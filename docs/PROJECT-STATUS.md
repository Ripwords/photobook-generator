# PhotobookGen — Project Status

**Last updated:** 2026-12-11
**Branch:** `master`, at v0.5.0 (`a88db0d`). Every feature branch is merged.

Read this before touching code. It says what is built, what is open, what is verified and
what is only assumed, and which traps already caused real bugs.

Other documents:

- [`docs/status-history.md`](status-history.md): the archive. Dated narratives, the full
  Phase 2 open-items ledger and the measurements behind each ruling below. Parts describe
  behaviour that has since changed.
- `docs/superpowers/specs/2026-08-12-photobook-generator-design.md`: the design. Accurate,
  except that export ships the user's own cropped photos (see the export traps).
- `docs/superpowers/plans/2026-08-12-phase-1-analysis-pipeline.md`: **parts are wrong and
  carry `⚠️ SUPERSEDED` warnings.** The original text reintroduces two real bugs.
- Later specs and plans: `docs/superpowers/specs/`, `docs/superpowers/plans/`. User manual:
  `docs/manual.md`. Pixajoy API as observed: `docs/providers/pixajoy.md`.

---

## What this is

A macOS desktop app that turns folders of personal photos into a print-ready photobook. It
analyses each photo on-device, picks and orders photos into chapters and spreads, scores a
template library to lay out each spread, lets the user edit the book, and then exports
cropped, colour-managed files or sends the book straight to Pixajoy.

**Stack:** Tauri 2 + Nuxt 4 + a long-lived Swift sidecar, arm64 only, macOS 15+.

**Privacy rule.** All pixel analysis is on-device. There is no hosted vision model and
there must never be one. What may leave the Mac:

- **Send to Pixajoy** uploads the whole, upright JPEG of each photo the book shows, to the
  user's own Pixajoy account, once per photo. This is the only path that sends an image, and
  only when the user presses Send.
- **The chat** sends derived JSON only: layouts, page numbers, photo tags and scores
  (`src-tauri/src/agent/view.rs` is the boundary).
- **Split chapters by place** sends a rounded chapter centre (lat/long) to Apple's reverse
  geocoder, and only with the switch on.

---

## Current state

All five design phases are built: analysis (1), layout engine and export (2), spread
controls (3), the editor (4) and the chat agent (5). Versions v0.1.0 to v0.5.0 are released
through `.github/workflows/release.yml`.

**Analysis.** `sidecar/Sources/PhotobookEngine/` (NDJSON over stdin/stdout) runs Apple
Vision (aesthetics, `isUtility`, faces with landmarks and capture quality, saliency,
horizon, scene tags, text, a 768-float feature print pinned to revision 2) and classical
metrics (tile-max sharpness, palette, pHash, p5-p95 contrast, clipping). `ANALYZER_VERSION`
is 3. Rust (`commands.rs`) walks subfolders, skips AppleDouble `._` files, hashes on every
core, reuses a hash when `file_stamps` size and mtime match, and sends only cache misses.
`cache.rs` enforces a storage limit (default 2 GiB, LRU, pinned hashes never evicted).
Thumbnails are 400 px; the Graphics setting (`graphics.rs`) adds 1600 or 2400 px editor
previews on a second sidecar pool.

**Selection.** `book::cull::cull` is the single culling authority. Near-duplicates are
`cluster::similar_clusters` (feature print ≤ 0.35, complete linkage, 120 s span cap).
Users override any photo (`Auto`/`Include`/`Exclude`, keyed by content hash). `pack::select`
takes one photo per 120 s moment before a second from any. Every event has a tier
(Featured, Normal, Brief, Skipped; `book/events.rs`) that sets its photo budget. The story
pass (`book/story.rs`) gives each event a wide shot, a face and a detail when it has them,
opens a chapter on a wide shot, closes it on a calm one, and swings spread density per
chapter (`arc_swing`). Capture order uses `Photo::instant` (wall clock minus UTC offset).

**Layout engine.** `book::pack` cuts groups per slot kind, `book::score` scores templates,
`book::crop` picks crops, `book::pace::assemble` lays pages and sheds the least seatable
photo rather than blanking a spread. `book/chapter_pages.rs` says where chapters land.
36 spread templates in `templates/` plus `weights.json` (hot-reloaded). Print geometry is
per book (`Book.spec`, `print_spec.rs`). A white page now means the selection ran out of
photos or nothing in the group could print.

