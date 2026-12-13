//! # Manual Move & Rename Reconciliation Tests
//!
//! Validates reconciliation of manual directory moves, in-place renames, and overrides.

use crate::common::copy_models_fixture_to_temp;
use avicull::db::*;
use avicull::organizer::*;
use avicull::types::*;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::process::Command;
use tempfile::tempdir;

#[test]
fn test_reconcile_manual_species_directory_move() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("input");
    let output_dir = dir.path().join("birds_hierarchy");
    let db_path = output_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");

    fs::create_dir_all(&input_dir).unwrap();
    fs::create_dir_all(&output_dir).unwrap();

    let src_file = input_dir.join("DSC_0001.JPG");
    let src_xmp = input_dir.join("DSC_0001.xmp");
    {
        let mut f1 = File::create(&src_file).unwrap();
        f1.write_all(b"fake image bytes").unwrap();
        let mut f2 = File::create(&src_xmp).unwrap();
        f2.write_all(b"<x:xmpmeta/>").unwrap();
    }

    let src_ino = fs::metadata(&src_file).unwrap().ino();

    let bundle = AssetBundle {
        bundle_id: "DSC_0001_bundle".to_string(),
        primary_image: src_file.clone(),
        companion_images: vec![],
        sidecar_files: vec![src_xmp.clone()],
        source_inode: src_ino,
        capture_timestamp_ms: None,
        gps_coords: None,
        original_stem: "DSC_0001".to_string(),
        trip_folder_name: "trip1".to_string(),
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("DSC_0001.JPG")),
    };

    let decision = BundleDecision {
        bundle_id: "DSC_0001_bundle".to_string(),
        burst_id: None,
        detection_confidence: 0.90,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.75,
        final_confidence: 0.75,
        classification: avicull::types::Classification::from_slug("Mallard"),
        routing_tier: RoutingTier::NeedsReview,
        is_user_override: false,
        review_state: Default::default(),
    };

    let run_id = "run-001";
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(run_id, &input_dir, &output_dir, false, "{}")
        .unwrap();
    db.record_run("run_init", &dir, &dir, false, "{}").unwrap();
    db.record_bundles(
        run_id,
        std::slice::from_ref(&decision),
        std::slice::from_ref(&bundle),
    )
    .unwrap();

    let ops = materialize_bundle_hardlinks(&bundle, &decision, &output_dir, run_id, false)
        .expect("materialize failed");
    db.record_hardlink_operations(&ops).unwrap();

    let initial_photo = output_dir.join("_Needs_Review/Mallard/DSC_0001_0.75.JPG");
    let initial_sidecar = output_dir.join("_Needs_Review/Mallard/DSC_0001_0.75.xmp");
    assert!(initial_photo.exists());
    assert!(initial_sidecar.exists());

    // 2. User manually moves DSC_0001 and its sidecar to birds_hierarchy/Northern_Pintail/
    let target_dir = output_dir.join("Northern_Pintail");
    fs::create_dir_all(&target_dir).unwrap();
    let moved_photo = target_dir.join("DSC_0001_0.75.JPG");
    let moved_sidecar = target_dir.join("DSC_0001_0.75.xmp");
    fs::rename(&initial_photo, &moved_photo).unwrap();
    fs::rename(&initial_sidecar, &moved_sidecar).unwrap();
    let _ = fs::remove_dir(output_dir.join("_Needs_Review/Mallard"));

    // 3. Run reconciliation
    let mut map = db.get_existing_bundle_map().unwrap();
    let reconciled_count =
        reconcile_manual_disk_moves(&output_dir, &db, &mut map).expect("reconciliation failed");
    assert_eq!(reconciled_count, 1);

    // 4. Verify in-memory map was updated
    let (mem_dec, _) = map.get("DSC_0001_bundle").unwrap();
    assert_eq!(mem_dec.assigned_species_slug(), "Northern_Pintail");
    assert_eq!(mem_dec.routing_tier, RoutingTier::ConfirmedSpecies);
    assert_eq!(mem_dec.final_confidence, 1.0);
    assert!(mem_dec.is_user_override);

    // 5. Verify SQLite database was updated
    let fresh_map = db.get_existing_bundle_map().unwrap();
    let (db_dec, _) = fresh_map.get("DSC_0001_bundle").unwrap();
    assert_eq!(db_dec.assigned_species_slug(), "Northern_Pintail");
    assert_eq!(db_dec.routing_tier, RoutingTier::ConfirmedSpecies);
    assert_eq!(db_dec.final_confidence, 1.0);
    assert!(db_dec.is_user_override);

    // 6. Verify hardlink operations destination paths were updated
    let can_target = target_dir.canonicalize().unwrap();
    let run_ops = db.get_run_operations(run_id).unwrap();
    assert_eq!(run_ops.len(), 2);
    for op in &run_ops {
        assert!(op
            .dest_path
            .canonicalize()
            .unwrap()
            .starts_with(&can_target));
        assert!(op.dest_path.exists());
    }
}

