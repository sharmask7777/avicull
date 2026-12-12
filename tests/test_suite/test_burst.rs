//! # Integration Test: Test Burst
//!
//! Burst clustering and confidence-weighted consensus.

use avicull::burst::*;
use avicull::types::*;

#[test]
fn test_burst_consensus_smoothing_5_frames() {
    // 5 frames taken 200 ms apart:
    // Frames 0, 1, 2, 4 predict White-throated Kingfisher at 0.92
    // Frame 3 (motion blurred) predicts Collared Kingfisher at 0.51
    // Cosine similarity between all 5 frames is high (0.88+)

    let kingfisher_pred = SpeciesPrediction {
        taxon_id: "whbkin1".to_string(),
        common_name: "White-throated Kingfisher".to_string(),
        folder_slug: "White-throated_Kingfisher".to_string(),
        scientific_name: "Halcyon smyrnensis".to_string(),
        visual_prob: 0.92,
        geo_prior: 1.0,
        combined_score: 0.92,
    };

    let blurred_pred = SpeciesPrediction {
        taxon_id: "colkin1".to_string(),
        common_name: "Collared Kingfisher".to_string(),
        folder_slug: "Collared_Kingfisher".to_string(),
        scientific_name: "Todiramphus chloris".to_string(),
        visual_prob: 0.51,
        geo_prior: 1.0,
        combined_score: 0.51,
    };

    let mut items = Vec::new();
    let embedding = vec![1.0; 512]; // unit embedding for cosine similarity = 1.0

    for i in 0..5 {
        let ts = 1000 + i * 200;
        let pred = if i == 3 {
            blurred_pred.clone()
        } else {
            kingfisher_pred.clone()
        };
        items.push(ClassifiedBundleItem {
            bundle_id: format!("b{}", i),
            trip_folder: "Trip1".to_string(),
            capture_timestamp_ms: Some(ts),
            detection_confidence: if i == 3 { 0.40 } else { 0.95 },
            bbox_norm: Some([0.1, 0.1, 0.8, 0.8]),
            embedding: embedding.clone(),
            top_predictions: vec![pred],
            posteriors: if i == 3 {
                vec![("colkin1".to_string(), 0.51), ("whbkin1".to_string(), 0.45)]
            } else {
                vec![("whbkin1".to_string(), 0.92), ("colkin1".to_string(), 0.05)]
            },
        });
    }

    let decisions =
        smooth_burst_consensus(&items, 3000, 0.80, ConfidenceMode::BurstConsensus, 0.65);
    assert_eq!(decisions.len(), 5);

    // Assert ALL 5 frames receive assigned_species_slug == "White-throated_Kingfisher"
    // and RoutingTier::ConfirmedSpecies
    for (idx, d) in decisions.iter().enumerate() {
        assert_eq!(
            d.assigned_species_slug(),
            "White-throated_Kingfisher",
            "Frame {} must be smoothed to White-throated Kingfisher",
            idx
        );
        assert_eq!(
            d.routing_tier,
            RoutingTier::ConfirmedSpecies,
            "Frame {} must be ConfirmedSpecies",
            idx
        );
        assert!(d.final_confidence >= 0.65);
    }
}

