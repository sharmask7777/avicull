//! # Burst Consensus Clustering & Temporal Confidence Pooling
//!
//! Avian wildlife photography is characterized by high-speed continuous shooting (bursts of 10–30 frames/sec).
//! Within a burst, individual frames suffer from motion blur, wing occlusions, or extreme angles where
//! a neural classifier's single-frame confidence may dip, even though adjacent frames provide crystal-clear views
//! of the exact same bird.
//!
//! This module clusters consecutive captures into cohesive temporal bursts and applies confidence-weighted
//! Bayesian consensus pooling across all frames in the burst.
//!
//! ## Mathematical Algorithm
//!
//! 1. **Temporal & Semantic Burst Partitioning**:
//!    Captures are grouped within each trip folder by timestamp $\Delta t$. Two consecutive frames $I_m$ and $I_{m+1}$
//!    belong to the same burst if and only if:
//!    $$\Delta t = |t_{m+1} - t_m| \le \text{burst\_window\_ms} \quad \text{AND} \quad \text{sim}(e_m, e_{m+1}) \ge \text{min\_similarity}$$
//!    where $\text{sim}(e_m, e_{m+1}) = \frac{e_m \cdot e_{m+1}}{\|e_m\| \|e_{m+1}\|}$ is the cosine similarity
//!    between normalized deep image embeddings.
//!
//! 2. **Confidence-Weighted Posterior Consensus**:
//!    Rather than taking an unweighted average (which could allow blurry frames to corrupt clear ones),
//!    each frame's species posterior distribution $P(s | I_m)$ is weighted by its bird detector confidence $w_m$:
//!    $$w_m = \max(0.01, \text{detection\_confidence}(I_m))$$
//!    $$\bar{P}(s) = \frac{\sum_{m=1}^M w_m \cdot P(s | I_m)}{\sum_{m=1}^M w_m}$$
//!
//! 3. **Consensus Winner Assignment**:
//!    The consensus winning species is $s^* = \arg\max_s \bar{P}(s)$ with score $C^* = \bar{P}(s^*)$.
//!    Depending on [`ConfidenceMode`], either the consensus score $C^*$ or the per-frame posterior $P(s^* | I_m)$
//!    is recorded on each bundle decision.

use crate::types::{
    AssetCategory, BundleDecision, Classification, ConfidenceMode, RoutingTier, SpeciesPrediction,
};
use std::collections::HashMap;

/// An intermediate representation of an image bundle with neural embeddings and posteriors ready for burst smoothing.
#[derive(Debug, Clone)]
pub struct ClassifiedBundleItem {
    /// Unique BLAKE3 hash identifying the bundle.
    pub bundle_id: String,
    /// Name of the trip folder or parent directory to prevent cross-trip burst clustering.
    pub trip_folder: String,
    /// UTC capture epoch in milliseconds from EXIF `DateTimeOriginal`.
    pub capture_timestamp_ms: Option<i64>,
    /// Avian detection confidence from YOLO detector in `[0.0, 1.0]`.
    pub detection_confidence: f32,
    /// Normalized bounding box `[ymin, xmin, ymax, xmax]`.
    pub bbox_norm: Option<[f32; 4]>,
    /// High-dimensional visual feature embedding vector (e.g. 512-dim or 768-dim).
    pub embedding: Vec<f32>,
    /// Top species predictions sorted descending.
    pub top_predictions: Vec<SpeciesPrediction>,
    /// Full posterior probability vector as pairs of `(taxon_id, posterior_probability)`.
    pub posteriors: Vec<(String, f32)>,
}

impl ClassifiedBundleItem {
    /// Resolves the taxonomic or photographic category of this classified item.
    #[must_use]
    pub fn category(&self) -> AssetCategory {
        self.top_predictions.first().map_or(
            AssetCategory::NoSubjectDetected,
            SpeciesPrediction::category,
        )
    }
}

