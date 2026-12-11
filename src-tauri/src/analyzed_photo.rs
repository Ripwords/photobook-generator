//! The analysed photo records the webview receives: `PartialAnalyzedPhoto`
//! in each `AnalysisEvent::Batch`, `AnalyzedPhoto` in `AnalysisSummary`.
//!
//! The sidecar's records and the features cache stay `serde_json::Value`;
//! `commands::partial_photo` and `commands::wire_photos` turn them into these
//! at the edge, so the shape the webview reads is a Rust type that
//! `bun run gen:types` writes to `app/types/generated/`.
//!
//! **Required here means required by the engine.** A field is required only
//! if `book::cull::from_features` refuses a record without it. Every other
//! field is optional, even ones Swift always writes, so any record the engine
//! accepts also converts. Making `thumbnailPath` required, say, would drop a
//! photo from the screen while the book still used it.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The `status` tag. Only successful records reach the webview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum OkStatus {
    #[serde(rename = "ok")]
    Ok,
}

/// Everything intrinsic to one photo: known the moment THAT photo has been
/// analysed, with no knowledge of the rest of the folder. Streamed in
/// `AnalysisEvent::Batch` so a tile renders long before the folder is done.
///
/// Deliberately has no `aestheticPct`, `sharpnessPct`, `nearDupCluster`,
/// `eventCluster` or `kept`: those are whole-set derivations that do not
/// exist, even provisionally, until every photo has been seen. A tile typed
/// against this cannot render a percentile that later changes under the
/// viewer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PartialAnalyzedPhoto {
    pub status: OkStatus,
    pub path: String,
    pub hash: String,
    pub width: u32,
    pub height: u32,
    pub is_utility: bool,
    pub face_count: usize,
    /// Absent, never `null`, when there is no usable smile signal: Swift
    /// omits a `nil` optional (`encodeIfPresent`). Read it through
    /// `smilePercent()` in `app/types/features.ts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub smile_fraction: Option<f64>,
    pub scene_tags: Vec<String>,
    /// Small JPEG contact-sheet thumbnail. Absent if writing it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thumbnail_path: Option<String>,
}

/// The fields of a sidecar features record a partial photo is built from.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IntrinsicFeatures {
    path: String,
    hash: String,
    width: u32,
    height: u32,
    is_utility: bool,
    faces: Vec<serde::de::IgnoredAny>,
    smile_fraction: Option<f64>,
    scene_tags: Vec<String>,
    thumbnail_path: Option<String>,
}

impl PartialAnalyzedPhoto {
    /// Projects a features record (a fresh sidecar result's `features` or a
    /// cache hit) down to its intrinsic fields.
    pub fn from_features(features: &serde_json::Value) -> Result<Self, serde_json::Error> {
        let f = IntrinsicFeatures::deserialize(features)?;
        Ok(Self {
            status: OkStatus::Ok,
            path: f.path,
            hash: f.hash,
            width: f.width,
            height: f.height,
            is_utility: f.is_utility,
            face_count: f.faces.len(),
            smile_fraction: f.smile_fraction,
            scene_tags: f.scene_tags,
            thumbnail_path: f.thumbnail_path,
        })
    }
}

/// A fully ranked photo, delivered in `AnalysisEvent::Done`: what the
/// contact sheet and draft screen read of a sidecar features record, plus the
/// whole-set derivations `commands::finalize_photos` stamps on.
///
/// **Only what the webview reads.** The engine's inputs (`featurePrint`,
/// `palette`, `faces`, `saliencyBox`, clipping and the raw scores) stay in
/// Rust: `analyze_folders` caches the run in `AnalysedRuns`, and every
/// command that judges or builds a book reads it there by run id. Sending
/// them was 5.8 KB a photo, 4.1 KB of it the base64 feature print -- 16 MB of
/// JSON for a 2,784-photo folder that nothing on screen used. Add a field here
/// only when a screen reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AnalyzedPhoto {
    pub status: OkStatus,
    pub path: String,
    pub hash: String,
    pub width: u32,
    pub height: u32,
    /// Read for `captureDate`, which dates an event's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub exif: Option<ExifData>,
    pub is_utility: bool,
    pub face_count: usize,
    /// See `PartialAnalyzedPhoto::smile_fraction`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub smile_fraction: Option<f64>,
    pub scene_tags: Vec<String>,
    /// See `PartialAnalyzedPhoto::thumbnail_path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thumbnail_path: Option<String>,
    pub aesthetic_pct: u8,
    pub sharpness_pct: u8,
    pub near_dup_cluster: usize,
    pub event_cluster: usize,
    /// The UTC offset the clustering used, seconds east: the file's own, or
    /// one borrowed from a neighbour (`cluster::resolve_offsets`). `null`
    /// when there was none to borrow.
    pub utc_offset_sec: Option<i32>,
    /// Whether this photo survives culling: Rust's VERDICT, stamped by
    /// `commands::stamp_kept` from `book::cull::cull`, the same function the
    /// book is built from.
    ///
    /// Do NOT recompute it in the webview. It used to be recomputed there,
    /// and the two ranked differently, so the contact sheet could disagree
    /// with the book about which photos survived. The rule's sharpness
    /// tie-break reads a face's `captureQuality`, so copying it faithfully
    /// would mean reimplementing the cull, not reading a field.
    pub kept: bool,
}

/// The photo's EXIF, as the sidecar's `ExifData` writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExifData {
    /// The camera's wall clock as Unix seconds, read as if it were UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub capture_date: Option<f64>,
    /// Seconds east of UTC, when the camera wrote one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub capture_offset_sec: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub latitude: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub longitude: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pixel_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pixel_height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub make: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub flash_fired: Option<bool>,
}