#[test]
fn test_reconcile_promote_from_needs_review_to_confirmed_same_species() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("input");
    let output_dir = dir.path().join("birds_hierarchy");
    let db_path = output_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");

    fs::create_dir_all(&input_dir).unwrap();
    fs::create_dir_all(&output_dir).unwrap();

    let src_file = input_dir.join("DSC_0002.JPG");
    {
        let mut f1 = File::create(&src_file).unwrap();
        f1.write_all(b"fake image bytes").unwrap();
    }

    let src_ino = fs::metadata(&src_file).unwrap().ino();

    let bundle = AssetBundle {
        bundle_id: "DSC_0002_bundle".to_string(),
        primary_image: src_file.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        source_inode: src_ino,
        capture_timestamp_ms: None,
        gps_coords: None,
        original_stem: "DSC_0002".to_string(),
        trip_folder_name: "trip1".to_string(),
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("DSC_0002.JPG")),
    };

    let decision = BundleDecision {
        bundle_id: "DSC_0002_bundle".to_string(),
        burst_id: None,
        detection_confidence: 0.90,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.70,
        final_confidence: 0.70,
        classification: avicull::types::Classification::from_slug("Mallard"),
        routing_tier: RoutingTier::NeedsReview,
        is_user_override: false,
        review_state: Default::default(),
    };

    let run_id = "run-002";
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(run_id, &input_dir, &output_dir, false, "{}")
        .unwrap();
    db.record_run("run_init", &dir, &dir, false, "{}").unwrap();
    db.record_bundles(
        run_id,
        std::slice::from_ref(&decision),
        std::slice::from_ref(&bundle),
    )
    .unwrap();

    let ops = materialize_bundle_hardlinks(&bundle, &decision, &output_dir, run_id, false)
        .expect("materialize failed");
    db.record_hardlink_operations(&ops).unwrap();

    let initial_photo = output_dir.join("_Needs_Review/Mallard/DSC_0002_0.70.JPG");
    assert!(initial_photo.exists());

    // User moves photo from _Needs_Review/Mallard to Mallard (confirming it without changing species)
    let target_dir = output_dir.join("Mallard");
    fs::create_dir_all(&target_dir).unwrap();
    let moved_photo = target_dir.join("DSC_0002_0.70.JPG");
    fs::rename(&initial_photo, &moved_photo).unwrap();

    let mut map = db.get_existing_bundle_map().unwrap();
    let count = reconcile_manual_disk_moves(&output_dir, &db, &mut map).unwrap();
    assert_eq!(count, 1);

    let (db_dec, _) = map.get("DSC_0002_bundle").unwrap();
    assert_eq!(db_dec.assigned_species_slug(), "Mallard");
    assert_eq!(db_dec.routing_tier, RoutingTier::ConfirmedSpecies);
    assert_eq!(db_dec.final_confidence, 1.0);
    assert!(db_dec.is_user_override);

    // Second run should be a no-op
    let count2 = reconcile_manual_disk_moves(&output_dir, &db, &mut map).unwrap();
    assert_eq!(count2, 0);
}

#[test]
fn test_reconcile_manual_move_to_no_bird_detected() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("input");
    let output_dir = dir.path().join("birds_hierarchy");
    let db_path = output_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");

    fs::create_dir_all(&input_dir).unwrap();
    fs::create_dir_all(&output_dir).unwrap();

    let src_file = input_dir.join("DSC_0003.JPG");
    {
        let mut f1 = File::create(&src_file).unwrap();
        f1.write_all(b"fake image bytes").unwrap();
    }

    let src_ino = fs::metadata(&src_file).unwrap().ino();

    let bundle = AssetBundle {
        bundle_id: "DSC_0003_bundle".to_string(),
        primary_image: src_file.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        source_inode: src_ino,
        capture_timestamp_ms: None,
        gps_coords: None,
        original_stem: "DSC_0003".to_string(),
        trip_folder_name: "trip1".to_string(),
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("DSC_0003.JPG")),
    };

    let decision = BundleDecision {
        bundle_id: "DSC_0003_bundle".to_string(),
        burst_id: None,
        detection_confidence: 0.85,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: avicull::types::Classification::from_slug("Mallard"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    let run_id = "run-003";
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(run_id, &input_dir, &output_dir, false, "{}")
        .unwrap();
    db.record_run("run_init", &dir, &dir, false, "{}").unwrap();
    db.record_bundles(
        run_id,
        std::slice::from_ref(&decision),
        std::slice::from_ref(&bundle),
    )
    .unwrap();

    let ops = materialize_bundle_hardlinks(&bundle, &decision, &output_dir, run_id, false).unwrap();
    db.record_hardlink_operations(&ops).unwrap();

    let initial_photo = output_dir.join("Bird/Mallard/DSC_0003_0.95.JPG");
    assert!(initial_photo.exists());

    // User moves photo into _No_Bird_Detected
    let target_dir = output_dir.join("_No_Bird_Detected");
    fs::create_dir_all(&target_dir).unwrap();
    let moved_photo = target_dir.join("DSC_0003_0.95.JPG");
    fs::rename(&initial_photo, &moved_photo).unwrap();

    let mut map = db.get_existing_bundle_map().unwrap();
    let count = reconcile_manual_disk_moves(&output_dir, &db, &mut map).unwrap();
    assert_eq!(count, 1);

    let (db_dec, _) = map.get("DSC_0003_bundle").unwrap();
    assert_eq!(db_dec.assigned_species_slug(), "_No_Bird_Detected");
    assert_eq!(db_dec.routing_tier, RoutingTier::NoBirdDetected);
    assert_eq!(db_dec.final_confidence, 1.0);
    assert!(db_dec.is_user_override);
}

#[test]
fn test_reconcile_does_not_mark_auto_no_bird_as_user_override() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("input");
    let output_dir = dir.path().join("birds_hierarchy");
    let db_path = output_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");

    fs::create_dir_all(&input_dir).unwrap();
    fs::create_dir_all(&output_dir).unwrap();

    let src_file = input_dir.join("DSC_0099.JPG");
    {
        let mut f = File::create(&src_file).unwrap();
        f.write_all(b"fake image bytes").unwrap();
    }
    let src_ino = fs::metadata(&src_file).unwrap().ino();

    let bundle = AssetBundle {
        bundle_id: "DSC_0099_bundle".to_string(),
        primary_image: src_file.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        source_inode: src_ino,
        capture_timestamp_ms: None,
        gps_coords: None,
        original_stem: "DSC_0099".to_string(),
        trip_folder_name: "trip1".to_string(),
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("DSC_0099.JPG")),
    };

    let decision = BundleDecision {
        bundle_id: "DSC_0099_bundle".to_string(),
        burst_id: None,
        detection_confidence: 0.15,
        bbox_xyxy_norm: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "Mallard".to_string(),
            common_name: "Mallard".to_string(),
            scientific_name: "Anas platyrhynchos".to_string(),
            folder_slug: "Mallard".to_string(),
            visual_prob: 0.10,
            geo_prior: 0.5,
            combined_score: 0.10,
        }],
        frame_confidence: 0.10,
        final_confidence: 0.10,
        classification: avicull::types::Classification::from_slug("Mallard"),
        routing_tier: RoutingTier::NoBirdDetected,
        is_user_override: false,
        review_state: Default::default(),
    };

    let run_id = "run-0099";
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(run_id, &input_dir, &output_dir, false, "{}")
        .unwrap();
    db.record_run("run_init", &dir, &dir, false, "{}").unwrap();
    db.record_bundles(
        run_id,
        std::slice::from_ref(&decision),
        std::slice::from_ref(&bundle),
    )
    .unwrap();

    // Materialize directly to _No_Bird_Detected as the pipeline normally would
    let ops = materialize_bundle_hardlinks(&bundle, &decision, &output_dir, run_id, false).unwrap();
    db.record_hardlink_operations(&ops).unwrap();

    let initial_photo = output_dir.join("_No_Subject_Detected/DSC_0099_0.10.JPG");
    assert!(initial_photo.exists());

    // Run reconciliation on the directory where the file was automatically placed in _No_Bird_Detected
    let mut map = db.get_existing_bundle_map().unwrap();
    let count = reconcile_manual_disk_moves(&output_dir, &db, &mut map).unwrap();
    // Reconcile count should be 0 because the file was already in NoBirdDetected!
    assert_eq!(count, 0);

    let (mem_dec, _) = map.get("DSC_0099_bundle").unwrap();
    assert_eq!(mem_dec.assigned_species_slug(), "Mallard");
    assert_eq!(mem_dec.routing_tier, RoutingTier::NoBirdDetected);
    assert!(
        !mem_dec.is_user_override,
        "Automated routing to _No_Bird_Detected must not be treated as a user override"
    );
}

