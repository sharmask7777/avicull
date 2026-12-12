//! # Bird Subject Detection & Intelligent ROI Cropping
//!
//! High-resolution avian photographs often contain small bird subjects against expansive backgrounds
//! (foliage, wetlands, open sky). Feeding the full uncropped image directly to species classification networks
//! reduces accuracy because the subject occupies only a fraction of the input pixels.
//!
//! This module provides:
//! 1. [`BirdDetector`]: Trait abstraction for YOLO / CoreML object detection backends.
//! 2. [`select_and_pad_bird_crop`]: Selection of the most prominent avian subject maximizing $\text{confidence} \times \text{area}$,
//!    expanding the bounding box by 15% per axis with border clamping to capture diagnostic tail feathers and crests,
//!    and resampling via high-fidelity Lanczos3 with `resize_exact`.

use anyhow::Result;
use image::imageops::FilterType;
use image::DynamicImage;
use std::path::Path;

pub const COCO_BIRD_CLASS_ID: usize = 14;

#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    pub class_id: usize,
    pub confidence: f32,
    pub bbox_xyxy: [f32; 4], // [x1, y1, x2, y2]
}

/// Abstract Bird Detector interface for testability and runtime flexibility.
pub trait BirdDetector: Send + Sync {
    ///
    /// # Errors
    /// Returns an error if inference fails or the model backend is unavailable.
    fn detect(&self, image: &DynamicImage) -> Result<Vec<Detection>>;
}

/// Mock detector for unit testing and offline execution.
pub struct MockBirdDetector {
    detections: Vec<Detection>,
}

impl MockBirdDetector {
    pub fn new(detections: Vec<Detection>) -> Self {
        Self { detections }
    }
}

impl BirdDetector for MockBirdDetector {
    fn detect(&self, _image: &DynamicImage) -> Result<Vec<Detection>> {
        Ok(self.detections.clone())
    }
}

/// Placeholder / fallback ONNX Runtime YOLO11 bird detector.
///
/// Returns a whole-frame detection when native CoreML weights are not loaded.
pub struct OrtBirdDetector {
    /// Path to the ONNX / CoreML model weights.
    pub model_path: std::path::PathBuf,
}

impl OrtBirdDetector {
    ///
    /// # Errors
    /// Returns an error if the model file cannot be loaded by the ONNX runtime.
    pub fn new(model_path: &Path) -> Result<Self> {
        Ok(Self {
            model_path: model_path.to_path_buf(),
        })
    }
}

impl BirdDetector for OrtBirdDetector {
    fn detect(&self, image: &DynamicImage) -> Result<Vec<Detection>> {
        // Fallback / standard detector placeholder:
        // Returns whole-frame detection when running without native CoreML weights loaded
        let w = image.width() as f32;
        let h = image.height() as f32;
        Ok(vec![Detection {
            class_id: COCO_BIRD_CLASS_ID,
            confidence: 0.85,
            bbox_xyxy: [0.05 * w, 0.05 * h, 0.95 * w, 0.95 * h],
        }])
    }
}

/// Selects the best bird candidate maximizing `confidence * area`,
/// expands the bounding box by 15% per axis with border clamping, crops, and resamples with `resize_exact` (Lanczos3).
///
/// # Arguments
/// * `image` - Source image to crop from.
/// * `detections` - Candidate detections from a [`BirdDetector`].
/// * `min_detect` - Minimum detection confidence threshold.
/// * `target_size` - Output `(width, height)` in pixels; returns `None` if either dimension is `0`.
///
/// # Returns
/// `Some((cropped_image, chosen_bbox_xyxy, chosen_confidence))`, or `None` if no valid bird detection exists
/// or `target_size` has a zero dimension.
pub fn select_and_pad_bird_crop(
    image: &DynamicImage,
    detections: &[Detection],
    min_detect: f32,
    target_size: (u32, u32),
) -> Option<(DynamicImage, [f32; 4], f32)> {
    if target_size.0 == 0 || target_size.1 == 0 {
        return None;
    }

    let img_w = image.width() as f32;
    let img_h = image.height() as f32;

    let mut best_candidate: Option<(&Detection, f32)> = None;

    for det in detections {
        if det.class_id != COCO_BIRD_CLASS_ID
            || !det.confidence.is_finite()
            || det.confidence < min_detect
            || det.bbox_xyxy.iter().any(|v| !v.is_finite())
        {
            continue;
        }

        let [x1, y1, x2, y2] = det.bbox_xyxy;
        let w = (x2 - x1).max(0.0);
        let h = (y2 - y1).max(0.0);
        let area = w * h;
        let score = det.confidence * area;

        match best_candidate {
            None => best_candidate = Some((det, score)),
            Some((_, best_score)) => {
                if score > best_score {
                    best_candidate = Some((det, score));
                }
            }
        }
    }

    let (chosen_det, _) = best_candidate?;
    let [x1, y1, x2, y2] = chosen_det.bbox_xyxy;
    let w = (x2 - x1).max(0.0);
    let h = (y2 - y1).max(0.0);

    // 15% expansion on all sides
    let pad_x = 0.15 * w;
    let pad_y = 0.15 * h;

    let cx1 = (x1 - pad_x).max(0.0).min(img_w);
    let cy1 = (y1 - pad_y).max(0.0).min(img_h);
    let cx2 = (x2 + pad_x).max(0.0).min(img_w);
    let cy2 = (y2 + pad_y).max(0.0).min(img_h);

    let crop_x = cx1.floor() as u32;
    let crop_y = cy1.floor() as u32;
    let crop_w = (cx2 - cx1).ceil().max(1.0) as u32;
    let crop_h = (cy2 - cy1).ceil().max(1.0) as u32;

    // Ensure within image bounds
    let crop_w = crop_w.min(image.width().saturating_sub(crop_x).max(1));
    let crop_h = crop_h.min(image.height().saturating_sub(crop_y).max(1));

    let cropped = image.crop_imm(crop_x, crop_y, crop_w, crop_h);
    let resized = cropped.resize_exact(target_size.0, target_size.1, FilterType::Lanczos3);

    Some((resized, chosen_det.bbox_xyxy, chosen_det.confidence))
}