**Editor.** One command, `edit_book`, takes a `BookEdit` (`book/edit.rs`): regenerate,
reject, set layout, lock, shuffle, swap, replace, move a photo to another page, add a photo,
set crop, move/resize a box, print size, cover photo/crop/spine colour. Every write returns
the whole `BookLayout`. Undo and redo cover every edit (`book/history.rs`, `book_history`
table). The UI is `BookEditor.vue`/`BookPreview.vue`: drag to swap, drop on a page to move,
drag left-out photos in, **Crop…** opens `CropPhotoDialog`, a page viewer, snap guides.
User layouts live in one global library (`custom_layouts.rs`, `LayoutsScreen.vue`,
`LayoutEditor.vue`), each with a **Use in auto layout** flag.

**Cover.** `book/cover.rs`: front and back photo and a spine colour, chosen automatically
and editable. Export writes `cover-front-*` and `cover-back-*`. No spine image.

**Places.** Off by default. Chapters split at a move over 25 km, and each chapter is named
from Apple's reverse geocoder, cached in `place_names`. Names never reach the chat.

**Export.** `export.rs` → sidecar `Exporter.swift`: the user's own photos, cropped, one file
per placement, sRGB. Pre-flight (`book/preflight.rs`) blocks first.

**Send to Pixajoy** (v0.4.0). `src-tauri/src/providers/`: a provider-neutral `PrintJob`
(`mod.rs`, `job.rs`), the commands (`commands.rs`), and `pixajoy/` (`auth` = Keychain token
and sign-in window, `client` = HTTP, `plan` = pure diff, page count and crop maths). Each send
creates a new Pixajoy project, uploads each photo once (upload cache `provider_assets`), and
records the send (`provider_sends`). UI: `SendToPixajoyDialog.vue`, `useProviders.ts`.

**Chat agent** (Phase 5, built 2026-09-18/19). `app/agent/` runs an AI SDK `ToolLoopAgent`
on DeepSeek with 3 read tools and 7 write tools (`tools.ts`); every write waits for the
user's approval. Jev (`jev.ts`) is an optional classifier for routing, photo search and a
pre-approval check; without a key each role degrades to plain DeepSeek. Rust owns the
model request (`agent/request.rs`: allowlisted host and path, key attached in Rust) and the
keys (`agent/keys.rs`: macOS keychain, accounts `deepseek` and `jev`; env vars only in debug
builds). UI: `BookChat.vue`, `useBookAgent.ts`, Settings → API keys. The write tools are
regenerate, reject_layout, set_layout, set_locked, shuffle, swap_photos and set_crop. Print
size, replace, move, add, box moves and cover edits are not agent tools.

**App shell.** Sidebar library with favourites and right-click menus, drafts persisted in
`drafts` and restored on launch, deleted books go to a 30-day trash with Undo, Settings
(appearance, Graphics, storage, shortcuts, API keys, about), self-update through
`tauri-plugin-updater` (`app/types/updater.ts`).

---

## Real-use evidence

The user reports using the packaged app on their own photos and sending books to Pixajoy.
The app's database (`~/Library/Application Support/com.jiajingteoh.photobook/photobook.sqlite`,
shared by dev and packaged builds) agrees. Read it only as
`sqlite3 'file:<path>?immutable=1'`, never write to it. On 2026-12-11 it held:

- 4,061 analysed photos, all analyzer v3: 2,868 ARW, 40 DNG, 1,091 JPG, 61 HEIC, 1 PNG.
  1,075 have detected faces.
- 7 projects (3 not trashed), 103 `book_history` rows (undo steps), 1 custom layout.
- 1 export: project 19, format `mixed`, 87 files, 2026-11-09, from a book of 1,133 ARW,
  61 HEIC and 2 JPG. So the RAW and HEIC export decode ran on real files.
- Empty `provider_sends`/`provider_assets`: the user's sends predate those tables. That a
  send happened is user-confirmed; nothing else about it is recorded.
- Empty `place_names`: reverse geocoding has no real-data evidence.

---

## Verified vs unverified

Be precise. Several things look verified and are not.

### Verified

- **The whole pipeline on real photos**, including RAW (ARW, DNG) and HEIC analysis, the
  face code path, editing, and export. Evidence: the section above.
- **A book reaching Pixajoy.** User-confirmed. Also the live test `providers::pixajoy::live`
  (ignored; needs `PIXAJOY_TOKEN`), 2026-11-09: create, upload, lay out, reload, then a
  second send that uploaded nothing and reused every asset id.
- **Pixajoy page-count semantics: settled.** A Pixajoy page is a page, not a spread. Page 1
  is a single right-hand page, then 2–3, 4–5, and the last is a single left-hand page
  (`docs/providers/pixajoy.md`). `page_count_for` in `src-tauri/src/providers/pixajoy/plan.rs`
  sends the book's own page count (min 20, even, max 150), matching the engine.
- Crash isolation (eight hostile fixtures), the Swift↔Rust wire from both sides (export
  end to end in `src-tauri/tests/export_roundtrip.rs`), `analyze_batches` one record per
  path, the tokio starvation fix, and `outerLips` returning 14 points on 15 of 15 real faces
  (do not re-open it). All mutation-verified where it applies.

