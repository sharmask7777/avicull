//! # Integration Test: Test Types
//!
//! Core domain types: AssetBundle, BundleDecision, RoutingTier.

use avicull::types::*;
use std::path::PathBuf;

#[test]
fn test_asset_bundle_serialization_roundtrip() {
    let bundle = AssetBundle {
        bundle_id: "test-bundle-123".to_string(),
        source_inode: 12345678,
        trip_folder_name: "2025-11_Bharatpur_Keoladeo".to_string(),
        original_stem: "DSC_4011".to_string(),
        primary_image: PathBuf::from("/photos/DSC_4011.ARW"),
        companion_images: vec![PathBuf::from("/photos/DSC_4011.JPG")],
        sidecar_files: vec![
            PathBuf::from("/photos/DSC_4011.xmp"),
            PathBuf::from("/photos/DSC_4011.ARW.xmp"),
        ],
        capture_timestamp_ms: Some(1732000000000),
        gps_coords: Some(GpsCoordinate {
            latitude: 27.1750,
            longitude: 77.5250,
            source: LocationSource::ExifGps,
        }),
        resolved_location_name: Some("Bharatpur".to_string()),
        relative_path: Some(PathBuf::from("2025-11_Bharatpur_Keoladeo/DSC_4011.ARW")),
    };

    let serialized = serde_json::to_string(&bundle).expect("serialization failed");
    let deserialized: AssetBundle =
        serde_json::from_str(&serialized).expect("deserialization failed");
    assert_eq!(bundle, deserialized);

    // Verify backward compatibility: missing resolved_location_name and relative_path in legacy JSON default safely
    let legacy_json = r#"{
        "bundle_id": "legacy-1",
        "source_inode": 100,
        "trip_folder_name": "Trip",
        "original_stem": "IMG_001",
        "primary_image": "/p/IMG_001.JPG",
        "companion_images": [],
        "sidecar_files": [],
        "capture_timestamp_ms": null,
        "gps_coords": null
    }"#;
    let legacy_bundle: AssetBundle = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(legacy_bundle.resolved_location_name, None);
    assert_eq!(legacy_bundle.relative_path, None);
}

#[test]
fn test_bundle_decision_serialization_roundtrip() {
    let prediction = SpeciesPrediction {
        taxon_id: "paisto1".to_string(),
        common_name: "Painted Stork".to_string(),
        folder_slug: "Painted_Stork".to_string(),
        scientific_name: "Mycteria leucocephala".to_string(),
        visual_prob: 0.95,
        geo_prior: 0.98,
        combined_score: 0.96,
    };

    let decision = BundleDecision {
        bundle_id: "test-bundle-123".to_string(),
        burst_id: Some("burst-001".to_string()),
        detection_confidence: 0.92,
        bbox_xyxy_norm: Some([0.1, 0.2, 0.8, 0.9]),
        top_predictions: vec![prediction],
        frame_confidence: 0.96,
        final_confidence: 0.96,
        classification: avicull::types::Classification::from_slug("Painted_Stork"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: true,
        review_state: avicull::types::ReviewState::HumanCorrected,
    };

    let serialized = serde_json::to_string(&decision).expect("serialization failed");
    let deserialized: BundleDecision =
        serde_json::from_str(&serialized).expect("deserialization failed");
    assert_eq!(decision, deserialized);

    // Verify backward compatibility: missing is_user_override in legacy JSON defaults to false
    let legacy_decision_json = r#"{
        "bundle_id": "legacy-decision",
        "burst_id": null,
        "detection_confidence": 0.9,
        "bbox_xyxy_norm": null,
        "top_predictions": [],
        "frame_confidence": 0.9,
        "final_confidence": 0.9,
        "assigned_species_slug": "Passer_domesticus",
        "routing_tier": "ConfirmedSpecies"
    }"#;
    let legacy_dec: BundleDecision = serde_json::from_str(legacy_decision_json).unwrap();
    assert!(!legacy_dec.is_user_override);
}