#[test]
fn test_reconcile_stem_matching_when_inode_differs() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("input");
    let output_dir = dir.path().join("birds_hierarchy");
    let db_path = output_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");

    fs::create_dir_all(&input_dir).unwrap();
    fs::create_dir_all(&output_dir).unwrap();

    let src_file = input_dir.join("DSC_0004.JPG");
    {
        let mut f1 = File::create(&src_file).unwrap();
        f1.write_all(b"fake image bytes").unwrap();
    }

    // Set source_inode in bundle to a dummy value so inode matching fails and stem matching is used
    let bundle = AssetBundle {
        bundle_id: "DSC_0004_bundle".to_string(),
        primary_image: src_file.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        source_inode: 9999999,
        capture_timestamp_ms: None,
        gps_coords: None,
        original_stem: "DSC_0004".to_string(),
        trip_folder_name: "trip1".to_string(),
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("DSC_0004.JPG")),
    };

    let decision = BundleDecision {
        bundle_id: "DSC_0004_bundle".to_string(),
        burst_id: None,
        detection_confidence: 0.85,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.60,
        final_confidence: 0.60,
        classification: avicull::types::Classification::from_slug("Mallard"),
        routing_tier: RoutingTier::NeedsReview,
        is_user_override: false,
        review_state: Default::default(),
    };

    let run_id = "run-004";
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(run_id, &input_dir, &output_dir, false, "{}")
        .unwrap();
    db.record_run("run_init", &dir, &dir, false, "{}").unwrap();
    db.record_bundles(
        run_id,
        std::slice::from_ref(&decision),
        std::slice::from_ref(&bundle),
    )
    .unwrap();

    // Place a file directly in Northern_Pintail (simulating copying photo on another machine)
    let target_dir = output_dir.join("Northern_Pintail");
    fs::create_dir_all(&target_dir).unwrap();
    let copied_photo = target_dir.join("DSC_0004_0.60.JPG");
    {
        let mut f = File::create(&copied_photo).unwrap();
        f.write_all(b"copied bytes").unwrap();
    }

    let mut map = db.get_existing_bundle_map().unwrap();
    let count = reconcile_manual_disk_moves(&output_dir, &db, &mut map).unwrap();
    assert_eq!(count, 1);

    let (db_dec, _) = map.get("DSC_0004_bundle").unwrap();
    assert_eq!(db_dec.assigned_species_slug(), "Northern_Pintail");
    assert_eq!(db_dec.routing_tier, RoutingTier::ConfirmedSpecies);
    assert_eq!(db_dec.final_confidence, 1.0);
    assert!(db_dec.is_user_override);
}

