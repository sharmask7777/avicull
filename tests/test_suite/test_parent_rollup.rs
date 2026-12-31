//! # Integration & Unit Tests for Zero-Image-I/O Parent Rollup & SQLite Staging
//!
//! Validates:
//! - Parent rollup operates with zero image I/O (succeeds even when RAWs are chmod 000).
//! - Incremental sync records child runs and re-uses records without redundant re-import.
//! - Pruning missing/deleted child trips cleans up parent manifest and catalog.

use crate::common::make_test_organize_args;
use avicull::catalog::{CATALOG_FILES_DIR, DEFAULT_CATALOG_FILENAME};
use avicull::db::ManifestDb;
use avicull::organizer::{run_organize, run_parent_rollup};
use std::fs;
use std::path::PathBuf;
use tempfile::tempdir;

#[test]
fn test_parent_rollup_zero_image_io() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();

    // 1. Create two mock child trips
    let trip_a = root.join("Trip_A");
    let trip_b = root.join("Trip_B");
    fs::create_dir_all(&trip_a).expect("create trip_a");
    fs::create_dir_all(&trip_b).expect("create trip_b");

    let raw_a = trip_a.join("IMG_0001.CR2");
    let raw_b = trip_b.join("IMG_0002.CR2");
    fs::write(&raw_a, b"fake_cr2_payload_a").expect("write raw_a");
    fs::write(&raw_b, b"fake_cr2_payload_b").expect("write raw_b");

    // 2. Organize children individually
    let args_a = make_test_organize_args(trip_a.clone(), None, PathBuf::new());
    run_organize(&args_a).expect("organize trip_a");

    let args_b = make_test_organize_args(trip_b.clone(), None, PathBuf::new());
    run_organize(&args_b).expect("organize trip_b");

    assert!(trip_a
        .join(CATALOG_FILES_DIR)
        .join("manifest.sqlite")
        .exists());
    assert!(trip_b
        .join(CATALOG_FILES_DIR)
        .join("manifest.sqlite")
        .exists());

    // 3. Make all RAW image files completely unreadable (chmod 000 on Unix)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&raw_a, fs::Permissions::from_mode(0o000)).expect("chmod 000 raw_a");
        fs::set_permissions(&raw_b, fs::Permissions::from_mode(0o000)).expect("chmod 000 raw_b");
    }

    // 4. Run parent rollup
    let mut all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    all_args.shared.verbose = true;

    let child_dirs = vec![trip_a.clone(), trip_b.clone()];
    run_parent_rollup(&all_args, &child_dirs)
        .expect("parent rollup must succeed with zero image I/O");

    // 5. Restore permissions for tempdir cleanup on Unix
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&raw_a, fs::Permissions::from_mode(0o644));
        let _ = fs::set_permissions(&raw_b, fs::Permissions::from_mode(0o644));
    }

    // 6. Assert parent catalog.html and manifest.sqlite exist
    let parent_manifest = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let parent_catalog = root.join(DEFAULT_CATALOG_FILENAME);
    assert!(parent_manifest.exists(), "Parent manifest must exist");
    assert!(parent_catalog.exists(), "Parent catalog.html must exist");

    // Assert parent catalog HTML contains preview links with child subdirectories
    let html = fs::read_to_string(&parent_catalog).expect("read parent catalog");
    assert!(html.contains("Trip_A/avicull_catalog_files/previews/IMG_0001.webp"));
    assert!(html.contains("Trip_B/avicull_catalog_files/previews/IMG_0002.webp"));
}