#[test]
fn test_organization_mode_default_and_parsing() {
    use clap::ValueEnum;

    // Verify Default is InPlace (no rename mode)
    assert_eq!(OrganizationMode::default(), OrganizationMode::InPlace);

    // Verify clap parsing from string for primary names
    assert_eq!(
        OrganizationMode::from_str("in-place", true).unwrap(),
        OrganizationMode::InPlace
    );
    assert_eq!(
        OrganizationMode::from_str("no-rename", true).unwrap(),
        OrganizationMode::InPlace
    );
    assert_eq!(
        OrganizationMode::from_str("in-place-rename", true).unwrap(),
        OrganizationMode::InPlaceRename
    );
    assert_eq!(
        OrganizationMode::from_str("hierarchy", true).unwrap(),
        OrganizationMode::HierarchicalHardlinkHierarchy
    );

    // Verify clap parsing from aliases
    assert_eq!(
        OrganizationMode::from_str("in-place-file-rename-to-descriptive-names", true).unwrap(),
        OrganizationMode::InPlaceRename
    );
    assert_eq!(
        OrganizationMode::from_str("hierarchical-hardlink-hierarchy", true).unwrap(),
        OrganizationMode::HierarchicalHardlinkHierarchy
    );
    assert_eq!(
        OrganizationMode::from_str("hardlink", true).unwrap(),
        OrganizationMode::HierarchicalHardlinkHierarchy
    );

    // Verify invalid values fail
    assert!(OrganizationMode::from_str("invalid-mode", true).is_err());
}

#[test]
fn test_organization_mode_serialization_roundtrip() {
    let mode_inplace = OrganizationMode::InPlace;
    let serialized_inplace = serde_json::to_string(&mode_inplace).expect("serialization failed");
    let deserialized_inplace: OrganizationMode =
        serde_json::from_str(&serialized_inplace).expect("deserialization failed");
    assert_eq!(mode_inplace, deserialized_inplace);

    let mode_rename = OrganizationMode::InPlaceRename;
    let serialized_rename = serde_json::to_string(&mode_rename).expect("serialization failed");
    let deserialized_rename: OrganizationMode =
        serde_json::from_str(&serialized_rename).expect("deserialization failed");
    assert_eq!(mode_rename, deserialized_rename);

    let mode_hierarchy = OrganizationMode::HierarchicalHardlinkHierarchy;
    let serialized_hierarchy =
        serde_json::to_string(&mode_hierarchy).expect("serialization failed");
    let deserialized_hierarchy: OrganizationMode =
        serde_json::from_str(&serialized_hierarchy).expect("deserialization failed");
    assert_eq!(mode_hierarchy, deserialized_hierarchy);
}

#[test]
fn test_confidence_mode_parsing_display_and_errors() {
    use std::str::FromStr;

    assert_eq!(
        ConfidenceMode::from_str("burst-consensus").unwrap(),
        ConfidenceMode::BurstConsensus
    );
    assert_eq!(
        ConfidenceMode::from_str("burstconsensus").unwrap(),
        ConfidenceMode::BurstConsensus
    );
    assert_eq!(
        ConfidenceMode::from_str("per-frame").unwrap(),
        ConfidenceMode::PerFrame
    );
    assert_eq!(
        ConfidenceMode::from_str("perframe").unwrap(),
        ConfidenceMode::PerFrame
    );

    let err = ConfidenceMode::from_str("unknown-mode").unwrap_err();
    match err {
        AvicullError::InvalidConfidenceMode(s) => assert_eq!(s, "unknown-mode"),
        _ => panic!("Expected InvalidConfidenceMode, got: {:?}", err),
    }

    assert_eq!(
        format!("{}", ConfidenceMode::BurstConsensus),
        "burst-consensus"
    );
    assert_eq!(format!("{}", ConfidenceMode::PerFrame), "per-frame");
}

#[test]
fn test_organization_mode_display() {
    assert_eq!(format!("{}", OrganizationMode::InPlace), "in-place");
    assert_eq!(
        format!("{}", OrganizationMode::InPlaceRename),
        "in-place-rename"
    );
    assert_eq!(
        format!("{}", OrganizationMode::HierarchicalHardlinkHierarchy),
        "hierarchy"
    );
}