#[test]
fn test_reconcile_inplace_manual_filename_rename() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("photos");
    fs::create_dir_all(&input_dir).unwrap();

    let orig_photo = input_dir.join("DSC_0001.JPG");
    let orig_xmp = input_dir.join("DSC_0001.xmp");
    let initial_photo = input_dir.join("DSC_0001_Mallard.JPG");
    let initial_sidecar = input_dir.join("DSC_0001_Mallard.xmp");

    {
        let mut f1 = File::create(&initial_photo).unwrap();
        f1.write_all(b"fake image bytes").unwrap();
        let mut f2 = File::create(&initial_sidecar).unwrap();
        f2.write_all(b"<x:xmpmeta/>").unwrap();
    }

    let src_ino = fs::metadata(&initial_photo).unwrap().ino();

    let bundle = AssetBundle {
        bundle_id: "DSC_0001_bundle".to_string(),
        primary_image: orig_photo.clone(),
        companion_images: vec![],
        sidecar_files: vec![orig_xmp.clone()],
        source_inode: src_ino,
        capture_timestamp_ms: None,
        gps_coords: None,
        original_stem: "DSC_0001".to_string(),
        trip_folder_name: "photos".to_string(),
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("DSC_0001.JPG")),
    };

    let decision = BundleDecision {
        bundle_id: "DSC_0001_bundle".to_string(),
        burst_id: None,
        detection_confidence: 0.90,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.85,
        final_confidence: 0.85,
        classification: avicull::types::Classification::from_slug("Mallard"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    let run_id = "run-001";
    let db_path = input_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(run_id, &input_dir, &input_dir, false, "{}")
        .unwrap();
    db.record_run("run_init", &dir, &dir, false, "{}").unwrap();
    db.record_bundles(
        run_id,
        std::slice::from_ref(&decision),
        std::slice::from_ref(&bundle),
    )
    .unwrap();
    db.record_inplace_rename(run_id, &orig_photo, &initial_photo)
        .unwrap();
    db.record_inplace_rename(run_id, &orig_xmp, &initial_sidecar)
        .unwrap();
    db.complete_run(run_id).unwrap();

    assert!(initial_photo.exists());
    assert!(initial_sidecar.exists());

    // User manually renames primary image from Mallard to Northern_Pintail
    let moved_photo = input_dir.join("DSC_0001_Northern_Pintail.JPG");
    fs::rename(&initial_photo, &moved_photo).unwrap();

    // Re-run organize in in-place-rename mode
    let status = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            input_dir.to_str().unwrap(),
            "--mode",
            "in-place-rename",
            "--no-prompt",
        ])
        .status()
        .expect("run avicull organize in-place-rename");
    assert!(status.success());

    // Primary photo with new name should exist
    assert!(moved_photo.exists(), "Moved primary photo must exist");
    assert!(!initial_photo.exists(), "Old primary photo must not exist");

    // Companion sidecar should be automatically renamed to match
    let expected_sidecar = input_dir.join("DSC_0001_Northern_Pintail.xmp");
    assert!(
        expected_sidecar.exists(),
        "Sidecar file should be reconciled and renamed to Northern_Pintail"
    );
    assert!(
        !initial_sidecar.exists(),
        "Old sidecar DSC_0001_Mallard.xmp should no longer exist"
    );

    // Verify SQLite manifest was updated with user override
    let fresh_map = db.get_existing_bundle_map().unwrap();
    let (db_dec, _) = fresh_map
        .get("DSC_0001_bundle")
        .expect("bundle must exist in manifest");
    assert_eq!(db_dec.assigned_species_slug(), "Northern_Pintail");
    assert_eq!(db_dec.routing_tier, RoutingTier::ConfirmedSpecies);
    assert_eq!(db_dec.final_confidence, 1.0);
    assert!(db_dec.is_user_override);

    // Verify bird_catalog.html was refreshed and contains Northern_Pintail
    let catalog_path = input_dir.join("bird_catalog.html");
    assert!(catalog_path.exists());
    let catalog_html = fs::read_to_string(&catalog_path).unwrap();
    assert!(catalog_html.contains("Northern_Pintail"));
}

#[test]
fn test_reconcile_inplace_does_not_override_unrenamed_photos_to_no_bird() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("photos");
    fs::create_dir_all(&input_dir).unwrap();

    let photo = input_dir.join("1X7A7827_Rose-ringed_Parakeet_20250518_K_Gudi.jpg");
    {
        let mut f1 = File::create(&photo).unwrap();
        f1.write_all(b"fake image bytes").unwrap();
    }

    let src_ino = fs::metadata(&photo).unwrap().ino();

    let bundle = AssetBundle {
        bundle_id: "bundle_parakeet".to_string(),
        primary_image: photo.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        source_inode: src_ino,
        capture_timestamp_ms: None,
        gps_coords: None,
        original_stem: "1X7A7827_Rose-ringed_Parakeet_20250518_K_Gudi".to_string(),
        trip_folder_name: "photos".to_string(),
        resolved_location_name: Some("K_Gudi".to_string()),
        relative_path: Some(PathBuf::from(
            "1X7A7827_Rose-ringed_Parakeet_20250518_K_Gudi.jpg",
        )),
    };

    let decision = BundleDecision {
        bundle_id: "bundle_parakeet".to_string(),
        burst_id: None,
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: avicull::types::Classification::from_slug("Rose-ringed_Parakeet"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    let run_id = "run-001";
    let db_path = input_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(run_id, &input_dir, &input_dir, false, "{}")
        .unwrap();
    db.record_run("run_init", &dir, &dir, false, "{}").unwrap();
    db.record_bundles(
        run_id,
        std::slice::from_ref(&decision),
        std::slice::from_ref(&bundle),
    )
    .unwrap();
    db.complete_run(run_id).unwrap();

    let mut map = db.get_existing_bundle_map().unwrap();
    let reconciled_count = reconcile_inplace_manual_renames(&input_dir, &db, &mut map).unwrap();

    assert_eq!(
        reconciled_count, 0,
        "An unrenamed photo must not trigger manual rename reconciliation"
    );

    let (db_dec, _) = map.get("bundle_parakeet").unwrap();
    assert_eq!(
        db_dec.assigned_species_slug(),
        "Rose-ringed_Parakeet",
        "Species should remain Rose-ringed_Parakeet and not be changed to _No_Bird_Detected"
    );
    assert_eq!(
        db_dec.routing_tier,
        RoutingTier::ConfirmedSpecies,
        "Tier should remain ConfirmedSpecies and not be changed to NoBirdDetected"
    );
    assert!(
        !db_dec.is_user_override,
        "is_user_override should remain false"
    );
}

#[test]
fn test_reconciliation_handles_deleted_files() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("Photos");
    let trip_dir = input_dir.join("Bharatpur");
    fs::create_dir_all(&trip_dir).unwrap();

    let photo1 = trip_dir.join("IMG_0001.JPG");
    let photo2 = trip_dir.join("IMG_0002.JPG");
    let photo3 = trip_dir.join("IMG_0003.JPG");

    File::create(&photo1).unwrap().write_all(b"PHOTO1").unwrap();
    File::create(&photo2).unwrap().write_all(b"PHOTO2").unwrap();
    File::create(&photo3).unwrap().write_all(b"PHOTO3").unwrap();

    let fixture_models_dir = copy_models_fixture_to_temp(dir.path());

    // 1. Initial organize in hierarchy mode
    let org_output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            input_dir.to_str().unwrap(),
            "--mode",
            "hierarchy",
            "--models-dir",
            fixture_models_dir.to_str().unwrap(),
            "--no-prompt",
        ])
        .output()
        .expect("initial organize failed");
    assert!(
        org_output.status.success(),
        "initial organize should succeed"
    );

    let output_dir = input_dir.join("birds_hierarchy");
    let db_path = output_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    assert!(db_path.exists());

    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let initial_map = db.get_existing_bundle_map().unwrap();
    assert_eq!(initial_map.len(), 3, "All 3 bundles recorded initially");

    // 2. Delete IMG_0002.JPG completely from source disk
    fs::remove_file(&photo2).expect("remove photo2");

    // Also remove the corresponding hardlink for IMG_0002 in birds_hierarchy so disk state is clean
    for entry in walkdir::WalkDir::new(&output_dir).into_iter().flatten() {
        if entry.file_type().is_file() {
            let fname = entry.file_name().to_string_lossy();
            if fname.contains("IMG_0002") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    // 3. User manually moves IMG_0001 into a new species folder: birds_hierarchy/Mallard/
    let mut moved_img_0001 = false;
    let target_mallard_dir = output_dir.join("Mallard");
    fs::create_dir_all(&target_mallard_dir).unwrap();

    for entry in walkdir::WalkDir::new(&output_dir).into_iter().flatten() {
        if entry.file_type().is_file() {
            let fname = entry.file_name().to_string_lossy();
            if fname.contains("IMG_0001") && !entry.path().starts_with(&target_mallard_dir) {
                let dest = target_mallard_dir.join(entry.file_name());
                fs::rename(entry.path(), &dest).unwrap();
                moved_img_0001 = true;
                break;
            }
        }
    }
    assert!(moved_img_0001, "IMG_0001 should have been found and moved");

    // 4. Re-run organize
    let rerun_output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            input_dir.to_str().unwrap(),
            "--mode",
            "hierarchy",
            "--models-dir",
            fixture_models_dir.to_str().unwrap(),
            "--no-prompt",
        ])
        .output()
        .expect("rerun organize failed");

    let stdout_str = String::from_utf8_lossy(&rerun_output.stdout);
    let stderr_str = String::from_utf8_lossy(&rerun_output.stderr);
    assert!(
        rerun_output.status.success(),
        "rerun organize must succeed. stderr: {}\nstdout: {}",
        stderr_str,
        stdout_str
    );

    // 5. Verify reconciliation results:
    // IMG_0001 was reconciled to Mallard override
    let updated_map = db.get_existing_bundle_map().unwrap();
    let (dec1, _) = updated_map
        .by_id
        .values()
        .find(|(_, b)| b.original_stem == "IMG_0001")
        .expect("IMG_0001 must exist in manifest");
    assert_eq!(dec1.assigned_species_slug(), "Mallard");
    assert!(dec1.is_user_override);

    // 6. Verify bird_catalog.html reflects surviving files:
    // It contains IMG_0001 and IMG_0003, and does NOT contain IMG_0002
    let catalog_path = output_dir.join("bird_catalog.html");
    assert!(catalog_path.exists(), "bird_catalog.html must exist");
    let catalog_html = fs::read_to_string(&catalog_path).unwrap();

    assert!(
        catalog_html.contains("IMG_0001"),
        "catalog must contain surviving IMG_0001"
    );
    assert!(
        catalog_html.contains("IMG_0003"),
        "catalog must contain surviving IMG_0003"
    );
    assert!(
        !catalog_html.contains("IMG_0002"),
        "catalog must NOT contain deleted IMG_0002"
    );

    // Also verify manifest purge/prune of deleted bundles if prune logic is in place
    assert!(
        updated_map
            .get_by_portable_key("Bharatpur", "IMG_0002")
            .is_none(),
        "Deleted bundle IMG_0002 should be pruned from manifest"
    );
}