#[test]
fn test_parent_rollup_incremental_sync() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();

    let trip_a = root.join("Trip_A");
    fs::create_dir_all(&trip_a).expect("create trip_a");
    fs::write(trip_a.join("IMG_0001.JPG"), b"fake_jpeg_1").expect("write img1");

    let args_a = make_test_organize_args(trip_a.clone(), None, PathBuf::new());
    run_organize(&args_a).expect("organize trip_a");

    let mut all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    all_args.shared.verbose = true;

    let child_dirs = vec![trip_a.clone()];
    run_parent_rollup(&all_args, &child_dirs).expect("first parent rollup");

    let parent_manifest = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open(&parent_manifest).expect("open parent db");

    let sync_rec = db
        .get_child_sync("Trip_A")
        .expect("get sync record")
        .expect("sync record must exist");
    assert_eq!(sync_rec.child_rel_path, "Trip_A");
    assert!(sync_rec.bundle_count >= 1);
    assert!(!sync_rec.child_last_run_id.is_empty());

    // Run second parent rollup: should succeed and keep synced records
    drop(db);
    run_parent_rollup(&all_args, &child_dirs).expect("second parent rollup");

    let db2 = ManifestDb::open(&parent_manifest).expect("open parent db after second rollup");
    let sync_rec2 = db2
        .get_child_sync("Trip_A")
        .expect("get sync record")
        .expect("sync record must exist");
    assert_eq!(sync_rec2.child_last_run_id, sync_rec.child_last_run_id);
    assert_eq!(sync_rec2.bundle_count, sync_rec.bundle_count);
}

#[test]
fn test_parent_rollup_prunes_deleted_child() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();

    let trip_a = root.join("Trip_A");
    let trip_b = root.join("Trip_B");
    fs::create_dir_all(&trip_a).expect("create trip_a");
    fs::create_dir_all(&trip_b).expect("create trip_b");
    fs::write(trip_a.join("IMG_0001.JPG"), b"fake_jpeg_1").expect("write img1");
    fs::write(trip_b.join("IMG_0002.JPG"), b"fake_jpeg_2").expect("write img2");

    let args_a = make_test_organize_args(trip_a.clone(), None, PathBuf::new());
    run_organize(&args_a).expect("organize trip_a");
    let args_b = make_test_organize_args(trip_b.clone(), None, PathBuf::new());
    run_organize(&args_b).expect("organize trip_b");

    let mut all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    all_args.shared.verbose = true;

    let child_dirs_initial = vec![trip_a.clone(), trip_b.clone()];
    run_parent_rollup(&all_args, &child_dirs_initial).expect("initial rollup");

    let parent_manifest = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open(&parent_manifest).expect("open parent db");
    assert!(db.get_child_sync("Trip_A").expect("sync").is_some());
    assert!(db.get_child_sync("Trip_B").expect("sync").is_some());
    let bundles_initial = db.get_all_bundles(None).expect("get bundles");
    assert_eq!(bundles_initial.len(), 2);
    drop(db);

    // Remove trip_b from disk
    fs::remove_dir_all(&trip_b).expect("remove trip_b");

    // Run parent rollup with only remaining child dirs
    let child_dirs_remaining = vec![trip_a.clone()];
    run_parent_rollup(&all_args, &child_dirs_remaining).expect("rollup after trip_b deleted");

    let db2 = ManifestDb::open(&parent_manifest).expect("open parent db after deletion");
    assert!(db2.get_child_sync("Trip_A").expect("sync").is_some());
    assert!(
        db2.get_child_sync("Trip_B").expect("sync").is_none(),
        "Trip_B sync record must be pruned"
    );

    let bundles_after = db2.get_all_bundles(None).expect("get bundles");
    assert_eq!(
        bundles_after.len(),
        1,
        "Only Trip_A bundles must remain in parent DB"
    );
    assert_eq!(bundles_after[0].1.trip_folder_name, "Trip_A");

    // Parent catalog HTML must not contain Trip_B
    let html =
        fs::read_to_string(root.join(DEFAULT_CATALOG_FILENAME)).expect("read parent catalog");
    assert!(html.contains("Trip_A/avicull_catalog_files/previews/IMG_0001.webp"));
    assert!(!html.contains("Trip_B/avicull_catalog_files/previews/IMG_0002.webp"));
}

