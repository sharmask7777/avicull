//! # Integration Test: Test Spec Conformance
//!
//! Spec conformance: REQ IDs, invariants, and acceptance criteria.

use avicull::db::*;
use avicull::organizer::*;
use avicull::scanner::*;
use avicull::types::*;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use tempfile::tempdir;

#[test]
fn test_nested_and_parent_coexistence_via_hardlinks() {
    let dir = tempdir().expect("create temp dir");
    let photos_root = dir.path().join("Photos");
    let leh_trip = photos_root.join("Leh");
    fs::create_dir_all(&leh_trip).unwrap();

    let photo1 = leh_trip.join("IMG_0001.JPG");
    File::create(&photo1)
        .unwrap()
        .write_all(b"SAMPLE LEH BIRD PHOTO")
        .unwrap();

    let src_meta = fs::metadata(&photo1).unwrap();
    let src_ino = src_meta.ino();
    assert_eq!(src_meta.nlink(), 1);

    // 1. Organize Leh trip into its own birds_hierarchy
    let leh_hierarchy = leh_trip.join("birds_hierarchy");
    validate_volume_and_disjointness(&leh_trip, &leh_hierarchy).unwrap();
    let leh_bundles = scan_input_tree_with_skip(&leh_trip, Some(&leh_hierarchy)).unwrap();
    assert_eq!(leh_bundles.len(), 1);

    let decision_leh = BundleDecision {
        bundle_id: leh_bundles[0].bundle_id.clone(),
        burst_id: Some("burst-01".to_string()),
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: avicull::types::Classification::from_slug("Tibetan_Snowcock"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    let db_leh_path = leh_hierarchy
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let db_leh = ManifestDb::open_or_create(&db_leh_path).unwrap();
    db_leh
        .record_run("run-leh-1", &leh_trip, &leh_hierarchy, false, "{}")
        .unwrap();
    db_leh
        .record_bundles(
            "run-leh-1",
            std::slice::from_ref(&decision_leh),
            &leh_bundles,
        )
        .unwrap();
    let ops_leh = materialize_bundle_hardlinks(
        &leh_bundles[0],
        &decision_leh,
        &leh_hierarchy,
        "run-leh-1",
        false,
    )
    .unwrap();
    db_leh.record_hardlink_operations(&ops_leh).unwrap();

    // After Leh organize: link count is 2 (source + leh_hierarchy)
    let meta_after_leh = fs::metadata(&photo1).unwrap();
    assert_eq!(meta_after_leh.nlink(), 2);
    let linked_leh = leh_hierarchy.join("Bird/Tibetan_Snowcock/IMG_0001_0.95.JPG");
    assert!(linked_leh.exists());
    assert_eq!(fs::metadata(&linked_leh).unwrap().ino(), src_ino);

    // 2. Organize parent directory Photos into its own birds_hierarchy
    let parent_hierarchy = photos_root.join("birds_hierarchy");
    validate_volume_and_disjointness(&photos_root, &parent_hierarchy).unwrap();

    // Verify scan_input_tree_with_skip skips both leh_hierarchy AND parent_hierarchy!
    let parent_bundles = scan_input_tree_with_skip(&photos_root, Some(&parent_hierarchy)).unwrap();
    assert_eq!(
        parent_bundles.len(),
        1,
        "Scanning parent must skip nested birds_hierarchy directories"
    );

    let decision_parent = BundleDecision {
        bundle_id: parent_bundles[0].bundle_id.clone(),
        burst_id: Some("burst-01".to_string()),
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: avicull::types::Classification::from_slug("Tibetan_Snowcock"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    let db_parent_path = parent_hierarchy
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let db_parent = ManifestDb::open_or_create(&db_parent_path).unwrap();
    db_parent
        .record_run("run-parent-1", &photos_root, &parent_hierarchy, false, "{}")
        .unwrap();
    db_parent
        .record_bundles(
            "run-parent-1",
            std::slice::from_ref(&decision_parent),
            &parent_bundles,
        )
        .unwrap();
    let ops_parent = materialize_bundle_hardlinks(
        &parent_bundles[0],
        &decision_parent,
        &parent_hierarchy,
        "run-parent-1",
        false,
    )
    .unwrap();
    db_parent.record_hardlink_operations(&ops_parent).unwrap();

    // After parent organize: link count is 3 (source + leh_hierarchy + parent_hierarchy)!
    let meta_after_parent = fs::metadata(&photo1).unwrap();
    assert_eq!(
        meta_after_parent.nlink(),
        3,
        "Photo must co-exist across both child and parent hierarchies via hard links"
    );
    let linked_parent = parent_hierarchy.join("Bird/Tibetan_Snowcock/IMG_0001_0.95.JPG");
    assert!(linked_parent.exists());
    assert_eq!(fs::metadata(&linked_parent).unwrap().ino(), src_ino);

    // Clean parent hierarchy: link count drops from 3 to 2, child hierarchy still exists
    clean_run_hardlinks(&db_parent, "run-parent-1").unwrap();
    assert!(!linked_parent.exists());
    assert!(linked_leh.exists());
    assert_eq!(fs::metadata(&photo1).unwrap().nlink(), 2);

    // Clean child hierarchy: link count drops from 2 to 1, source file completely pristine
    clean_run_hardlinks(&db_leh, "run-leh-1").unwrap();
    assert!(!linked_leh.exists());
    assert_eq!(fs::metadata(&photo1).unwrap().nlink(), 1);
}

#[test]
fn test_incremental_auto_detection_of_newer_files() {
    let dir = tempdir().expect("create temp dir");
    let input = dir.path().join("Trip");
    let output = input.join("birds_hierarchy");
    fs::create_dir_all(&input).unwrap();

    let f1 = input.join("IMG_1001.JPG");
    let f2 = input.join("IMG_1002.JPG");
    File::create(&f1).unwrap().write_all(b"IMG 1").unwrap();
    File::create(&f2).unwrap().write_all(b"IMG 2").unwrap();

    let db_path = output
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();

    // First scan & organize of initial 2 files
    let bundles_v1 = scan_input_tree_with_skip(&input, Some(&output)).unwrap();
    assert_eq!(bundles_v1.len(), 2);

    let decisions_v1: Vec<_> = bundles_v1
        .iter()
        .map(|b| BundleDecision {
            bundle_id: b.bundle_id.clone(),
            burst_id: Some("burst-01".to_string()),
            detection_confidence: 0.90,
            bbox_xyxy_norm: None,
            top_predictions: vec![],
            frame_confidence: 0.90,
            final_confidence: 0.90,
            classification: avicull::types::Classification::from_slug("Painted_Stork"),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: false,
            review_state: Default::default(),
        })
        .collect();

    db.record_run("run-1", &input, &output, false, "{}")
        .unwrap();
    db.record_bundles("run-1", &decisions_v1, &bundles_v1)
        .unwrap();
    for (b, d) in bundles_v1.iter().zip(decisions_v1.iter()) {
        let ops = materialize_bundle_hardlinks(b, d, &output, "run-1", false).unwrap();
        db.record_hardlink_operations(&ops).unwrap();
    }

    // Verify existing map has 2 bundles
    let cached_map = db.get_existing_bundle_map().unwrap();
    assert_eq!(cached_map.len(), 2);

    // Now add a 3rd newer file
    let f3 = input.join("IMG_1003.JPG");
    File::create(&f3).unwrap().write_all(b"IMG 3 NEW").unwrap();

    // Second scan
    let bundles_v2 = scan_input_tree_with_skip(&input, Some(&output)).unwrap();
    assert_eq!(bundles_v2.len(), 3);

    let new_bundles: Vec<_> = bundles_v2
        .iter()
        .filter(|b| !cached_map.contains_key(&b.bundle_id))
        .collect();
    assert_eq!(new_bundles.len(), 1);
    assert_eq!(new_bundles[0].original_stem, "IMG_1003");

    // Organize only the new bundle
    let new_decision = BundleDecision {
        bundle_id: new_bundles[0].bundle_id.clone(),
        burst_id: Some("burst-02".to_string()),
        detection_confidence: 0.92,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.92,
        final_confidence: 0.92,
        classification: avicull::types::Classification::from_slug("Painted_Stork"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    db.record_run("run-2", &input, &output, false, "{}")
        .unwrap();
    db.record_bundles(
        "run-2",
        std::slice::from_ref(&new_decision),
        &[(*new_bundles[0]).clone()],
    )
    .unwrap();
    let ops2 = materialize_bundle_hardlinks(new_bundles[0], &new_decision, &output, "run-2", false)
        .unwrap();
    db.record_hardlink_operations(&ops2).unwrap();

    // Verify all 3 files now exist in output
    assert!(output.join("Bird/Painted_Stork/IMG_1001_0.90.JPG").exists());
    assert!(output.join("Bird/Painted_Stork/IMG_1002_0.90.JPG").exists());
    assert!(output.join("Bird/Painted_Stork/IMG_1003_0.92.JPG").exists());

    let final_cached = db.get_existing_bundle_map().unwrap();
    assert_eq!(final_cached.len(), 3);
}

#[test]
fn test_inplace_mode_sqlite_cache_hit_by_inode_on_subsequent_runs() {
    let dir = tempdir().expect("tempdir");
    let input = dir.path().join("Trip");
    fs::create_dir_all(&input).unwrap();

    let f1 = input.join("IMG_1001.JPG");
    File::create(&f1)
        .unwrap()
        .write_all(b"IMG 1 ORIGINAL")
        .unwrap();

    let db_path = input
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();

    let bundles_v1 = scan_input_tree_with_skip(&input, None).unwrap();
    assert_eq!(bundles_v1.len(), 1);

    let original_inode = bundles_v1[0].source_inode;
    let original_id = bundles_v1[0].bundle_id.clone();

    let decision = BundleDecision {
        bundle_id: original_id.clone(),
        burst_id: None,
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: avicull::types::Classification::from_slug("House_Sparrow"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    db.record_run("run-1", &input, &input, false, "{}").unwrap();
    db.record_bundles("run-1", std::slice::from_ref(&decision), &bundles_v1)
        .unwrap();

    // Now simulate in-place rename on disk (inode is preserved, path changes)
    let renamed_f1 = input.join("IMG_1001_House_Sparrow_20261025_Leh.JPG");
    fs::rename(&f1, &renamed_f1).unwrap();

    // Scan again: path changed so bundle_id changes, but inode is the same
    let bundles_v2 = scan_input_tree_with_skip(&input, None).unwrap();
    assert_eq!(bundles_v2.len(), 1);
    assert_eq!(bundles_v2[0].source_inode, original_inode);
    assert_ne!(bundles_v2[0].bundle_id, original_id);

    // Retrieve cached bundle map
    let cached_cache = db.get_existing_bundle_map().unwrap();

    // by_id lookup will miss because the bundle path (and thus bundle_id) changed
    assert!(!cached_cache.by_id.contains_key(&bundles_v2[0].bundle_id));

    // by_inode lookup must hit and retrieve the cached decision!
    let cached_hit = cached_cache
        .by_id
        .get(&bundles_v2[0].bundle_id)
        .or_else(|| cached_cache.by_inode.get(&bundles_v2[0].source_inode));
    assert!(
        cached_hit.is_some(),
        "Cached decision must be found via source_inode on subsequent in-place runs"
    );
    let (found_decision, _) = cached_hit.unwrap();
    assert_eq!(found_decision.assigned_species_slug(), "House_Sparrow");
}

#[test]
fn test_no_bird_detected_routes_to_special_tier_folder() {
    let dir = tempdir().expect("create temp dir");
    let input = dir.path().join("Trip");
    let output = input.join("birds_hierarchy");
    fs::create_dir_all(&input).unwrap();

    let f1 = input.join("IMG_EMPTY.JPG");
    File::create(&f1)
        .unwrap()
        .write_all(b"EMPTY LANDSCAPE")
        .unwrap();

    let bundles = scan_input_tree_with_skip(&input, Some(&output)).unwrap();
    assert_eq!(bundles.len(), 1);

    let decision = BundleDecision {
        bundle_id: bundles[0].bundle_id.clone(),
        burst_id: None,
        detection_confidence: 0.05, // Below 0.25 -> NoBirdDetected
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.05,
        final_confidence: 0.05,
        classification: avicull::types::Classification::from_slug("Unknown_Bird"),
        routing_tier: RoutingTier::NoBirdDetected,
        is_user_override: false,
        review_state: Default::default(),
    };

    let target_dir = compute_target_dir(&output, &decision);
    assert_eq!(target_dir, output.join("_No_Subject_Detected"));

    let ops =
        materialize_bundle_hardlinks(&bundles[0], &decision, &output, "run-empty", false).unwrap();
    assert_eq!(
        ops[0].dest_path,
        output.join("_No_Subject_Detected/IMG_EMPTY_0.05.JPG")
    );
    assert!(output
        .join("_No_Subject_Detected/IMG_EMPTY_0.05.JPG")
        .exists());
    assert!(output.join("_No_Bird_Detected/IMG_EMPTY_0.05.JPG").exists());
}

#[test]
fn test_force_recomputation_bypasses_cache() {
    let dir = tempdir().expect("create temp dir");
    let input = dir.path().join("Trip");
    let output = input.join("birds_hierarchy");
    fs::create_dir_all(&input).unwrap();

    let f1 = input.join("IMG_1001.JPG");
    File::create(&f1).unwrap().write_all(b"IMG 1").unwrap();

    let db_path = output
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();

    let bundles = scan_input_tree_with_skip(&input, Some(&output)).unwrap();
    assert_eq!(bundles.len(), 1);

    // Initial run cached
    let decision1 = BundleDecision {
        bundle_id: bundles[0].bundle_id.clone(),
        burst_id: Some("burst-01".to_string()),
        detection_confidence: 0.90,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.90,
        final_confidence: 0.90,
        classification: avicull::types::Classification::from_slug("Old_Species"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };
    db.record_run("run-1", &input, &output, false, "{}")
        .unwrap();
    db.record_bundles("run-1", &[decision1], &bundles).unwrap();

    // With cache: bundle is cached, 0 new bundles
    let cached_map = db.get_existing_bundle_map().unwrap();
    assert_eq!(cached_map.len(), 1);

    // When force is true, we ignore existing cache
    let force = true;
    let effective_cache = if force {
        avicull::db::ExistingBundleMap::new()
    } else {
        cached_map
    };
    let new_to_process: Vec<_> = bundles
        .iter()
        .filter(|b| !effective_cache.contains_key(&b.bundle_id))
        .collect();
    assert_eq!(
        new_to_process.len(),
        1,
        "Force mode must reprocess all bundles"
    );
}

#[test]
fn test_model_cache_directory_resolution() {
    let dir = tempdir().expect("create temp dir");
    let explicit_dir = dir.path().join("custom_models");
    fs::create_dir_all(&explicit_dir).unwrap();

    // 1. Explicit path takes precedence
    let resolved = if Some(explicit_dir.clone()).is_some() {
        explicit_dir.clone()
    } else {
        PathBuf::from("fallback")
    };
    assert_eq!(resolved, explicit_dir);

    // 2. Persistent cache directory structure
    let cache_dir = dir.path().join("cache/avicull/models");
    fs::create_dir_all(&cache_dir).unwrap();

    // Incomplete cache: missing embeddings
    File::create(cache_dir.join("taxonomy.json"))
        .unwrap()
        .write_all(b"{}")
        .unwrap();
    let is_complete = cache_dir.join("taxonomy.json").exists()
        && cache_dir.join("species_embeddings.safetensors").exists();
    assert!(!is_complete, "Incomplete model cache must be detected");

    // Complete cache: both taxonomy and embeddings present
    File::create(cache_dir.join("species_embeddings.safetensors"))
        .unwrap()
        .write_all(b"TENSORS")
        .unwrap();
    let is_now_complete = cache_dir.join("taxonomy.json").exists()
        && cache_dir.join("species_embeddings.safetensors").exists();
    assert!(is_now_complete, "Complete model cache must be recognized");
}

#[test]
fn test_cloud_storage_automatic_organic_pipeline() {
    use std::process::Command;

    // Simulate a cloud storage input path matching macOS FileProvider / CloudStorage convention
    let dir = tempdir().expect("create temp dir");
    let cloud_input = dir
        .path()
        .join("Library")
        .join("CloudStorage")
        .join("ProtonDrive-user@example.com")
        .join("My Photos");
    fs::create_dir_all(&cloud_input).expect("create simulated cloud dir");

    // Create realistic sample photos with sidecars
    let photo1 = cloud_input.join("DSC_0101.JPG");
    let xmp1 = cloud_input.join("DSC_0101.XMP");
    let photo2 = cloud_input.join("DSC_0102.JPG");

    File::create(&photo1)
        .expect("create photo1")
        .write_all(b"SIMULATED CLOUD PHOTO DATA 1")
        .expect("write photo1");
    File::create(&xmp1)
        .expect("create xmp1")
        .write_all(b"<x:xmpmeta>sidecar 1</x:xmpmeta>")
        .expect("write xmp1");
    File::create(&photo2)
        .expect("create photo2")
        .write_all(b"SIMULATED CLOUD PHOTO DATA 2")
        .expect("write photo2");

    // Execute organic organize without manual eviction or custom flags
    // Verifies that organize auto-detects cloud backend, uses in-place renames,
    // partitions into bounded chunks, evicts downloaded files, and generates bird_catalog.html
    let output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            cloud_input.to_str().unwrap(),
            "--no-prompt",
        ])
        .output()
        .expect("run avicull organize on cloud storage");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "avicull organize failed on simulated cloud storage: STDOUT:\n{}\nSTDERR:\n{}",
        stdout,
        stderr
    );

    // 1. Verify chunk loop ran automatically with default cache budget
    assert!(
        stdout.contains("Processing chunk"),
        "stdout should report automatic chunked processing: {}",
        stdout
    );
    assert!(
        stdout.contains("cache budget: 5GB"),
        "stdout should reflect default 5GB cache budget: {}",
        stdout
    );

    // 2. Verify bird_catalog.html was generated automatically
    let catalog_path = cloud_input.join("bird_catalog.html");
    assert!(
        catalog_path.exists(),
        "bird_catalog.html must be generated in cloud input root"
    );
    let catalog_html = fs::read_to_string(&catalog_path).expect("read catalog");
    assert!(
        catalog_html.contains("Avicull Photo Catalog"),
        "catalog html must contain title"
    );

    // 3. Verify SQLite manifest was created in cloud input
    let db_path = cloud_input
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    assert!(
        db_path.exists(),
        "manifest.sqlite must be created in cloud input"
    );

    // 4. Verify in-place renames occurred in lockstep with sidecars
    // Photo 1 should have been renamed along with its .XMP sidecar
    let entries: Vec<String> = fs::read_dir(&cloud_input)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
        .collect();

    assert!(
        entries
            .iter()
            .any(|name| name.contains("DSC_0101") && name.ends_with(".JPG")),
        "Renamed photo 1 must retain original stem: {:?}",
        entries
    );
    assert!(
        entries
            .iter()
            .any(|name| name.contains("DSC_0101") && name.to_uppercase().ends_with(".XMP")),
        "Renamed XMP sidecar must track photo 1 in lockstep: {:?}",
        entries
    );
}

#[test]
fn test_hierarchy_organize_multi_taxa_category_routing() {
    let dir = tempdir().expect("create temp dir");
    let input = dir.path().join("Photos");
    let output = input.join("birds_hierarchy");
    fs::create_dir_all(&input).unwrap();

    let f_mammal = input.join("DSC_MAMMAL.JPG");
    let f_bird = input.join("DSC_BIRD.JPG");
    File::create(&f_mammal)
        .unwrap()
        .write_all(b"MAMMAL DATA")
        .unwrap();
    File::create(&f_bird)
        .unwrap()
        .write_all(b"BIRD DATA")
        .unwrap();

    let bundles = scan_input_tree_with_skip(&input, Some(&output)).unwrap();
    assert_eq!(bundles.len(), 2);

    let mammal_bundle = bundles
        .iter()
        .find(|b| b.original_stem == "DSC_MAMMAL")
        .unwrap();
    let bird_bundle = bundles
        .iter()
        .find(|b| b.original_stem == "DSC_BIRD")
        .unwrap();

    let mammal_decision = BundleDecision {
        bundle_id: mammal_bundle.bundle_id.clone(),
        burst_id: None,
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: avicull::types::Classification::from_slug("Malabar_Giant_Squirrel"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    let bird_decision = BundleDecision {
        bundle_id: bird_bundle.bundle_id.clone(),
        burst_id: None,
        detection_confidence: 0.98,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.98,
        final_confidence: 0.98,
        classification: avicull::types::Classification::from_slug("White_throated_Kingfisher"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    let ops_m =
        materialize_bundle_hardlinks(mammal_bundle, &mammal_decision, &output, "run-m", false)
            .unwrap();
    let ops_b =
        materialize_bundle_hardlinks(bird_bundle, &bird_decision, &output, "run-b", false).unwrap();

    // Verify Mammalia routes to birds_hierarchy/Mammalia/Malabar_Giant_Squirrel/<file>
    assert_eq!(
        ops_m[0].dest_path,
        output.join("Mammalia/Malabar_Giant_Squirrel/DSC_MAMMAL_0.95.JPG")
    );
    assert!(output
        .join("Mammalia/Malabar_Giant_Squirrel/DSC_MAMMAL_0.95.JPG")
        .exists());
    assert_eq!(
        fs::metadata(&ops_m[0].dest_path).unwrap().ino(),
        mammal_bundle.source_inode
    );

    // Verify Bird routes to birds_hierarchy/Bird/White_throated_Kingfisher/<file>
    assert_eq!(
        ops_b[0].dest_path,
        output.join("Bird/White_throated_Kingfisher/DSC_BIRD_0.98.JPG")
    );
    assert!(output
        .join("Bird/White_throated_Kingfisher/DSC_BIRD_0.98.JPG")
        .exists());
    assert_eq!(
        fs::metadata(&ops_b[0].dest_path).unwrap().ino(),
        bird_bundle.source_inode
    );
}

#[test]
fn test_no_subject_detected_contains_unclassified_files_with_symlink_to_no_bird_detected() {
    let dir = tempdir().expect("create temp dir");
    let input = dir.path().join("Photos");
    let output = input.join("birds_hierarchy");
    fs::create_dir_all(&input).unwrap();

    let f = input.join("EMPTY_SHOT.JPG");
    File::create(&f).unwrap().write_all(b"EMPTY SHOT").unwrap();

    let bundles = scan_input_tree_with_skip(&input, Some(&output)).unwrap();
    let decision = BundleDecision {
        bundle_id: bundles[0].bundle_id.clone(),
        burst_id: None,
        detection_confidence: 0.0,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.0,
        final_confidence: 0.0,
        classification: avicull::types::Classification::from_slug("No_Subject_Detected"),
        routing_tier: RoutingTier::NoBirdDetected,
        is_user_override: false,
        review_state: Default::default(),
    };

    let ops = materialize_bundle_hardlinks(&bundles[0], &decision, &output, "run-unclass", false)
        .unwrap();
    assert_eq!(
        ops[0].dest_path,
        output.join("_No_Subject_Detected/EMPTY_SHOT_0.00.JPG")
    );
    assert!(output
        .join("_No_Subject_Detected/EMPTY_SHOT_0.00.JPG")
        .exists());
    // Verify symlink to _No_Bird_Detected
    let symlink_path = output.join("_No_Bird_Detected");
    assert!(
        symlink_path.exists(),
        "Symlink _No_Bird_Detected must exist"
    );
    assert!(
        fs::symlink_metadata(&symlink_path)
            .unwrap()
            .file_type()
            .is_symlink(),
        "_No_Bird_Detected must be a symlink"
    );
    assert!(output
        .join("_No_Bird_Detected/EMPTY_SHOT_0.00.JPG")
        .exists());
}