#[test]
fn test_reconcile_inplace_manual_two_level_rename_and_legacy_promotion() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("photos");
    let db_path = input_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");

    fs::create_dir_all(&input_dir).unwrap();

    let file_bird = input_dir.join("DSC_0042.CR2");
    let file_mammal = input_dir.join("DSC_0105.CR2");
    {
        let mut f1 = File::create(&file_bird).unwrap();
        f1.write_all(b"bird-raw").unwrap();
        let mut f2 = File::create(&file_mammal).unwrap();
        f2.write_all(b"mammal-raw").unwrap();
    }

    let ino_bird = fs::metadata(&file_bird).unwrap().ino();
    let ino_mammal = fs::metadata(&file_mammal).unwrap().ino();

    let bundle_bird = AssetBundle {
        bundle_id: "bundle_bird_0042".to_string(),
        primary_image: file_bird.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        source_inode: ino_bird,
        capture_timestamp_ms: None,
        gps_coords: None,
        original_stem: "DSC_0042".to_string(),
        trip_folder_name: "trip".to_string(),
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("DSC_0042.CR2")),
    };

    let bundle_mammal = AssetBundle {
        bundle_id: "bundle_mammal_0105".to_string(),
        primary_image: file_mammal.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        source_inode: ino_mammal,
        capture_timestamp_ms: None,
        gps_coords: None,
        original_stem: "DSC_0105".to_string(),
        trip_folder_name: "trip".to_string(),
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("DSC_0105.CR2")),
    };

    let dec_bird = BundleDecision {
        bundle_id: "bundle_bird_0042".to_string(),
        burst_id: None,
        detection_confidence: 0.90,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.70,
        final_confidence: 0.70,
        classification: avicull::types::Classification::from_slug("Common_Kingfisher"),
        routing_tier: RoutingTier::NeedsReview,
        is_user_override: false,
        review_state: Default::default(),
    };

    let dec_mammal = BundleDecision {
        bundle_id: "bundle_mammal_0105".to_string(),
        burst_id: None,
        detection_confidence: 0.90,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.70,
        final_confidence: 0.70,
        classification: avicull::types::Classification::from_slug("Indian_Palm_Squirrel"),
        routing_tier: RoutingTier::NeedsReview,
        is_user_override: false,
        review_state: Default::default(),
    };

    let run_id = "run-reconcile-two-level";
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(run_id, &input_dir, &input_dir, false, "{}")
        .unwrap();
    db.record_run("run_init", &dir, &dir, false, "{}").unwrap();
    db.record_bundles(
        run_id,
        &[dec_bird.clone(), dec_mammal.clone()],
        &[bundle_bird, bundle_mammal],
    )
    .unwrap();
    db.insert_bundle_decision(&dec_bird, &AssetCategory::Bird, None)
        .unwrap();
    db.insert_bundle_decision(&dec_mammal, &AssetCategory::Mammalia, None)
        .unwrap();

    // 1. User renames DSC_0042 to 2-level Bird name with date & location
    let renamed_bird =
        input_dir.join("DSC_0042_Bird_white-throated_kingfisher_20261102_Western_Ghats.CR2");
    fs::rename(&file_bird, &renamed_bird).unwrap();

    // 2. User renames DSC_0105 to 2-level Mammalia name
    let renamed_mammal =
        input_dir.join("DSC_0105_Mammalia_malabar_giant_squirrel_20261102_Western_Ghats.CR2");
    fs::rename(&file_mammal, &renamed_mammal).unwrap();

    // 3. Reconcile in-place renames
    let mut map = db.get_existing_bundle_map().unwrap();
    let reconciled_count = reconcile_inplace_manual_renames(&input_dir, &db, &mut map).unwrap();
    assert_eq!(reconciled_count, 2);

    // Verify bird update
    let (mem_dec_bird, _) = map.get("bundle_bird_0042").unwrap();
    assert_eq!(
        mem_dec_bird.assigned_species_slug(),
        "white-throated_kingfisher"
    );
    assert_eq!(mem_dec_bird.routing_tier, RoutingTier::ConfirmedSpecies);
    assert!(mem_dec_bird.is_user_override);

    // Verify mammal update
    let (mem_dec_mammal, _) = map.get("bundle_mammal_0105").unwrap();
    assert_eq!(
        mem_dec_mammal.assigned_species_slug(),
        "malabar_giant_squirrel"
    );
    assert_eq!(mem_dec_mammal.routing_tier, RoutingTier::ConfirmedSpecies);
    assert!(mem_dec_mammal.is_user_override);

    // Verify SQLite database has category = 'Mammalia', NOT 'Bird'!
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let cat: String = conn
        .query_row(
            "SELECT category FROM bundles WHERE bundle_id = 'bundle_mammal_0105'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        cat, "Mammalia",
        "SQLite bundles category must be Mammalia, never Bird"
    );

    let dec_cat: String = conn
        .query_row(
            "SELECT category FROM bundle_decisions WHERE bundle_id = 'bundle_mammal_0105'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        dec_cat, "Mammalia",
        "SQLite bundle_decisions category must be Mammalia, never Bird"
    );
}