#[test]
fn test_parent_rollup_preserves_nested_subdirectories_and_heals_missing_bundles() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();

    // Create a trip directory with nested subfolders (common in real photography archives)
    let trip = root.join("Trip_2025");
    let sub1 = trip.join("Safari_Day1");
    let sub2 = trip.join("Safari_Day2");
    fs::create_dir_all(&sub1).expect("create sub1");
    fs::create_dir_all(&sub2).expect("create sub2");
    fs::write(sub1.join("IMG_0101.JPG"), b"fake_jpeg_101").expect("write img101");
    fs::write(sub2.join("IMG_0102.JPG"), b"fake_jpeg_102").expect("write img102");

    let args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    run_organize(&args).expect("organize trip");

    let mut all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    all_args.shared.verbose = true;

    let child_dirs = vec![trip.clone()];
    run_parent_rollup(&all_args, &child_dirs).expect("first parent rollup");

    let parent_manifest = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open(&parent_manifest).expect("open parent db");

    let bundles = db.get_all_bundles(None).expect("get bundles");
    assert_eq!(
        bundles.len(),
        2,
        "Parent DB must retain all bundles from nested subdirectories, not prune them!"
    );
    drop(db);

    // Now simulate the corruption/desync: simulate that bundles were cleared or lost,
    // but parent_child_sync still has child_last_run_id recorded.
    {
        let conn = rusqlite::Connection::open(&parent_manifest).expect("open raw sqlite conn");
        conn.execute("DELETE FROM bundles", [])
            .expect("delete bundles");
    }

    // Verify bundles are indeed 0
    {
        let db = ManifestDb::open(&parent_manifest).expect("open parent db");
        let bundles_empty = db.get_all_bundles(None).expect("get bundles");
        assert_eq!(bundles_empty.len(), 0);
    }

    // Run parent rollup again WITHOUT --force: it must detect the missing bundles and self-heal!
    run_parent_rollup(&all_args, &child_dirs).expect("parent rollup self-healing pass");

    let db_healed = ManifestDb::open(&parent_manifest).expect("open healed parent db");
    let healed_bundles = db_healed.get_all_bundles(None).expect("get healed bundles");
    assert_eq!(
        healed_bundles.len(),
        2,
        "Parent rollup must automatically self-heal and re-import missing bundles without --force!"
    );
}

#[test]
fn test_parent_rollup_catalog_relative_path_matches_manifest_and_preserves_mode() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();

    let trip = root.join("Trip_2025");
    let nested = trip.join("processed");
    fs::create_dir_all(&nested).expect("create nested processed dir");
    fs::write(nested.join("IMG_0101.JPG"), b"fake_jpeg_101").expect("write img101");

    let mut args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    args.mode = avicull::types::OrganizationMode::InPlaceRename;
    run_organize(&args).expect("organize trip in-place-rename");

    let mut all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    all_args.mode = avicull::types::OrganizationMode::InPlaceRename;
    run_parent_rollup(&all_args, &[trip]).expect("run parent rollup");

    let parent_manifest = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open(&parent_manifest).expect("open parent db");

    assert_eq!(
        db.get_latest_run_mode().expect("get latest run mode"),
        Some(avicull::types::OrganizationMode::InPlaceRename),
        "Parent rollup manifest must preserve child run mode"
    );

    let html = fs::read_to_string(root.join(DEFAULT_CATALOG_FILENAME)).expect("read catalog.html");
    let start_marker = "<script id=\"catalog-data\" type=\"application/json\">";
    let start = html
        .find(start_marker)
        .expect("catalog-data script tag present")
        + start_marker.len();
    let end = html[start..]
        .find("</script>")
        .expect("catalog-data closing tag present")
        + start;
    let payload: serde_json::Value =
        serde_json::from_str(&html[start..end]).expect("parse catalog-data json");
    let item = payload["items"][0].clone();

    let rel_path = item["relative_path"]
        .as_str()
        .expect("item must have relative_path");
    assert_eq!(
        rel_path, "Trip_2025/processed/IMG_0101.JPG",
        "Parent rollup relative_path must preserve nested subdirectory segments"
    );
    assert_eq!(
        item["subdirectory"].as_str(),
        Some("Trip_2025/processed"),
        "Parent rollup subdirectory must preserve nested subdirectory segments"
    );
    assert_eq!(
        item["preview_url"].as_str(),
        Some("Trip_2025/avicull_catalog_files/previews/IMG_0101.webp"),
        "Parent rollup preview_url must still resolve to top-level child trip previews"
    );
    assert!(
        db.find_bundle_by_query(rel_path)
            .expect("query bundle by catalog relative_path")
            .is_some(),
        "catalog relative_path '{rel_path}' must resolve unambiguously in parent manifest.sqlite"
    );
}