#[test]
fn test_burst_split_when_camera_pans_to_different_bird() {
    let mut items = Vec::new();

    // Frame 0: Bird A with embedding [1, 0, 0, ...]
    let mut emb_a = vec![0.0f32; 512];
    emb_a[0] = 1.0;
    items.push(ClassifiedBundleItem {
        bundle_id: "b0".to_string(),
        trip_folder: "Trip1".to_string(),
        capture_timestamp_ms: Some(1000),
        detection_confidence: 0.9,
        bbox_norm: None,
        embedding: emb_a,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "paisto1".to_string(),
            common_name: "Painted Stork".to_string(),
            folder_slug: "Painted_Stork".to_string(),
            scientific_name: "Mycteria leucocephala".to_string(),
            visual_prob: 0.9,
            geo_prior: 1.0,
            combined_score: 0.9,
        }],
        posteriors: vec![("paisto1".to_string(), 0.9)],
    });

    // Frame 1: 500 ms later, but camera panned to Bird B with orthogonal embedding [0, 1, 0, ...]
    // Cosine similarity = 0.0 (< 0.80) -> MUST SPLIT BURST!
    let mut emb_b = vec![0.0f32; 512];
    emb_b[1] = 1.0;
    items.push(ClassifiedBundleItem {
        bundle_id: "b1".to_string(),
        trip_folder: "Trip1".to_string(),
        capture_timestamp_ms: Some(1500),
        detection_confidence: 0.9,
        bbox_norm: None,
        embedding: emb_b,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "sttswa1".to_string(),
            common_name: "Streak-throated Swallow".to_string(),
            folder_slug: "Streak-throated_Swallow".to_string(),
            scientific_name: "Petrochelidon fluvicola".to_string(),
            visual_prob: 0.9,
            geo_prior: 1.0,
            combined_score: 0.9,
        }],
        posteriors: vec![("sttswa1".to_string(), 0.9)],
    });

    let decisions =
        smooth_burst_consensus(&items, 3000, 0.80, ConfidenceMode::BurstConsensus, 0.65);
    assert_eq!(decisions.len(), 2);
    assert_ne!(
        decisions[0].burst_id, decisions[1].burst_id,
        "Low visual similarity must split burst"
    );
    assert_eq!(decisions[0].assigned_species_slug(), "Painted_Stork");
    assert_eq!(
        decisions[1].assigned_species_slug(),
        "Streak-throated_Swallow"
    );
}

#[test]
fn test_burst_consensus_fallback_when_winner_not_in_frame_posteriors() {
    let mut items = Vec::new();
    let embedding = vec![1.0; 512];

    // Frame 0: Strongly predicts Chukar (0.95)
    items.push(ClassifiedBundleItem {
        bundle_id: "b0".to_string(),
        trip_folder: "Trip".to_string(),
        capture_timestamp_ms: Some(1000),
        detection_confidence: 0.95,
        bbox_norm: None,
        embedding: embedding.clone(),
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "chukar1".to_string(),
            common_name: "Chukar".to_string(),
            folder_slug: "Chukar".to_string(),
            scientific_name: "Alectoris chukar".to_string(),
            visual_prob: 0.95,
            geo_prior: 1.0,
            combined_score: 0.95,
        }],
        posteriors: vec![("chukar1".to_string(), 0.95)],
    });

    // Frame 1: 100ms later in same burst, but top predictions were noisy and didn't include chukar1
    items.push(ClassifiedBundleItem {
        bundle_id: "b1".to_string(),
        trip_folder: "Trip".to_string(),
        capture_timestamp_ms: Some(1100),
        detection_confidence: 0.40,
        bbox_norm: None,
        embedding: embedding.clone(),
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "mallar3".to_string(),
            common_name: "Mallard".to_string(),
            folder_slug: "Mallard".to_string(),
            scientific_name: "Anas platyrhynchos".to_string(),
            visual_prob: 0.30,
            geo_prior: 1.0,
            combined_score: 0.30,
        }],
        posteriors: vec![("mallar3".to_string(), 0.30)], // chukar1 is completely absent
    });

    let decisions = smooth_burst_consensus(&items, 3000, 0.80, ConfidenceMode::PerFrame, 0.65);
    assert_eq!(decisions.len(), 2);
    // Frame 0 has chukar1 with 0.95
    assert_eq!(decisions[0].assigned_species_slug(), "Chukar");
    assert_eq!(decisions[0].final_confidence, 0.95);
    // Frame 1 was smoothed to Chukar, but under PerFrame mode fallback to 0.0 because chukar1 is not in its posteriors
    assert_eq!(decisions[1].assigned_species_slug(), "Chukar");
    assert_eq!(decisions[1].final_confidence, 0.0);
}