#[test]
fn test_apply_bundle_correction_rejects_or_corrects_non_bird_assigned_to_bird() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();

    let run_id = "run_corr_test";
    db.record_run(run_id, dir.path(), dir.path(), false, "{}")
        .unwrap();

    let img_path = dir.path().join("IMG_9999.JPG");
    std::fs::File::create(&img_path)
        .unwrap()
        .write_all(b"fake")
        .unwrap();

    let bundle = AssetBundle {
        bundle_id: "b_corr_1".to_string(),
        source_inode: 9999,
        trip_folder_name: "test".to_string(),
        original_stem: "IMG_9999".to_string(),
        primary_image: img_path.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("IMG_9999.JPG")),
    };

    let decision = BundleDecision {
        bundle_id: "b_corr_1".to_string(),
        burst_id: None,
        detection_confidence: 0.9,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.9,
        final_confidence: 0.9,
        classification: avicull::types::Classification::from_slug("House_Sparrow"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    db.record_bundles(run_id, &[decision], &[bundle]).unwrap();

    // Attempt to correct to "Sacred_Lotus" under "Bird" category
    let res = avicull::organizer::correct::apply_bundle_correction_with_category(
        &db,
        dir.path(),
        OrganizationMode::InPlaceFileRenameToDescriptiveNames,
        "IMG_9999",
        "Bird",
        "Sacred_Lotus",
        None,
        false,
    )
    .unwrap();

    assert_eq!(res.len(), 1);
    let (updated_dec, _) = &res[0];

    // Must NEVER resolve to Bird for a non-bird!
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let cat_in_bundles: String = conn
        .query_row(
            "SELECT category FROM bundles WHERE bundle_id = 'b_corr_1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(
        cat_in_bundles, "Bird",
        "Sacred Lotus must NEVER be recorded as Bird in bundles"
    );
    assert_eq!(
        cat_in_bundles, "No_Subject_Detected",
        "Sacred Lotus must be corrected to No_Subject_Detected"
    );
    assert_eq!(
        updated_dec.routing_tier,
        RoutingTier::NoBirdDetected,
        "Routing tier must be NoBirdDetected"
    );
}

#[test]
fn test_apply_bundle_correction_with_botanical_category_normalizes_to_no_subject_detected() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir
        .path()
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let db = ManifestDb::open_or_create(&db_path).unwrap();

    let run_id = "run_botanical_cat_test";
    db.record_run(run_id, dir.path(), dir.path(), false, "{}")
        .unwrap();

    let img_path = dir.path().join("IMG_8888.JPG");
    File::create(&img_path)
        .unwrap()
        .write_all(b"fake img")
        .unwrap();
    let meta = fs::metadata(&img_path).unwrap();
    let ino = meta.ino();

    let bundle = AssetBundle {
        bundle_id: "b_botanical_1".to_string(),
        source_inode: ino,
        trip_folder_name: "photos".to_string(),
        original_stem: "IMG_8888".to_string(),
        primary_image: img_path.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("IMG_8888.JPG")),
    };

    let decision = BundleDecision {
        bundle_id: "b_botanical_1".to_string(),
        burst_id: None,
        detection_confidence: 0.9,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.9,
        final_confidence: 0.9,
        classification: avicull::types::Classification::from_slug("House_Sparrow"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    db.record_bundles(run_id, &[decision], &[bundle]).unwrap();

    let res = avicull::organizer::correct::apply_bundle_correction_with_category(
        &db,
        dir.path(),
        OrganizationMode::InPlaceFileRenameToDescriptiveNames,
        "IMG_8888",
        "Botanical",
        "Lotus",
        None,
        false,
    )
    .unwrap();

    assert_eq!(res.len(), 1);
    let (updated_dec, _) = &res[0];

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let cat_in_bundles: String = conn
        .query_row(
            "SELECT category FROM bundles WHERE bundle_id = 'b_botanical_1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        cat_in_bundles, "No_Subject_Detected",
        "Category 'Botanical' must normalize to No_Subject_Detected"
    );
    assert_eq!(updated_dec.routing_tier, RoutingTier::NoBirdDetected);
}

#[test]
fn test_reconcile_manual_disk_moves_never_resolves_botanical_or_non_bird_to_bird() {
    let dir = tempdir().unwrap();
    let output_root = dir.path().join("birds_hierarchy");
    let botanical_dir = output_root.join("Bird/Sacred_Lotus");
    fs::create_dir_all(&botanical_dir).unwrap();

    let img_path = botanical_dir.join("IMG_1001.JPG");
    File::create(&img_path)
        .unwrap()
        .write_all(b"fake img")
        .unwrap();
    let meta = fs::metadata(&img_path).unwrap();
    let ino = meta.ino();

    let db_path = output_root
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let db = ManifestDb::open_or_create(&db_path).unwrap();

    let run_id = "run_disk_move_test";
    db.record_run(run_id, &output_root, &output_root, false, "{}")
        .unwrap();

    let bundle = AssetBundle {
        bundle_id: "b_disk_1".to_string(),
        source_inode: ino,
        trip_folder_name: "photos".to_string(),
        original_stem: "IMG_1001".to_string(),
        primary_image: img_path.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("Bird/Sacred_Lotus/IMG_1001.JPG")),
    };

    let decision = BundleDecision {
        bundle_id: "b_disk_1".to_string(),
        burst_id: None,
        detection_confidence: 0.0,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.0,
        final_confidence: 0.9,
        classification: avicull::types::Classification::from_slug("House_Sparrow"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    db.record_bundles(run_id, &[decision], &[bundle]).unwrap();

    let mut existing_bundle_map = db.get_existing_bundle_map().unwrap();
    let _reconciled =
        reconcile_manual_disk_moves(&output_root, &db, &mut existing_bundle_map).unwrap();

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let cat_in_db: String = conn
        .query_row(
            "SELECT category FROM bundles WHERE bundle_id = 'b_disk_1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(
        cat_in_db, "Bird",
        "Sacred_Lotus in Bird/ folder must NEVER be recognized as Bird"
    );
    assert_eq!(
        cat_in_db, "No_Subject_Detected",
        "Sacred_Lotus must resolve to No_Subject_Detected"
    );
}

#[test]
fn test_reconcile_manual_needs_review_removal_sets_human_validated() {
    let temp = tempdir().unwrap();
    let input_dir = temp.path().join("photos");
    fs::create_dir_all(&input_dir).unwrap();

    let new_path = input_dir.join("DSC_0042_Bird_Painted_Stork_20251002.NEF");
    fs::write(&new_path, b"raw nef").unwrap();
    let ino = fs::metadata(&new_path).unwrap().ino();

    let db_path = input_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let run_id = "run_reconcile_val";
    db.record_run(run_id, &input_dir, &input_dir, false, "{}")
        .unwrap();

    let old_path = input_dir.join("DSC_0042_Needs_Review_Bird_Painted_Stork_20251002.NEF");
    let bundle = AssetBundle {
        bundle_id: "b_reconcile_val".to_string(),
        source_inode: ino,
        trip_folder_name: "photos".to_string(),
        original_stem: "DSC_0042".to_string(),
        primary_image: old_path,
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1759363200000),
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from(
            "DSC_0042_Needs_Review_Bird_Painted_Stork_20251002.NEF",
        )),
    };
    let decision = BundleDecision {
        bundle_id: "b_reconcile_val".to_string(),
        burst_id: None,
        detection_confidence: 0.75,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.75,
        final_confidence: 0.75,
        classification: avicull::types::Classification::from_slug("Painted_Stork"),
        routing_tier: RoutingTier::NeedsReview,
        is_user_override: false,
        review_state: Default::default(),
    };
    db.record_bundles(run_id, &[decision], &[bundle]).unwrap();

    let mut existing_bundle_map = db.get_existing_bundle_map().unwrap();
    let reconciled = avicull::organizer::reconcile::reconcile_inplace_manual_renames(
        &input_dir,
        &db,
        &mut existing_bundle_map,
    )
    .unwrap();
    assert!(
        reconciled > 0,
        "Must reconcile manual Needs_Review_ removal"
    );

    let (updated_dec, _) = existing_bundle_map
        .get("b_reconcile_val")
        .expect("bundle in map");
    assert_eq!(updated_dec.routing_tier, RoutingTier::ConfirmedSpecies);
    assert_eq!(
        updated_dec.review_state,
        avicull::types::ReviewState::HumanValidated
    );

    let all_bundles = db.get_all_bundles(None).unwrap();
    let (db_dec, _) = all_bundles
        .iter()
        .find(|(_, b)| b.bundle_id == "b_reconcile_val")
        .expect("bundle in SQLite");
    assert_eq!(
        db_dec.review_state,
        avicull::types::ReviewState::HumanValidated
    );
}