#[test]
fn test_parent_rollup_hierarchy_mode_preserves_nested_relative_path() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();

    let trip = root.join("Trip_2025");
    let nested = trip.join("processed");
    fs::create_dir_all(&nested).expect("create nested processed dir");
    fs::write(nested.join("IMG_0102.JPG"), b"fake_jpeg_102").expect("write img102");

    let out_root = root.join("birds_hierarchy");
    let mut args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    args.mode = avicull::types::OrganizationMode::HierarchicalHardlinkHierarchy;
    args.output = Some(out_root.join("Trip_2025"));
    run_organize(&args).expect("organize trip in hierarchy mode");

    let mut all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    all_args.mode = avicull::types::OrganizationMode::HierarchicalHardlinkHierarchy;
    all_args.output = Some(out_root.clone());
    run_parent_rollup(&all_args, &[trip]).expect("run hierarchy parent rollup");

    let parent_manifest = out_root.join(".avicull").join("manifest.sqlite");
    let parent_manifest = if parent_manifest.exists() {
        parent_manifest
    } else {
        out_root.join(CATALOG_FILES_DIR).join("manifest.sqlite")
    };
    let db = ManifestDb::open(&parent_manifest).expect("open parent hierarchy db");

    let html = fs::read_to_string(out_root.join(DEFAULT_CATALOG_FILENAME))
        .expect("read hierarchy catalog.html");
    let start_marker = "<script id=\"catalog-data\" type=\"application/json\">";
    let start = html
        .find(start_marker)
        .expect("catalog-data script tag present")
        + start_marker.len();
    let end = html[start..]
        .find("</script>")
        .expect("catalog-data closing tag present")
        + start;
    let payload: serde_json::Value =
        serde_json::from_str(&html[start..end]).expect("parse catalog-data json");
    let item = payload["items"][0].clone();

    let rel_path = item["relative_path"]
        .as_str()
        .expect("item must have relative_path");
    assert_eq!(
        rel_path, "Trip_2025/processed/IMG_0102.JPG",
        "Hierarchy parent rollup relative_path must preserve nested subdirectory segments"
    );
    assert!(
        db.find_bundle_by_query(rel_path)
            .expect("query bundle by catalog relative_path")
            .is_some(),
        "catalog relative_path '{rel_path}' must resolve unambiguously in hierarchy parent manifest.sqlite"
    );
}

