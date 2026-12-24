use crate::book::cull::{Override, Overrides};
use crate::book::events::{EventTiers, Tier};
use crate::book::history::{HistoryStatus, Step};
use crate::book::pace::Book;
use crate::place_names::PlaceKey;
use crate::project::{self, ExportRecord, Project, ProjectSummary};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use crate::providers::{CachedAsset, ProviderId, SendRecord};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Bump this whenever the Swift analyzer's output changes shape or semantics.
/// Cached rows at an older version are ignored and re-analysed.
///
/// v2 (a9121da): the embedded-preview decode path changed which pixels are
/// analysed -- RAW and HEIC files are now analysed from the camera's
/// embedded preview rather than a full ImageIO demosaic. That shifts
/// aesthetics, sharpness, palette and phash for every RAW/HEIC row, so rows
/// cached under v1 must not be served as if they came from the same
/// pipeline as v2 rows (see raw-performance-report.md for the measured
/// deltas). This is the worked example for what counts as a "semantic
/// change" the next time this constant needs bumping.
///
/// v3: adds `clippedLow`, `clippedHigh` and `featurePrint`, and `contrast`
/// became the p5-p95 luma spread instead of min-max. `from_features` requires
/// the clipping fields, so a v2 row served from the cache would be refused as
/// incomplete. The bump turns that refusal into a re-analysis.
pub const ANALYZER_VERSION: u32 = 3;

pub const DEFAULT_CACHE_LIMIT: u64 = 2 * 1024 * 1024 * 1024;

/// How many states of a book are kept for undo, the current one included,
/// so `HISTORY_CAP - 1` edits can be stepped back. A 40-page book measures
/// around 17 KB of JSON, which puts a full timeline under a megabyte.
pub const HISTORY_CAP: i64 = 50;

/// A file's size and modified time. When both match what they were when the
/// file was last hashed, its contents are taken to be unchanged and the hash
/// is reused rather than read again -- the check backup and sync tools make.
/// Re-reading a folder of RAW files on an external drive took over a minute
/// when every photo was already analysed.
///
/// An edit that keeps both the size and the modified time slips past it.
/// Editors and cameras set the modified time on every write, so that takes a
/// tool that deliberately restores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub size: i64,
    pub modified_ns: i64,
}

impl FileStamp {
    /// How a file that would not even open is remembered in
    /// `analysis_failures`, which is otherwise keyed by content hash.
    ///
    /// There is no hash for a file whose bytes could not be read, and the
    /// size and modified time are the only identity left. They are also the
    /// right one: fix the file and its modified time moves, so the mark comes
    /// off by itself and the photo is news again.
    ///
    /// The prefix keeps this out of the hash namespace it shares the column
    /// with -- a content hash is hex and never contains a colon.
    pub fn failure_key(self) -> String {
        format!("stamp:{}:{}", self.size, self.modified_ns)
    }

    pub fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(Self {
            size: i64::try_from(meta.len()).ok()?,
            modified_ns: i64::try_from(modified.as_nanos()).ok()?,
        })
    }
}

fn provider_key(provider: ProviderId) -> &'static str {
    match provider {
        ProviderId::Pixajoy => "pixajoy",
    }
}

pub struct Db {
    pub(crate) conn: Connection,
}

