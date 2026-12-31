//! # Integration Test: Test Subdirectory Manifest Inheritance
//!
//! Subdirectory manifest inheritance and rollups.

use avicull::db::ManifestDb;
use avicull::types::{
    AssetBundle, BundleDecision, GpsCoordinate, LocationSource, RoutingTier, SpeciesPrediction,
};
use std::path::{Path, PathBuf};
use tempfile::tempdir;

fn sample_bundle(subdir: &str, stem: &str) -> (BundleDecision, AssetBundle) {
    let bundle_id = format!("bundle_{}_{}", subdir, stem);
    let rel_path = PathBuf::from(format!("{}/{}.jpg", subdir, stem));
    let bundle = AssetBundle {
        bundle_id: bundle_id.clone(),
        source_inode: 12345,
        trip_folder_name: subdir.to_string(),
        original_stem: stem.to_string(),
        primary_image: PathBuf::from(format!("/fake/root/{}/{}.jpg", subdir, stem)),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1730000000000),
        gps_coords: Some(GpsCoordinate {
            latitude: 12.06,
            longitude: 76.15,
            source: LocationSource::SubdirectoryGazetteer,
        }),
        resolved_location_name: Some("Nagarhole".to_string()),
        relative_path: Some(rel_path),
    };

    let decision = BundleDecision {
        bundle_id,
        burst_id: None,
        detection_confidence: 0.99,
        bbox_xyxy_norm: Some([0.1, 0.1, 0.9, 0.9]),
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "indpea1".into(),
            common_name: "Indian Peafowl".into(),
            folder_slug: "Indian_Peafowl".into(),
            scientific_name: "Pavo cristatus".into(),
            visual_prob: 0.96,
            geo_prior: 1.0,
            combined_score: 0.96,
        }],
        frame_confidence: 0.96,
        final_confidence: 0.96,
        classification: avicull::types::Classification::from_slug("Indian_Peafowl"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    (decision, bundle)
}

#[test]
fn test_discover_child_manifests_finds_subfolder_manifests() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    // Create child trip A with in-place manifest
    let trip_a = root.join("TripA");
    let manifest_a = trip_a.join(".avicull/manifest.sqlite");
    std::fs::create_dir_all(manifest_a.parent().unwrap()).unwrap();
    ManifestDb::open_or_create(&manifest_a).unwrap();

    // Create child trip B with hierarchy manifest
    let trip_b = root.join("TripB");
    let manifest_b = trip_b.join("birds_hierarchy/.avicull/manifest.sqlite");
    std::fs::create_dir_all(manifest_b.parent().unwrap()).unwrap();
    ManifestDb::open_or_create(&manifest_b).unwrap();

    // Root output itself shouldn't be counted as child
    let root_out = root.join("birds_hierarchy/.avicull/manifest.sqlite");
    std::fs::create_dir_all(root_out.parent().unwrap()).unwrap();
    ManifestDb::open_or_create(&root_out).unwrap();

    let discovered = avicull::scanner::discover_child_manifests(root).unwrap();

    // Should discover manifest_a and manifest_b, but NOT root_out
    assert_eq!(
        discovered.len(),
        2,
        "Should discover exactly 2 child manifests"
    );
    let paths: Vec<PathBuf> = discovered.into_iter().map(|(p, _)| p).collect();
    let can_a = manifest_a.canonicalize().unwrap();
    let can_b = manifest_b.canonicalize().unwrap();
    assert!(paths.contains(&can_a));
    assert!(paths.contains(&can_b));
}