#[test]
fn test_parent_rollup_resyncs_after_child_correction() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();

    let trip = root.join("Trip_A");
    fs::create_dir_all(&trip).expect("create trip");
    fs::write(trip.join("IMG_0001.JPG"), b"fake_jpeg_1").expect("write img1");

    let args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    run_organize(&args).expect("organize trip");

    let all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    let child_dirs = vec![trip.clone()];
    run_parent_rollup(&all_args, &child_dirs).expect("initial parent rollup");

    // Apply a human override inside the child manifest without creating a new run_id
    let child_manifest = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let child_db = ManifestDb::open(&child_manifest).expect("open child db");
    let (_, bundle) = child_db
        .get_all_bundles(None)
        .expect("list child bundles")
        .pop()
        .expect("child must have 1 bundle");
    let run_id_before = child_db.get_latest_run_id().expect("latest run id");
    child_db
        .update_bundle_override_with_category(
            &bundle.bundle_id,
            "Bird",
            "Indian_Golden_Oriole",
            avicull::types::RoutingTier::ConfirmedSpecies,
            1.0,
            avicull::types::ReviewState::HumanCorrected,
        )
        .expect("apply child override");
    let run_id_after = child_db.get_latest_run_id().expect("latest run id");
    assert_eq!(run_id_before, run_id_after);
    drop(child_db);

    // Re-run parent rollup WITHOUT --force: it must detect the child override and resync
    run_parent_rollup(&all_args, &child_dirs).expect("second parent rollup");

    let parent_manifest = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let parent_db = ManifestDb::open(&parent_manifest).expect("open parent db");
    let (parent_dec, _) = parent_db
        .get_all_bundles(None)
        .expect("list parent bundles")
        .pop()
        .expect("parent must have 1 bundle");
    assert_eq!(
        parent_dec.assigned_species_slug(),
        "Indian_Golden_Oriole",
        "Parent rollup must resync after in-place child override even when run_id is unchanged"
    );
    assert!(
        parent_dec.is_human_reviewed(),
        "Parent rollup must preserve child human review state"
    );
}

#[test]
fn test_parent_rollup_resyncs_after_child_validation() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();

    let trip = root.join("Trip_Val");
    fs::create_dir_all(&trip).expect("create trip");
    fs::write(trip.join("IMG_0001.JPG"), b"fake_jpeg_val").expect("write img1");

    let args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    run_organize(&args).expect("organize trip");

    let all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    let child_dirs = vec![trip.clone()];
    run_parent_rollup(&all_args, &child_dirs).expect("initial parent rollup");

    let child_manifest = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let child_db = ManifestDb::open(&child_manifest).expect("open child db");
    let (_, bundle) = child_db
        .get_all_bundles(None)
        .expect("list child bundles")
        .pop()
        .expect("child must have 1 bundle");
    child_db
        .validate_bundle(
            &bundle.bundle_id,
            avicull::types::RoutingTier::ConfirmedSpecies,
        )
        .expect("validate child bundle");
    drop(child_db);

    run_parent_rollup(&all_args, &child_dirs).expect("second parent rollup");

    let parent_manifest = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let parent_db = ManifestDb::open(&parent_manifest).expect("open parent db");
    let (parent_dec, _) = parent_db
        .get_all_bundles(None)
        .expect("list parent bundles")
        .pop()
        .expect("parent must have 1 bundle");
    assert_eq!(
        parent_dec.review_state,
        avicull::types::ReviewState::HumanValidated
    );
    assert!(parent_dec.is_human_reviewed());
}