### Not verified

1. **RAW and HEIC throughput.** Never timed. Timeouts are generous (`10s + 3s/photo`)
   because nobody knows. `scripts/benchmark.sh` measures it per extension.
2. **How a sent book looks in Pixajoy's editor**: the reused-asset project and a cropped
   box were checked by reload, not by eye. The Pixajoy sign-in window was fixed three times
   on 2026-11-09 (`7a35f9d`, `4368c8d`, `7ee80a7`), so it was exercised, but no record says
   which build.
3. **Whether Pixajoy's picker accepts PNG** from a manual export. Send always exports JPEG,
   so this matters only for manual upload. Manual export sends PNG for every lossless source,
   including all RAW.
4. **The notification banner.** Gating logic is unit-tested; nobody has seen the banner.
5. **An in-app update actually installing.** Releases with `latest.json` now exist, but no
   install has been recorded.
6. **Reverse geocoding on real data** (see above).
7. **Whether the red Pixajoy editor guide is the trim line or a safe-text margin.** Cosmetic.

**Untuned is not unverified.** The four dormant scoring terms work as unit-tested; nobody has
chosen weights for them. See open item 1.

---

## Open items

Each is real and has a ruling. History and measurements are in `docs/status-history.md`.

### 1. Four scoring terms ship at weight 0.0

`face_quality`, `spread_diversity`, `gutter_saliency` and `hero_prominence` are unit-tested
and wired into `score_spread`, and all four are `0.0` in `templates/weights.json`. At 0.0
they cannot change any layout. **Do not claim they made the book better.** No book has been
generated with them above zero and looked at.

`weights.json` is hot-reloaded, so tuning is an edit and a regenerate, no rebuild.

| Term | Addresses | Ships at | Settled weight |
|---|---|---|---|
| `face_quality` | Soft, badly lit or turned faces. Not expression: Vision has no expression signal. | `0.0` | |
| `spread_diversity` | Too many similar photos on a spread. Scene tags + palette + time gap, equal weight (unmeasured). | `0.0` | |
| `gutter_saliency` | Graded penalty for saliency in the fold band. | `0.0` | |
| `hero_prominence` | A standout photo buried in a group. Scorer half only. | `0.0` | |

Try first: lower `palette_harmony` (0.2) against higher `spread_diversity`, since they pull
opposite ways; raise `face_quality` alone. `hero_prominence`'s graduated scaling is
untested (both tests compare a flat group with a full standout).

**Rejected, not deferred: the hero packer.** The other half of `hero_prominence` was to let
photo merit change group size in `pack`, so a standout photo gets a page to itself. The user
decided they do not want it. Do not propose it again.

### 2. `palette_harmony` is effectively inert

It computes hue as `atan2(b, r)` over sRGB, not Oklab. Its circular-variance floor is about
0.707, so at weight 0.2 it is about 1% of a spread's score. It also rewards the sameness
that `spread_diversity` penalises. Parked until a tuning session.

### Deferred: smile detection calibration

`SmileProxy`'s threshold is miscalibrated, proven on real data. The badge is suppressed in
`app/components/PhotoTile.vue`; the pipeline still computes and stores `smileFraction`.

Measured with `scripts/calibrate-smile.sh`, 15 faces in 10 real photos, every face confirmed
smiling by the user:

```
lift          n=15  min=0.005  median=0.018  max=0.072
midpointLift  n=15  min=-0.081 median=0.063  max=0.089
```

1. `minOuterLipPoints = 6` is correct. Vision returns 14.
2. **The threshold gives a 100% false-negative rate.** `confidence > 0.5` needs
   `lift > 0.10`; the largest real smile measured 0.072.
3. **`midpointLift` is disqualified. Do not revisit it.** The strongest smile in the set
   (open mouth, teeth) scored the most negative midpointLift (-0.081).

Missing: neutral faces. To finish: run the script over 15–20 clearly neutral faces (real
photos, no synthetic fixtures). If neutral and smiling `lift` separate, set the threshold in
`SmileProxy.swift` (`confidence(for:)`, the `[-0.15, 0.35]` map gated at `> 0.5`) where they
separate and re-enable the badge. If they do not, **drop `smile_fraction` entirely**
(sidecar, wire, types). Do not lower the threshold to force separation.

### 3. Constants chosen, not measured

- Crop-bounds tolerance `1e-6` (`Exporter.cropRect`): reasoned.
- `EXPORT_BATCH_SIZE = 8` and `timeout_for` (`sidecar.rs`, `10s + 3s/photo`): nobody has
  timed an export at scale.