#[test]
fn test_burst_consensus_empty_and_missing_timestamps() {
    // Empty input must safely return empty vec without panicking
    let empty_decisions =
        smooth_burst_consensus(&[], 3000, 0.80, ConfidenceMode::BurstConsensus, 0.65);
    assert!(empty_decisions.is_empty());

    // Single item with None timestamp
    let single_item = ClassifiedBundleItem {
        bundle_id: "single".to_string(),
        trip_folder: "Trip".to_string(),
        capture_timestamp_ms: None,
        detection_confidence: 0.90,
        bbox_norm: None,
        embedding: vec![1.0; 512],
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "sp1".to_string(),
            common_name: "Species".to_string(),
            folder_slug: "Species".to_string(),
            scientific_name: "Species sp".to_string(),
            visual_prob: 0.90,
            geo_prior: 1.0,
            combined_score: 0.90,
        }],
        posteriors: vec![("sp1".to_string(), 0.90)],
    };

    let single_decision = smooth_burst_consensus(
        std::slice::from_ref(&single_item),
        3000,
        0.80,
        ConfidenceMode::BurstConsensus,
        0.65,
    );
    assert_eq!(single_decision.len(), 1);
    assert_eq!(single_decision[0].assigned_species_slug(), "Species");

    // Multiple items with None timestamps should safely form separate bursts
    let mut item2 = single_item.clone();
    item2.bundle_id = "single2".to_string();
    let items = vec![single_item, item2];
    let multiple_decisions =
        smooth_burst_consensus(&items, 3000, 0.80, ConfidenceMode::BurstConsensus, 0.65);
    assert_eq!(multiple_decisions.len(), 2);
    assert_ne!(
        multiple_decisions[0].burst_id, multiple_decisions[1].burst_id,
        "Items with None timestamps should belong to separate bursts"
    );
}

#[test]
fn test_burst_consensus_non_avian_categories_route_without_bird_detector_gate() {
    // Non-avian items (Mammalia, Insecta, Scenery) might have low avian YOLO detection confidence (e.g. 0.0)
    // but high visual/classification confidence. They should route to ConfirmedSpecies or NeedsReview,
    // not get forced into NoBirdDetected!
    let squirrel_item = ClassifiedBundleItem {
        bundle_id: "sq1".to_string(),
        trip_folder: "Western Ghats".to_string(),
        capture_timestamp_ms: Some(1_000_000),
        detection_confidence: 0.0, // Avian YOLO detector found no bird
        bbox_norm: None,
        embedding: vec![0.5; 512],
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "mammalia_malabar_giant_squirrel".to_string(),
            common_name: "Malabar Giant Squirrel".to_string(),
            folder_slug: "Mammalia_Malabar_Giant_Squirrel".to_string(),
            scientific_name: String::new(),
            visual_prob: 0.95,
            geo_prior: 1.0,
            combined_score: 0.95,
        }],
        posteriors: vec![("mammalia_malabar_giant_squirrel".to_string(), 0.95)],
    };

    let decisions = smooth_burst_consensus(
        std::slice::from_ref(&squirrel_item),
        3000,
        0.80,
        ConfidenceMode::BurstConsensus,
        0.65,
    );
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].assigned_species_slug(),
        "Mammalia_Malabar_Giant_Squirrel"
    );
    assert_eq!(
        decisions[0].routing_tier,
        RoutingTier::ConfirmedSpecies,
        "Mammalia with score 0.95 should route to ConfirmedSpecies despite detection_confidence == 0.0"
    );
}

#[test]
fn test_cosine_similarity_nan_returns_zero() {
    let sim = avicull::burst::cosine_similarity(&[f32::NAN, 1.0], &[1.0, 1.0]);
    assert_eq!(sim, 0.0, "NaN in embedding must return 0.0 similarity");
}