#[test]
fn test_avicull_error_display_formatting() {
    let err_vol = AvicullError::VolumeMismatch {
        input_dev: 100,
        output_dev: 200,
    };
    assert!(err_vol.to_string().contains("Filesystem volume mismatch"));

    let err_disjoint = AvicullError::NestedPathDisjointness {
        nested: PathBuf::from("/a/b"),
        parent: PathBuf::from("/a"),
    };
    assert!(err_disjoint.to_string().contains("Disjointness violation"));

    let err_cloud = AvicullError::CloudStorageAccessDenied {
        path: PathBuf::from("/cloud/drive"),
    };
    assert!(err_cloud
        .to_string()
        .contains("macOS Privacy & Security (TCC) prevented reading"));

    let err_perm = AvicullError::DirectoryPermissionDenied {
        path: PathBuf::from("/read_only"),
    };
    assert!(err_perm.to_string().contains("Cannot read input directory"));

    let err_remote = AvicullError::HierarchyModeUnsupportedOnRemote {
        storage_type: "iCloud Drive",
    };
    assert!(err_remote
        .to_string()
        .contains("Hard-linked species hierarchy mode"));

    let err_conf = AvicullError::InvalidConfidenceMode("bogus".into());
    assert!(err_conf
        .to_string()
        .contains("Unknown confidence mode: 'bogus'"));
}

#[test]
fn test_enum_variants_and_debug_representation() {
    let loc_sources = [
        LocationSource::ExifGps,
        LocationSource::ImageLocationOverride,
        LocationSource::SubdirectoryGazetteer,
        LocationSource::TripFolderGazetteer,
        LocationSource::SiblingPropagation,
        LocationSource::UserDefaultRegion,
    ];
    for src in &loc_sources {
        assert!(!format!("{:?}", src).is_empty());
        assert_eq!(*src, src.clone());
    }

    let tiers = [
        RoutingTier::ConfirmedSpecies,
        RoutingTier::NeedsReview,
        RoutingTier::NoBirdDetected,
    ];
    for tier in &tiers {
        assert!(!format!("{:?}", tier).is_empty());
        assert_eq!(*tier, tier.clone());
    }
}

#[test]
fn test_species_prediction_category_checks_taxon_id_and_common_name_when_slug_unrecognized() {
    let pred_by_tid = SpeciesPrediction {
        taxon_id: "paisto1".to_string(),
        common_name: "Unknown Name".to_string(),
        folder_slug: "Unrecognized_Slug".to_string(),
        scientific_name: "Mycteria leucocephala".to_string(),
        visual_prob: 0.9,
        geo_prior: 1.0,
        combined_score: 0.9,
    };
    assert_eq!(
        pred_by_tid.category(),
        AssetCategory::Bird,
        "Unrecognized folder_slug must fall through to taxon_id ('paisto1' -> Bird)"
    );

    let pred_explicit_no_subj = SpeciesPrediction {
        taxon_id: "paisto1".to_string(),
        common_name: "Painted Stork".to_string(),
        folder_slug: "_No_Subject_Detected".to_string(),
        scientific_name: String::new(),
        visual_prob: 0.0,
        geo_prior: 1.0,
        combined_score: 0.0,
    };
    assert_eq!(
        pred_explicit_no_subj.category(),
        AssetCategory::NoSubjectDetected
    );
}

#[test]
fn test_bundle_decision_legacy_fallback_without_slug_is_no_subject_detected() {
    let legacy_json = r#"{
        "bundle_id": "legacy-no-slug",
        "burst_id": null,
        "detection_confidence": 0.0,
        "bbox_xyxy_norm": null,
        "top_predictions": [],
        "frame_confidence": 0.0,
        "final_confidence": 0.0,
        "routing_tier": "NoBirdDetected"
    }"#;
    let dec: BundleDecision = serde_json::from_str(legacy_json).expect("deserialize legacy JSON");
    assert_eq!(
        dec.classification.category,
        AssetCategory::NoSubjectDetected,
        "Missing both classification and assigned_species_slug must NOT default to Bird"
    );
}

#[test]
fn test_classification_from_slug_and_from_db_fields_agree_on_underscore_slugs() {
    assert_eq!(
        Classification::from_slug("_foo").entity_slug,
        Classification::from_db_fields(AssetCategory::Bird, "_foo").entity_slug,
        "Classification::from_slug and from_db_fields must agree on sentinel/underscore prefixes"
    );
    assert_eq!(
        Classification::from_slug("_foo"),
        Classification::from_db_fields(AssetCategory::NoSubjectDetected, "_foo")
    );
}