- `MOMENT_GAP_SECONDS = 120`, `MAX_PER_MOMENT = 2`, `TARGET_PER_SPREAD = 4` (`pack.rs`).
- Event-tier merit weights (`events.rs` `Tuning`): only hand-tiering a real trip can measure
  them; not done. `NORMAL_SLOT_SHARE` is fragile by discrete arithmetic (status-history,
  "event tiers").

### 4. The `ORDER BY position` guard is weaker than it looks

Deleting `ORDER BY position` in `db.rs` is inert because the composite primary key already
returns rows in that order. The test catches only a wrong-column substitution. Keep the
clause; do not read the test as proof.

### 5. No automated RAW test, on purpose

macOS has no writable RAW type, so any generated fixture is a renamed JPEG that tests the
extension path while looking like RAW coverage. **Do not manufacture a RAW fixture.** RAW
now runs on real data (see "Real-use evidence"); the format rule is unit-tested against
`UTType`s.

### 6. Story round, still open

Vietnam's closers stay at 0 (short chapters; the closer rule needs four photos and a calm
frame in the last 40%). Soft event boundaries (plan U7) were skipped. Whether the book reads
like a story is the user's call.

### 7. Not built

- **Updating a sent Pixajoy project in place.** Each send makes a new project. An update
  needs a three-way merge against the send record and reopening a project, and
  `editProject` returned "Project user mismatch" after two successes.
- **A spine image or one wrap-around cover file.** Pixajoy publishes no spine-width formula.
- **Same-person face clustering: BLOCKED.** Vision's feature print on face crops gave AUC
  0.705 over 555 faces. InsightFace/ArcFace is research-only, weights included. **Do not
  reach for InsightFace.**
- **SigLIP mood axes.** Needs Core ML conversion and measurement on ~200 real photos.
- **jpg/dng twins.** Not joined by pHash or print (prints reach 0.66). Needs handling by
  file stem.
- **A global default print size.** Deliberately not built (a second authority for one
  number). Pre-filling from the last project's spec is the deferred fix.
- **An Update that keeps history.** **Update** on a re-edited selection saves a new book and
  trashes the old one (`useBook.ts`), losing its export history. The fix is a Rust-side
  in-place update.
- "Discard draft…" in the sidebar row's menu (it is on the draft's toolbar only).

### 8. Known smaller debts

- **The Rust/TypeScript boundary is generated, with five known limits** (closed the old
  "untyped `AnalysisSummary.photos`" debt on 2026-12-11). Every type a command takes,
  returns or streams derives `ts_rs::TS` (ts-rs 12). `bun run gen:types` writes
  `app/types/generated/`, which is committed and drift-checked in CI. The photo records are
  `AnalyzedPhoto`/`PartialAnalyzedPhoto` (`src-tauri/src/analyzed_photo.rs`), whose required
  keys match `cull::from_features` exactly. Every call goes through `call` in
  `app/ipc/commands.ts`, and oxlint bans `invoke` elsewhere. Limits:
  1. The result type each entry in `Commands` maps to is written by hand. The name list is
     pinned against `generate_handler!` (`tests/ipc-commands.test.ts`), but nothing proves
     each result type.
  2. Command rejections are untyped.
  3. The fixture `satisfies` check (`tests/types/wire-fixtures.ts`) widens JSON strings, so
     it cannot check a variant's tag.
- **Performance pass, 2026-12-11** (measured on Iceland 25, 2,784 photos, release build;
  numbers are in each `perf:` commit message):
  - `generate_book` takes `runId` and builds from `AnalysedRuns`. The webview no longer
    sends the photos back (16.2 MB and about 39 ms per generate before).
  - `AnalyzedPhoto` carries only the fields the webview reads: 689 B per photo, down from
    5,814. `featurePrint`, `palette`, `faces`, `saliencyBox`, clipping and the raw scores
    stay in Rust. **Add a field only when a screen reads it.** The old note that the feature
    print round-trips through the webview from `finalize_photos` to `generate_book` is no
    longer true.
  - `layout_of` and `edit_book` read a saved book's records once (`ResolvedPhotos`).
    `book_layout` went from 61 to 30 ms, `edit_book` from 93 to 31 ms.
  - Measured and not fixed:
    - The summary still goes out twice (`Done` event and command return): about 3 ms and
      1.9 MB.
    - ARW analysis is bound by reading the file off the drive (about 210 ms per 25 MB file
      over USB). The sidecar's second hash read hits the disk cache (about 9 ms).
    - The HEIC full-decode fallback costs nothing measurable.
    - The first folder listing on an external exFAT drive is about 600 ms of a warm
      re-analysis.
  - Known: a crop read back from `book_json` can be one float step off from the one
    `edit_book` answered with, because serde_json's default float parser isn't exact on
    the way back in.
- `scripts/benchmark.sh` counts macOS's hidden `._*` AppleDouble files as photos (71 of the
  first 100 entries in an exFAT camera folder). The app's own scan skips them; the script
  does not.