impl Db {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let db = Self { conn: Connection::open(path)? };
        db.migrate()?;
        Ok(db)
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let db = Self { conn: Connection::open_in_memory()? };
        db.migrate()?;
        Ok(db)
    }

    /// A transaction for a write path that reads before it writes.
    ///
    /// Every Tauri command opens its own `Connection`, so two writes can be
    /// in flight at once. `unchecked_transaction` is DEFERRED: it takes its
    /// read snapshot at the first SELECT and only asks for the write lock at
    /// the first write, and if another connection has committed in between,
    /// SQLite refuses the upgrade with SQLITE_BUSY_SNAPSHOT. That is a
    /// refusal, not a wait -- no `busy_timeout` can retry it -- and the work
    /// being committed exists only in the caller's memory, so the refusal
    /// loses it. Taking the write lock at BEGIN turns the race back into a
    /// queue that `busy_timeout` can sit out.
    fn write_txn(&self) -> rusqlite::Result<Transaction<'_>> {
        Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
    }

    /// `project_photo_overrides` holds the user's own include/exclude
    /// decisions, keyed by content hash exactly as `Overrides` is. Unordered,
    /// unlike `project_photos`: it is a map, and nothing indexes into it
    /// positionally. `Auto` is never stored -- it is the ABSENCE of a
    /// decision (see `Overrides::set`), so a row for it would be a second
    /// representation of "no decision".
    fn migrate(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS features (
                 hash             TEXT PRIMARY KEY,
                 path             TEXT NOT NULL,
                 json             TEXT NOT NULL,
                 analyzer_version INTEGER NOT NULL,
                 created_at       INTEGER NOT NULL DEFAULT (unixepoch())
             );
             CREATE INDEX IF NOT EXISTS idx_features_version
                 ON features (analyzer_version);
             CREATE TABLE IF NOT EXISTS projects (
                 id            INTEGER PRIMARY KEY AUTOINCREMENT,
                 name          TEXT NOT NULL,
                 source_folder TEXT NOT NULL,
                 page_count    INTEGER NOT NULL,
                 photo_count   INTEGER NOT NULL,
                 book_json     TEXT NOT NULL,
                 created_at    INTEGER NOT NULL DEFAULT (unixepoch()),
                 updated_at    INTEGER NOT NULL DEFAULT (unixepoch())
             );
             CREATE INDEX IF NOT EXISTS idx_projects_updated_at
                 ON projects (updated_at);
             CREATE TABLE IF NOT EXISTS project_exports (
                 id          INTEGER PRIMARY KEY AUTOINCREMENT,
                 project_id  INTEGER NOT NULL REFERENCES projects(id),
                 output_dir  TEXT NOT NULL,
                 format      TEXT NOT NULL,
                 file_count  INTEGER NOT NULL,
                 exported_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             CREATE INDEX IF NOT EXISTS idx_project_exports_project_id
                 ON project_exports (project_id);
             CREATE TABLE IF NOT EXISTS project_photos (
                 project_id INTEGER NOT NULL REFERENCES projects(id),
                 position   INTEGER NOT NULL,
                 hash       TEXT NOT NULL,
                 PRIMARY KEY (project_id, position)
             );
             CREATE TABLE IF NOT EXISTS project_photo_overrides (
                 project_id INTEGER NOT NULL REFERENCES projects(id),
                 hash       TEXT NOT NULL,
                 state      TEXT NOT NULL,
                 PRIMARY KEY (project_id, hash)
             );
             CREATE TABLE IF NOT EXISTS project_event_tiers (
                 project_id INTEGER NOT NULL REFERENCES projects(id),
                 hash       TEXT NOT NULL,
                 tier       TEXT NOT NULL,
                 PRIMARY KEY (project_id, hash)
             );
             CREATE TABLE IF NOT EXISTS file_stamps (
                 path        TEXT PRIMARY KEY,
                 size        INTEGER NOT NULL,
                 modified_ns INTEGER NOT NULL,
                 hash        TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_file_stamps_by_stamp
                 ON file_stamps (size, modified_ns);
             CREATE TABLE IF NOT EXISTS analysis_failures (
                 hash    TEXT PRIMARY KEY,
                 path    TEXT NOT NULL,
                 message TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS drafts (
                 id         INTEGER PRIMARY KEY,
                 json       TEXT NOT NULL,
                 updated_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             CREATE TABLE IF NOT EXISTS project_folders (
                 project_id INTEGER NOT NULL REFERENCES projects(id),
                 position   INTEGER NOT NULL,
                 path       TEXT NOT NULL,
                 PRIMARY KEY (project_id, position)
             );
             CREATE TABLE IF NOT EXISTS book_history (
                 project_id INTEGER NOT NULL REFERENCES projects(id),
                 seq        INTEGER NOT NULL,
                 label      TEXT NOT NULL,
                 book_json  TEXT NOT NULL,
                 PRIMARY KEY (project_id, seq)
             );
             CREATE TABLE IF NOT EXISTS settings (
                 key   TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS place_names (
                 lat_e2 INTEGER NOT NULL,
                 lon_e2 INTEGER NOT NULL,
                 name   TEXT NOT NULL,
                 PRIMARY KEY (lat_e2, lon_e2)
             );
             CREATE TABLE IF NOT EXISTS provider_assets (
                 provider   TEXT NOT NULL,
                 account    TEXT NOT NULL,
                 hash       TEXT NOT NULL,
                 rendition  INTEGER NOT NULL,
                 asset_id   TEXT NOT NULL,
                 width      INTEGER NOT NULL,
                 height     INTEGER NOT NULL,
                 created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                 PRIMARY KEY (provider, account, hash, rendition)
             );
             CREATE TABLE IF NOT EXISTS provider_sends (
                 id          INTEGER PRIMARY KEY AUTOINCREMENT,
                 project_id  INTEGER NOT NULL REFERENCES projects(id),
                 record_json TEXT NOT NULL,
                 sent_at     INTEGER NOT NULL DEFAULT (unixepoch())
             );
             CREATE INDEX IF NOT EXISTS idx_provider_sends_project_id
                 ON provider_sends (project_id);
             CREATE TABLE IF NOT EXISTS custom_layouts (
                 id         TEXT PRIMARY KEY,
                 name       TEXT NOT NULL,
                 shape_json TEXT NOT NULL,
                 auto       INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                 updated_at INTEGER NOT NULL DEFAULT (unixepoch())
             );",
        )?;
        let has_deleted_at: bool = self
            .conn
            .prepare("SELECT 1 FROM pragma_table_info('projects') WHERE name = 'deleted_at'")?
            .exists([])?;
        if !has_deleted_at {
            self.conn.execute("ALTER TABLE projects ADD COLUMN deleted_at INTEGER", [])?;
        }
        let has_favourite: bool = self
            .conn
            .prepare("SELECT 1 FROM pragma_table_info('projects') WHERE name = 'favourite'")?
            .exists([])?;
        if !has_favourite {
            self.conn
                .execute("ALTER TABLE projects ADD COLUMN favourite INTEGER NOT NULL DEFAULT 0", [])?;
        }
        let has_history_seq: bool = self
            .conn
            .prepare("SELECT 1 FROM pragma_table_info('projects') WHERE name = 'history_seq'")?
            .exists([])?;
        if !has_history_seq {
            self.conn.execute("ALTER TABLE projects ADD COLUMN history_seq INTEGER", [])?;
        }
        let has_last_used_at: bool = self
            .conn
            .prepare("SELECT 1 FROM pragma_table_info('features') WHERE name = 'last_used_at'")?
            .exists([])?;
        if !has_last_used_at {
            self.conn.execute_batch(
                "ALTER TABLE features ADD COLUMN last_used_at INTEGER;
                 UPDATE features SET last_used_at = created_at WHERE last_used_at IS NULL;",
            )?;
        }
        Ok(())
    }

    /// The assets `account` already holds at `provider` for `hashes`, in the
    /// given rendition. Holds ids and sizes only, never pixels.
    pub fn provider_assets(
        &self,
        provider: ProviderId,
        account: &str,
        rendition: u32,
        hashes: &[String],
    ) -> rusqlite::Result<HashMap<String, CachedAsset>> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, width, height FROM provider_assets
             WHERE provider = ?1 AND account = ?2 AND rendition = ?3 AND hash = ?4",
        )?;
        let mut found = HashMap::new();
        for hash in hashes {
            let row = stmt
                .query_row(rusqlite::params![provider_key(provider), account, rendition, hash], |r| {
                    Ok(CachedAsset { asset_id: r.get(0)?, width: r.get(1)?, height: r.get(2)? })
                })
                .optional()?;
            if let Some(asset) = row {
                found.insert(hash.clone(), asset);
            }
        }
        Ok(found)
    }

    pub fn put_provider_asset(
        &self,
        provider: ProviderId,
        account: &str,
        rendition: u32,
        hash: &str,
        asset: &CachedAsset,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO provider_assets (provider, account, hash, rendition, asset_id, width, height)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(provider, account, hash, rendition) DO UPDATE SET
                 asset_id = excluded.asset_id, width = excluded.width, height = excluded.height,
                 created_at = unixepoch()",
            rusqlite::params![provider_key(provider), account, hash, rendition, asset.asset_id, asset.width, asset.height],
        )?;
        Ok(())
    }

    /// Forgets assets the provider no longer has, so they upload again.
    pub fn forget_provider_assets(&self, provider: ProviderId, account: &str, asset_ids: &[String]) -> rusqlite::Result<()> {
        let mut stmt =
            self.conn.prepare("DELETE FROM provider_assets WHERE provider = ?1 AND account = ?2 AND asset_id = ?3")?;
        for id in asset_ids {
            stmt.execute(rusqlite::params![provider_key(provider), account, id])?;
        }
        Ok(())
    }

    pub fn record_send(&self, project_id: i64, record: &SendRecord) -> rusqlite::Result<()> {
        let json = serde_json::to_string(record).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        self.conn.execute(
            "INSERT INTO provider_sends (project_id, record_json) VALUES (?1, ?2)",
            rusqlite::params![project_id, json],
        )?;
        Ok(())
    }

    /// A project's sends, newest first.
    pub fn sends(&self, project_id: i64) -> rusqlite::Result<Vec<SendRecord>> {
        let mut stmt =
            self.conn.prepare("SELECT record_json FROM provider_sends WHERE project_id = ?1 ORDER BY id DESC")?;
        let rows = stmt.query_map([project_id], |r| r.get::<_, String>(0))?;
        rows.map(|json| {
            serde_json::from_str(&json?)
                .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
        })
        .collect()
    }

    pub fn get_features(&self, hash: &str) -> rusqlite::Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT json FROM features WHERE hash = ?1 AND analyzer_version = ?2",
                rusqlite::params![hash, ANALYZER_VERSION],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn put_features(&self, hash: &str, path: &str, json: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO features (hash, path, json, analyzer_version, last_used_at)
             VALUES (?1, ?2, ?3, ?4, unixepoch())
             ON CONFLICT(hash) DO UPDATE SET
                 path = excluded.path,
                 json = excluded.json,
                 analyzer_version = excluded.analyzer_version,
                 last_used_at = excluded.last_used_at",
            rusqlite::params![hash, path, json, ANALYZER_VERSION],
        )?;
        Ok(())
    }

    /// Marks cache hits as used now, for least-recently-used eviction. One
    /// transaction for the whole batch: a commit per row would fsync once per
    /// photo on a folder that is otherwise answered entirely from the cache.
    pub fn touch_features(&self, hashes: &[&str]) -> rusqlite::Result<()> {
        if hashes.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut touch = tx.prepare_cached("UPDATE features SET last_used_at = unixepoch() WHERE hash = ?1")?;
            for hash in hashes {
                touch.execute([hash])?;
            }
        }
        tx.commit()
    }

    /// How many bytes of analysis cache the user allows. Stored as text
    /// because SQLite integers are signed and the limit is a `u64`.
    pub fn cache_limit(&self) -> rusqlite::Result<u64> {
        let stored: Option<String> = self
            .conn
            .query_row("SELECT value FROM settings WHERE key = 'cache_limit_bytes'", [], |r| r.get(0))
            .optional()?;
        Ok(stored.and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_CACHE_LIMIT))
    }

    pub fn set_cache_limit(&self, limit_bytes: u64) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('cache_limit_bytes', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [limit_bytes.to_string()],
        )?;
        Ok(())
    }

    /// The Graphics setting, or `None` when the user never chose one (or a
    /// newer build stored a mode this one does not know), which
    /// `graphics::status` reads as Auto.
    pub fn graphics_mode(&self) -> rusqlite::Result<Option<crate::graphics::GraphicsMode>> {
        let stored: Option<String> = self
            .conn
            .query_row("SELECT value FROM settings WHERE key = 'graphics_mode'", [], |r| r.get(0))
            .optional()?;
        Ok(stored.as_deref().and_then(crate::graphics::GraphicsMode::parse))
    }

    pub fn set_graphics_mode(&self, mode: crate::graphics::GraphicsMode) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('graphics_mode', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [mode.as_str()],
        )?;
        Ok(())
    }

    /// Apple's name for a place, if it has named it before. See
    /// `place_names::name_chapters`.
    pub fn place_name(&self, key: PlaceKey) -> rusqlite::Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT name FROM place_names WHERE lat_e2 = ?1 AND lon_e2 = ?2",
                rusqlite::params![key.lat_e2, key.lon_e2],
                |r| r.get(0),
            )
            .optional()
    }

    pub fn put_place_name(&self, key: PlaceKey, name: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO place_names (lat_e2, lon_e2, name) VALUES (?1, ?2, ?3)
             ON CONFLICT(lat_e2, lon_e2) DO UPDATE SET name = excluded.name",
            rusqlite::params![key.lat_e2, key.lon_e2, name],
        )?;
        Ok(())
    }

    /// The content hash last computed for `path`, with the size and modified
    /// time the file had then. See `FileStamp`.
    pub fn get_stamp(&self, path: &str) -> rusqlite::Result<Option<(FileStamp, String)>> {
        self.conn
            .prepare_cached("SELECT size, modified_ns, hash FROM file_stamps WHERE path = ?1")?
            .query_row([path], |row| {
                Ok((FileStamp { size: row.get(0)?, modified_ns: row.get(1)? }, row.get(2)?))
            })
            .optional()
    }

    /// Remember that analysing this photo was tried and did not work.
    ///
    /// Keyed by content hash, like the feature cache, so the same bytes under
    /// two names are one failure. `path` and `message` are for whoever reads
    /// the log next; nothing branches on them.
    pub fn put_analysis_failure(&self, hash: &str, path: &str, message: &str) -> rusqlite::Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO analysis_failures (hash, path, message) VALUES (?1, ?2, ?3)
                 ON CONFLICT(hash) DO UPDATE SET path = excluded.path, message = excluded.message",
            )?
            .execute((hash, path, message))?;
        Ok(())
    }

    /// Take the mark off a photo that analysed after all.
    ///
    /// Called on every successful record, not just the retried ones, so it
    /// has to be cheap and silent about a hash that was never marked.
    pub fn clear_analysis_failure(&self, hash: &str) -> rusqlite::Result<()> {
        self.conn
            .prepare_cached("DELETE FROM analysis_failures WHERE hash = ?1")?
            .execute([hash])?;
        Ok(())
    }

    /// Every photo analysis has given up on.
    ///
    /// `folder_check` subtracts these from its count of photos the book has
    /// never seen. Without it a photo Vision could not read was counted new
    /// on every open, and the "Edit photos" run the count invites would fail
    /// on it again and leave the number exactly where it was.
    pub fn failed_hashes(&self) -> rusqlite::Result<HashSet<String>> {
        self.conn
            .prepare_cached("SELECT hash FROM analysis_failures")?
            .query_map([], |row| row.get(0))?
            .collect()
    }

    /// Every hash recorded for a file of this exact size and modified time,
    /// whatever it was called at the time.
    ///
    /// For recognising a file that MOVED. A rename or a re-copy gives a photo
    /// a path nothing has ever hashed, and without this `folder_check` calls
    /// every one of them new -- so a batch rename after building a book left
    /// "412 new photos" on screen that re-analysing could never clear.
    ///
    /// Size and modified time together, because that is what a rename keeps
    /// and an edit changes. Two genuinely different photos would have to
    /// agree on their byte count AND on the nanosecond they were written to
    /// be confused, and the cost of that is one uncounted new photo.
    pub fn hashes_for_stamp(&self, stamp: FileStamp) -> rusqlite::Result<Vec<String>> {
        self.conn
            .prepare_cached("SELECT hash FROM file_stamps WHERE size = ?1 AND modified_ns = ?2")?
            .query_map([stamp.size, stamp.modified_ns], |row| row.get(0))?
            .collect()
    }

    /// Records the hash computed for each file, in one transaction.
    pub fn put_stamps(&self, stamps: &[(&str, FileStamp, &str)]) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO file_stamps (path, size, modified_ns, hash) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(path) DO UPDATE SET
                     size = excluded.size, modified_ns = excluded.modified_ns, hash = excluded.hash",
            )?;
            for (path, stamp, hash) in stamps {
                insert.execute(rusqlite::params![path, stamp.size, stamp.modified_ns, hash])?;
            }
        }
        tx.commit()
    }

    /// Drafts not yet generated into a book, as the webview saved them. The
    /// JSON is the webview's own record; nothing here reads inside it.
    pub fn list_drafts(&self) -> rusqlite::Result<Vec<(i64, String)>> {
        // Even an unreadable draft owns its id. Let the webview reserve it.
        let mut rows = self.conn.prepare("SELECT id, json FROM drafts ORDER BY id")?;
        let drafts = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect();
        drafts
    }

    pub fn save_draft(&self, id: i64, json: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO drafts (id, json) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET json = excluded.json, updated_at = unixepoch()",
            rusqlite::params![id, json],
        )?;
        Ok(())
    }

    pub fn delete_draft(&self, id: i64) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM drafts WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Persists a new project. `book` is serialised whole into `book_json`
    /// (see `project.rs` for why); `page_count`/`photo_count` are
    /// denormalised alongside it so `list_projects` never has to parse
    /// JSON. Returns the new row's id.
    ///
    /// `photo_hashes` is the content hash of every photo the book was
    /// assembled against, in that slice's own order -- see
    /// `Project::photo_hashes` for why the ORDER and the FULL set are both
    /// load-bearing. Written in the same transaction as the project row, so
    /// a half-written project (a book whose photo list is missing or short)
    /// is not a state that can exist.
    ///
    /// `overrides` is written in that SAME transaction, for the same reason.
    /// The user's include/exclude decisions are the only record of what they
    /// asked for that differs from what the engine would have chosen; a
    /// project that reopened without them would silently revert every one of
    /// those decisions to `Auto`, which is exactly the "the analysis was
    /// lost" failure this table exists to avoid repeating.
    pub fn save_project(
        &self,
        name: &str,
        source_folder: &str,
        book: &Book,
        photo_hashes: &[String],
        overrides: &Overrides,
    ) -> rusqlite::Result<i64> {
        self.save_project_in(name, &[source_folder.to_string()], book, photo_hashes, overrides)
    }

    /// As `save_project`, for a book drawn from several folders. Delegates to
    /// `save_project_with` with no tier choices: every caller that has not
    /// been taught about event tiers saves a project with none, which is
    /// exactly what an absent choice means (see `EventTiers`).
    pub fn save_project_in(
        &self,
        name: &str,
        source_folders: &[String],
        book: &Book,
        photo_hashes: &[String],
        overrides: &Overrides,
    ) -> rusqlite::Result<i64> {
        self.save_project_with(name, source_folders, book, photo_hashes, overrides, &EventTiers::new())
    }

    /// As `save_project_in`, also persisting the user's event tier choices.
    /// The first folder also lands in `projects.source_folder`, which the
    /// list reads for its label and which every row saved before
    /// `project_folders` existed relies on; the full list lives in
    /// `project_folders`, in the order the user picked them.
    ///
    /// `tiers` is written in the SAME transaction as the project row and the
    /// overrides, for the same reason overrides are: a project that reopened
    /// without them would silently revert every tier choice to the engine's
    /// own suggestion, which is exactly the failure this table exists to
    /// avoid.
    pub fn save_project_with(
        &self,
        name: &str,
        source_folders: &[String],
        book: &Book,
        photo_hashes: &[String],
        overrides: &Overrides,
        tiers: &EventTiers,
    ) -> rusqlite::Result<i64> {
        let book_json = serde_json::to_string(book)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let (page_count, photo_count) = project::book_counts(book);
        let first = source_folders.first().cloned().unwrap_or_default();

        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO projects (name, source_folder, page_count, photo_count, book_json)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![name, first, page_count, photo_count, book_json],
        )?;
        let id = tx.last_insert_rowid();
        {
            let mut stmt = tx.prepare(
                "INSERT INTO project_folders (project_id, position, path) VALUES (?1, ?2, ?3)",
            )?;
            for (position, path) in source_folders.iter().enumerate() {
                stmt.execute(rusqlite::params![id, position as i64, path])?;
            }
        }
        {
            let mut stmt = tx.prepare(
                "INSERT INTO project_photos (project_id, position, hash) VALUES (?1, ?2, ?3)",
            )?;
            for (position, hash) in photo_hashes.iter().enumerate() {
                stmt.execute(rusqlite::params![id, position as i64, hash])?;
            }
        }
        {
            let mut stmt = tx.prepare(
                "INSERT INTO project_photo_overrides (project_id, hash, state) VALUES (?1, ?2, ?3)",
            )?;
            for (hash, state) in overrides.iter() {
                stmt.execute(rusqlite::params![id, hash, state.as_str()])?;
            }
        }
        {
            let mut stmt = tx.prepare(
                "INSERT INTO project_event_tiers (project_id, hash, tier) VALUES (?1, ?2, ?3)",
            )?;
            for (hash, tier) in tiers.iter() {
                stmt.execute(rusqlite::params![id, hash, tier.as_str()])?;
            }
        }
        tx.commit()?;
        Ok(id)
    }

    /// Loads a project and its export history. `None` if `id` does not
    /// exist.
    pub fn load_project(&self, id: i64) -> rusqlite::Result<Option<Project>> {
        let row = self
            .conn
            .query_row(
                "SELECT name, source_folder, book_json, created_at, updated_at
                 FROM projects WHERE id = ?1 AND deleted_at IS NULL",
                rusqlite::params![id],
                |row| {
                    let name: String = row.get(0)?;
                    let source_folder: String = row.get(1)?;
                    let book_json: String = row.get(2)?;
                    let created_at: i64 = row.get(3)?;
                    let updated_at: i64 = row.get(4)?;
                    Ok((name, source_folder, book_json, created_at, updated_at))
                },
            )
            .optional()?;

        let Some((name, source_folder, book_json, created_at, updated_at)) = row else {
            return Ok(None);
        };

        let book: Book = serde_json::from_str(&book_json).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(e))
        })?;

        // `ORDER BY position` is not cosmetic: `Placement::photo_index`
        // indexes this list positionally, so any other order silently
        // repoints every placement at a different photo.
        let mut stmt = self
            .conn
            .prepare("SELECT hash FROM project_photos WHERE project_id = ?1 ORDER BY position ASC")?;
        let photo_hashes = stmt
            .query_map(rusqlite::params![id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut stmt = self
            .conn
            .prepare("SELECT hash, state FROM project_photo_overrides WHERE project_id = ?1")?;
        let overrides = stmt
            .query_map(rusqlite::params![id], |row| {
                let hash: String = row.get(0)?;
                let token: String = row.get(1)?;
                // An unrecognised token fails the LOAD rather than degrading
                // to `Auto`. Silently forgetting a decision the user made is
                // the failure this feature exists to prevent, and it would be
                // invisible: the project would simply open with the engine's
                // own verdict and look correct.
                let state = Override::from_token(&token).ok_or_else(|| {
                    rusqlite::Error::FromSqlConversionFailure(
                        1,
                        rusqlite::types::Type::Text,
                        format!("unknown photo override state {token:?}").into(),
                    )
                })?;
                Ok((hash, state))
            })?
            .collect::<rusqlite::Result<Overrides>>()?;

        let mut stmt = self.conn.prepare("SELECT hash, tier FROM project_event_tiers WHERE project_id = ?1")?;
        let tiers = stmt
            .query_map(rusqlite::params![id], |row| {
                let hash: String = row.get(0)?;
                let token: String = row.get(1)?;
                // As with overrides: an unrecognised tier token fails the
                // LOAD rather than degrading to the engine's own suggestion.
                // Silently forgetting the user's choice is invisible -- the
                // project would simply open showing `suggest`'s verdict and
                // look correct -- which is worse than refusing to open.
                let tier = Tier::from_token(&token).ok_or_else(|| {
                    rusqlite::Error::FromSqlConversionFailure(
                        1,
                        rusqlite::types::Type::Text,
                        format!("unknown event tier {token:?}").into(),
                    )
                })?;
                Ok((hash, tier))
            })?
            .collect::<rusqlite::Result<EventTiers>>()?;

        let source_folders = self.project_folders(id, &source_folder)?;

        let mut stmt = self.conn.prepare(
            "SELECT output_dir, format, file_count, exported_at
             FROM project_exports WHERE project_id = ?1 ORDER BY exported_at ASC, id ASC",
        )?;
        let exports = stmt
            .query_map(rusqlite::params![id], |row| {
                let output_dir: String = row.get(0)?;
                let format: String = row.get(1)?;
                let file_count: i64 = row.get(2)?;
                let at: i64 = row.get(3)?;
                Ok(ExportRecord { at, output_dir, format, file_count: file_count as usize })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(Some(Project {
            id,
            name,
            source_folder,
            source_folders,
            created_at,
            updated_at,
            book,
            photo_hashes,
            overrides,
            tiers,
            exports,
        }))
    }

    /// The folders a project was analysed from, in the order they were
    /// picked. A row saved before `project_folders` existed has none, and its
    /// one `source_folder` column IS the list.
    fn project_folders(&self, id: i64, source_folder: &str) -> rusqlite::Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path FROM project_folders WHERE project_id = ?1 ORDER BY position ASC")?;
        let folders = stmt
            .query_map(rusqlite::params![id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(if folders.is_empty() { vec![source_folder.to_string()] } else { folders })
    }

    /// Summaries for every saved project, newest-updated first.
    pub fn list_projects(&self) -> rusqlite::Result<Vec<ProjectSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, source_folder, page_count, photo_count, created_at, updated_at, favourite
             FROM projects WHERE deleted_at IS NULL ORDER BY updated_at DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ProjectSummary {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    source_folder: row.get(2)?,
                    source_folders: Vec::new(),
                    page_count: row.get(3)?,
                    photo_count: row.get(4)?,
                    created_at: row.get(5)?,
                    updated_at: row.get(6)?,
                    favourite: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|mut summary| {
                summary.source_folders = self.project_folders(summary.id, &summary.source_folder)?;
                Ok(summary)
            })
            .collect()
    }

    /// Appends an export to a project's history. The persisted timestamp
    /// always comes from SQLite's `unixepoch()`, not `rec.at` -- see the
    /// doc comment on `ExportRecord`.
    pub fn record_export(&self, project_id: i64, rec: &ExportRecord) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO project_exports (project_id, output_dir, format, file_count)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![project_id, rec.output_dir, rec.format, rec.file_count as i64],
        )?;
        Ok(())
    }

    /// Saves `book` as the project's current state and records the step that
    /// produced it, so `step_book` can walk back to what was there before.
    /// Returns the rows affected (0 or 1), like `rename_project`.
    ///
    /// ## The timeline
    ///
    /// `book_history` holds successive whole states of the book, numbered by
    /// `seq`, and `projects.history_seq` says which one the project is
    /// currently showing. `label` names the edit that produced the state it
    /// is stored with, which is what the Undo control reads.
    ///
    /// A project saved before any of this existed -- or simply never edited
    /// -- has a NULL `history_seq`, so the first commit seeds `seq` 0 from
    /// the book already on disk. That state is the one undo returns to, and
    /// nothing produced it, so its label is empty.
    ///
    /// Everything happens in one transaction with the `projects` write: the
    /// row at `history_seq` and `projects.book_json` are the same book, and
    /// a crash between the two would make the Undo control lie.
    pub fn commit_book(&self, id: i64, book: &Book, label: &str) -> rusqlite::Result<usize> {
        let book_json = serde_json::to_string(book)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let tx = self.write_txn()?;
        let current: Option<(String, Option<i64>)> = tx
            .query_row(
                "SELECT book_json, history_seq FROM projects WHERE id = ?1 AND deleted_at IS NULL",
                rusqlite::params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((saved_json, seq)) = current else {
            return Ok(0);
        };
        let seq = match seq {
            Some(seq) => seq,
            None => {
                tx.execute(
                    "INSERT OR REPLACE INTO book_history (project_id, seq, label, book_json)
                     VALUES (?1, 0, '', ?2)",
                    rusqlite::params![id, saved_json],
                )?;
                0
            }
        };
        // An edit made after an undo abandons the branch redo would have
        // re-applied, which is what every undo stack does and what stops the
        // two controls describing different books.
        tx.execute(
            "DELETE FROM book_history WHERE project_id = ?1 AND seq > ?2",
            rusqlite::params![id, seq],
        )?;
        let next = seq + 1;
        tx.execute(
            "INSERT INTO book_history (project_id, seq, label, book_json) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![id, next, label, book_json],
        )?;
        tx.execute(
            "DELETE FROM book_history WHERE project_id = ?1 AND seq <= ?2",
            rusqlite::params![id, next - HISTORY_CAP],
        )?;
        let changed = write_book(&tx, id, &book_json, book, next)?;
        tx.commit()?;
        Ok(changed)
    }

    /// Moves the project one state along its timeline and returns the book
    /// now saved, or `None` when there is nothing that way -- which is what
    /// a Cmd-Z at the start of the timeline should do, rather than fail.
    pub fn step_book(&self, id: i64, step: Step) -> rusqlite::Result<Option<Book>> {
        let tx = self.write_txn()?;
        let Some(Some(seq)) = self.history_seq(&tx, id)? else {
            return Ok(None);
        };
        let target = match step {
            Step::Undo => seq - 1,
            Step::Redo => seq + 1,
        };
        let found: Option<String> = tx
            .query_row(
                "SELECT book_json FROM book_history WHERE project_id = ?1 AND seq = ?2",
                rusqlite::params![id, target],
                |row| row.get(0),
            )
            .optional()?;
        let Some(book_json) = found else {
            return Ok(None);
        };
        let book: Book = serde_json::from_str(&book_json).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })?;
        write_book(&tx, id, &book_json, &book, target)?;
        tx.commit()?;
        Ok(Some(book))
    }

    /// What the Undo and Redo controls may offer this project right now.
    pub fn history_status(&self, id: i64) -> rusqlite::Result<HistoryStatus> {
        let Some(Some(seq)) = self.history_seq(&self.conn, id)? else {
            return Ok(HistoryStatus::default());
        };
        let label = |at: i64| -> rusqlite::Result<Option<String>> {
            self.conn
                .query_row(
                    "SELECT label FROM book_history WHERE project_id = ?1 AND seq = ?2",
                    rusqlite::params![id, at],
                    |row| row.get(0),
                )
                .optional()
        };
        // The label of the CURRENT state names the edit that produced it,
        // which is the one undo reverses -- but only if the state before it
        // is still kept. Trimming the oldest is what makes that "only if"
        // real rather than theoretical.
        let undo = match label(seq - 1)? {
            Some(_) => label(seq)?,
            None => None,
        };
        Ok(HistoryStatus { undo, redo: label(seq + 1)? })
    }

    /// The project's place on its timeline: `None` if there is no such
    /// project, `Some(None)` if it has never been edited.
    fn history_seq(&self, conn: &Connection, id: i64) -> rusqlite::Result<Option<Option<i64>>> {
        conn.query_row(
            "SELECT history_seq FROM projects WHERE id = ?1 AND deleted_at IS NULL",
            rusqlite::params![id],
            |row| row.get(0),
        )
        .optional()
    }

    /// Appends one photo to a project's list and returns the position it
    /// landed at, which is its `Placement::photo_index`.
    ///
    /// Append, never insert: `project_photos.position` is what every
    /// placement in the saved book indexes into, so putting a hash anywhere
    /// but the end would silently repoint every placement after it at the
    /// wrong photo. The same reason `commit_book` leaves this table
    /// alone.
    ///
    /// No deduplication. The list is positional and the same hash may hold
    /// two positions legitimately (two byte-identical files, both placed), so
    /// whether an already-listed photo should be reused instead of appended
    /// is a decision only the caller has the context to make.
    ///
    /// The new position is the ROW COUNT, not `MAX(position) + 1`. The two
    /// agree while positions run contiguously from 0, which is the only way
    /// they are ever written, and only the count is the index `load_project`
    /// will hand the photo back at -- it reads `ORDER BY position` and
    /// numbers the result 0..n itself, so a gap would already have broken the
    /// mapping before this function ran. If contiguity is ever violated the
    /// count collides with an existing row and the primary key on
    /// `(project_id, position)` refuses the insert, which is the loud failure
    /// this file prefers: the quiet alternative is a book whose placements
    /// silently point one photo along.
    ///
    /// The read and the write are one transaction, so two imports racing for
    /// the same project cannot both take the same position.
    pub fn append_project_photo(&self, project_id: i64, hash: &str) -> rusqlite::Result<usize> {
        let tx = self.write_txn()?;
        let next: i64 = tx.query_row(
            "SELECT COUNT(*) FROM project_photos WHERE project_id = ?1",
            rusqlite::params![project_id],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO project_photos (project_id, position, hash) VALUES (?1, ?2, ?3)",
            rusqlite::params![project_id, next, hash],
        )?;
        tx.commit()?;
        Ok(next as usize)
    }

    /// Renames a project. Returns the number of rows affected (0 or 1), so a
    /// caller can tell "renamed" from "that id does not exist" without a
    /// separate lookup -- `rename_project` (the Tauri command) turns 0 into
    /// the same "project no longer exists" error `open_project` already
    /// gives for a missing `load_project`.
    ///
    /// `updated_at` is stamped again here, same as `record_export`: a rename
    /// is a real edit, and `list_projects`' "newest first" ordering should
    /// reflect it.
    pub fn rename_project(&self, id: i64, name: &str) -> rusqlite::Result<usize> {
        self.conn.execute(
            "UPDATE projects SET name = ?1, updated_at = unixepoch() WHERE id = ?2",
            rusqlite::params![name, id],
        )
    }

    /// Stars or unstars a project. Returns the rows affected, 0 for an id
    /// that is gone or in the trash. `updated_at` is left alone, unlike
    /// `rename_project`: starring files a book, it does not edit it.
    pub fn set_favourite(&self, id: i64, favourite: bool) -> rusqlite::Result<usize> {
        self.conn.execute(
            "UPDATE projects SET favourite = ?1 WHERE id = ?2 AND deleted_at IS NULL",
            rusqlite::params![favourite, id],
        )
    }

    /// Moves a project to the trash: it is no longer listed or loadable, but
    /// nothing is removed, so `restore_project` can undo it until
    /// `purge_deleted` clears it.
    pub fn delete_project(&self, id: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE projects SET deleted_at = unixepoch() WHERE id = ?1 AND deleted_at IS NULL",
            rusqlite::params![id],
        )?;
        Ok(())
    }

    /// Takes a project back out of the trash. Returns the rows affected, 0
    /// once it has been purged.
    pub fn restore_project(&self, id: i64) -> rusqlite::Result<usize> {
        self.conn.execute("UPDATE projects SET deleted_at = NULL WHERE id = ?1", rusqlite::params![id])
    }

    /// Permanently removes every project trashed at or before `before`
    /// (unix seconds). Returns how many.
    pub fn purge_deleted(&self, before: i64) -> rusqlite::Result<usize> {
        let ids: Vec<i64> = self
            .conn
            .prepare("SELECT id FROM projects WHERE deleted_at <= ?1")?
            .query_map(rusqlite::params![before], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for &id in &ids {
            self.purge_project(id)?;
        }
        Ok(ids.len())
    }

    /// Removes a project for good, with every export row recorded against
    /// it, its photo list, its folder list, the user's overrides for it and
    /// its event tier choices and its provider sends. The child rows go first: `migrate()` turns
    /// `PRAGMA foreign_keys` on, and no child table declares `ON DELETE
    /// CASCADE`.
    pub(crate) fn purge_project(&self, id: i64) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM project_exports WHERE project_id = ?1", rusqlite::params![id])?;
        self.conn.execute("DELETE FROM project_photos WHERE project_id = ?1", rusqlite::params![id])?;
        self.conn.execute(
            "DELETE FROM project_photo_overrides WHERE project_id = ?1",
            rusqlite::params![id],
        )?;
        self.conn.execute(
            "DELETE FROM project_event_tiers WHERE project_id = ?1",
            rusqlite::params![id],
        )?;
        self.conn.execute("DELETE FROM project_folders WHERE project_id = ?1", rusqlite::params![id])?;
        self.conn.execute("DELETE FROM book_history WHERE project_id = ?1", rusqlite::params![id])?;
        self.conn.execute("DELETE FROM provider_sends WHERE project_id = ?1", rusqlite::params![id])?;
        self.conn.execute("DELETE FROM projects WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    }
}

/// Writes a book into the `projects` row and puts the project at `seq` on
/// its timeline, re-deriving the denormalised counts the book list reads.
/// Shared by `commit_book` and `step_book` so an undone book is stored
/// exactly the way an edited one is.
fn write_book(
    conn: &Connection,
    id: i64,
    book_json: &str,
    book: &Book,
    seq: i64,
) -> rusqlite::Result<usize> {
    let (page_count, photo_count) = project::book_counts(book);
    conn.execute(
        "UPDATE projects SET book_json = ?1, page_count = ?2, photo_count = ?3,
         updated_at = unixepoch(), history_seq = ?4 WHERE id = ?5",
        rusqlite::params![book_json, page_count, photo_count, seq, id],
    )
}

#[cfg(test)]
mod tests {
    /// `fixture_book` with a different seed, a different page count and a
    /// locked opening, so a snapshot that lost any of the three is visible.
    /// `controls` is the point: it is the part of a `Book` that `BookLayout`
    /// does not carry, so a webview-side undo could never restore it.
    fn edited_book(seed: u64, locked: bool) -> Book {
        let mut book = fixture_book();
        book.seed = seed;
        let mut tail = book.pages[1].clone();
        tail.number = 3;
        book.pages.push(tail);
        if locked {
            book.controls.insert(0, crate::book::edit::OpeningControls {
                locked: true,
                rejected: vec!["spread-a".into()],
                rerolls: 2,
            });
        }
        book
    }

    fn saved(db: &Db) -> i64 {
        db.save_project("Book", "/tmp/book", &fixture_book(), &fixture_hashes(), &Overrides::new())
            .unwrap()
    }

    fn book_of(db: &Db, id: i64) -> Book {
        db.load_project(id).unwrap().unwrap().book
    }

    /// The lookup that recognises a photo which was renamed or re-copied:
    /// keyed by what a move KEEPS (the byte count and the modified time),
    /// never by the path, which is the only thing a move changes.
    #[test]
    fn hashes_for_stamp_finds_a_photo_under_whatever_it_is_called_now() {
        let db = Db::open_in_memory().unwrap();
        let stamp = FileStamp { size: 4_200, modified_ns: 1_700_000_000_000_000_000 };
        let edited = FileStamp { size: 4_300, modified_ns: stamp.modified_ns };
        db.put_stamps(&[
            ("/photos/IMG_0001.jpg", stamp, "aaa"),
            ("/photos/copy of IMG_0001.jpg", stamp, "aaa"),
            ("/photos/IMG_0002.jpg", edited, "bbb"),
        ])
        .unwrap();

        let mut found = db.hashes_for_stamp(stamp).unwrap();
        found.sort();
        found.dedup();
        assert_eq!(found, vec!["aaa".to_string()], "a different size is a different file");

        assert_eq!(db.hashes_for_stamp(edited).unwrap(), vec!["bbb".to_string()]);
        let never_seen = FileStamp { size: 4_200, modified_ns: 1 };
        assert!(db.hashes_for_stamp(never_seen).unwrap().is_empty(), "a different mtime is a different file");
    }

    /// The record that stops a photo Vision could not read being counted as
    /// one the book has never seen, run after run, by a re-analysis that can
    /// never clear it.
    #[test]
    fn failed_hashes_lists_what_analysis_gave_up_on() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.failed_hashes().unwrap().is_empty(), "nothing has failed yet");

        db.put_analysis_failure("aaa", "/photos/broken.jpg", "sidecar failed twice").unwrap();
        db.put_analysis_failure("bbb", "/photos/truncated.heic", "record count mismatch").unwrap();
        let found = db.failed_hashes().unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.contains("aaa") && found.contains("bbb"));
    }

    /// Retrying is the whole point of not hiding these photos: a run that
    /// finally reads one has to take the mark off, or the book would count it
    /// as unanalysable while it sits on a page.
    #[test]
    fn a_photo_that_analyses_on_a_later_run_stops_counting_as_failed() {
        let db = Db::open_in_memory().unwrap();
        db.put_analysis_failure("aaa", "/photos/broken.jpg", "sidecar failed twice").unwrap();
        db.clear_analysis_failure("aaa").unwrap();
        assert!(db.failed_hashes().unwrap().is_empty());
        // Clearing one nothing ever recorded is not an error: every success
        // clears, and almost none of them had failed.
        db.clear_analysis_failure("never-seen").unwrap();
    }

    /// Two files with the same bytes fail for the same reason, and the second
    /// attempt must not collide with the first.
    #[test]
    fn put_analysis_failure_replaces_the_row_for_a_hash_it_already_has() {
        let db = Db::open_in_memory().unwrap();
        db.put_analysis_failure("aaa", "/photos/one.jpg", "sidecar failed twice").unwrap();
        db.put_analysis_failure("aaa", "/photos/two.jpg", "record count mismatch").unwrap();
        assert_eq!(db.failed_hashes().unwrap().len(), 1);
        let (path, message): (String, String) = db
            .conn
            .query_row("SELECT path, message FROM analysis_failures WHERE hash = 'aaa'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((path.as_str(), message.as_str()), ("/photos/two.jpg", "record count mismatch"));
    }

    #[test]
    fn commit_book_lets_the_edit_be_undone_back_to_the_book_that_was_saved_before_it() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        let before = book_of(&db, id);

        assert_eq!(db.commit_book(id, &edited_book(7, false), "resize").unwrap(), 1);
        assert_eq!(book_of(&db, id).seed, 7);

        assert_eq!(db.step_book(id, Step::Undo).unwrap(), Some(before.clone()));
        assert_eq!(book_of(&db, id), before);
    }

    #[test]
    fn stepping_back_restores_the_controls_a_layout_could_not_have_carried() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        db.commit_book(id, &edited_book(7, true), "lock").unwrap();
        assert!(book_of(&db, id).controls[&0].locked);

        db.step_book(id, Step::Undo).unwrap();
        assert!(book_of(&db, id).controls.is_empty(), "the lock survived the undo");

        db.step_book(id, Step::Redo).unwrap();
        let back = book_of(&db, id);
        assert!(back.controls[&0].locked);
        assert_eq!(back.controls[&0].rerolls, 2);
        assert_eq!(back.controls[&0].rejected, vec!["spread-a".to_string()]);
    }

    #[test]
    fn the_controls_say_what_stepping_either_way_would_do() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        assert_eq!(db.history_status(id).unwrap(), HistoryStatus::default());

        db.commit_book(id, &edited_book(7, false), "resize").unwrap();
        assert_eq!(
            db.history_status(id).unwrap(),
            HistoryStatus { undo: Some("resize".into()), redo: None }
        );

        db.step_book(id, Step::Undo).unwrap();
        assert_eq!(
            db.history_status(id).unwrap(),
            HistoryStatus { undo: None, redo: Some("resize".into()) }
        );
    }

    #[test]
    fn undo_and_redo_walk_a_run_of_edits_one_at_a_time_and_in_order() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        for (seed, label) in [(7, "resize"), (8, "crop"), (9, "swap")] {
            db.commit_book(id, &edited_book(seed, false), label).unwrap();
        }

        // Bounded, not `while let`: a `step_book` that never moves would
        // hang a loop that trusts it to run out, and a hanging test reports
        // nothing. Four tries for three states, so the fourth proving it has
        // stopped is part of the assertion.
        let walked: Vec<Option<u64>> =
            (0..4).map(|_| db.step_book(id, Step::Undo).unwrap().map(|b| b.seed)).collect();
        assert_eq!(walked, vec![Some(8), Some(7), Some(fixture_book().seed), None]);

        let forward: Vec<Option<u64>> =
            (0..4).map(|_| db.step_book(id, Step::Redo).unwrap().map(|b| b.seed)).collect();
        assert_eq!(forward, vec![Some(7), Some(8), Some(9), None]);
        assert_eq!(book_of(&db, id).seed, 9);
    }

    #[test]
    fn a_fresh_edit_after_an_undo_abandons_what_redo_would_have_re_applied() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        db.commit_book(id, &edited_book(7, false), "resize").unwrap();
        db.commit_book(id, &edited_book(8, false), "crop").unwrap();
        db.step_book(id, Step::Undo).unwrap();

        db.commit_book(id, &edited_book(9, false), "swap").unwrap();

        assert_eq!(db.history_status(id).unwrap().redo, None);
        assert_eq!(db.step_book(id, Step::Redo).unwrap(), None);
        assert_eq!(book_of(&db, id).seed, 9);
        assert_eq!(db.step_book(id, Step::Undo).unwrap().map(|b| b.seed), Some(7));
    }

    #[test]
    fn undo_stops_at_the_book_as_it_was_first_saved_and_leaves_it_there() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        db.commit_book(id, &edited_book(7, false), "resize").unwrap();

        assert!(db.step_book(id, Step::Undo).unwrap().is_some());
        assert_eq!(db.step_book(id, Step::Undo).unwrap(), None);
        assert_eq!(book_of(&db, id), fixture_book());
        assert_eq!(db.history_status(id).unwrap().undo, None);
    }

    #[test]
    fn a_book_that_has_never_been_edited_has_nothing_to_step_to() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        assert_eq!(db.step_book(id, Step::Undo).unwrap(), None);
        assert_eq!(db.step_book(id, Step::Redo).unwrap(), None);
        assert_eq!(book_of(&db, id), fixture_book());
    }

    #[test]
    fn the_timeline_keeps_the_most_recent_edits_and_forgets_the_oldest() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        let edits = HISTORY_CAP + 5;
        for n in 1..=edits {
            db.commit_book(id, &edited_book(1000 + n as u64, false), "resize").unwrap();
        }

        let kept: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM book_history WHERE project_id = ?1", [id], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, HISTORY_CAP);

        // Bounded for the same reason as the walk test above: one more try
        // than the timeline can possibly answer.
        let steps = (0..edits + 1)
            .take_while(|_| db.step_book(id, Step::Undo).unwrap().is_some())
            .count() as i64;
        assert_eq!(steps, HISTORY_CAP - 1);
        // The oldest retained state, not the book as first saved -- that one
        // fell off the end.
        assert_ne!(book_of(&db, id), fixture_book());
    }

    #[test]
    fn purging_a_project_takes_its_timeline_with_it() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        let other = saved(&db);
        db.commit_book(id, &edited_book(7, false), "resize").unwrap();
        db.commit_book(other, &edited_book(8, false), "crop").unwrap();

        db.purge_project(id).unwrap();

        let left: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM book_history WHERE project_id = ?1", [id], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "the purged project's snapshots outlived it");
        assert_eq!(db.history_status(other).unwrap().undo, Some("crop".into()));
    }

    #[test]
    fn stepping_re_derives_the_page_and_photo_counts_the_book_list_shows() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        let bigger = edited_book(7, false);
        db.commit_book(id, &bigger, "regenerate").unwrap();
        let listed = db.list_projects().unwrap();
        assert_eq!(listed[0].page_count, bigger.pages.len() as i64);
        assert_eq!(
            listed[0].photo_count,
            bigger.pages.iter().map(|p| p.placements.len() as i64).sum::<i64>()
        );

        db.step_book(id, Step::Undo).unwrap();
        let listed = db.list_projects().unwrap();
        assert_eq!(listed[0].page_count, fixture_book().pages.len() as i64);
    }

    #[test]
    fn committing_to_a_project_that_is_gone_changes_nothing_and_records_nothing() {
        let db = Db::open_in_memory().unwrap();
        let id = saved(&db);
        db.purge_project(id).unwrap();

        assert_eq!(db.commit_book(id, &edited_book(7, false), "resize").unwrap(), 0);
        let rows: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM book_history WHERE project_id = ?1", [id], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn two_connections_committing_to_one_book_both_get_their_edits_written() {
        // Every Tauri command opens its own `Connection`, so two writes in
        // flight at once -- the agent's edit and the user's, or an edit
        // landing while cache enforcement sweeps `features` -- really are
        // separate writers on one WAL database. A DEFERRED transaction takes
        // its read snapshot at the first SELECT and cannot upgrade to a
        // writer once another connection has committed underneath it;
        // SQLITE_BUSY_SNAPSHOT is not a wait, it is a refusal no busy
        // handler can retry. The edited `Book` exists only inside that
        // command's closure, so a refusal here loses the user's edit outright
        // rather than delaying it.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("books.sqlite");
        let id = {
            let db = Db::open(&path).unwrap();
            saved(&db)
        };

        const ROUNDS: u64 = 40;
        let refused: Vec<String> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..2)
                .map(|worker| {
                    let path = path.clone();
                    scope.spawn(move || {
                        let db = Db::open(&path).unwrap();
                        let mut refused = Vec::new();
                        for round in 0..ROUNDS {
                            let book = edited_book(worker * 1000 + round, false);
                            if let Err(err) = db.commit_book(id, &book, "resize") {
                                refused.push(format!("worker {worker} round {round}: {err}"));
                            }
                        }
                        refused
                    })
                })
                .collect();
            workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
        });

        assert!(refused.is_empty(), "no edit should be refused: {refused:#?}");
    }

    #[test]
    fn a_place_name_is_kept_by_its_cell_and_a_later_name_replaces_it() {
        let db = Db::open_in_memory().unwrap();
        let kyoto = PlaceKey { lat_e2: 3501, lon_e2: 13577 };
        let beside = PlaceKey { lat_e2: 3501, lon_e2: 13578 };
        assert_eq!(db.place_name(kyoto).unwrap(), None);

        db.put_place_name(kyoto, "Kyoto").unwrap();
        db.put_place_name(beside, "Higashiyama").unwrap();
        assert_eq!(db.place_name(kyoto).unwrap().as_deref(), Some("Kyoto"));

        db.put_place_name(kyoto, "Kyōto").unwrap();
        assert_eq!(db.place_name(kyoto).unwrap().as_deref(), Some("Kyōto"));
        assert_eq!(db.place_name(beside).unwrap().as_deref(), Some("Higashiyama"));
    }

    #[test]
    fn a_deleted_project_is_neither_listed_nor_loadable() {
        let db = Db::open_in_memory().unwrap();
        let keep = db.save_project("Keep", "/tmp/keep", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        let gone = db.save_project("Gone", "/tmp/gone", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();

        db.delete_project(gone).unwrap();

        let ids: Vec<i64> = db.list_projects().unwrap().iter().map(|s| s.id).collect();
        assert_eq!(ids, vec![keep]);
        assert!(db.load_project(gone).unwrap().is_none());
    }

    #[test]
    fn a_restored_project_comes_back_whole() {
        let db = Db::open_in_memory().unwrap();
        let mut overrides = Overrides::new();
        overrides.set("hz22", Override::Include);
        let id = db.save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &overrides).unwrap();
        let before = db.load_project(id).unwrap().unwrap();

        db.delete_project(id).unwrap();
        assert_eq!(db.restore_project(id).unwrap(), 1);

        let after = db.load_project(id).unwrap().expect("restored project loads");
        assert_eq!(after.photo_hashes, before.photo_hashes);
        assert_eq!(after.overrides, before.overrides);
        assert_eq!(db.list_projects().unwrap().len(), 1);
    }

    #[test]
    fn restoring_a_purged_project_restores_nothing() {
        let db = Db::open_in_memory().unwrap();
        let id = db.save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        db.delete_project(id).unwrap();
        db.purge_project(id).unwrap();

        assert_eq!(db.restore_project(id).unwrap(), 0);
    }

    #[test]
    fn purging_removes_only_projects_deleted_before_the_cutoff() {
        let db = Db::open_in_memory().unwrap();
        let save = |name: &str| {
            db.save_project(name, "/tmp/x", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap()
        };
        let old = save("Deleted long ago");
        let recent = save("Deleted just now");
        let live = save("Never deleted");
        db.delete_project(old).unwrap();
        db.delete_project(recent).unwrap();
        db.conn.execute("UPDATE projects SET deleted_at = 100 WHERE id = ?1", rusqlite::params![old]).unwrap();
        db.conn.execute("UPDATE projects SET deleted_at = 300 WHERE id = ?1", rusqlite::params![recent]).unwrap();
        db.conn.execute("UPDATE projects SET updated_at = 0, created_at = 0 WHERE id = ?1", rusqlite::params![live]).unwrap();

        assert_eq!(db.purge_deleted(200).unwrap(), 1);

        let left: Vec<i64> = db
            .conn
            .prepare("SELECT id FROM projects ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(left, vec![recent, live]);
        assert_eq!(db.restore_project(recent).unwrap(), 1, "a recent delete can still be undone");
    }

    #[test]
    fn migrate_adds_deleted_at_to_a_database_that_predates_it() {
        let dir = std::env::temp_dir().join(format!("pbg-deleted-at-migrate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.sqlite");
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE projects (
                     id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL,
                     source_folder TEXT NOT NULL, page_count INTEGER NOT NULL,
                     photo_count INTEGER NOT NULL, book_json TEXT NOT NULL,
                     created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                     updated_at INTEGER NOT NULL DEFAULT (unixepoch()));
                 INSERT INTO projects (name, source_folder, page_count, photo_count, book_json)
                     VALUES ('Old', '/tmp/old', 2, 4, '{}');",
            )
            .unwrap();
        }

        let db = Db::open(&path).unwrap();
        db.migrate().unwrap();

        assert_eq!(db.list_projects().unwrap().len(), 1, "an existing book is not deleted");
        db.delete_project(1).unwrap();
        assert!(db.list_projects().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrate_adds_favourite_to_a_database_that_predates_it() {
        let dir = std::env::temp_dir().join(format!("pbg-favourite-migrate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.sqlite");
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE projects (
                     id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL,
                     source_folder TEXT NOT NULL, page_count INTEGER NOT NULL,
                     photo_count INTEGER NOT NULL, book_json TEXT NOT NULL,
                     created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                     updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
                     deleted_at INTEGER);
                 INSERT INTO projects (name, source_folder, page_count, photo_count, book_json)
                     VALUES ('Old', '/tmp/old', 2, 4, '{}');",
            )
            .unwrap();
        }

        let db = Db::open(&path).unwrap();
        db.migrate().unwrap();

        assert!(!db.list_projects().unwrap()[0].favourite, "an existing book starts unfavourited");
        db.set_favourite(1, true).unwrap();
        assert!(db.list_projects().unwrap()[0].favourite);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_drafts_come_back_in_id_order() {
        let db = Db::open_in_memory().unwrap();
        db.save_draft(2, r#"{"name":"Bali"}"#).unwrap();
        db.save_draft(1, r#"{"name":"Kyoto"}"#).unwrap();
        assert_eq!(db.list_drafts().unwrap(), vec![(1, r#"{"name":"Kyoto"}"#.to_string()), (2, r#"{"name":"Bali"}"#.to_string())]);
    }

    #[test]
    fn saving_a_draft_again_replaces_it() {
        let db = Db::open_in_memory().unwrap();
        db.save_draft(1, r#"{"name":"Kyoto"}"#).unwrap();
        db.save_draft(1, r#"{"name":"Kyoto 2026"}"#).unwrap();
        assert_eq!(db.list_drafts().unwrap(), vec![(1, r#"{"name":"Kyoto 2026"}"#.to_string())]);
    }

    #[test]
    fn a_deleted_draft_is_gone_and_the_others_stay() {
        let db = Db::open_in_memory().unwrap();
        db.save_draft(1, r#"{"name":"Kyoto"}"#).unwrap();
        db.save_draft(2, r#"{"name":"Bali"}"#).unwrap();
        db.delete_draft(1).unwrap();
        assert_eq!(db.list_drafts().unwrap(), vec![(2, r#"{"name":"Bali"}"#.to_string())]);
    }

    use super::*;
    use crate::print_spec::pixajoy_spec;
    use crate::book::cull::Override;
    use crate::book::events::{EventTiers, Tier};
    use crate::book::pace::{Book, Page, Placement};
    use crate::geometry::{Rect, Side};

    /// Seven hashes, deliberately NOT in sorted order and NOT equal to their
    /// own positions: `Placement::photo_index` indexes this list
    /// positionally, so a fixture whose order happens to match any incidental
    /// ordering (alphabetical, insertion-by-id) could not tell a correct
    /// round trip from one that re-sorted on the way out. Seven because
    /// `fixture_book` places 4 photos and reports 3 dropped.
    fn fixture_hashes() -> Vec<String> {
        ["hf00", "ha11", "hz22", "hb33", "hy44", "hc55", "hx66"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    /// Two pages, two placements per page, distinct non-round `z` values,
    /// and `slot_rect`/`crop` rects that differ from each other AND carry
    /// enough decimal precision to catch rounding. A one-page,
    /// one-placement, round-numbers fixture cannot detect most of the
    /// round-trip mutations this file pins.
    fn fixture_book() -> Book {
        Book {
            spec: pixajoy_spec(),
            cover: Default::default(),
            controls: Default::default(),
            seed: 424_242,
            dropped: 3,
            pages: vec![
                Page {
                    number: 1,
                    side: Side::Right,
                    template_id: "spread-a:right".into(),
                    placements: vec![
                        Placement {
                            photo_index: 0,
                            slot_rect: Rect::new(0.0123, 0.0456, 0.4321, 0.2109),
                            crop: Rect::new(0.1111, 0.2222, 0.3333, 0.4444),
                            z: 1,
                        },
                        Placement {
                            photo_index: 1,
                            slot_rect: Rect::new(0.5555, 0.1234, 0.4321, 0.2109),
                            crop: Rect::new(0.0987, 0.0654, 0.3210, 0.1987),
                            z: 2,
                        },
                    ],
                },
                Page {
                    number: 2,
                    side: Side::Left,
                    template_id: "spread-b:left".into(),
                    placements: vec![
                        Placement {
                            photo_index: 2,
                            slot_rect: Rect::new(0.0789, 0.0912, 0.4567, 0.2345),
                            crop: Rect::new(0.2468, 0.1357, 0.3691, 0.2580),
                            z: 3,
                        },
                        Placement {
                            photo_index: 3,
                            slot_rect: Rect::new(0.6013, 0.0456, 0.3579, 0.2864),
                            crop: Rect::new(0.0135, 0.0246, 0.4680, 0.3579),
                            z: 4,
                        },
                    ],
                },
            ],
            options: Default::default(),
        }
    }

    /// A book drawn from several folders remembers all of them, in the order
    /// they were picked; a row saved before `project_folders` existed still
    /// reports its one folder as the list.
    #[test]
    fn a_project_remembers_every_folder_it_was_analysed_from_in_order() {
        let db = Db::open_in_memory().unwrap();
        let folders = vec!["/Users/j/Photos/kyoto".to_string(), "/Users/j/Phone/2026-05".to_string()];
        let id = db
            .save_project_in("Kyoto", &folders, &fixture_book(), &["h0".into()], &Overrides::new())
            .unwrap();

        let loaded = db.load_project(id).unwrap().unwrap();
        assert_eq!(loaded.source_folders, folders);
        assert_eq!(loaded.source_folder, "/Users/j/Photos/kyoto", "the first folder is the label");
        let listed = db.list_projects().unwrap();
        assert_eq!(listed[0].source_folders, folders);

        // A row from before the folder table: delete its folder rows to
        // stand in for a database that never had them.
        db.conn.execute("DELETE FROM project_folders WHERE project_id = ?1", rusqlite::params![id]).unwrap();
        let legacy = db.load_project(id).unwrap().unwrap();
        assert_eq!(legacy.source_folders, vec!["/Users/j/Photos/kyoto".to_string()]);

        db.purge_project(id).unwrap();
        let left: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM project_folders WHERE project_id = ?1", rusqlite::params![id], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn migration_is_additive_and_preserves_the_features_cache() {
        let db = Db::open_in_memory().unwrap();
        db.put_features("abc", "/tmp/a.jpg", r#"{"v":1}"#).unwrap();

        // Re-running the migration against a live connection must be a
        // no-op for existing data -- `CREATE TABLE IF NOT EXISTS` is what
        // makes this safe, and this test is what proves it stays safe.
        db.migrate().unwrap();

        assert_eq!(db.get_features("abc").unwrap().unwrap(), r#"{"v":1}"#);
    }

    #[test]
    fn migrate_turns_foreign_key_enforcement_on_for_the_connection() {
        let db = Db::open_in_memory().unwrap();

        // A `PRAGMA foreign_keys` statement is a silent no-op if issued
        // inside a transaction, so this reads the pragma back rather than
        // just trusting that the statement was written into migrate().
        let fk: i64 = db.conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();

        assert_eq!(fk, 1, "foreign_keys must read ON after migrate() has run");
    }

    #[test]
    fn foreign_keys_reject_an_export_row_for_a_project_that_does_not_exist() {
        let db = Db::open_in_memory().unwrap();

        let result = db.conn.execute(
            "INSERT INTO project_exports (project_id, output_dir, format, file_count)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![999_i64, "/tmp/orphan", "jpeg", 1_i64],
        );

        assert!(
            result.is_err(),
            "inserting an export row against a non-existent project_id must be rejected, got {result:?}"
        );
    }

    #[test]
    fn round_trips_a_saved_project_through_load() {
        let db = Db::open_in_memory().unwrap();
        let book = fixture_book();

        let id = db.save_project("Kyoto Trip", "/Users/j/Photos/kyoto", &book, &fixture_hashes(), &Overrides::new()).unwrap();
        let loaded = db.load_project(id).unwrap().expect("project should exist");

        assert_eq!(loaded.book, book);
        assert_eq!(loaded.name, "Kyoto Trip");
        assert_eq!(loaded.source_folder, "/Users/j/Photos/kyoto");
        assert!(loaded.exports.is_empty());
    }

    #[test]
    fn load_project_returns_none_for_unknown_id() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.load_project(999).unwrap().is_none());
    }

    /// Spec 5.4a: a project stores the photo set the book is defined over,
    /// by content hash. The ORDER is the contract -- `Placement::photo_index`
    /// indexes this list positionally -- so this asserts the exact sequence,
    /// not a set.
    #[test]
    fn round_trips_the_photo_hash_list_in_its_original_order() {
        let db = Db::open_in_memory().unwrap();
        let hashes = fixture_hashes();

        let id = db.save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &hashes, &Overrides::new()).unwrap();
        let loaded = db.load_project(id).unwrap().unwrap();

        assert_eq!(loaded.photo_hashes, hashes);
        // Sanity: the fixture is not already sorted, so a query that lost its
        // `ORDER BY position` (or re-sorted by hash) is distinguishable from
        // one that kept insertion order.
        let mut sorted = hashes.clone();
        sorted.sort();
        assert_ne!(sorted, hashes, "fixture must not be pre-sorted");
    }

    /// Two byte-identical files in one folder hash the same and are two real
    /// placements. The list is positional, not a set, so it must keep both.
    #[test]
    fn keeps_a_repeated_hash_at_both_of_its_positions() {
        let db = Db::open_in_memory().unwrap();
        let hashes: Vec<String> =
            ["hdup", "hb11", "hdup"].iter().map(|s| s.to_string()).collect();

        let id = db.save_project("Dupes", "/tmp/dupes", &fixture_book(), &hashes, &Overrides::new()).unwrap();

        assert_eq!(db.load_project(id).unwrap().unwrap().photo_hashes, hashes);
    }

    /// A photo imported from outside the analysed folders lands at the END
    /// of the list. Position is the contract `Placement::photo_index` reads,
    /// so appending is the only safe way to add one: inserting anywhere else
    /// would renumber every placement after it.
    #[test]
    fn append_project_photo_adds_a_hash_at_the_end_of_the_list() {
        let db = Db::open_in_memory().unwrap();
        let hashes = fixture_hashes();
        let id = db.save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &hashes, &Overrides::new()).unwrap();

        let at = db.append_project_photo(id, "imported").unwrap();

        assert_eq!(at, hashes.len());
        let mut expected = hashes.clone();
        expected.push("imported".to_string());
        let loaded = db.load_project(id).unwrap().unwrap().photo_hashes;
        assert_eq!(loaded, expected);
        // The contract, stated as the caller relies on it: the number that
        // came back is the index the photo loads at, which is what becomes
        // its `Placement::photo_index`.
        assert_eq!(loaded.get(at).map(String::as_str), Some("imported"));
    }

    /// `position` is dense by construction, and the returned index is only
    /// meaningful because of it -- `load_project` renumbers what it reads
    /// 0..n and a gap would already have desynchronised the two. So a gapped
    /// table must fail loudly rather than hand back an index that points at
    /// the wrong photo.
    #[test]
    fn append_project_photo_refuses_a_project_whose_positions_have_a_gap() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .save_project("Gapped", "/tmp/gapped", &fixture_book(), &fixture_hashes(), &Overrides::new())
            .unwrap();
        // A hole at the end of the run, so the row count lands on a taken
        // position. Reachable only through corruption, which is the point.
        db.conn
            .execute(
                "INSERT INTO project_photos (project_id, position, hash) VALUES (?1, ?2, 'squatter')",
                rusqlite::params![id, fixture_hashes().len() as i64 + 1],
            )
            .unwrap();

        assert!(db.append_project_photo(id, "imported").is_err());
    }

    /// Twice over means two positions, not one: the list is positional, and
    /// the same file may legitimately be placed twice (see
    /// `keeps_a_repeated_hash_at_both_of_its_positions`). Deciding whether a
    /// hash is already there is the caller's job, not the table's.
    #[test]
    fn append_project_photo_appends_again_rather_than_deduplicating() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new())
            .unwrap();

        let first = db.append_project_photo(id, "imported").unwrap();
        let second = db.append_project_photo(id, "imported").unwrap();

        assert_eq!(second, first + 1);
    }

    /// A project saved before `project_photos` existed has no rows there, so
    /// the next position is 0 rather than a `MAX(position)` of NULL.
    #[test]
    fn append_project_photo_starts_at_zero_on_a_project_with_no_photo_list() {
        let db = Db::open_in_memory().unwrap();
        let id = db.save_project("Legacy", "/tmp/legacy", &fixture_book(), &[], &Overrides::new()).unwrap();

        assert_eq!(db.append_project_photo(id, "imported").unwrap(), 0);
        assert_eq!(db.load_project(id).unwrap().unwrap().photo_hashes, vec!["imported".to_string()]);
    }

    /// A project saved before `project_photos` existed has no rows there.
    /// That must read back as an empty list, not fail the load -- the caller
    /// turns it into "re-analyse this folder", and a project the user cannot
    /// even list is worse than one they cannot export.
    #[test]
    fn a_project_with_no_stored_photo_list_loads_with_an_empty_one() {
        let db = Db::open_in_memory().unwrap();
        let id = db.save_project("Legacy", "/tmp/legacy", &fixture_book(), &[], &Overrides::new()).unwrap();

        let loaded = db.load_project(id).unwrap().expect("the project must still load");

        assert!(loaded.photo_hashes.is_empty());
        assert_eq!(loaded.book, fixture_book(), "the book itself is unaffected");
    }

    /// `save_project` writes the project row and its photo list in one
    /// transaction, so a failure partway through must leave NO project row
    /// at all rather than one whose photo list is missing or short -- a
    /// project that looks saved but cannot be exported is worse than a save
    /// that visibly failed.
    ///
    /// The failure is forced by pre-claiming the `(project_id, position)`
    /// primary key the next save will need. Foreign keys are switched off
    /// only for the duration of that squatting insert, since the project row
    /// it references does not exist yet by construction.
    #[test]
    fn a_failed_photo_list_write_leaves_no_half_written_project() {
        let db = Db::open_in_memory().unwrap();
        let existing =
            db.save_project("First", "/tmp/first", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        let next_id = existing + 1;

        db.conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        db.conn
            .execute(
                "INSERT INTO project_photos (project_id, position, hash) VALUES (?1, 0, 'squatter')",
                rusqlite::params![next_id],
            )
            .unwrap();
        db.conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();

        let before: i64 =
            db.conn.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0)).unwrap();

        let result =
            db.save_project("Second", "/tmp/second", &fixture_book(), &fixture_hashes(), &Overrides::new());

        assert!(result.is_err(), "the colliding photo-list insert must fail the save");
        let after: i64 =
            db.conn.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0)).unwrap();
        assert_eq!(after, before, "a rolled-back save must leave no project row behind");
        assert!(
            db.load_project(next_id).unwrap().is_none(),
            "and the id it would have taken must still be unused"
        );
    }

    /// **Overrides survive a save and a reopen.**
    ///
    /// They are the only record of what the user asked for that the engine
    /// would not have chosen by itself, and nothing about the saved `Book`
    /// encodes WHY a photo is in it -- so a project that reopened without
    /// them would silently revert every decision to `Auto` and look correct
    /// while doing it.
    ///
    /// Both states are asserted, and a hash with NO decision is asserted to
    /// come back with none: a round trip that stored only one of the two
    /// states, or that turned every listed hash into the same state, passes a
    /// single-state fixture.
    #[test]
    fn round_trips_the_users_include_and_exclude_decisions() {
        let db = Db::open_in_memory().unwrap();
        let mut overrides = Overrides::new();
        overrides.set("hz22", Override::Include);
        overrides.set("hb33", Override::Exclude);
        overrides.set("hf00", Override::Include);

        let id = db
            .save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &overrides)
            .unwrap();
        let loaded = db.load_project(id).unwrap().unwrap();

        assert_eq!(loaded.overrides, overrides);
        assert_eq!(loaded.overrides.get("hz22"), Override::Include);
        assert_eq!(loaded.overrides.get("hb33"), Override::Exclude);
        assert_eq!(loaded.overrides.get("ha11"), Override::Auto, "an untouched photo stays auto");
        assert_eq!(loaded.overrides.len(), 3, "and nothing else was invented");
    }

    /// A project saved with no decisions at all reads back as none, not as a
    /// failure and not as a map of `Auto` entries.
    #[test]
    fn a_project_with_no_overrides_loads_with_an_empty_map() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .save_project("Plain", "/tmp/plain", &fixture_book(), &fixture_hashes(), &Overrides::new())
            .unwrap();

        assert!(db.load_project(id).unwrap().unwrap().overrides.is_empty());
    }

    /// An override row whose state this build does not recognise fails the
    /// load rather than degrading to `Auto`. Silently forgetting a decision
    /// is invisible -- the project simply opens with the engine's verdict and
    /// looks right -- which makes it worse than refusing to open at all.
    #[test]
    fn an_unrecognised_override_state_fails_the_load_rather_than_reverting_to_auto() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new())
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO project_photo_overrides (project_id, hash, state) VALUES (?1, 'hz22', 'pin')",
                rusqlite::params![id],
            )
            .unwrap();

        let result = db.load_project(id);

        assert!(result.is_err(), "an unknown state must not load as auto, got {result:?}");
    }

    /// The overrides go in the SAME transaction as the project row: a save
    /// that half-succeeded would leave a book whose photo selection is
    /// somebody else's.
    #[test]
    fn a_failed_override_write_leaves_no_half_written_project() {
        let db = Db::open_in_memory().unwrap();
        let mut overrides = Overrides::new();
        overrides.set("hz22", Override::Include);
        let existing = db
            .save_project("First", "/tmp/first", &fixture_book(), &fixture_hashes(), &Overrides::new())
            .unwrap();
        let next_id = existing + 1;

        db.conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        db.conn
            .execute(
                "INSERT INTO project_photo_overrides (project_id, hash, state) VALUES (?1, 'hz22', 'include')",
                rusqlite::params![next_id],
            )
            .unwrap();
        db.conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();

        let result =
            db.save_project("Second", "/tmp/second", &fixture_book(), &fixture_hashes(), &overrides);

        assert!(result.is_err(), "the colliding override insert must fail the save");
        assert!(db.load_project(next_id).unwrap().is_none(), "and roll the project row back");
    }

    #[test]
    fn purge_project_removes_the_users_overrides_too() {
        let db = Db::open_in_memory().unwrap();
        let mut overrides = Overrides::new();
        overrides.set("hz22", Override::Include);
        let keep = db
            .save_project("Keep", "/tmp/keep", &fixture_book(), &fixture_hashes(), &overrides)
            .unwrap();
        let gone = db
            .save_project("Gone", "/tmp/gone", &fixture_book(), &fixture_hashes(), &overrides)
            .unwrap();
        let rows = |id: i64| -> i64 {
            db.conn
                .query_row(
                    "SELECT COUNT(*) FROM project_photo_overrides WHERE project_id = ?1",
                    rusqlite::params![id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(rows(gone), 1, "sanity: the overrides were written");

        db.purge_project(gone).unwrap();

        assert_eq!(rows(gone), 0);
        assert_eq!(rows(keep), 1, "and only that project's");
    }

    #[test]
    fn project_tiers_round_trip_and_an_unknown_token_fails_the_load() {
        let db = Db::open_in_memory().unwrap();
        let tiers: EventTiers =
            [("h1".to_string(), Tier::Featured), ("h2".to_string(), Tier::Skipped)].into_iter().collect();
        let id = db
            .save_project_with("T", &["/a".to_string()], &fixture_book(), &fixture_hashes(), &Overrides::new(), &tiers)
            .unwrap();
        assert_eq!(db.load_project(id).unwrap().unwrap().tiers, tiers);
        db.conn.execute("UPDATE project_event_tiers SET tier = 'hero' WHERE hash = 'h1'", []).unwrap();
        assert!(db.load_project(id).is_err(), "an unknown tier must fail the load, never become Auto");
    }

    /// `delete_project` is a soft delete (the library's undo): the tiers must
    /// survive it and come back with `restore_project`, and go only on purge.
    #[test]
    fn tiers_survive_a_restore_and_go_with_a_purge() {
        let db = Db::open_in_memory().unwrap();
        let tiers: EventTiers = [("h1".to_string(), Tier::Brief)].into_iter().collect();
        let id = db
            .save_project_with("T", &["/a".to_string()], &fixture_book(), &fixture_hashes(), &Overrides::new(), &tiers)
            .unwrap();
        db.delete_project(id).unwrap();
        assert_eq!(db.restore_project(id).unwrap(), 1);
        assert_eq!(db.load_project(id).unwrap().unwrap().tiers, tiers);
        db.delete_project(id).unwrap();
        db.purge_project(id).unwrap();
        let rows: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM project_event_tiers WHERE project_id = ?1", [id], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }

    /// A project saved on disk before `project_event_tiers` existed opens
    /// with an empty `tiers` map, not a missing-table error. `migrate()`
    /// runs its whole schema, `project_event_tiers` included, on every
    /// `Db::open` -- `CREATE TABLE IF NOT EXISTS` needs no version flag the
    /// way the `ALTER TABLE ADD COLUMN` migrations above it do -- so the
    /// SECOND open (with today's code, against a file written by "yesterday's")
    /// adds the table before `load_project` ever queries it.
    #[test]
    fn a_project_saved_before_tiers_existed_opens_with_an_empty_tiers_map() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("books.sqlite");
        let id = {
            // Stand in for a database written by a build that predates this
            // table: the same schema, minus `project_event_tiers` and its
            // index, created by hand rather than through `Db::migrate`.
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE projects (
                     id            INTEGER PRIMARY KEY AUTOINCREMENT,
                     name          TEXT NOT NULL,
                     source_folder TEXT NOT NULL,
                     page_count    INTEGER NOT NULL,
                     photo_count   INTEGER NOT NULL,
                     book_json     TEXT NOT NULL,
                     created_at    INTEGER NOT NULL DEFAULT (unixepoch()),
                     updated_at    INTEGER NOT NULL DEFAULT (unixepoch())
                 );
                 CREATE TABLE project_photos (
                     project_id INTEGER NOT NULL REFERENCES projects(id),
                     position   INTEGER NOT NULL,
                     hash       TEXT NOT NULL,
                     PRIMARY KEY (project_id, position)
                 );
                 CREATE TABLE project_photo_overrides (
                     project_id INTEGER NOT NULL REFERENCES projects(id),
                     hash       TEXT NOT NULL,
                     state      TEXT NOT NULL,
                     PRIMARY KEY (project_id, hash)
                 );",
            )
            .unwrap();
            let book_json = serde_json::to_string(&fixture_book()).unwrap();
            conn.execute(
                "INSERT INTO projects (name, source_folder, page_count, photo_count, book_json)
                 VALUES ('Old', '/tmp/old', 2, 4, ?1)",
                [book_json],
            )
            .unwrap();
            conn.last_insert_rowid()
        };

        // Today's code opens the same file. `migrate()` adds
        // `project_event_tiers` (and the `deleted_at`/`favourite`/
        // `history_seq` columns, and `project_folders`) before anything reads
        // from them.
        let db = Db::open(&path).unwrap();
        let loaded = db.load_project(id).unwrap().expect("the old row still opens");
        assert!(loaded.tiers.is_empty(), "a pre-tiers project must load with none chosen, not fail");
    }

    #[test]
    fn purge_project_removes_its_photo_list_too() {
        let db = Db::open_in_memory().unwrap();
        let keep =
            db.save_project("Keep", "/tmp/keep", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        let gone =
            db.save_project("Gone", "/tmp/gone", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();

        let photo_rows = |id: i64| -> i64 {
            db.conn
                .query_row(
                    "SELECT COUNT(*) FROM project_photos WHERE project_id = ?1",
                    rusqlite::params![id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(photo_rows(gone), 7, "sanity: the photo list was written");

        db.purge_project(gone).unwrap();

        assert_eq!(photo_rows(gone), 0, "the deleted project's photo list must go with it");
        assert_eq!(photo_rows(keep), 7, "and only that project's");
    }

    #[test]
    fn save_project_denormalises_page_and_photo_counts_for_listing() {
        let db = Db::open_in_memory().unwrap();
        let id = db.save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();

        let summaries = db.list_projects().unwrap();
        let summary = summaries.iter().find(|s| s.id == id).unwrap();

        assert_eq!(summary.page_count, 2);
        assert_eq!(summary.photo_count, 4);
    }

    #[test]
    fn list_projects_orders_newest_updated_first() {
        let db = Db::open_in_memory().unwrap();
        let older = db.save_project("Older", "/tmp/older", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        let newer = db.save_project("Newer", "/tmp/newer", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();

        // `unixepoch()` has one-second granularity, so two saves in the
        // same test can easily tie -- force a deterministic ordering
        // directly rather than depending on wall-clock timing.
        db.conn
            .execute("UPDATE projects SET updated_at = 100 WHERE id = ?1", rusqlite::params![older])
            .unwrap();
        db.conn
            .execute("UPDATE projects SET updated_at = 200 WHERE id = ?1", rusqlite::params![newer])
            .unwrap();

        let ids: Vec<i64> = db.list_projects().unwrap().iter().map(|s| s.id).collect();
        assert_eq!(ids, vec![newer, older]);
    }

    /// Favouriting files a book, it does not edit it: the list's "newest
    /// first" order must not move a book just because it was starred.
    #[test]
    fn set_favourite_persists_without_touching_updated_at() {
        let db = Db::open_in_memory().unwrap();
        let kyoto = db.save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        let bali = db.save_project("Bali", "/tmp/bali", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        db.conn.execute("UPDATE projects SET updated_at = 100", []).unwrap();

        assert_eq!(db.set_favourite(kyoto, true).unwrap(), 1);

        let listed = db.list_projects().unwrap();
        let find = |id: i64| listed.iter().find(|s| s.id == id).unwrap();
        assert!(find(kyoto).favourite);
        assert!(!find(bali).favourite, "only the named book is starred");
        assert_eq!(find(kyoto).updated_at, 100);

        db.set_favourite(kyoto, false).unwrap();
        assert!(!db.list_projects().unwrap().iter().any(|s| s.favourite));
    }

    #[test]
    fn set_favourite_of_an_unknown_or_deleted_id_affects_no_rows() {
        let db = Db::open_in_memory().unwrap();
        let id = db.save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        db.delete_project(id).unwrap();
        assert_eq!(db.set_favourite(id, true).unwrap(), 0);
        assert_eq!(db.set_favourite(9999, true).unwrap(), 0);
    }

    #[test]
    fn record_export_appends_and_load_project_returns_them_in_order() {
        let db = Db::open_in_memory().unwrap();
        let id = db.save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();

        db.record_export(
            id,
            &ExportRecord { at: 0, output_dir: "/tmp/out1".into(), format: "jpeg".into(), file_count: 12 },
        )
        .unwrap();
        db.record_export(
            id,
            &ExportRecord { at: 0, output_dir: "/tmp/out2".into(), format: "png".into(), file_count: 7 },
        )
        .unwrap();

        let project = db.load_project(id).unwrap().unwrap();
        assert_eq!(project.exports.len(), 2);
        assert_eq!(project.exports[0].output_dir, "/tmp/out1");
        assert_eq!(project.exports[0].format, "jpeg");
        assert_eq!(project.exports[0].file_count, 12);
        assert_eq!(project.exports[1].output_dir, "/tmp/out2");
        assert_eq!(project.exports[1].file_count, 7);
    }

    #[test]
    fn purge_project_removes_the_project_and_its_export_rows_only() {
        let db = Db::open_in_memory().unwrap();
        let keep = db.save_project("Keep", "/tmp/keep", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        let gone = db.save_project("Gone", "/tmp/gone", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        db.record_export(
            gone,
            &ExportRecord { at: 0, output_dir: "/tmp/gone-out".into(), format: "jpeg".into(), file_count: 3 },
        )
        .unwrap();
        db.record_export(
            keep,
            &ExportRecord { at: 0, output_dir: "/tmp/keep-out".into(), format: "jpeg".into(), file_count: 5 },
        )
        .unwrap();

        let count = |table: &str| -> i64 {
            db.conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
        };
        assert_eq!(count("projects"), 2, "sanity: both projects present before delete");
        assert_eq!(count("project_exports"), 2, "sanity: both export rows present before delete");

        db.purge_project(gone).unwrap();

        assert_eq!(count("projects"), 1, "only the deleted project should be gone");
        assert_eq!(count("project_exports"), 1, "only the deleted project's export row should be gone");
        assert!(db.load_project(gone).unwrap().is_none());
        assert!(db.load_project(keep).unwrap().is_some());
    }

    /// Renaming is the only edit a saved project gets after generation: the
    /// name is set once at generate time from the source folder, and this is
    /// how the user fixes it later. `updated_at` moves too, on purpose -- a
    /// rename is a real edit, and `list_projects`' "newest first" ordering
    /// should reflect it, exactly as it would for a re-export.
    #[test]
    fn rename_project_changes_the_name_and_bumps_updated_at() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .save_project("Kyoto Trip", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new())
            .unwrap();
        db.conn
            .execute("UPDATE projects SET updated_at = 100 WHERE id = ?1", rusqlite::params![id])
            .unwrap();

        let affected = db.rename_project(id, "Kyoto Trip (final)").unwrap();

        assert_eq!(affected, 1);
        let loaded = db.load_project(id).unwrap().unwrap();
        assert_eq!(loaded.name, "Kyoto Trip (final)");
        assert!(loaded.updated_at > 100, "rename must bump updated_at, got {}", loaded.updated_at);
    }

    /// A rename touches ONLY the targeted row -- the book, the photo list,
    /// the overrides and every other project's name must survive untouched.
    #[test]
    fn rename_project_touches_only_the_named_project() {
        let db = Db::open_in_memory().unwrap();
        let mut overrides = Overrides::new();
        overrides.set("hz22", Override::Include);
        let target = db
            .save_project("Kyoto Trip", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &overrides)
            .unwrap();
        let other =
            db.save_project("Osaka Trip", "/tmp/osaka", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();

        db.rename_project(target, "Kyoto Trip (final)").unwrap();

        let target_loaded = db.load_project(target).unwrap().unwrap();
        assert_eq!(target_loaded.book, fixture_book(), "the book itself is unaffected by a rename");
        assert_eq!(target_loaded.overrides, overrides, "and neither are the user's decisions");
        let other_loaded = db.load_project(other).unwrap().unwrap();
        assert_eq!(other_loaded.name, "Osaka Trip", "a rename must not leak to a different project");
    }

    /// Renaming an id that does not exist affects no rows rather than
    /// erroring -- the caller (the `rename_project` command) is the one that
    /// turns "zero rows" into "project no longer exists", exactly as
    /// `open_project` already does for a missing `load_project`.
    #[test]
    fn rename_project_of_an_unknown_id_affects_no_rows() {
        let db = Db::open_in_memory().unwrap();
        let affected = db.rename_project(999, "Anything").unwrap();
        assert_eq!(affected, 0);
    }

    /// **Duplicate names are allowed, on purpose.** `projects.name` has no
    /// `UNIQUE` constraint -- `save_project` never required distinct names
    /// (two folders named "Kyoto" on different disks are a real scenario, and
    /// inventing a collision rule for rename alone, when generate never had
    /// one, would be a new restriction nobody asked for). Asserts both rows
    /// really do carry the same name afterwards -- not just "no error", but
    /// the actual state both callers would then read back.
    #[test]
    fn rename_project_allows_two_projects_to_share_a_name() {
        let db = Db::open_in_memory().unwrap();
        let first =
            db.save_project("Kyoto Trip", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        let second =
            db.save_project("Osaka Trip", "/tmp/osaka", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();

        let affected = db.rename_project(second, "Kyoto Trip").unwrap();

        assert_eq!(affected, 1, "the rename itself must succeed, not be rejected as a collision");
        assert_eq!(db.load_project(first).unwrap().unwrap().name, "Kyoto Trip");
        assert_eq!(
            db.load_project(second).unwrap().unwrap().name,
            "Kyoto Trip",
            "both rows now legitimately share the name"
        );
    }

    /// **The analysis cache must survive a delete.** `features` is keyed by
    /// content hash and shared across every project -- it is the expensive
    /// thing, the result of running Apple Vision over every photo. A project
    /// delete that reached into it would force a full re-analysis the next
    /// time the same folder (or an overlapping one) is opened, which is
    /// exactly the cost the user objected to.
    #[test]
    fn purge_project_leaves_the_features_cache_untouched() {
        let db = Db::open_in_memory().unwrap();
        db.put_features("hz22", "/tmp/kyoto/a.jpg", r#"{"v":1}"#).unwrap();
        db.put_features("hb33", "/tmp/kyoto/b.jpg", r#"{"v":2}"#).unwrap();
        let id = db
            .save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new())
            .unwrap();

        db.purge_project(id).unwrap();

        assert_eq!(
            db.get_features("hz22").unwrap(),
            Some(r#"{"v":1}"#.to_string()),
            "a project delete must never remove rows from the shared features cache"
        );
        assert_eq!(db.get_features("hb33").unwrap(), Some(r#"{"v":2}"#.to_string()));
    }

    /// **A project delete must never touch the filesystem.** Exported files
    /// live in a folder the user chose, and may already be uploaded to a
    /// printer -- removing a book from the app's own database must not reach
    /// onto their disk. `Db::delete_project` only issues `DELETE` statements
    /// against its own tables, so this proves that by observing the real
    /// world, not by reading the implementation.
    #[test]
    fn purge_project_does_not_touch_files_on_disk() {
        let db = Db::open_in_memory().unwrap();
        let dir = std::env::temp_dir()
            .join(format!("pbg-delete-project-fs-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exported_file = dir.join("page-01.jpg");
        std::fs::write(&exported_file, b"fake exported jpeg bytes").unwrap();

        let id = db
            .save_project("Kyoto", "/tmp/kyoto", &fixture_book(), &fixture_hashes(), &Overrides::new())
            .unwrap();
        db.record_export(
            id,
            &ExportRecord {
                at: 0,
                output_dir: dir.to_string_lossy().into_owned(),
                format: "jpeg".into(),
                file_count: 1,
            },
        )
        .unwrap();

        db.purge_project(id).unwrap();

        assert!(
            exported_file.exists(),
            "delete_project must never remove files the user exported to disk"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn returns_none_for_unknown_hash() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.get_features("deadbeef").unwrap().is_none());
    }

    #[test]
    fn round_trips_features() {
        let db = Db::open_in_memory().unwrap();
        db.put_features("abc", "/tmp/a.jpg", r#"{"width":100}"#).unwrap();
        assert_eq!(db.get_features("abc").unwrap().unwrap(), r#"{"width":100}"#);
    }

    #[test]
    fn overwrites_on_reanalysis_of_same_hash() {
        let db = Db::open_in_memory().unwrap();
        db.put_features("abc", "/tmp/a.jpg", r#"{"v":1}"#).unwrap();
        db.put_features("abc", "/tmp/a.jpg", r#"{"v":2}"#).unwrap();
        assert_eq!(db.get_features("abc").unwrap().unwrap(), r#"{"v":2}"#);
    }

    #[test]
    fn ignores_rows_from_an_older_analyzer_version() {
        let db = Db::open_in_memory().unwrap();
        db.conn
            .execute(
                "INSERT INTO features (hash, path, json, analyzer_version) VALUES (?1,?2,?3,?4)",
                rusqlite::params!["old", "/tmp/o.jpg", "{}", ANALYZER_VERSION - 1],
            )
            .unwrap();
        assert!(db.get_features("old").unwrap().is_none());
    }

    fn last_used_at(db: &Db, hash: &str) -> Option<i64> {
        db.conn
            .query_row("SELECT last_used_at FROM features WHERE hash = ?1", [hash], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn migrate_adds_last_used_at_to_a_features_table_that_predates_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE features (
                     hash TEXT PRIMARY KEY, path TEXT NOT NULL, json TEXT NOT NULL,
                     analyzer_version INTEGER NOT NULL,
                     created_at INTEGER NOT NULL DEFAULT (unixepoch()));
                 INSERT INTO features (hash, path, json, analyzer_version, created_at)
                     VALUES ('h1', '/a.jpg', '{}', 3, 1234), ('h2', '/b.jpg', '{}', 3, 5678);",
            )
            .unwrap();
        }

        let db = Db::open(&path).unwrap();

        assert_eq!(last_used_at(&db, "h1"), Some(1234));
        assert_eq!(last_used_at(&db, "h2"), Some(5678));
        assert_eq!(db.get_features("h1").unwrap().as_deref(), Some("{}"), "the cached row survives");
    }

    #[test]
    fn putting_features_marks_them_used_now() {
        let db = Db::open_in_memory().unwrap();
        db.put_features("abc", "/a.jpg", "{}").unwrap();
        db.conn.execute("UPDATE features SET last_used_at = 1", []).unwrap();
        db.put_features("abc", "/a.jpg", "{}").unwrap();
        assert!(last_used_at(&db, "abc").unwrap() > 1_700_000_000);
    }

    #[test]
    fn touching_features_marks_only_the_named_hashes_used_now() {
        let db = Db::open_in_memory().unwrap();
        for hash in ["hit1", "hit2", "untouched"] {
            db.put_features(hash, "/x.jpg", "{}").unwrap();
        }
        db.conn.execute("UPDATE features SET last_used_at = 1", []).unwrap();

        db.touch_features(&["hit1", "hit2"]).unwrap();

        assert!(last_used_at(&db, "hit1").unwrap() > 1_700_000_000);
        assert!(last_used_at(&db, "hit2").unwrap() > 1_700_000_000);
        assert_eq!(last_used_at(&db, "untouched"), Some(1));
    }

    #[test]
    fn the_cache_limit_defaults_to_two_gibibytes_and_round_trips() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.cache_limit().unwrap(), 2 * 1024 * 1024 * 1024);
        db.set_cache_limit(500 * 1024 * 1024).unwrap();
        assert_eq!(db.cache_limit().unwrap(), 500 * 1024 * 1024);
        db.set_cache_limit(u64::MAX).unwrap();
        assert_eq!(db.cache_limit().unwrap(), u64::MAX, "stored as text, so no i64 overflow");
    }

    #[test]
    fn the_graphics_mode_is_unset_until_chosen_and_then_round_trips() {
        use crate::graphics::GraphicsMode;
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.graphics_mode().unwrap(), None);
        db.set_graphics_mode(GraphicsMode::Low).unwrap();
        assert_eq!(db.graphics_mode().unwrap(), Some(GraphicsMode::Low));
        db.set_graphics_mode(GraphicsMode::Maximum).unwrap();
        assert_eq!(db.graphics_mode().unwrap(), Some(GraphicsMode::Maximum));
    }

    fn asset(id: &str) -> CachedAsset {
        CachedAsset { asset_id: id.into(), width: 4032, height: 3024 }
    }

    #[test]
    fn provider_assets_are_per_account_and_rendition_and_can_be_forgotten() {
        let db = Db::open_in_memory().unwrap();
        let p = ProviderId::Pixajoy;
        db.put_provider_asset(p, "me", 1, "aa", &asset("10")).unwrap();
        db.put_provider_asset(p, "me", 1, "bb", &asset("11")).unwrap();
        db.put_provider_asset(p, "other", 1, "cc", &asset("12")).unwrap();
        db.put_provider_asset(p, "me", 2, "cc", &asset("13")).unwrap();
        let hashes: Vec<String> = ["aa", "bb", "cc"].map(String::from).to_vec();

        let mine = db.provider_assets(p, "me", 1, &hashes).unwrap();
        assert_eq!(mine, HashMap::from([("aa".to_string(), asset("10")), ("bb".to_string(), asset("11"))]));

        db.put_provider_asset(p, "me", 1, "aa", &asset("20")).unwrap();
        db.forget_provider_assets(p, "me", &["11".to_string()]).unwrap();
        assert_eq!(db.provider_assets(p, "me", 1, &hashes).unwrap(), HashMap::from([("aa".to_string(), asset("20"))]));
        assert_eq!(db.provider_assets(p, "other", 1, &hashes).unwrap().len(), 1, "another account's assets stay");
    }

    #[test]
    fn sends_are_recorded_per_project_newest_first_and_purged_with_it() {
        use crate::geometry::{CoverSide, Rect};
        use crate::providers::{SentBox, SentSlot};
        let db = Db::open_in_memory().unwrap();
        let id = db.save_project("Book", "/tmp/book", &fixture_book(), &fixture_hashes(), &Overrides::new()).unwrap();
        let record = |projectref: &str| SendRecord {
            provider: ProviderId::Pixajoy,
            account: "me".into(),
            projectref: projectref.into(),
            project_name: "Book".into(),
            page_count: 20,
            boxes: vec![
                SentBox {
                    reference: 500,
                    slot: SentSlot::Page { number: 3, rect: Rect::new(0.1, 0.2, 0.3, 0.4) },
                    hash: "aa".into(),
                    asset_id: "10".into(),
                    crop: Rect::new(0.0, 0.1, 0.9, 0.8),
                },
                SentBox {
                    reference: 82448,
                    slot: SentSlot::Cover { side: CoverSide::Front },
                    hash: "bb".into(),
                    asset_id: "11".into(),
                    crop: Rect::new(0.0, 0.0, 1.0, 1.0),
                },
            ],
        };
        db.record_send(id, &record("P1")).unwrap();
        db.record_send(id, &record("P2")).unwrap();
        assert_eq!(db.sends(id).unwrap(), vec![record("P2"), record("P1")]);

        db.purge_project(id).unwrap();
        assert!(db.sends(id).unwrap().is_empty());
    }
}