#[test]
fn test_burst_routing_tier_parameterized_min_detect() {
    // Low det_conf (0.40) with high min_detect (0.50) -> NoBirdDetected
    let tier_low = avicull::burst::compute_burst_routing_tier(0.90, 0.40, 0.80, 0.50);
    assert_eq!(tier_low, RoutingTier::NoBirdDetected);

    // Same det_conf (0.40) with lower min_detect (0.25) -> ConfirmedSpecies
    let tier_ok = avicull::burst::compute_burst_routing_tier(0.90, 0.40, 0.80, 0.25);
    assert_eq!(tier_ok, RoutingTier::ConfirmedSpecies);
}

#[test]
fn test_smooth_burst_consensus_preserves_duplicate_bundle_ids() {
    let item1 = ClassifiedBundleItem {
        bundle_id: "dup_id".to_string(),
        trip_folder: "Trip".to_string(),
        capture_timestamp_ms: Some(1_000_000),
        detection_confidence: 0.9,
        bbox_norm: None,
        embedding: vec![1.0; 4],
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "sp1".to_string(),
            common_name: "Sparrow".to_string(),
            folder_slug: "Sparrow".to_string(),
            scientific_name: "Passer".to_string(),
            visual_prob: 0.9,
            geo_prior: 1.0,
            combined_score: 0.9,
        }],
        posteriors: vec![("sp1".to_string(), 0.9)],
    };
    let item2 = item1.clone();
    let decisions = smooth_burst_consensus(
        &[item1, item2],
        3000,
        0.80,
        ConfidenceMode::BurstConsensus,
        0.35,
    );
    assert_eq!(
        decisions.len(),
        2,
        "duplicate bundle_id entries must not be silently dropped"
    );
}

#[test]
fn test_per_frame_mode_keeps_classification_consistent_with_confidence() {
    let item1 = ClassifiedBundleItem {
        bundle_id: "f1".to_string(),
        trip_folder: "Trip".to_string(),
        capture_timestamp_ms: Some(1_000_000),
        detection_confidence: 0.9,
        bbox_norm: None,
        embedding: vec![1.0, 0.0, 0.0, 0.0],
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "sp_a".to_string(),
            common_name: "Species A".to_string(),
            folder_slug: "Species_A".to_string(),
            scientific_name: "A".to_string(),
            visual_prob: 0.60,
            geo_prior: 1.0,
            combined_score: 0.60,
        }],
        posteriors: vec![("sp_a".to_string(), 0.60), ("sp_b".to_string(), 0.40)],
    };
    let item2 = ClassifiedBundleItem {
        bundle_id: "f2".to_string(),
        trip_folder: "Trip".to_string(),
        capture_timestamp_ms: Some(1_000_500),
        detection_confidence: 0.9,
        bbox_norm: None,
        embedding: vec![1.0, 0.0, 0.0, 0.0],
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "sp_b".to_string(),
            common_name: "Species B".to_string(),
            folder_slug: "Species_B".to_string(),
            scientific_name: "B".to_string(),
            visual_prob: 0.90,
            geo_prior: 1.0,
            combined_score: 0.90,
        }],
        posteriors: vec![("sp_b".to_string(), 0.90), ("sp_a".to_string(), 0.10)],
    };
    let item3 = item2.clone();
    let decisions = smooth_burst_consensus(
        &[
            item1,
            item2,
            ClassifiedBundleItem {
                bundle_id: "f3".to_string(),
                ..item3
            },
        ],
        3000,
        0.80,
        ConfidenceMode::PerFrame,
        0.35,
    );
    // In PerFrame mode, f1's classification is the burst winner (Species_B) and final_confidence
    // is f1's own posterior for Species_B (0.40), not the burst consensus (0.90).
    assert_eq!(decisions[0].assigned_species_slug(), "Species_B");
    assert!((decisions[0].final_confidence - 0.40).abs() < 1e-5);
}