- Two byte-identical files in the same scan both go to the sidecar; the cache dedupes only
  across runs.
- `SidecarPool`'s respawn-on-crash path is untested (needs a live `AppHandle`).
- Per-tile sharpness normalises by raw min/max luma (`Metrics.swift`), which one hot pixel
  can saturate. `contrast` had the same flaw and became p5–p95 in v3.
- `ImageLoader` decodes twice when a source's long edge is under `analysisMaxPixel` (PNGs,
  web-sized JPEGs, scans). Performance only, and no camera file in the real library is that
  small, so it was left alone in the 2026-12-11 pass. Guard if needed: skip pass 2 when
  `min(sourceLongEdge, maxPixel) <= returnedLongEdge`.
- An undated photo folded into a dated chapter prints first: `instant()` is `None` and sorts
  first (`pack.rs`).
- `EventTierControl` reads the choice from `row.chosen`, so a chosen event shows **Auto**
  until the first recommendation lands.
- `hero_prominence`'s `standout` gates twice (early return and multiplier). Deliberate;
  don't delete one half as dead code.
- Template `20`'s panes sit exactly on the gutter lines and pass only via
  `clear_of_gutter`'s epsilon.
- Local `bun run build` builds for the host architecture; only `release.yml` passes
  `--target aarch64-apple-darwin`. No universal config exists.

### Tried and rejected: do not retry

- **The hero packer** (open item 1). User decision.
- **An intersection single-page set** in `Buildable` (instead of per-side sets): measured as
  a net loss of photos. The warning on `Buildable::from_library` in `pack.rs` says so.
- **A density term inside similarity clusters**: inert under complete linkage.
- **Merging adjacent events by look**: across 17 real boundaries the closest pair was 0.656;
  it never fires.
- **The hero opener spread for Featured chapters** (`e2b18e0`, reverted): its facing page
  printed white once titles stopped printing.
- **Chapter titles** of any kind, printed or as a guide. Removed in v0.5.0 (`d61ee03`) at the
  user's request ("remove the titles from the app completely").

---

## Traps that will bite you

Each of these was a real bug or a near miss. Tests did not catch them.

**Similarity clustering**
- **Never single-link feature prints or pHash.** A~B and B~C does not make A~C. pHash
  single-link chained flat grey skies across 30 h on Iceland. `similar_clusters` is complete
  linkage, and `similar_clusters_do_not_chain_through_a_middle_photo` pins it.
- **Look-alike is not the same as time-adjacent.** A time-lapse is all look-alikes, which is
  why the 120 s cap exists. A 6 s gap can separate a close portrait from a wide street shot,
  so time alone is not a substitute either.
- **The cull's 120 s cap lets look-alikes through, and per-event budgets print them.** A
  look-alike retaken minutes later is its own cluster and moment. Iceland's night-sky
  time-lapse got 5 slots and put 13 pairs at print distance ≤ 0.35 in one 40-page book.
  `pack::defer_look_alikes` moves a look-alike to the back of its event's order;
  `EventOrder::distinct` counts what is left; `budget` caps floors at that count. Measured:
  0 pairs ≤ 0.35 in any book. Deferral is not dropping. Not pinned: the Brief promotion's
  use of the distinct limit.
- **pHash says nothing reliable about sky, mist or snow.** Iceland's pHash-matching pairs have
  a median print distance of 0.52. Trust the print when both photos have one.
- **Do not rank a cluster's members by their print distance to each other.** Complete
  linkage already makes them all mutually within 0.35, so any neighbour count ties.

**Apple Vision**
- `VNFaceLandmarkRegion2D.normalizedPoints` are normalised to the **face's bounding box**,
  not the image. Offset and scale by the Vision-space (bottom-left) box, then flip. Do not
  mix the already-flipped box into the offset.
- Landmark points must come from **`outerLips`**, never `allPoints`. `allPoints` spans jaw
  to forehead, so the smile signal *inverts*.
- Seed `VNDetectFaceLandmarksRequest` and `VNDetectFaceCaptureQualityRequest` with
  `inputFaceObservations`. Pairing standalone result arrays by index attaches one person's
  quality score to another person's box.
- Use one `VNImageRequestHandler` for everything; it reuses the decoded surface.
- Vision **deadlocks** on `VNControlledCapacityTasksQueue` under many simultaneous
  handlers. `VisionGate` caps in-flight Vision work at 4, guarding **only** the Vision call.
- **Vision returns face boxes that leave the image** (up to 0.15 past the edge). An
  overhanging box can never be contained by a crop, so every slot rejected the photo and one
  such photo blanked a whole spread. `cull::in_frame` clamps boxes at the parse boundary, in
  Rust so it repairs cached rows without a re-analysis. Keep it.