#[test]
fn test_import_child_manifest_merges_bundles_and_locations() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    let child_dir = root.join("Nagarhole_2024");
    let child_db_path = child_dir.join(".avicull/manifest.sqlite");
    std::fs::create_dir_all(child_db_path.parent().unwrap()).unwrap();
    let child_db = ManifestDb::open_or_create(&child_db_path).unwrap();

    // Record a run and bundles in child db
    let (dec, bundle) = sample_bundle("Nagarhole_2024", "IMG_5001");
    child_db
        .record_run("child_run_1", &child_dir, &child_dir, false, "{}")
        .unwrap();
    child_db
        .record_bundle("child_run_1", &bundle, &dec)
        .unwrap();
    child_db.complete_run("child_run_1").unwrap();
    child_db
        .store_thumbnail(&bundle.bundle_id, "data:image/jpeg;base64,CHILD_THUMB")
        .unwrap();

    // Parent db
    let parent_db_path = root.join(".avicull/manifest.sqlite");
    std::fs::create_dir_all(parent_db_path.parent().unwrap()).unwrap();
    let parent_db = ManifestDb::open_or_create(&parent_db_path).unwrap();

    // Import child manifest
    let imported_count = parent_db
        .import_child_manifest(&child_db_path, Path::new("Nagarhole_2024"))
        .unwrap();

    assert_eq!(imported_count, 1, "Should have imported 1 bundle");

    // Verify parent existing_bundle_map has the imported bundle
    let existing_map = parent_db.get_existing_bundle_map().unwrap();
    assert!(
        existing_map.by_id.contains_key(&bundle.bundle_id),
        "Imported bundle must exist in parent ExistingBundleMap by ID"
    );

    // Verify thumbnail was also imported
    assert_eq!(
        parent_db.get_thumbnail_data_uri(&bundle.bundle_id).unwrap(),
        Some("data:image/jpeg;base64,CHILD_THUMB".to_string())
    );
}

#[test]
fn test_import_empty_stray_child_manifest_preserves_parent_bundles_and_overrides() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    // Parent manifest already owns a human-reviewed bundle under processed/
    let parent_db_path = root.join("avicull_catalog_files/manifest.sqlite");
    std::fs::create_dir_all(parent_db_path.parent().unwrap()).unwrap();
    let parent_db = ManifestDb::open_or_create(&parent_db_path).unwrap();

    let (mut dec, bundle) = sample_bundle("processed", "1X7A0019");
    dec.is_user_override = true;
    dec.review_state = avicull::types::ReviewState::HumanCorrected;
    dec.final_confidence = 1.0;

    parent_db
        .record_run("parent_run_1", root, root, false, "{}")
        .unwrap();
    parent_db
        .record_bundle("parent_run_1", &bundle, &dec)
        .unwrap();
    parent_db
        .insert_bundle_decision(&dec, &avicull::types::AssetCategory::Bird, None)
        .unwrap();
    parent_db.complete_run("parent_run_1").unwrap();

    // Stray empty manifest created inside processed/ (0 bundles, 0 runs)
    let stray_db_path = root.join("processed/avicull_catalog_files/manifest.sqlite");
    std::fs::create_dir_all(stray_db_path.parent().unwrap()).unwrap();
    let _stray_db = ManifestDb::open_or_create(&stray_db_path).unwrap();

    // Importing the stray empty manifest MUST NOT prune parent bundles or human overrides
    let imported = parent_db
        .import_child_manifest(&stray_db_path, Path::new("processed"))
        .unwrap();
    assert_eq!(imported, 0);

    let surviving = parent_db.get_all_bundles(None).unwrap();
    assert_eq!(
        surviving.len(),
        1,
        "Empty stray child manifest must never prune existing parent bundles"
    );
    assert!(
        surviving[0].0.is_human_reviewed(),
        "Human review state must survive empty stray child manifest import"
    );
    assert!(
        parent_db.get_child_sync("processed").unwrap().is_none(),
        "Empty stray child manifest must not be recorded in parent_child_sync"
    );
}

#[test]
fn test_import_child_manifest_with_run_and_zero_bundles_records_sync() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    let child_dir = root.join("Empty_After_Delete");
    let child_db_path = child_dir.join("avicull_catalog_files/manifest.sqlite");
    std::fs::create_dir_all(child_db_path.parent().unwrap()).unwrap();
    let child_db = ManifestDb::open_or_create(&child_db_path).unwrap();
    child_db
        .record_run("child_run_empty", &child_dir, &child_dir, false, "{}")
        .unwrap();
    child_db.complete_run("child_run_empty").unwrap();

    let parent_db_path = root.join("avicull_catalog_files/manifest.sqlite");
    std::fs::create_dir_all(parent_db_path.parent().unwrap()).unwrap();
    let parent_db = ManifestDb::open_or_create(&parent_db_path).unwrap();

    let imported = parent_db
        .import_child_manifest(&child_db_path, Path::new("Empty_After_Delete"))
        .unwrap();
    assert_eq!(imported, 0);
    let sync = parent_db
        .get_child_sync("Empty_After_Delete")
        .unwrap()
        .expect("real child trip with a run and 0 bundles should still record sync");
    assert_eq!(sync.child_last_run_id, "child_run_empty");
    assert_eq!(sync.bundle_count, 0);
}
