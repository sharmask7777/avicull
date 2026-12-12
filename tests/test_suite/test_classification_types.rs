//! # Integration Test: Test Classification Types
//!
//! Classification and AssetCategory domain type contracts.

use avicull::types::{AssetCategory, BundleDecision, Classification, ReviewState, RoutingTier};
use std::str::FromStr;

#[test]
fn test_classification_top_level_and_granular() {
    let top_mammal = Classification::top_level(AssetCategory::Mammalia);
    assert_eq!(top_mammal.category, AssetCategory::Mammalia);
    assert_eq!(top_mammal.entity_slug, None);

    let granular_mammal = Classification::granular(AssetCategory::Mammalia, "Snow_Leopard");
    assert_eq!(granular_mammal.category, AssetCategory::Mammalia);
    assert_eq!(granular_mammal.entity_slug.as_deref(), Some("Snow_Leopard"));

    let empty_granular = Classification::granular(AssetCategory::Scenery, "   ");
    assert_eq!(empty_granular.entity_slug, None);
}

#[test]
fn test_bundle_decision_classification_accessors() {
    let dec = BundleDecision {
        bundle_id: "b1".to_string(),
        burst_id: None,
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: Classification::granular(AssetCategory::Mammalia, "Snow_Leopard"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: true,
        review_state: Default::default(),
    };

    assert_eq!(dec.category(), &AssetCategory::Mammalia);
    assert_eq!(dec.entity_slug(), Some("Snow_Leopard"));
    assert_eq!(dec.assigned_species_slug(), "Snow_Leopard");
    assert_eq!(
        dec.destination_path_tokens(),
        ("Mammalia", Some("Snow_Leopard"))
    );

    let top_dec = BundleDecision {
        classification: Classification::top_level(AssetCategory::Scenery),
        ..dec
    };
    assert_eq!(top_dec.category(), &AssetCategory::Scenery);
    assert_eq!(top_dec.entity_slug(), None);
    assert_eq!(top_dec.assigned_species_slug(), "");
    assert_eq!(top_dec.destination_path_tokens(), ("Scenery", None));
}

#[test]
fn test_review_state_enum_and_from_str() {
    assert_eq!(ReviewState::default(), ReviewState::None);
    assert_eq!(ReviewState::None.as_str(), "none");
    assert_eq!(ReviewState::HumanValidated.as_str(), "human_validated");
    assert_eq!(ReviewState::HumanCorrected.as_str(), "human_corrected");

    assert_eq!(ReviewState::from_str("none").ok(), Some(ReviewState::None));
    assert_eq!(
        ReviewState::from_str("human_validated").ok(),
        Some(ReviewState::HumanValidated)
    );
    assert_eq!(
        ReviewState::from_str("human_corrected").ok(),
        Some(ReviewState::HumanCorrected)
    );
    assert!(ReviewState::from_str("invalid").is_err());

    let serialized = serde_json::to_string(&ReviewState::HumanValidated).unwrap();
    assert_eq!(serialized, "\"human_validated\"");
    let deserialized: ReviewState = serde_json::from_str("\"human_corrected\"").unwrap();
    assert_eq!(deserialized, ReviewState::HumanCorrected);
}

#[test]
fn test_bundle_decision_review_state_and_legacy_deserialization() {
    let base_json = r#"{
        "bundle_id": "b1",
        "burst_id": null,
        "detection_confidence": 0.9,
        "bbox_xyxy_norm": null,
        "top_predictions": [],
        "frame_confidence": 0.9,
        "final_confidence": 0.9,
        "classification": {"category": "Bird", "entity_slug": "Snow_Pigeon"},
        "routing_tier": "ConfirmedSpecies",
        "is_user_override": false
    }"#;
    let dec: BundleDecision = serde_json::from_str(base_json).unwrap();
    assert_eq!(dec.review_state, ReviewState::None);
    assert!(!dec.is_human_reviewed());

    let legacy_override_json = r#"{
        "bundle_id": "b2",
        "burst_id": null,
        "detection_confidence": 0.9,
        "bbox_xyxy_norm": null,
        "top_predictions": [],
        "frame_confidence": 0.9,
        "final_confidence": 0.9,
        "classification": {"category": "Bird", "entity_slug": "Snow_Pigeon"},
        "routing_tier": "ConfirmedSpecies",
        "is_user_override": true
    }"#;
    let legacy_dec: BundleDecision = serde_json::from_str(legacy_override_json).unwrap();
    assert_eq!(legacy_dec.review_state, ReviewState::HumanCorrected);
    assert!(legacy_dec.is_human_reviewed());

    let validated_json = r#"{
        "bundle_id": "b3",
        "burst_id": null,
        "detection_confidence": 0.9,
        "bbox_xyxy_norm": null,
        "top_predictions": [],
        "frame_confidence": 0.9,
        "final_confidence": 0.9,
        "classification": {"category": "Bird", "entity_slug": "Snow_Pigeon"},
        "routing_tier": "ConfirmedSpecies",
        "is_user_override": false,
        "review_state": "human_validated"
    }"#;
    let validated_dec: BundleDecision = serde_json::from_str(validated_json).unwrap();
    assert_eq!(validated_dec.review_state, ReviewState::HumanValidated);
    assert!(validated_dec.is_human_reviewed());
}