- **A Swift test that blocks inside Vision deadlocks the suite** on a small runner
  (swift-testing runs bodies on the cooperative pool). Wrap every real Vision call in a test
  in `offCooperativePool` (`sidecar/Tests/PhotobookEngineTests/OffCooperativePool.swift`).
  Reproduce with `LIBDISPATCH_COOPERATIVE_POOL_STRICT=1 swift test --package-path sidecar`.
  CI runs `scripts/ci-swift-test.sh`, which fails after 300 s and samples every thread.

**ImageIO / EXIF / export**
- EXIF orientations 5–8 swap width and height. Compute layout boxes *after* orienting.
- HEIC orientation lives in both container `irot`/`imir` and EXIF, and they can disagree.
  `kCGImageSourceCreateThumbnailWithTransform` reconciles them; keep it on both passes.
- Pin `DateFormatter.locale` to `en_US_POSIX`, or a non-Gregorian calendar makes every
  capture date vanish.
- The `autoreleasepool` must enclose the **decode**, not just the analysis.
- **Export ships the photo, never a composite.** Decode, orient, crop, re-encode. No page
  canvases, no transparent PNGs. Lossy source (JPEG, HEIC) → JPEG q0.95; lossless (PNG,
  TIFF, RAW) → PNG; unknown → PNG. The container is sniffed by ImageIO. Send overrides this
  with `outputFormat: "jpeg"`.
- Colour is **converted** to sRGB (redrawn), never reinterpreted (`CGImage.copy(colorSpace:)`
  shifts every wide-gamut colour).
- Orient before cropping (`ImageLoader.loadOriented`), or every portrait crop is the wrong
  region and looks fine.
- **Filename collisions fail**; they never overwrite or uniquify. Paths are claimed in
  request order.

**Rust / Tauri**
- `Sidecar::request` blocks. Call it inside `spawn_blocking`, or it starves the tokio worker
  its own stdout-drain task needs.
- `bundle.resources` binaries are **not** codesigned; `externalBin` are. The sidecar ships
  via `externalBin` with the target-triple suffix.
- `bun run sidecar` must precede `cargo build`/`cargo test`.
- **`bun run dev` never rebuilds the sidecar after startup.** A Swift change never reaches a
  running dev session. A stale sidecar once poisoned the cache with v2-shaped rows labelled
  v3. `engine_can_read` now guards both cache boundaries. If "photos are no longer loaded"
  comes back, stop dev, `bun run sidecar`, start again.
- Strip `phash` before returning to the webview (64-bit; JS loses precision above 2^53).
- `event_clusters` and `percentiles` return values in **input order**. Callers zip them.
- **Asset scope globs don't cross `/`.** Previews live in `thumbnails/<px>/<hash>.jpg`, so
  `tauri.conf.json` needs `$APPDATA/thumbnails/*/*` as well as `*`. Remove it and every
  preview silently fails while the thumbnail stays on screen.
- **Icons named only in `.ts` files** load only because `nuxt.config.ts` scans
  `app/**/*.{vue,ts}`.
- **`plugins.updater.pubkey` is the whole trust anchor.** Replacing it strands every
  installed copy. The private key is in repo secrets `TAURI_SIGNING_PRIVATE_KEY(_PASSWORD)`.
  A release built without the secret succeeds with no `.sig` and a `latest.json` no app will
  accept.
- `check:build` while `bun run dev` runs deletes `.nuxt/dist` under the dev server; the
  webview logs `Importing a module script failed` until reloaded. Not an app bug.

**Selection and state**
- **One culling authority.** Rust stamps `kept` (`commands::stamp_kept`); `keepers()` only
  filters. A second copy once showed one burst winner on screen and exported another.
  Overrides go **down** to Rust (`apply_photo_overrides`), pinned by `tests/overrides.test.ts`.
- **Overrides are hash-keyed; verdicts are path-keyed** (byte-identical files share a hash).
- An `Include` never displaces its cluster's `Auto` winner. `pace::assemble`'s
  post-condition (`BookError::IncludedNotPlaced`) is the load-bearing guard.
- **Watch `photoSetId`, never the photos array.** Commands answering from analysed photos
  take the analysis `run_id` (`commands::AnalysedRuns`), so one draft is never answered from
  another's photos.

**Engine and editor**
- **Two library queries.** `Library::auto_*` is "what may automatic layout pick";
  `menu_*` is "what may the user pick". Generate, Regenerate, Reject, Shuffle and Add photo
  must use `auto_*`, or auto-off user layouts leak into books.
- **Never cache a `Library` across commands.** `commands::book_library` merges user layouts
  at the book's spec on every call.
- Regenerate's enabled state is `PreviewOpening.regenerable`, not `alternatives`
  (`canRegenerate`/`canChooseLayout` in `app/types/preview.ts`). Don't merge them.