/// Computes the cosine similarity between two feature vectors in $[-1.0, 1.0]$.
///
/// $$\text{sim}(a, b) = \frac{\sum_i a_i b_i}{\sqrt{\sum_i a_i^2} \sqrt{\sum_i b_i^2}}$$
///
/// Returns `0.0` if vector dimensions differ, any element is non-finite (`NaN`/`Inf`),
/// or vector magnitudes are near zero ($\le 10^{-12}$).
///
/// # Arguments
/// * `a` - First feature vector.
/// * `b` - Second feature vector.
///
/// # Returns
/// Cosine similarity clamped to `[-1.0, 1.0]`, or `0.0` on invalid/degenerate input.
#[inline]
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut norm_a = 0.0f32;
    let mut norm_b = 0.0f32;

    for (&x, &y) in a.iter().zip(b.iter()) {
        if !x.is_finite() || !y.is_finite() {
            return 0.0;
        }
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
    }

    let denom = norm_a.sqrt() * norm_b.sqrt();
    if !denom.is_finite() || !dot.is_finite() || denom <= 1e-12 {
        0.0
    } else {
        (dot / denom).clamp(-1.0, 1.0)
    }
}

/// Clusters a slice of items from a single trip folder into temporal bursts based on timestamp deltas and embedding similarity.
fn cluster_items_into_bursts<'a>(
    trip_items: &[&'a ClassifiedBundleItem],
    burst_window_ms: i64,
    min_similarity: f32,
) -> Vec<Vec<&'a ClassifiedBundleItem>> {
    let mut bursts: Vec<Vec<&'a ClassifiedBundleItem>> = Vec::new();
    let mut current_burst: Vec<&'a ClassifiedBundleItem> = Vec::new();

    for &item in trip_items {
        if let Some(&prev) = current_burst.last() {
            let dt = match (item.capture_timestamp_ms, prev.capture_timestamp_ms) {
                (Some(t1), Some(t0)) => (t1 - t0).abs(),
                _ => i64::MAX,
            };

            let sim = cosine_similarity(&item.embedding, &prev.embedding);
            let same_category = item.category() == prev.category();

            if dt <= burst_window_ms && sim >= min_similarity && same_category {
                current_burst.push(item);
            } else {
                bursts.push(current_burst);
                current_burst = vec![item];
            }
        } else {
            current_burst.push(item);
        }
    }

    if !current_burst.is_empty() {
        bursts.push(current_burst);
    }
    bursts
}

fn determine_assigned_slug(
    burst: &[&ClassifiedBundleItem],
    species_slugs: &HashMap<String, String>,
    best_species: &str,
) -> String {
    species_slugs.get(best_species).cloned().unwrap_or_else(|| {
        burst[0].top_predictions.first().map_or_else(
            || match burst[0].category() {
                AssetCategory::Mammalia => "Unknown_Mammalia".to_string(),
                AssetCategory::Insecta => "Unknown_Insecta".to_string(),
                AssetCategory::Reptilia => "Unknown_Reptilia".to_string(),
                AssetCategory::Amphibia => "Unknown_Amphibia".to_string(),
                AssetCategory::Scenery => "Scenery".to_string(),
                AssetCategory::Architecture => "Unknown_Architecture".to_string(),
                AssetCategory::Portrait => "Portrait".to_string(),
                AssetCategory::Abstract => "Abstract".to_string(),
                AssetCategory::Other(ref g) => format!("Unknown_{g}"),
                AssetCategory::Bird => "Unknown_Bird".to_string(),
                AssetCategory::NoSubjectDetected => {
                    RoutingTier::SENTINEL_NO_SUBJECT_DETECTED.to_string()
                }
            },
            |p| p.folder_slug.clone(),
        )
    })
}

/// Computes the [`RoutingTier`] for an avian subject given its classification confidence,
/// detection confidence, and configured thresholds.
///
/// # Arguments
/// * `final_conf` - Final classification confidence in `[0.0, 1.0]`.
/// * `det_conf` - Effective bird detection confidence in `[0.0, 1.0]`.
/// * `min_conf` - Minimum classification confidence for [`RoutingTier::ConfirmedSpecies`].
/// * `min_detect` - Minimum detection confidence below which [`RoutingTier::NoBirdDetected`] is returned.
///
/// # Returns
/// The resolved [`RoutingTier`].
#[must_use]
pub fn compute_burst_routing_tier(
    final_conf: f32,
    det_conf: f32,
    min_conf: f32,
    min_detect: f32,
) -> RoutingTier {
    if det_conf < min_detect {
        RoutingTier::NoBirdDetected
    } else if det_conf < (min_detect + 0.15).min(0.95) {
        RoutingTier::NeedsReview
    } else if final_conf >= min_conf {
        RoutingTier::ConfirmedSpecies
    } else {
        RoutingTier::NeedsReview
    }
}