#[test]
fn test_parent_rollup_resyncs_from_legacy_mtime_sync_record() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();

    let trip = root.join("Trip_Legacy");
    fs::create_dir_all(&trip).expect("create trip");
    fs::write(trip.join("IMG_0001.JPG"), b"fake_jpeg_leg").expect("write img1");

    let args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    run_organize(&args).expect("organize trip");

    let all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    let child_dirs = vec![trip.clone()];
    run_parent_rollup(&all_args, &child_dirs).expect("initial parent rollup");

    // Simulate a legacy parent_child_sync row holding a Unix timestamp in deep_mtime_secs
    let parent_manifest = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    {
        let conn = rusqlite::Connection::open(&parent_manifest).expect("open raw parent db");
        conn.execute(
            "UPDATE parent_child_sync SET deep_mtime_secs = 1730000000 WHERE child_rel_path = 'Trip_Legacy'",
            [],
        )
        .expect("overwrite legacy deep_mtime_secs");
    }

    let child_manifest = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let child_db = ManifestDb::open(&child_manifest).expect("open child db");
    let (_, bundle) = child_db
        .get_all_bundles(None)
        .expect("list child bundles")
        .pop()
        .expect("child must have 1 bundle");
    child_db
        .update_bundle_override_with_category(
            &bundle.bundle_id,
            "Bird",
            "Shikra",
            avicull::types::RoutingTier::ConfirmedSpecies,
            1.0,
            avicull::types::ReviewState::HumanCorrected,
        )
        .expect("override child bundle");
    drop(child_db);

    run_parent_rollup(&all_args, &child_dirs).expect("rollup upgrades legacy sync");

    let parent_db = ManifestDb::open(&parent_manifest).expect("open parent db");
    let (parent_dec, _) = parent_db
        .get_all_bundles(None)
        .expect("list parent bundles")
        .pop()
        .expect("parent must have 1 bundle");
    assert_eq!(parent_dec.assigned_species_slug(), "Shikra");
    assert!(parent_dec.is_human_reviewed());
}

#[test]
fn test_parent_rollup_skips_empty_stray_child_manifest_without_shadowing_ops() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();

    let stray_dir = root.join("Stray");
    let stray_db_path = stray_dir.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    fs::create_dir_all(stray_db_path.parent().expect("parent")).expect("mkdir stray");
    let _stray_db = ManifestDb::open_or_create(&stray_db_path).expect("create empty stray db");

    // Seed parent manifest with an existing renamed bundle under Stray/
    let parent_manifest = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    fs::create_dir_all(parent_manifest.parent().expect("parent")).expect("mkdir parent");
    let parent_db = ManifestDb::open_or_create(&parent_manifest).expect("create parent db");
    let orig_path = stray_dir.join("DSC_0001.JPG");
    let renamed_path = stray_dir.join("DSC_0001_Bird_Shikra_20261229.JPG");
    fs::write(&renamed_path, b"fake_jpeg").expect("write renamed img");

    let bundle = avicull::types::AssetBundle {
        bundle_id: "bundle_stray_parent_1".into(),
        source_inode: 4242,
        trip_folder_name: "Stray".into(),
        original_stem: "DSC_0001".into(),
        primary_image: orig_path.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1730000000000),
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("Stray/DSC_0001.JPG")),
    };
    let dec = avicull::types::BundleDecision {
        bundle_id: "bundle_stray_parent_1".into(),
        burst_id: None,
        detection_confidence: 0.99,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 1.0,
        final_confidence: 1.0,
        classification: avicull::types::Classification::granular(
            avicull::types::AssetCategory::Bird,
            "Shikra",
        ),
        routing_tier: avicull::types::RoutingTier::ConfirmedSpecies,
        is_user_override: true,
        review_state: avicull::types::ReviewState::HumanCorrected,
    };
    parent_db
        .record_run("parent_run_1", ".", ".", false, "{}")
        .expect("record run");
    parent_db
        .record_bundle("parent_run_1", &bundle, &dec)
        .expect("record bundle");
    parent_db
        .record_inplace_rename_for_bundle(
            "parent_run_1",
            Some(&bundle.bundle_id),
            &orig_path,
            &renamed_path,
        )
        .expect("record rename op");
    parent_db
        .complete_run("parent_run_1")
        .expect("complete run");
    drop(parent_db);

    let mut all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    all_args.mode = avicull::types::OrganizationMode::InPlaceRename;
    run_parent_rollup(&all_args, &[stray_dir]).expect("run parent rollup");

    let html = fs::read_to_string(root.join(DEFAULT_CATALOG_FILENAME)).expect("read catalog");
    assert!(
        html.contains("DSC_0001_Bird_Shikra_20261229.JPG"),
        "Empty stray child manifest must not shadow surviving parent rename operations"
    );
}