- Shapes cross `invoke` through `plainShape`; a reactive proxy throws `DataCloneError`.
- Built-in template ids must not start with `user-` or contain `:`.
- Every edit returns the whole `BookLayout`; the webview never patches locally.
- **`draggable="false"` on images in drag gestures is load-bearing** (`BookPreviewPage.vue`,
  `BookPreviewCover.vue`). Without it WebKit fires `dragstart` and kills the pointer stream.
- `BoxStyle`/`CropStyle` in `app/types/preview.ts` must stay **type aliases**, not
  interfaces, or no `:style` binding type-checks.
- `GenerateBook.vue`'s length select uses `v-model.nullable`; switching the ref to
  `undefined` flips reka-ui's select to uncontrolled.

**Cache eviction**
- **Evicting a pinned hash breaks a book**, silently until opened. Anything that removes
  `features` rows goes through `cache::pins`. A new place that holds photo hashes must join
  the pin set.
- Never run `cache::enforce` without the exclusive `cache_gate`: the sidecar writes a
  thumbnail before Rust writes its row.

**Pixajoy**
- **Never call `/api/project/order`, a cart endpoint, or `editProject`.** Each send creates a
  project. Nothing reopens one, nothing orders.
- **The token never leaves Rust.** Keychain service `KEYCHAIN_SERVICE`, account `pixajoy`;
  never logged or returned; errors go through `without_url()`, bodies cut to 200 chars.
- `service.pixajoy.com` speaks only TLS 1.2 with CBC suites. Only the Pixajoy client uses
  native-tls (`tls_backend_native()`); every other client stays on rustls, because enabling
  reqwest's `native-tls` feature makes it the default.
- **Pages load lazily.** `project/load` fills items only for `pagenumber < 10`; later pages
  come from `project/pageData/<slice>` (`Session::page_data`). The reply's `pageItems` is top
  level, and an empty slice is `[]`.
- Asset ids are **integers**; a string id is a 422. `assets/status` cannot check another
  project's asset (`unableToCheck`); the send uses `assets/add` and re-uploads refused ids.
- Default interior picture boxes are deleted, then the job's added; cover text boxes are
  never touched. Page geometry comes from the load, not `PrintSpec`; `check_size` refuses a
  book more than 5 % off Pixajoy's aspect. Page count is fixed at creation. No text is sent.

**Testing**
- **swift-testing's top-level `@Test func`s share one module namespace.** Prefix by area.
- `@Test(.timeLimit(...))` cannot fire on a synchronous body, and a `DispatchQueue.global()`
  watchdog shares the pool a deadlock exhausts. Use a raw `Thread`.
- **Non-square fixtures are mandatory** for anything aspect-dependent; use a negative width,
  not zero, to test a degenerate box (zero "passes" via NaN).
- `src-tauri/tests/export_roundtrip.rs` is the only test that drives both sides of the export
  wire. Keep its fixtures non-square with asymmetric crops; a drifted key otherwise fails as
  the opaque `malformed request`.
- `src-tauri/tests/pack_sweep.rs` (~24 s) is the instrument to run after any packer change.
- `src-tauri/examples/book_report.rs` measures books on a **copy** of the real database
  (`--scenarios`, `--stability`, `--sensitivity`). Never point it at the live file.

---

## Print geometry

**These are `PrintSpec::pixajoy()`, the default.** Each book carries its own `PrintSpec`
(`src-tauri/src/print_spec.rs`, deserialised only through `try_from = "RawPrintSpec"`).
Never reintroduce a module-level page constant. Values come from Taopix's own `layout` for
product IHL8511 (since 2026-11-09); books saved earlier keep 11.197" × 8.894", about 2 % off.

| | Value |
|---|---|
| Page, with bleed | 11.22047" × 8.74016" |
| Paper, per page | 10.82677" × 8.34646" |
| Bleed, outer edges | 0.19685" (5 mm) |
| **Spread canvas** | **22.44094" × 8.74016"** = 6732 × 2622 px @ 300 DPI |
| Fold centre | x = 11.22047" (normalised 0.5) |
| Gutter dead band | 18 mm across the fold: normalised 0.484211–0.515789. `gutter_in` is 9 mm, measured from each page's fold. |
| Safe area (trim) | x 0.008772–0.991228, y 0.022523–0.977477 (normalised) |
| Known gap | Taopix bleeds the fold too; PrintSpec does not, so its trim is 11.024" wide, not 10.827". The gutter band covers it. |
| **Minimum print DPI** | **200** (`min_dpi`). 300 is a warn band (`warn_dpi`), not a second floor. |
| **Safe margin** | **0.125"** inside the trim on every edge except the fold (`safe_margin_in`, `in_safe_margin`). Not the same as the trim row above. |

