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
//! accepts also converts. Making `hasText` required, say, would drop a photo
//! from the screen while the book still used it.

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

/// A fully ranked photo, delivered in `AnalysisEvent::Done`: the sidecar's
/// features (minus `phash`, which JavaScript cannot hold exactly) plus the
/// whole-set derivations `commands::finalize_photos` stamps on.
///
/// The webview reads few of these fields, but it hands the whole array back
/// to `generate_book`, which builds the book from `faces`, `palette`,
/// `saliencyBox`, `featurePrint` and the rest. Forward these objects as they
/// came; never rebuild one from the fields a screen happens to use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AnalyzedPhoto {
    pub status: OkStatus,
    pub path: String,
    pub hash: String,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub exif: Option<ExifData>,
    pub is_utility: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub aesthetic_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sharpness: Option<f64>,
    pub faces: Vec<FaceObservation>,
    pub face_count: usize,
    pub face_area_fraction: f64,
    /// See `PartialAnalyzedPhoto::smile_fraction`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub smile_fraction: Option<f64>,
    /// `[x, y, w, h]`, image-normalised, top-left origin. Absent when Vision
    /// found no attention box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub saliency_box: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub horizon_tilt_deg: Option<f64>,
    pub scene_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub has_text: Option<bool>,
    pub palette: Vec<PaletteColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub warmth: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub contrast: Option<f64>,
    pub clipped_low: f64,
    pub clipped_high: f64,
    /// Vision's feature print, base64. Absent when Vision produced none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub feature_print: Option<String>,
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

/// One face, as the sidecar's `FaceObservation` writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FaceObservation {
    /// `[x, y, w, h]`, image-normalised, top-left origin.
    #[serde(rename = "box")]
    pub box_: [f64; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub yaw: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pitch: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub roll: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub capture_quality: Option<f64>,
    /// The outer lip contour, image-normalised `[x, y]` points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub outer_lips: Option<Vec<Vec<f64>>>,
}

/// One dominant colour, as the sidecar's `PaletteColor` writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PaletteColor {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub weight: f64,
}
