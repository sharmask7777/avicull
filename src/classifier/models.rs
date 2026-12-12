//! Species classifier trait and backend implementations (`MockSpeciesClassifier`, `OrtSpeciesClassifier`).

use super::assets::EMBEDDED_REGIONAL_CHECKLISTS;
use super::posterior::{apply_regional_priors_and_sort, compute_posterior};
use crate::types::{GpsCoordinate, SpeciesPrediction};
use anyhow::Result;
use image::DynamicImage;
use std::path::Path;

/// Abstract Taxon Classifier interface for testability and runtime flexibility.
///
/// Produces both a 512-D L2-normalized BioCLIP feature embedding and calibrated top-k
/// species/taxon predictions.
pub trait TaxonClassifier: Send + Sync {
    /// Classifies an image crop with optional GPS/temporal context.
    ///
    /// # Arguments
    /// * `crop` - Cropped subject image.
    /// * `gps` - Optional GPS coordinate for spatio-temporal prior lookup.
    /// * `geo_weight` - Geographic prior exponent $\alpha \in [0.0, 2.0]$.
    ///
    /// # Returns
    /// `(embedding_512d, top_predictions)`.
    ///
    /// # Errors
    /// Returns an error if inference or posterior calibration fails.
    fn classify(
        &self,
        crop: &DynamicImage,
        gps: Option<GpsCoordinate>,
        geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)>;

    /// Classifies an image crop with an explicit ISO 3166-2 `region_code` checklist prior.
    ///
    /// # Arguments
    /// * `crop` - Cropped subject image.
    /// * `gps` - Optional GPS coordinate.
    /// * `region_code` - Optional ISO 3166-2 region code (e.g. `"IN-RJ"`).
    /// * `geo_weight` - Geographic prior exponent $\alpha \in [0.0, 2.0]$.
    ///
    /// # Returns
    /// `(embedding_512d, top_predictions)`.
    ///
    /// # Errors
    /// Returns an error if inference or posterior calibration fails.
    fn classify_with_region(
        &self,
        crop: &DynamicImage,
        gps: Option<GpsCoordinate>,
        region_code: Option<&str>,
        geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)> {
        let (emb, mut preds) = self.classify(crop, gps, geo_weight)?;
        if let Some(region) = region_code {
            apply_regional_priors_and_sort(
                &mut preds,
                Some(region),
                geo_weight,
                &EMBEDDED_REGIONAL_CHECKLISTS,
            );
        }
        Ok((emb, preds))
    }
}

/// Mock classifier for unit testing and offline execution.
pub struct MockSpeciesClassifier {
    predictions: Vec<SpeciesPrediction>,
    embedding: Vec<f32>,
}

impl MockSpeciesClassifier {
    /// Creates a mock classifier returning `predictions` with a zeroed 512-D embedding.
    #[must_use]
    pub fn new(predictions: Vec<SpeciesPrediction>) -> Self {
        Self {
            predictions,
            embedding: vec![0.0; 512],
        }
    }

    /// Creates a mock classifier returning `predictions` and `embedding`.
    #[must_use]
    pub fn with_embedding(predictions: Vec<SpeciesPrediction>, embedding: Vec<f32>) -> Self {
        Self {
            predictions,
            embedding,
        }
    }
}

impl TaxonClassifier for MockSpeciesClassifier {
    fn classify(
        &self,
        _crop: &DynamicImage,
        _gps: Option<GpsCoordinate>,
        _geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)> {
        Ok((self.embedding.clone(), self.predictions.clone()))
    }

    fn classify_with_region(
        &self,
        crop: &DynamicImage,
        gps: Option<GpsCoordinate>,
        region_code: Option<&str>,
        geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)> {
        let (emb, mut preds) = self.classify(crop, gps, geo_weight)?;
        apply_regional_priors_and_sort(
            &mut preds,
            region_code,
            geo_weight,
            &EMBEDDED_REGIONAL_CHECKLISTS,
        );
        Ok((emb, preds))
    }
}

/// Placeholder / fallback ONNX Runtime BioCLIP species classifier.
///
/// Returns deterministic fallback predictions when native CoreML/ONNX weights are not loaded;
/// production inference runs via the Python/CoreML worker (`scripts/infer.py`).
pub struct OrtSpeciesClassifier {
    /// Path to the ONNX / CoreML model weights.
    pub model_path: std::path::PathBuf,
    /// Path to the taxonomy metadata JSON.
    pub taxonomy_path: std::path::PathBuf,
}

impl OrtSpeciesClassifier {
    /// Creates a new [`OrtSpeciesClassifier`] pointing at `model_dir`.
    ///
    /// # Errors
    /// Currently infallible; returns `Result` for API parity with native weight loaders.
    pub fn new(model_dir: &Path) -> Result<Self> {
        Ok(Self {
            model_path: model_dir.to_path_buf(),
            taxonomy_path: model_dir.join("taxonomy.json"),
        })
    }
}

impl TaxonClassifier for OrtSpeciesClassifier {
    fn classify(
        &self,
        _crop: &DynamicImage,
        gps: Option<GpsCoordinate>,
        geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)> {
        let vis_probs = [0.88, 0.08];
        let geo_priors = if gps.is_some() {
            [0.92, 0.50]
        } else {
            [0.50, 0.50]
        };

        let posteriors = compute_posterior(&vis_probs, &geo_priors, geo_weight, 0.01)?;

        let mut preds = vec![
            SpeciesPrediction {
                taxon_id: "paisto1".to_string(),
                common_name: "Painted Stork".to_string(),
                folder_slug: "Painted_Stork".to_string(),
                scientific_name: "Mycteria leucocephala".to_string(),
                visual_prob: vis_probs[0],
                geo_prior: geo_priors[0],
                combined_score: posteriors[0],
            },
            SpeciesPrediction {
                taxon_id: "sttswa1".to_string(),
                common_name: "Streak-throated Swallow".to_string(),
                folder_slug: "Streak-throated_Swallow".to_string(),
                scientific_name: "Petrochelidon fluvicola".to_string(),
                visual_prob: vis_probs[1],
                geo_prior: geo_priors[1],
                combined_score: posteriors[1],
            },
        ];
        preds.sort_by(|a, b| {
            b.combined_score
                .partial_cmp(&a.combined_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok((vec![0.0; 512], preds))
    }

    fn classify_with_region(
        &self,
        crop: &DynamicImage,
        gps: Option<GpsCoordinate>,
        region_code: Option<&str>,
        geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)> {
        let (emb, mut preds) = self.classify(crop, gps, geo_weight)?;
        apply_regional_priors_and_sort(
            &mut preds,
            region_code,
            geo_weight,
            &EMBEDDED_REGIONAL_CHECKLISTS,
        );
        Ok((emb, preds))
    }
}