Hard rejections: a face in the gutter band, a face outside the safe margin, a face clipped
by the crop, resolution under `min_dpi`. Pre-flight also blocks on a missing source file
and low disk space.

**Page structure** (confirmed by the user, and matched by Pixajoy's API):

```
[inside front cover] p1 | p2-p3 | ... | p18-p19 | p20 [inside back cover]
                    single   9 full spreads       single
```

`2 singles + (N - 2) / 2 spreads`. `templates.rs` decomposes each spread template into left
and right halves, and the first and last pages are built from that half-pool. Slots may not
span the fold (Pixajoy boxes cannot), which keeps the decomposition clean.

**Template contract** (validated by `tests/templates.test.ts` and Rust's real-library tests):

- `rect` values are normalised to the spread canvas. **`aspect_pref` is a real-world inch
  ratio**, not the rect ratio (the canvas is 2.57:1). It is validator-only: the scorer
  derives slot aspect from the rect (`score::slot_aspect`, `PrintSpec::page_aspect`,
  pinned by `score_slot_aspect_uses_page_inches_not_the_normalised_ratio`).
- Every template is exact-count. Coverage: 8 one-photo, 6 two, 6 three, 7 four, 4 five,
  5 six (`templates_real_library_covers_every_group_size_from_one_to_six`).
- The eight one-photo templates with an empty half are only used as page halves. Size 1 is
  banned from spreads.
- Two photos on one page never touch: bleed layouts keep a 0.2" gap between neighbours
  (`templates/README.md`, rule 4).
- `text_zones` were removed in v0.5.0. An old file carrying the key still loads.

---

## Build, run, test

```sh
bun install
bun run sidecar        # REQUIRED before any cargo command
bun run dev            # dev app (signs the debug binary first, see below)
bun run build          # PhotobookGen.app and the dmg
bun run ui:mock        # webview in a browser with the Tauri bridge stubbed (port 3123)

bun run test           # TypeScript (vitest)
bun run test:rust      # cargo test
bun run test:swift     # swift test
bun run lint           # oxlint, warnings are failures
bun run typecheck      # nuxt prepare + vue-tsc, the only template type check
bun run check:build    # nuxt generate, the only step that compiles .vue files
```

CI (`.github/workflows/ci.yml`) runs test, lint, typecheck, check:build, the Swift suite
and the Rust suite on each push to master and each pull request. Releases are in
`docs/development.md`. Two Rust tests are `#[ignore]`d on purpose: the real-cache report in
`cache.rs` and the live Pixajoy send in `providers/pixajoy/mod.rs`.

API keys (DeepSeek, Jev) are stored in the macOS keychain from Settings → API keys. A debug
build falls back to `DEEPSEEK_API_KEY` / `TYPESAFE_API_KEY` in the environment; a packaged
app reads only the keychain.

**`bun run dev` signs the app before it starts.** `src-tauri/.cargo/config.toml` makes
`scripts/dev-sign-run.sh` cargo's runner. It signs `target/debug/PhotobookGen` with the
machine's first Apple Development certificate, so one keychain "Always Allow" survives
rebuilds. Without a certificate, nothing is signed and the keychain prompts on every build.

---

## On tests in this project — the warning that matters most

Phase 1 shipped eight tests that passed under a broken implementation. Phase 2 found nine
more decorative fixtures and four inert prescribed mutations, then six more in the
completion branch, every one found by mutation, not by reading. One was written into the
plan by the controller whose job was to police for exactly that shape. Nobody is immune.

The standing rule:

- **Do not trust that a test tests what it says.** Break the thing deliberately and confirm
  the test notices.
- **Mutation-check anything load-bearing and paste the evidence** into the commit message.
- **A test that passes with the feature deleted is worse than no test**, because it reads
  as protection.

The recurring shapes, all of which appeared for real:

| Shape | Example |
|---|---|
| A fixture where the property under test is already true of the input | An ordering test whose input was already sorted |
| A fixture where an earlier key decides the outcome, so later keys are never reached | A culling tie-break test where sharpness already picked the winner |
| A boundary test using a value nowhere near the boundary | |
| A symmetric fixture that survives a swap | A square image, which hides every aspect bug |
| A round-trip that cannot detect a symmetric error | Serialise-then-deserialise with the same struct round-trips a wrong rename; only literal wire bytes catch it |
| A degenerate value that "passes" a guard via NaN propagation | A zero-width box; use a negative width |
| Uniqueness that rides on the wrong axis | Filenames "unique by page+z" tested with a fixture that also varied the hash |
| A fixture the pipeline cannot produce | A similarity cluster with members 0.5 apart, which complete linkage at 0.35 never builds |
| A whole-library assertion that never reaches the broken item | A "no empty template page" check that stayed green because the packer never picked template `20` at the swept counts |