#[test]
fn test_write_file_atomically_and_dataless_primitives() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let nested = dir.path().join("sub/dir/atomic.txt");

    write_file_atomically(&nested, b"initial").expect("atomic write initial");
    assert_eq!(std::fs::read(&nested).unwrap(), b"initial");

    write_file_atomically(&nested, b"replaced").expect("atomic write overwrite");
    assert_eq!(std::fs::read(&nested).unwrap(), b"replaced");

    assert_eq!(SF_DATALESS, 0x4000_0000);
    assert!(!is_dataless_file(&nested));
    assert!(!is_dataless_file(&dir.path().join("missing_file.jpg")));
}

#[cfg(unix)]
#[test]
fn test_is_dataless_file_preserves_symlinks_without_following_or_reading() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let target = dir.path().join("target.jpg");
    std::fs::write(&target, b"not-dataless-target-bytes").expect("write target");
    let link = dir.path().join("link.jpg");
    std::os::unix::fs::symlink(&target, &link).expect("create symlink");

    assert!(!is_dataless_file(&target));
    assert!(!is_dataless_file(&link));

    let link_meta = std::fs::symlink_metadata(&link).expect("lstat link");
    assert!(
        link_meta.file_type().is_symlink(),
        "is_dataless_file must not replace or modify the symlink"
    );
    assert_eq!(std::fs::read_link(&link).expect("read link target"), target);
    assert_eq!(
        std::fs::read(&link).expect("read target through link"),
        b"not-dataless-target-bytes"
    );

    let dangling = dir.path().join("dangling.jpg");
    std::os::unix::fs::symlink(dir.path().join("missing.jpg"), &dangling)
        .expect("create dangling symlink");
    assert!(
        !is_dataless_file(&dangling),
        "dangling symlink must not report dataless"
    );
}

#[test]
fn test_has_user_override_tracks_the_raw_field() {
    let mut decision = BundleDecision {
        bundle_id: "test-bundle-123".to_string(),
        burst_id: None,
        detection_confidence: 0.9,
        bbox_xyxy_norm: None,
        top_predictions: Vec::new(),
        frame_confidence: 0.9,
        final_confidence: 0.9,
        classification: Classification::from_slug("Painted_Stork"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: ReviewState::None,
    };
    assert!(!decision.has_user_override());
    decision.is_user_override = true;
    assert!(decision.has_user_override());
    decision.review_state = ReviewState::HumanValidated;
    assert!(decision.has_user_override());
    assert!(decision.is_human_reviewed());
    // The two predicates must stay distinguishable: a validated bundle is
    // human-reviewed but carries no override flag, so persisting a decision
    // must read the raw flag rather than the wider predicate.
    decision.is_user_override = false;
    assert!(!decision.has_user_override());
    assert!(decision.is_human_reviewed());
}

#[test]
fn test_default_output_dir_is_single_source() {
    assert_eq!(avicull::types::DEFAULT_OUTPUT_DIR, "birds_hierarchy");
    assert_eq!(
        RoutingTier::DEFAULT_OUTPUT_DIR,
        avicull::types::DEFAULT_OUTPUT_DIR
    );
    assert_eq!(avicull::types::EA_DIR_METADATA, "@eaDir");
    assert_eq!(avicull::types::PHOTOS_LIBRARY_SUFFIX, ".photoslibrary");
    assert_eq!(avicull::types::CATALOG_FILES_DIR, "avicull_catalog_files");
    assert_eq!(avicull::types::LEGACY_CATALOG_FILES_DIR, ".avicull");
}

#[test]
fn test_taxonomy_index_and_mode_from_str() {
    assert!(!canonical_bird_common_names().is_empty());
    assert!(is_known_bird_slug("paisto1"));
    assert!(is_known_bird_slug("Painted_Stork"));
    assert!(!is_known_bird_slug(""));

    assert_eq!(
        "in-place".parse::<OrganizationMode>().unwrap(),
        OrganizationMode::InPlace
    );
    assert_eq!(
        "hierarchy".parse::<OrganizationMode>().unwrap(),
        OrganizationMode::HierarchicalHardlinkHierarchy
    );
    assert!("invalid".parse::<OrganizationMode>().is_err());

    assert_eq!(
        "fast".parse::<ReclassifyMode>().unwrap(),
        ReclassifyMode::Fast
    );
    assert_eq!(
        "forced-all".parse::<ReclassifyMode>().unwrap(),
        ReclassifyMode::ForcedAll
    );
    assert!("invalid".parse::<ReclassifyMode>().is_err());
}