#[test]
fn test_reconcile_inplace_manual_renames_non_hijacking_companion_and_dedups_reconciled_ids() {
    use avicull::organizer::reconcile_inplace_manual_renames;
    use avicull::{AssetBundle, BundleDecision, ManifestDb, ReviewState, RoutingTier};
    use std::os::unix::fs::MetadataExt;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("photos");
    std::fs::create_dir_all(&dir).unwrap();

    let renamed_jpg = dir.join("IMG_1_Mallard.JPG");
    let xmp_cr2 = dir.join("IMG_1.CR2.xmp");
    let xmp_jpg = dir.join("IMG_1.JPG.xmp");
    let edit_jpg = dir.join("IMG_1_edit.JPG");
    std::fs::write(&renamed_jpg, b"jpg").unwrap();
    std::fs::write(&xmp_cr2, b"xmp-cr2").unwrap();
    std::fs::write(&xmp_jpg, b"xmp-jpg").unwrap();
    std::fs::write(&edit_jpg, b"edit-jpg").unwrap();

    let db = ManifestDb::open(&tmp.path().join("manifest.sqlite")).unwrap();
    let b1 = AssetBundle {
        bundle_id: "b_img_1".to_string(),
        source_inode: std::fs::metadata(&renamed_jpg).unwrap().ino(),
        trip_folder_name: "photos".to_string(),
        original_stem: "IMG_1".to_string(),
        primary_image: dir.join("IMG_1.JPG"),
        companion_images: vec![],
        sidecar_files: vec![xmp_cr2.clone(), xmp_jpg.clone()],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };
    let b_edit = AssetBundle {
        bundle_id: "b_img_1_edit".to_string(),
        source_inode: std::fs::metadata(&edit_jpg).unwrap().ino(),
        trip_folder_name: "photos".to_string(),
        original_stem: "IMG_1_edit".to_string(),
        primary_image: edit_jpg.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };
    let mk_dec = |id: &str| BundleDecision {
        bundle_id: id.to_string(),
        burst_id: None,
        detection_confidence: 0.0,
        bbox_xyxy_norm: None,
        frame_confidence: 0.0,
        final_confidence: 0.0,
        routing_tier: RoutingTier::NeedsReview,
        classification: avicull::Classification::top_level(
            avicull::AssetCategory::NoSubjectDetected,
        ),
        top_predictions: vec![],
        review_state: ReviewState::None,
        is_user_override: false,
    };
    db.record_run("run_init", &dir, &dir, false, "{}").unwrap();
    db.record_bundles(
        "run_init",
        &[mk_dec("b_img_1"), mk_dec("b_img_1_edit")],
        &[b1, b_edit],
    )
    .unwrap();

    let mut existing = db.get_existing_bundle_map().unwrap();
    let _ = reconcile_inplace_manual_renames(&dir, &db, &mut existing).unwrap();
    assert!(
        edit_jpg.exists(),
        "IMG_1_edit.JPG must be left untouched and not hijacked"
    );
}

