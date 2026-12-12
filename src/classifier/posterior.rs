//! Bayesian spatio-temporal posterior calibration and regional checklist priors.
//!
//! Combines raw visual probabilities $P_{\text{vis}}(s \mid I)$ with geographic occurrence
//! priors $P_{\text{geo}}(s \mid \ell, t)$ using temperature-weighted Bayesian fusion:
//!
//! $$P_{\text{unnorm}}(s \mid I, \ell, t) = P_{\text{vis}}(s \mid I) \cdot \left[\max(P_{\text{geo}}(s \mid \ell, t), \epsilon)\right]^\alpha$$
//!
//! $$P_{\text{post}}(s \mid I, \ell, t) = \frac{P_{\text{unnorm}}(s \mid I, \ell, t)}{\sum_{s'} P_{\text{unnorm}}(s' \mid I, \ell, t)}$$
//!
//! where $\alpha = \text{geo\_weight} \in [0.0, 2.0]$ and $\epsilon > 0$ prevents zeroing out
//! rare vagrants.

use crate::types::{AssetCategory, SpeciesPrediction};
use anyhow::Result;
use std::collections::{HashMap, HashSet};

/// Soft regional checklist prior multiplier for a taxon of a given category.
///
/// Biological categories ([`AssetCategory::Bird`], [`AssetCategory::Mammalia`],
/// [`AssetCategory::Insecta`], [`AssetCategory::Reptilia`], [`AssetCategory::Amphibia`])
/// are all subject to checklist membership; photographic genres
/// (Scenery, Architecture, Portrait, Abstract, [`AssetCategory::NoSubjectDetected`]) are ignored.
///
/// # Arguments
/// * `region_code` - Optional ISO 3166-2 region code (e.g. `"IN-RJ"`).
/// * `taxon_id` - Canonical taxon identifier.
/// * `category` - Taxonomic or genre category of the prediction.
/// * `checklists` - Mapping from region codes to documented taxon ID sets.
///
/// # Returns
/// `1.0` for genre categories, missing/unrecognized regions, or documented taxa; `0.05` for
/// biological taxa absent from a recognized regional checklist.
#[must_use]
pub fn get_regional_prior_multiplier(
    region_code: Option<&str>,
    taxon_id: &str,
    category: &AssetCategory,
    checklists: &HashMap<String, HashSet<String>>,
) -> f32 {
    if !category.is_biological() {
        return 1.0;
    }
    let Some(region) = region_code.filter(|r| !r.is_empty()) else {
        return 1.0;
    };
    let Some(list) = checklists.get(region) else {
        return 1.0;
    };
    if list.contains(taxon_id) {
        1.0
    } else {
        0.05
    }
}

/// Computes normalized Bayesian posterior probabilities from visual probabilities and
/// geographic prior weights.
///
/// $$P_{\text{unnorm}}(s) = P_{\text{vis}}(s) \cdot \left[\max(P_{\text{geo}}(s), \epsilon)\right]^\alpha, \qquad P_{\text{post}}(s) = \frac{P_{\text{unnorm}}(s)}{\sum_{s'} P_{\text{unnorm}}(s')}$$
///
/// Non-finite (`NaN`/`Inf`) inputs are sanitized to `0.0` so `NaN` never propagates into
/// downstream routing decisions.
///
/// # Arguments
/// * `visual_probs` - Raw visual classifier probabilities $P_{\text{vis}}(s \mid I)$.
/// * `geo_weights` - Geographic prior weights $P_{\text{geo}}(s \mid \ell, t)$.
/// * `geo_weight` - Prior exponent $\alpha \in [0.0, 2.0]$ (`0.0` disables geographic priors).
/// * `epsilon` - Non-zero floor $\epsilon$ for geographic weights.
///
/// # Returns
/// Normalized posterior probability vector summing to `1.0` (or all `0.0` if total mass is `0.0`).
///
/// # Errors
/// Returns an error if `visual_probs.len() != geo_weights.len()`.
pub fn compute_posterior(
    visual_probs: &[f32],
    geo_weights: &[f32],
    geo_weight: f32,
    epsilon: f32,
) -> Result<Vec<f32>> {
    anyhow::ensure!(
        visual_probs.len() == geo_weights.len(),
        "visual_probs length ({}) must match geo_weights length ({})",
        visual_probs.len(),
        geo_weights.len()
    );

    if visual_probs.is_empty() {
        return Ok(Vec::new());
    }

    let alpha = if geo_weight.is_finite() {
        geo_weight.clamp(0.0, 2.0)
    } else {
        0.0
    };
    let eps = if epsilon.is_finite() {
        epsilon.max(0.0)
    } else {
        0.0
    };

    let mut unnorm = Vec::with_capacity(visual_probs.len());
    let mut sum = 0.0f32;

    for (&v, &g) in visual_probs.iter().zip(geo_weights.iter()) {
        let vis = if v.is_finite() { v.max(0.0) } else { 0.0 };
        let prior = if alpha == 0.0 {
            1.0
        } else {
            let geo = if g.is_finite() { g.max(0.0) } else { 0.0 };
            geo.max(eps).powf(alpha)
        };
        let p = vis * prior;
        let p = if p.is_finite() { p } else { 0.0 };
        unnorm.push(p);
        sum += p;
    }

    if sum > 0.0 && sum.is_finite() {
        for p in &mut unnorm {
            *p /= sum;
        }
    } else {
        let uniform = 1.0 / unnorm.len() as f32;
        unnorm.fill(uniform);
    }

    Ok(unnorm)
}

/// Applies regional checklist priors to `preds`, recomputes `combined_score`, and sorts
/// descending by `combined_score`.
///
/// Shared by both [`super::models::MockSpeciesClassifier`] and
/// [`super::models::OrtSpeciesClassifier`].
///
/// # Arguments
/// * `preds` - Mutable slice of species predictions to re-score and sort.
/// * `region_code` - Optional ISO 3166-2 region code.
/// * `geo_weight` - Geographic prior exponent $\alpha \in [0.0, 2.0]$.
/// * `checklists` - Regional checklist map.
pub fn apply_regional_priors_and_sort(
    preds: &mut [SpeciesPrediction],
    region_code: Option<&str>,
    geo_weight: f32,
    checklists: &HashMap<String, HashSet<String>>,
) {
    if preds.is_empty() {
        return;
    }
    let alpha = if geo_weight.is_finite() {
        geo_weight.clamp(0.0, 2.0)
    } else {
        0.0
    };
    for pred in preds.iter_mut() {
        let category = AssetCategory::from_slug(&pred.folder_slug);
        let mult =
            get_regional_prior_multiplier(region_code, &pred.taxon_id, &category, checklists);
        pred.geo_prior = mult;
        pred.combined_score = if alpha == 0.0 {
            pred.visual_prob
        } else {
            pred.visual_prob * mult
        };
    }
    preds.sort_by(|a, b| {
        b.combined_score
            .partial_cmp(&a.combined_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}