fn compute_burst_routing_tier_for_item(
    item: &ClassifiedBundleItem,
    assigned_slug: &str,
    effective_det: f32,
    final_conf: f32,
    min_confidence: f32,
    min_detect: f32,
) -> RoutingTier {
    let is_bird = item.category() == AssetCategory::Bird;
    let is_no_subject = item.category() == AssetCategory::NoSubjectDetected
        || assigned_slug == RoutingTier::SENTINEL_NO_SUBJECT_DETECTED
        || assigned_slug == RoutingTier::SENTINEL_NO_BIRD_DETECTED;

    if is_no_subject {
        RoutingTier::NoBirdDetected
    } else if is_bird {
        compute_burst_routing_tier(final_conf, effective_det, min_confidence, min_detect)
    } else if effective_det < 0.25 && final_conf < min_confidence {
        RoutingTier::NoBirdDetected
    } else if final_conf >= min_confidence {
        RoutingTier::ConfirmedSpecies
    } else {
        RoutingTier::NeedsReview
    }
}

fn process_single_burst(
    burst: &[&ClassifiedBundleItem],
    burst_id: &str,
    confidence_mode: ConfidenceMode,
    min_confidence: f32,
) -> Vec<BundleDecision> {
    let mut weighted_sums: HashMap<String, f32> = HashMap::new();
    let mut species_slugs: HashMap<String, String> = HashMap::new();
    let mut weight_total = 0.0f32;

    for item in burst {
        let w = item.detection_confidence.max(0.01);
        weight_total += w;

        for (taxon_id, prob) in &item.posteriors {
            *weighted_sums.entry(taxon_id.clone()).or_insert(0.0) += w * prob;
        }
        for pred in &item.top_predictions {
            species_slugs
                .entry(pred.taxon_id.clone())
                .or_insert_with(|| pred.folder_slug.clone());
        }
    }

    let mut best_species = String::new();
    let mut best_consensus_score = -1.0f32;

    if weight_total > 0.0 {
        for (taxon_id, sum_val) in &weighted_sums {
            let score = sum_val / weight_total;
            if score > best_consensus_score {
                best_consensus_score = score;
                best_species.clone_from(taxon_id);
            }
        }
    }

    let assigned_slug = determine_assigned_slug(burst, &species_slugs, &best_species);
    let burst_max_det = burst
        .iter()
        .map(|b| b.detection_confidence)
        .fold(0.0f32, f32::max);

    let mut burst_decisions = Vec::with_capacity(burst.len());

    for item in burst {
        let frame_conf = item
            .top_predictions
            .first()
            .map_or(0.0, |p| p.combined_score);

        let per_frame_for_winner = item
            .posteriors
            .iter()
            .find(|(id, _)| id == &best_species)
            .map_or(0.0, |(_, p)| *p);

        let (item_slug, final_conf) = match confidence_mode {
            ConfidenceMode::BurstConsensus => {
                (assigned_slug.clone(), best_consensus_score.max(0.0))
            }
            ConfidenceMode::PerFrame => (assigned_slug.clone(), per_frame_for_winner.max(0.0)),
        };

        let effective_det = match confidence_mode {
            ConfidenceMode::BurstConsensus => burst_max_det,
            ConfidenceMode::PerFrame => item.detection_confidence,
        };

        let routing_tier = compute_burst_routing_tier_for_item(
            item,
            &item_slug,
            effective_det,
            final_conf,
            min_confidence,
            0.35,
        );

        burst_decisions.push(BundleDecision {
            bundle_id: item.bundle_id.clone(),
            burst_id: Some(burst_id.to_string()),
            detection_confidence: item.detection_confidence,
            bbox_xyxy_norm: item.bbox_norm,
            top_predictions: item.top_predictions.clone(),
            frame_confidence: frame_conf,
            final_confidence: final_conf,
            classification: Classification::from_slug(&item_slug),
            routing_tier,
            is_user_override: false,
            review_state: crate::types::ReviewState::None,
        });
    }

    burst_decisions
}