#[test]
fn test_reconcile_walkers_skip_catalog_directories() {
    let dir = tempdir().expect("create temp dir");
    let output_root = dir.path().join("birds_hierarchy");
    let db_path = output_root
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().unwrap()).unwrap();

    // The one real bundle, living outside every catalog directory.
    let real_dir = output_root.join("Mallard");
    fs::create_dir_all(&real_dir).unwrap();
    let real_photo = real_dir.join("DSC_0001.JPG");
    fs::write(&real_photo, b"real image bytes").unwrap();
    let real_ino = fs::metadata(&real_photo).unwrap().ino();

    // Decoys inside the catalog directories. Each carries the real bundle's
    // stem so that a walker which descends matches it to the bundle by stem,
    // and each carries a species suffix so that both walkers would classify
    // the match as a manual move away from `Mallard`.
    let decoy_stem = "DSC_0001_Northern_Pintail";
    let decoy_photo = decoy_stem.to_string() + ".JPG";
    let decoy_dirs = [
        output_root
            .join(avicull::CATALOG_FILES_DIR)
            .join("previews"),
        output_root.join(".avicull").join("previews"),
    ];
    for decoy_dir in &decoy_dirs {
        fs::create_dir_all(decoy_dir).unwrap();
        fs::write(decoy_dir.join(&decoy_photo), b"decoy image bytes").unwrap();
    }

    let bundle = AssetBundle {
        bundle_id: "DSC_0001_bundle".to_string(),
        primary_image: real_photo.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        source_inode: real_ino,
        capture_timestamp_ms: None,
        gps_coords: None,
        original_stem: "DSC_0001".to_string(),
        trip_folder_name: "trip1".to_string(),
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("Mallard/DSC_0001.JPG")),
    };

    let decision = BundleDecision {
        bundle_id: "DSC_0001_bundle".to_string(),
        burst_id: None,
        detection_confidence: 0.90,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.75,
        final_confidence: 0.75,
        classification: avicull::types::Classification::from_slug("Mallard"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let run_id = "run-walker-skip";
    db.record_run(run_id, &output_root, &output_root, false, "{}")
        .unwrap();
    db.record_bundles(
        run_id,
        std::slice::from_ref(&decision),
        std::slice::from_ref(&bundle),
    )
    .unwrap();

    // The map must be populated: both walkers early-return `Ok(0)` on an
    // empty map, which would make the assertions below vacuous.
    let mut map = db.get_existing_bundle_map().unwrap();
    assert_eq!(
        map.len(),
        1,
        "the existing bundle map must hold the seeded bundle"
    );

    let disk_move_count = reconcile_manual_disk_moves(&output_root, &db, &mut map).unwrap();
    assert_eq!(
        disk_move_count,
        0,
        "the disk-move walker must not descend into `{}` or `.avicull/`",
        avicull::CATALOG_FILES_DIR
    );

    let mut map = db.get_existing_bundle_map().unwrap();
    let inplace_count = reconcile_inplace_manual_renames(&output_root, &db, &mut map).unwrap();
    assert_eq!(
        inplace_count,
        0,
        "the in-place rename walker must not descend into `{}` or `.avicull/`",
        avicull::CATALOG_FILES_DIR
    );

    // The real bundle is untouched: no override was recorded for it.
    let fresh_map = db.get_existing_bundle_map().unwrap();
    let (db_dec, _) = fresh_map.get("DSC_0001_bundle").unwrap();
    assert_eq!(
        db_dec.assigned_species_slug(),
        "Mallard",
        "a decoy inside a catalog directory must not change the bundle's species"
    );
    assert!(
        !db_dec.is_user_override,
        "a decoy inside a catalog directory must not mark the bundle as user-overridden"
    );
}
