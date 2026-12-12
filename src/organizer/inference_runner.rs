//! # Inference Runner & Bundle Item Construction
//!
//! Shared helpers for constructing [`ClassifiedBundleItem`]s from
//! [`BundleDecision`]s or inference predictions, and resolving RAW preview
//! paths for inference.

use crate::burst::ClassifiedBundleItem;
use crate::types::{AssetBundle, BundleDecision, SpeciesPrediction};
use std::path::{Path, PathBuf};

/// Resolves the image path to pass to ML inference for `bundle`.
///
/// Prefers an existing JPEG/PNG companion or extracted RAW preview over a raw
/// sensor file when available, falling back to `bundle.primary_image`.
///
/// # Arguments
/// * `bundle` - The [`AssetBundle`] to resolve a preview for.
/// * `preview_dir` - Directory where extracted RAW previews are stored.
///
/// # Returns
/// [`PathBuf`] to the best available image for inference.
#[must_use]
pub fn resolve_preview_path(bundle: &AssetBundle, preview_dir: &Path) -> PathBuf {
    let extracted = preview_dir.join(format!("{}.jpg", bundle.bundle_id));
    if extracted.exists() {
        return extracted;
    }
    for comp in &bundle.companion_images {
        if let Some(ext) = comp.extension().and_then(|e| e.to_str()) {
            let lower = ext.to_ascii_lowercase();
            if lower == "jpg" || lower == "jpeg" || lower == "png" {
                return comp.clone();
            }
        }
    }
    bundle.primary_image.clone()
}

/// Constructs a [`ClassifiedBundleItem`] from an existing [`BundleDecision`].
///
/// # Arguments
/// * `bundle` - The [`AssetBundle`] being classified.
/// * `decision` - Existing [`BundleDecision`] for the bundle.
///
/// # Returns
/// A [`ClassifiedBundleItem`] ready for burst consensus smoothing.
#[must_use]
pub fn build_classified_bundle_item(
    bundle: &AssetBundle,
    decision: &BundleDecision,
) -> ClassifiedBundleItem {
    ClassifiedBundleItem {
        bundle_id: bundle.bundle_id.clone(),
        trip_folder: bundle.trip_folder_name.clone(),
        capture_timestamp_ms: bundle.capture_timestamp_ms,
        detection_confidence: decision.detection_confidence,
        bbox_norm: decision.bbox_xyxy_norm,
        embedding: Vec::new(),
        top_predictions: decision.top_predictions.clone(),
        posteriors: Vec::new(),
    }
}

/// Constructs a [`ClassifiedBundleItem`] from raw inference outputs.
///
/// # Arguments
/// * `bundle` - The [`AssetBundle`] being classified.
/// * `detection_confidence` - Detector confidence in `[0.0, 1.0]`.
/// * `bbox_norm` - Optional normalized bounding box `[x1, y1, x2, y2]`.
/// * `top_predictions` - Top-K [`SpeciesPrediction`]s.
///
/// # Returns
/// A [`ClassifiedBundleItem`] ready for burst consensus smoothing.
#[must_use]
pub fn build_inferred_bundle_item(
    bundle: &AssetBundle,
    detection_confidence: f32,
    bbox_norm: Option<[f32; 4]>,
    top_predictions: Vec<SpeciesPrediction>,
) -> ClassifiedBundleItem {
    ClassifiedBundleItem {
        bundle_id: bundle.bundle_id.clone(),
        trip_folder: bundle.trip_folder_name.clone(),
        capture_timestamp_ms: bundle.capture_timestamp_ms,
        detection_confidence,
        bbox_norm,
        embedding: Vec::new(),
        top_predictions,
        posteriors: Vec::new(),
    }
}