/// Clusters classified bundles into temporal bursts and calculates confidence-weighted consensus pooling.
///
/// # Arguments
/// * `items` - Slices of classified bundles with timestamps and embedding vectors.
/// * `burst_window_ms` - Maximum time delta between frames in milliseconds (typically 3,000 ms for 3-second bursts).
/// * `min_similarity` - Minimum cosine similarity required to merge adjacent frames into the same burst (e.g. 0.80).
/// * `confidence_mode` - Whether to assign the pooled burst consensus score or individual per-frame score to each bundle.
/// * `min_confidence` - Threshold for routing to [`RoutingTier::ConfirmedSpecies`] vs [`RoutingTier::NeedsReview`].
///
/// # Invariants
/// * Bundles in different `trip_folder` partitions are never clustered together.
/// * The output vector preserves the exact original item ordering of `items`.
pub fn smooth_burst_consensus(
    items: &[ClassifiedBundleItem],
    burst_window_ms: i64,
    min_similarity: f32,
    confidence_mode: ConfidenceMode,
    min_confidence: f32,
) -> Vec<BundleDecision> {
    if items.is_empty() {
        return Vec::new();
    }

    // Partition by trip folder (using BTreeMap for deterministic trip ordering)
    let mut trip_map: std::collections::BTreeMap<String, Vec<&ClassifiedBundleItem>> =
        std::collections::BTreeMap::new();
    for item in items {
        trip_map
            .entry(item.trip_folder.clone())
            .or_default()
            .push(item);
    }

    let mut decisions: Vec<BundleDecision> = Vec::with_capacity(items.len());
    let mut burst_counter = 0usize;

    for (_trip, mut trip_items) in trip_map {
        // Sort items by capture_timestamp_ms
        trip_items.sort_by_key(|it| it.capture_timestamp_ms.unwrap_or(0));

        let bursts = cluster_items_into_bursts(&trip_items, burst_window_ms, min_similarity);

        for burst in bursts {
            burst_counter += 1;
            let burst_id = format!("burst-{burst_counter:04}");
            let burst_decisions =
                process_single_burst(&burst, &burst_id, confidence_mode, min_confidence);
            decisions.extend(burst_decisions);
        }
    }

    // Preserve original bundle order from input items (including duplicate bundle_ids)
    let mut decision_map: HashMap<String, std::collections::VecDeque<BundleDecision>> =
        HashMap::new();
    for d in decisions {
        decision_map
            .entry(d.bundle_id.clone())
            .or_default()
            .push_back(d);
    }

    items
        .iter()
        .filter_map(|it| {
            decision_map
                .get_mut(&it.bundle_id)
                .and_then(std::collections::VecDeque::pop_front)
        })
        .collect()
}

/// Clusters classified multi-taxa bundles into temporal bursts and calculates confidence-weighted consensus pooling.
///
/// Convenience entry point defaulting to standard 3,000 ms burst windows and 0.80 cosine similarity threshold.
///
/// # Arguments
/// * `items` - Slices of classified bundles with timestamps, embeddings, and category predictions.
/// * `confidence_mode` - Whether to assign pooled burst consensus score or individual per-frame score.
/// * `min_confidence` - Threshold for routing to [`RoutingTier::ConfirmedSpecies`] vs [`RoutingTier::NeedsReview`].
///
/// # Returns
/// A vector of [`BundleDecision`] preserving the exact original ordering of `items`.
#[must_use]
pub fn burst_consensus_multi_taxa(
    items: &[ClassifiedBundleItem],
    confidence_mode: ConfidenceMode,
    min_confidence: f32,
) -> Vec<BundleDecision> {
    smooth_burst_consensus(items, 3000, 0.80, confidence_mode, min_confidence)
}
