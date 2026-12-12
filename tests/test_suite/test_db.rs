//! # Integration Test: Test Db
//!
//! SQLite manifest schema, transactions, and bundle persistence.

use avicull::db::*;
use avicull::types::*;
use std::path::{Path, PathBuf};
use tempfile::tempdir;

#[test]
fn test_db_lifecycle_record_and_query() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("manifest.sqlite");

    let db = ManifestDb::open_or_create(&db_path).expect("open_or_create failed");

    let run_id = "run-001";
    db.record_run(
        run_id,
        Path::new("/photos/Trips"),
        Path::new("/photos/By_Species"),
        false,
        "{}",
    )
    .expect("record_run failed");

    let bundle = AssetBundle {
        bundle_id: "b1".to_string(),
        source_inode: 999,
        trip_folder_name: "2025-11_Bharatpur".to_string(),
        original_stem: "DSC_4011".to_string(),
        primary_image: PathBuf::from("/photos/Trips/DSC_4011.JPG"),
        companion_images: vec![],
        sidecar_files: vec![PathBuf::from("/photos/Trips/DSC_4011.xmp")],
        capture_timestamp_ms: Some(1730000000000),
        gps_coords: Some(GpsCoordinate {
            latitude: 27.17,
            longitude: 77.52,
            source: LocationSource::ExifGps,
        }),
        resolved_location_name: None,
        relative_path: None,
    };

    let decision = BundleDecision {
        bundle_id: "b1".to_string(),
        burst_id: Some("burst-001".to_string()),
        detection_confidence: 0.95,
        bbox_xyxy_norm: Some([0.1, 0.1, 0.9, 0.9]),
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "paisto1".to_string(),
            common_name: "Painted Stork".to_string(),
            folder_slug: "Painted_Stork".to_string(),
            scientific_name: "Mycteria leucocephala".to_string(),
            visual_prob: 0.95,
            geo_prior: 0.98,
            combined_score: 0.96,
        }],
        frame_confidence: 0.96,
        final_confidence: 0.96,
        classification: avicull::types::Classification::from_slug("Painted_Stork"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    db.record_bundles(
        run_id,
        std::slice::from_ref(&decision),
        std::slice::from_ref(&bundle),
    )
    .expect("record_bundles failed");

    let op = HardlinkOperation {
        op_id: None,
        run_id: run_id.to_string(),
        bundle_id: "b1".to_string(),
        source_path: PathBuf::from("/photos/Trips/DSC_4011.JPG"),
        dest_path: PathBuf::from("/photos/By_Species/Painted_Stork/DSC_4011_0.96.JPG"),
        source_inode: 999,
        status: "linked".to_string(),
        operation_type: "hardlink".to_string(),
        executed_at: Some("2026-10-24T12:00:00Z".to_string()),
    };

    db.record_hardlink_operations(std::slice::from_ref(&op))
        .expect("record_hardlink_operations failed");

    // Query operations back
    let ops = db
        .get_run_operations(run_id)
        .expect("get_run_operations failed");
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].dest_path, op.dest_path);
    assert_eq!(ops[0].status, "linked");

    // Query bundles for relink
    let loaded = db
        .get_all_bundles(Some(run_id))
        .expect("get_all_bundles failed");
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].0.assigned_species_slug(), "Painted_Stork");
    assert_eq!(loaded[0].1.original_stem, "DSC_4011");
}

#[test]
fn test_update_bundle_routing_tier() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open_or_create failed");

    let run_id = "run-002";
    db.record_run(
        run_id,
        Path::new("/photos/Trips"),
        Path::new("/photos/By_Species"),
        false,
        "{}",
    )
    .unwrap();

    let bundle = AssetBundle {
        bundle_id: "bundle_xyz".to_string(),
        source_inode: 1234,
        trip_folder_name: "Trip".to_string(),
        original_stem: "IMG_001".to_string(),
        primary_image: PathBuf::from("/photos/Trips/IMG_001.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };

    let decision = BundleDecision {
        bundle_id: "bundle_xyz".to_string(),
        burst_id: None,
        detection_confidence: 0.85,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.60,
        final_confidence: 0.60,
        classification: avicull::types::Classification::from_slug("Common_Merganser"),
        routing_tier: RoutingTier::NeedsReview, // Initially NeedsReview
        is_user_override: false,
        review_state: Default::default(),
    };

    db.record_bundles(run_id, &[decision], &[bundle]).unwrap();

    // Verify initial routing tier
    let initial = db.get_all_bundles(Some(run_id)).unwrap();
    assert_eq!(initial[0].0.routing_tier, RoutingTier::NeedsReview);

    // Update to ConfirmedSpecies (e.g. after relink with lower threshold)
    db.update_bundle_routing_tier("bundle_xyz", RoutingTier::ConfirmedSpecies)
        .unwrap();

    let updated = db.get_all_bundles(Some(run_id)).unwrap();
    assert_eq!(updated[0].0.routing_tier, RoutingTier::ConfirmedSpecies);
}

fn dummy_bundle() -> AssetBundle {
    AssetBundle {
        bundle_id: "b_test_1".to_string(),
        source_inode: 12345,
        trip_folder_name: "TripA".to_string(),
        original_stem: "DSC_0001".to_string(),
        primary_image: PathBuf::from("/input/TripA/DSC_0001.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1730000000000),
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    }
}

fn dummy_decision() -> BundleDecision {
    BundleDecision {
        bundle_id: "b_test_1".to_string(),
        burst_id: None,
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: avicull::types::Classification::from_slug("Passer_domesticus"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    }
}

#[test]
fn test_manifest_db_portable_bundle_lookup_and_override() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();

    let mut bundle = dummy_bundle();
    bundle.relative_path = Some(PathBuf::from("TripA/DSC_0001.JPG"));
    let mut decision = dummy_decision();
    decision.is_user_override = true;

    db.record_run("run_1", "/input", "/output", false, "{}")
        .unwrap();
    db.record_bundle("run_1", &bundle, &decision).unwrap();

    let map = db.get_existing_bundle_map().unwrap();
    // Inode changed (e.g. simulated different machine)
    bundle.source_inode = 999999;
    let found = map.get_by_bundle(&bundle);
    assert!(found.is_some());
    assert!(found.unwrap().0.is_user_override);
    assert!(map.get_by_portable_key("TripA", "DSC_0001").is_some());
}

#[test]
fn test_poisoned_mutex_graceful_error() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open_or_create failed");

    // Deliberately poison the inner connection mutex on a background thread.
    let raw = std::sync::Arc::clone(db.raw_conn());
    let _ = std::thread::spawn(move || {
        let _guard = raw.lock().unwrap();
        panic!("deliberate panic while holding mutex to test poison handling");
    })
    .join();

    // Calling any ManifestDb method must return an error rather than panicking.
    let result = db.get_latest_run_id();
    assert!(
        result.is_err(),
        "Expected Err on poisoned mutex, but got Ok"
    );
    let err = result.unwrap_err();
    let err_msg = err.to_string();
    assert!(
        err_msg.contains("Database connection mutex poisoned"),
        "Error message '{err_msg}' does not mention mutex poisoning"
    );

    // Verify error matches AvicullError::DatabaseError variant
    let avicull_err = err
        .downcast_ref::<AvicullError>()
        .expect("Expected error to downcast to AvicullError");
    match avicull_err {
        AvicullError::DatabaseError(msg) => {
            assert!(msg.contains("Database connection mutex poisoned"));
        }
        other => panic!("Expected AvicullError::DatabaseError, got {other:?}"),
    }
}

#[test]
fn test_schema_migration_idempotent() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open_or_create failed");

    let raw = std::sync::Arc::clone(db.raw_conn());
    let conn = raw.lock().expect("lock conn");

    // Running migration multiple times must be idempotent
    migrate_bundle_decisions(&conn).expect("first migration failed");
    migrate_bundle_decisions(&conn).expect("second migration failed");

    // Verify columns exist on bundle_decisions
    let mut stmt = conn
        .prepare("PRAGMA table_info(bundle_decisions)")
        .expect("prepare pragma");
    let mut rows = stmt.query([]).expect("query pragma");
    let mut has_category = false;
    let mut has_embedding = false;
    while let Some(row) = rows.next().expect("next row") {
        let name: String = row.get(1).expect("col name");
        if name == "category" {
            has_category = true;
        } else if name == "visual_embedding" {
            has_embedding = true;
        }
    }
    assert!(has_category, "bundle_decisions missing category column");
    assert!(
        has_embedding,
        "bundle_decisions missing visual_embedding column"
    );
}

#[test]
fn test_insert_and_query_with_512_dim_embedding() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open_or_create failed");

    let raw = std::sync::Arc::clone(db.raw_conn());
    let conn = raw.lock().expect("lock conn");

    let mut decision = dummy_decision();
    decision.bundle_id = "mammal_001".to_string();
    decision.classification = avicull::types::Classification::from_slug("Malabar_Giant_Squirrel");

    let embedding: Vec<f32> = (0..512).map(|i| (i as f32) / 512.0).collect();

    insert_bundle_decision(&conn, &decision, &AssetCategory::Mammalia, Some(&embedding))
        .expect("insert_bundle_decision failed");

    let results = query_decisions(&conn).expect("query_decisions failed");
    assert_eq!(results.len(), 1);

    let (dec, cat, emb) = &results[0];
    assert_eq!(dec.bundle_id, "mammal_001");
    assert_eq!(dec.assigned_species_slug(), "Malabar_Giant_Squirrel");
    assert_eq!(*cat, AssetCategory::Mammalia);

    let queried_emb = emb.as_ref().expect("expected embedding");
    assert_eq!(queried_emb.len(), 512);
    for (i, val) in queried_emb.iter().enumerate() {
        assert!(
            (val - (i as f32 / 512.0)).abs() < 1e-6,
            "embedding mismatch at index {i}"
        );
    }
}

#[test]
fn test_legacy_schema_migration_without_data_loss() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("legacy.sqlite");

    // Manually create legacy table without category and visual_embedding columns
    let conn = rusqlite::Connection::open(&db_path).expect("open legacy db");
    conn.execute(
        "CREATE TABLE bundle_decisions (
            bundle_id TEXT PRIMARY KEY,
            burst_id TEXT,
            detection_conf REAL NOT NULL,
            bbox_json TEXT,
            assigned_species_slug TEXT NOT NULL,
            frame_conf REAL NOT NULL,
            final_conf REAL NOT NULL,
            routing_tier TEXT NOT NULL,
            top5_predictions_json TEXT NOT NULL,
            is_user_override INTEGER NOT NULL DEFAULT 0
        )",
        [],
    )
    .expect("create legacy table");

    // Insert legacy row
    conn.execute(
        "INSERT INTO bundle_decisions (
            bundle_id, burst_id, detection_conf, bbox_json, assigned_species_slug,
            frame_conf, final_conf, routing_tier, top5_predictions_json, is_user_override
        ) VALUES (
            'legacy_001', 'burst_1', 0.95, '[0.1, 0.1, 0.9, 0.9]', 'Painted_Stork',
            0.95, 0.95, 'ConfirmedSpecies', '[]', 0
        )",
        [],
    )
    .expect("insert legacy row");

    // Run migration
    migrate_bundle_decisions(&conn).expect("migration failed");

    // Query decisions to verify data preserved with defaults
    let results = query_decisions(&conn).expect("query_decisions failed");
    assert_eq!(results.len(), 1);
    let (dec, cat, emb) = &results[0];
    assert_eq!(dec.bundle_id, "legacy_001");
    assert_eq!(dec.assigned_species_slug(), "Painted_Stork");
    assert_eq!(
        *cat,
        AssetCategory::Bird,
        "expected default category 'Bird'"
    );
    assert!(emb.is_none(), "legacy row should have no embedding");
}

#[test]
fn test_embedding_serialization_roundtrip_and_errors() {
    let valid_vec: Vec<f32> = (0..512).map(|i| i as f32 * 0.1).collect();
    let bytes = serialize_embedding_512(&valid_vec).expect("serialize failed");
    assert_eq!(bytes.len(), 2048, "serialized bytes must be exactly 2048");

    let deserialized = deserialize_embedding_512(&bytes).expect("deserialize failed");
    assert_eq!(deserialized.len(), 512);
    for (a, b) in valid_vec.iter().zip(deserialized.iter()) {
        assert!((a - b).abs() < 1e-6);
    }

    // Invalid dimension
    let short_vec = vec![1.0f32; 511];
    assert!(
        serialize_embedding_512(&short_vec).is_err(),
        "511-dim must fail serialization"
    );

    let long_vec = vec![1.0f32; 513];
    assert!(
        serialize_embedding_512(&long_vec).is_err(),
        "513-dim must fail serialization"
    );

    // Invalid byte lengths
    let short_bytes = vec![0u8; 2047];
    assert!(
        deserialize_embedding_512(&short_bytes).is_err(),
        "2047 bytes must fail deserialization"
    );

    let long_bytes = vec![0u8; 2049];
    assert!(
        deserialize_embedding_512(&long_bytes).is_err(),
        "2049 bytes must fail deserialization"
    );
}

#[test]
fn test_legacy_schema_migration_and_query_decisions_reconciles_all_non_avian_categories() {
    let conn = rusqlite::Connection::open_in_memory().expect("open in-memory db");

    conn.execute(
        "CREATE TABLE bundle_decisions (
            bundle_id TEXT PRIMARY KEY,
            burst_id TEXT,
            detection_conf REAL NOT NULL,
            bbox_json TEXT,
            assigned_species_slug TEXT NOT NULL,
            frame_conf REAL NOT NULL,
            final_conf REAL NOT NULL,
            routing_tier TEXT NOT NULL,
            top5_predictions_json TEXT NOT NULL,
            is_user_override INTEGER NOT NULL DEFAULT 0,
            category TEXT NOT NULL DEFAULT 'Bird'
        )",
        [],
    )
    .expect("create legacy table");

    // Seed rows with legacy erroneous categories
    let sample_cases = [
        ("bd_marmot", "Himalayan_Marmot", "Bird", "ConfirmedSpecies"),
        (
            "bd_portrait",
            "Close-up_Human_Portrait",
            "Bird",
            "ConfirmedSpecies",
        ),
        ("bd_dunes", "Desert_Dunes", "Bird", "ConfirmedSpecies"),
        ("bd_banyan", "Banyan_Tree", "Botanical", "ConfirmedSpecies"),
        ("bd_stork", "Painted_Stork", "Bird", "ConfirmedSpecies"),
        (
            "bd_wheatear",
            "Desert_Wheatear",
            "Scenery",
            "ConfirmedSpecies",
        ),
        (
            "bd_vulture",
            "Bearded_Vulture",
            "Mammalia",
            "ConfirmedSpecies",
        ),
    ];

    for (bid, slug, cat, tier) in sample_cases {
        conn.execute(
            "INSERT INTO bundle_decisions (
                bundle_id, burst_id, detection_conf, bbox_json, assigned_species_slug,
                frame_conf, final_conf, routing_tier, top5_predictions_json, is_user_override, category
            ) VALUES (?1, NULL, 0.9, '[]', ?2, 0.9, 0.9, ?3, '[]', 0, ?4)",
            rusqlite::params![bid, slug, tier, cat],
        )
        .expect("insert test row");
    }

    // Run migration
    migrate_bundle_decisions(&conn).expect("migration failed");

    // Query decisions to verify categories and slugs are reconciled
    let results = query_decisions(&conn).expect("query_decisions failed");
    let lookup: std::collections::HashMap<String, (AssetCategory, String)> = results
        .into_iter()
        .map(|(dec, cat, _)| {
            let slug = dec.assigned_species_slug().to_string();
            (dec.bundle_id, (cat, slug))
        })
        .collect();

    // 1. Himalayan Marmot must be Mammalia, not Bird
    let (marmot_cat, _) = lookup.get("bd_marmot").expect("found marmot");
    assert_eq!(*marmot_cat, AssetCategory::Mammalia);

    // 2. Human Portrait must be Portrait, not Bird
    let (portrait_cat, _) = lookup.get("bd_portrait").expect("found portrait");
    assert_eq!(*portrait_cat, AssetCategory::Portrait);

    // 3. Desert Dunes must be Scenery, not Bird
    let (dunes_cat, _) = lookup.get("bd_dunes").expect("found dunes");
    assert_eq!(*dunes_cat, AssetCategory::Scenery);

    // 4. Banyan Tree must be NoSubjectDetected, slug _No_Subject_Detected
    let (banyan_cat, banyan_slug) = lookup.get("bd_banyan").expect("found banyan");
    assert_eq!(*banyan_cat, AssetCategory::NoSubjectDetected);
    assert_eq!(banyan_slug, "_No_Subject_Detected");

    // 5. Painted Stork must remain Bird
    let (stork_cat, _) = lookup.get("bd_stork").expect("found stork");
    assert_eq!(*stork_cat, AssetCategory::Bird);

    // 6. Desert Wheatear must be restored to Bird, not Scenery
    let (wheatear_cat, _) = lookup.get("bd_wheatear").expect("found wheatear");
    assert_eq!(*wheatear_cat, AssetCategory::Bird);

    // 7. Bearded Vulture must be restored to Bird, not Mammalia
    let (vulture_cat, _) = lookup.get("bd_vulture").expect("found vulture");
    assert_eq!(*vulture_cat, AssetCategory::Bird);
}

#[test]
fn test_migrate_no_bird_tier_forces_no_subject_category_even_with_bird_slug() {
    // Regression: a bundle demoted to NoBirdDetected (low detector confidence)
    // can keep its model top-1 bird slug for provenance. The legacy slug-based
    // reconciliation used to rewrite such rows back to category='Bird', which
    // contradicted resolve_category_for_decision (tier-aware -> NoSubjectDetected)
    // and made the DB tally disagree with the rendered catalog.
    let conn = rusqlite::Connection::open_in_memory().expect("open in-memory db");
    conn.execute(
        "CREATE TABLE bundle_decisions (
            bundle_id TEXT PRIMARY KEY,
            burst_id TEXT,
            detection_conf REAL NOT NULL,
            bbox_json TEXT,
            assigned_species_slug TEXT NOT NULL,
            frame_conf REAL NOT NULL,
            final_conf REAL NOT NULL,
            routing_tier TEXT NOT NULL,
            top5_predictions_json TEXT NOT NULL,
            is_user_override INTEGER NOT NULL DEFAULT 0,
            category TEXT NOT NULL DEFAULT 'Bird'
        )",
        [],
    )
    .expect("create legacy table");
    conn.execute(
        "INSERT INTO bundle_decisions (
            bundle_id, burst_id, detection_conf, bbox_json, assigned_species_slug,
            frame_conf, final_conf, routing_tier, top5_predictions_json, is_user_override, category
        ) VALUES ('bd_nobird_owl', NULL, 0.1, '[]', 'Spotted_Owlet', 0.9, 0.99,
                  'NoBirdDetected', '[]', 0, 'Bird')",
        [],
    )
    .expect("insert row");

    migrate_bundle_decisions(&conn).expect("migration failed");

    let (tier, category): (String, String) = conn
        .query_row(
            "SELECT routing_tier, category FROM bundle_decisions WHERE bundle_id = 'bd_nobird_owl'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("query migrated row");
    assert_eq!(tier, "NoBirdDetected");
    assert_eq!(
        category, "No_Subject_Detected",
        "NoBirdDetected tier must resolve to No_Subject_Detected even when the slug is a bird"
    );

    let decision = BundleDecision {
        bundle_id: "bd_nobird_owl".to_string(),
        burst_id: None,
        detection_confidence: 0.1,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.9,
        final_confidence: 0.99,
        classification: Classification {
            category: AssetCategory::Bird,
            entity_slug: Some("Spotted_Owlet".to_string()),
        },
        routing_tier: RoutingTier::NoBirdDetected,
        is_user_override: false,
        review_state: Default::default(),
    };
    assert_eq!(
        avicull::organizer::resolve_category_for_decision(&decision),
        AssetCategory::NoSubjectDetected,
        "migration must agree with tier-aware category resolution"
    );
}

#[test]
fn test_insert_bundle_decision_zero_embedding_stored_as_null() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");

    let decision = BundleDecision {
        bundle_id: "bundle_zero_emb".to_string(),
        burst_id: Some("burst_1".to_string()),
        detection_confidence: 0.0,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.0,
        final_confidence: 0.0,
        classification: avicull::types::Classification::from_slug("_No_Subject_Detected"),
        routing_tier: RoutingTier::NoBirdDetected,
        is_user_override: false,
        review_state: Default::default(),
    };

    let zero_emb = vec![0.0f32; 512];
    db.insert_bundle_decision(
        &decision,
        &AssetCategory::NoSubjectDetected,
        Some(&zero_emb),
    )
    .expect("insert decision with zero embedding");

    let conn = rusqlite::Connection::open(&db_path).expect("open raw sqlite");
    let not_null_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM bundle_decisions WHERE visual_embedding IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .expect("query not null count");

    assert_eq!(
        not_null_count, 0,
        "Zero-magnitude embedding vector must be stored as SQL NULL, never as a 2048-byte BLOB of zeros"
    );
}

#[test]
fn test_insert_bundle_decision_preserves_existing_embedding_when_none_provided() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");

    let decision = BundleDecision {
        bundle_id: "bundle_preserve_emb".to_string(),
        burst_id: Some("burst_1".to_string()),
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.90,
        final_confidence: 0.90,
        classification: avicull::types::Classification::from_slug("House_Sparrow"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    let mut valid_emb = vec![0.0f32; 512];
    valid_emb[0] = 0.42;

    // First insert with valid embedding
    db.insert_bundle_decision(&decision, &AssetCategory::Bird, Some(&valid_emb))
        .expect("initial insert with embedding");

    let queried = db.query_decisions().expect("query decisions");
    assert_eq!(queried.len(), 1);
    assert!(queried[0].2.is_some(), "Embedding must be present");
    assert_eq!(queried[0].2.as_ref().unwrap()[0], 0.42);

    // Second insert (e.g. during re-run or mode switch) with None embedding
    db.insert_bundle_decision(&decision, &AssetCategory::Bird, None)
        .expect("second insert with None embedding");

    let queried_after = db.query_decisions().expect("query decisions");
    assert_eq!(queried_after.len(), 1);
    assert!(
        queried_after[0].2.is_some(),
        "Existing embedding must be preserved via COALESCE, not nullified"
    );
    assert_eq!(queried_after[0].2.as_ref().unwrap()[0], 0.42);
}

#[test]
fn test_query_decisions_preserves_user_override_bird_category() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");

    let decision = BundleDecision {
        bundle_id: "bundle_override_bird".to_string(),
        burst_id: Some("burst_1".to_string()),
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: avicull::types::Classification::from_slug("Unlisted_Rare_Finch"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: true,
        review_state: Default::default(),
    };

    db.insert_bundle_decision(&decision, &AssetCategory::Bird, None)
        .expect("insert user override decision");

    let conn = rusqlite::Connection::open(&db_path).expect("open raw sqlite");
    let results = query_decisions(&conn).expect("query decisions");
    assert_eq!(results.len(), 1);
    let (dec, cat, _) = &results[0];
    assert_eq!(dec.bundle_id, "bundle_override_bird");
    assert_eq!(
        *cat,
        AssetCategory::Bird,
        "User override to Bird must be preserved, never clobbered to NoSubjectDetected"
    );
}

#[test]
fn test_migrate_preserves_user_override_in_bundles_table() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");

    let run_id = "run_override_test";
    db.record_run(
        run_id,
        Path::new("/photos/input"),
        Path::new("/photos/output"),
        false,
        "{}",
    )
    .expect("record run");

    let bundle = AssetBundle {
        bundle_id: "b_override_1".to_string(),
        source_inode: 555,
        trip_folder_name: "Trip1".to_string(),
        original_stem: "IMG_5555".to_string(),
        primary_image: PathBuf::from("/photos/input/IMG_5555.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };

    let decision = BundleDecision {
        bundle_id: "b_override_1".to_string(),
        burst_id: None,
        detection_confidence: 0.9,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.9,
        final_confidence: 0.9,
        classification: avicull::types::Classification::from_slug("Unlisted_Rare_Finch"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: true,
        review_state: Default::default(),
    };

    db.record_bundles(run_id, &[decision], &[bundle])
        .expect("record bundle");

    db.update_bundle_override_with_category(
        "b_override_1",
        "Bird",
        "Unlisted_Rare_Finch",
        RoutingTier::ConfirmedSpecies,
        1.0,
        ReviewState::HumanCorrected,
    )
    .expect("update override with category");

    let conn = rusqlite::Connection::open(&db_path).expect("open raw sqlite");
    migrate_bundle_decisions(&conn).expect("run migration");

    let cat_in_bundles: String = conn
        .query_row(
            "SELECT category FROM bundles WHERE bundle_id = 'b_override_1'",
            [],
            |r| r.get(0),
        )
        .expect("query category from bundles");

    assert_eq!(
        cat_in_bundles, "Bird",
        "Migration must preserve user override category in bundles table"
    );
}

#[test]
fn test_migrate_purges_botanical_and_bogus_fallbacks_even_with_user_override() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");

    let run_id = "run_botanical_purge";
    db.record_run(
        run_id,
        Path::new("/photos/input"),
        Path::new("/photos/output"),
        false,
        "{}",
    )
    .expect("record run");

    let test_cases = [
        ("b_lotus", "IMG_3082", "Sacred_Lotus", "Bird", true),
        ("b_banyan", "IMG_3079", "Banyan_Tree", "Bird", true),
        ("b_rhodo", "IMG_3090", "Rhododendron", "Botanical", true),
    ];

    for (b_id, stem, slug, cat, is_override) in test_cases {
        let bundle = AssetBundle {
            bundle_id: b_id.to_string(),
            source_inode: 12345,
            trip_folder_name: "Leh".to_string(),
            original_stem: stem.to_string(),
            primary_image: PathBuf::from(format!("/photos/input/{stem}.JPG")),
            companion_images: vec![],
            sidecar_files: vec![],
            capture_timestamp_ms: None,
            gps_coords: None,
            resolved_location_name: None,
            relative_path: None,
        };

        let decision = BundleDecision {
            bundle_id: b_id.to_string(),
            burst_id: None,
            detection_confidence: 0.0,
            bbox_xyxy_norm: None,
            top_predictions: vec![],
            frame_confidence: 0.0,
            final_confidence: 1.0,
            classification: avicull::types::Classification::from_slug(slug),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: is_override,
            review_state: Default::default(),
        };

        let cat_enum = cat.parse().unwrap_or(AssetCategory::Bird);
        db.record_bundles(run_id, std::slice::from_ref(&decision), &[bundle])
            .expect("record bundle");
        db.insert_bundle_decision(&decision, &cat_enum, None)
            .expect("insert decision");

        // Force is_user_override = 1 in both tables
        let raw_conn = db.raw_conn();
        let conn = raw_conn.lock().expect("lock conn");
        conn.execute(
            "UPDATE bundles SET is_user_override = 1, category = ?1, assigned_species_slug = ?2 WHERE bundle_id = ?3",
            rusqlite::params![cat, slug, b_id],
        )
        .expect("update bundles override");
        conn.execute(
            "UPDATE bundle_decisions SET is_user_override = 1, category = ?1, assigned_species_slug = ?2 WHERE bundle_id = ?3",
            rusqlite::params![cat, slug, b_id],
        )
        .expect("update bundle_decisions override");
    }

    let conn = rusqlite::Connection::open(&db_path).expect("open raw sqlite");
    migrate_bundle_decisions(&conn).expect("run migration");

    for (b_id, _, _, _, _) in test_cases {
        let (bundle_cat, bundle_slug, bundle_tier, bundle_override, bundle_conf): (
            String,
            String,
            String,
            i64,
            f64,
        ) = conn
            .query_row(
                "SELECT category, assigned_species_slug, routing_tier, is_user_override, final_conf FROM bundles WHERE bundle_id = ?1",
                rusqlite::params![b_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .expect("query bundle row");

        assert_eq!(
            bundle_cat, "No_Subject_Detected",
            "Bundle {b_id} category must be purged to No_Subject_Detected"
        );
        assert_eq!(
            bundle_slug, "_No_Subject_Detected",
            "Bundle {b_id} slug must be purged to _No_Subject_Detected"
        );
        assert_eq!(
            bundle_tier, "NoBirdDetected",
            "Bundle {b_id} tier must be NoBirdDetected"
        );
        assert_eq!(
            bundle_override, 0,
            "Bundle {b_id} user override flag must be reset to 0"
        );
        assert!(
            bundle_conf < 1e-4,
            "Bundle {b_id} final_conf must be reset to 0.0"
        );

        let (dec_cat, dec_slug, dec_tier, dec_override): (String, String, String, i64) = conn
            .query_row(
                "SELECT category, assigned_species_slug, routing_tier, is_user_override FROM bundle_decisions WHERE bundle_id = ?1",
                rusqlite::params![b_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .expect("query decision row");

        assert_eq!(
            dec_cat, "No_Subject_Detected",
            "Decision {b_id} category must be purged to No_Subject_Detected"
        );
        assert_eq!(
            dec_slug, "_No_Subject_Detected",
            "Decision {b_id} slug must be purged to _No_Subject_Detected"
        );
        assert_eq!(
            dec_tier, "NoBirdDetected",
            "Decision {b_id} tier must be NoBirdDetected"
        );
        assert_eq!(
            dec_override, 0,
            "Decision {b_id} user override flag must be reset to 0"
        );
    }
}

#[test]
fn test_db_migrates_legacy_user_override_to_human_corrected() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("legacy_manifest.sqlite");

    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "
            CREATE TABLE runs (
                run_id TEXT PRIMARY KEY,
                started_at TEXT NOT NULL,
                input_root TEXT NOT NULL,
                mode TEXT NOT NULL,
                status TEXT NOT NULL
            );
            INSERT INTO runs (run_id, started_at, input_root, mode, status)
            VALUES ('run1', '2026-01-01T00:00:00Z', '/tmp', 'in-place', 'completed');

            CREATE TABLE bundles (
                bundle_id TEXT PRIMARY KEY,
                run_id TEXT NOT NULL,
                source_inode INTEGER NOT NULL DEFAULT 1,
                trip_folder TEXT NOT NULL DEFAULT 'trip',
                original_stem TEXT NOT NULL DEFAULT 'stem',
                burst_id TEXT,
                detection_conf REAL NOT NULL,
                bbox_json TEXT,
                assigned_species_slug TEXT NOT NULL,
                frame_conf REAL NOT NULL,
                final_conf REAL NOT NULL,
                routing_tier TEXT NOT NULL,
                top5_predictions_json TEXT NOT NULL,
                bundle_json TEXT NOT NULL,
                is_user_override INTEGER NOT NULL DEFAULT 0,
                relative_path TEXT,
                was_dataless INTEGER NOT NULL DEFAULT 0,
                category TEXT NOT NULL DEFAULT 'Birds'
            );

            CREATE TABLE bundle_decisions (
                bundle_id TEXT PRIMARY KEY,
                assigned_species_slug TEXT NOT NULL,
                routing_tier TEXT NOT NULL,
                frame_conf REAL NOT NULL,
                final_conf REAL NOT NULL,
                detection_conf REAL NOT NULL,
                burst_id TEXT,
                bbox_json TEXT,
                top5_predictions_json TEXT NOT NULL,
                is_user_override INTEGER NOT NULL DEFAULT 0,
                category TEXT NOT NULL DEFAULT 'Birds'
            );

            INSERT INTO bundles (
                bundle_id, run_id, detection_conf, assigned_species_slug,
                frame_conf, final_conf, routing_tier, top5_predictions_json,
                bundle_json, is_user_override, category
            ) VALUES
                ('b_override', 'run1', 0.9, 'mallard', 0.8, 1.0, 'BirdConfirmed', '[]', '{\"bundle_id\":\"b_override\",\"primary_path\":\"/tmp/a.jpg\",\"sidecar_paths\":[],\"capture_timestamp\":null,\"gps_coords\":null,\"is_raw\":false}', 1, 'Birds'),
                ('b_auto', 'run1', 0.9, 'mallard', 0.8, 0.8, 'BirdConfirmed', '[]', '{\"bundle_id\":\"b_auto\",\"primary_path\":\"/tmp/b.jpg\",\"sidecar_paths\":[],\"capture_timestamp\":null,\"gps_coords\":null,\"is_raw\":false}', 0, 'Birds');

            INSERT INTO bundle_decisions (
                bundle_id, assigned_species_slug, routing_tier, frame_conf, final_conf,
                detection_conf, top5_predictions_json, is_user_override, category
            ) VALUES
                ('b_override', 'mallard', 'BirdConfirmed', 0.8, 1.0, 0.9, '[]', 1, 'Birds'),
                ('b_auto', 'mallard', 'BirdConfirmed', 0.8, 0.8, 0.9, '[]', 0, 'Birds');
            ",
        )
        .unwrap();
    }

    let db = ManifestDb::open(&db_path).unwrap();

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let b_override_state: String = conn
        .query_row(
            "SELECT review_state FROM bundles WHERE bundle_id = 'b_override'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(b_override_state, "human_corrected");

    let b_auto_state: String = conn
        .query_row(
            "SELECT review_state FROM bundles WHERE bundle_id = 'b_auto'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(b_auto_state, "none");

    let d_override_state: String = conn
        .query_row(
            "SELECT review_state FROM bundle_decisions WHERE bundle_id = 'b_override'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(d_override_state, "human_corrected");

    let decisions = db.query_decisions().unwrap();
    let (dec, _, _) = decisions
        .into_iter()
        .find(|(d, _, _)| d.bundle_id == "b_override")
        .expect("b_override decision should be loaded");
    assert_eq!(
        dec.review_state,
        avicull::types::ReviewState::HumanCorrected
    );
}

#[test]
fn test_db_persists_human_validated_state() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("validated_manifest.sqlite");
    let db = ManifestDb::open(&db_path).unwrap();
    db.record_run("run1", "/tmp", "/tmp", false, "{}").unwrap();

    let mut bundle = dummy_bundle();
    bundle.bundle_id = "b1".to_string();
    let mut decision = dummy_decision();
    decision.bundle_id = "b1".to_string();
    decision.frame_confidence = 0.72;
    decision.final_confidence = 0.72;
    decision.routing_tier = RoutingTier::NeedsReview;
    decision.is_user_override = false;
    decision.review_state = avicull::types::ReviewState::None;

    db.record_bundle("run1", &bundle, &decision).unwrap();
    db.insert_bundle_decision(&decision, &avicull::types::AssetCategory::Bird, None)
        .unwrap();

    db.validate_bundle("b1", RoutingTier::ConfirmedSpecies)
        .unwrap();

    let decisions = db.query_decisions().unwrap();
    let (fetched, _, _) = decisions
        .into_iter()
        .find(|(d, _, _)| d.bundle_id == "b1")
        .expect("b1 decision should be loaded");
    assert_eq!(
        fetched.review_state,
        avicull::types::ReviewState::HumanValidated
    );
    assert!(fetched.is_user_override);
    assert!((fetched.final_confidence - 1.0).abs() < 1e-6);
    assert_eq!(fetched.routing_tier, RoutingTier::ConfirmedSpecies);

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let (b_state, b_override, b_tier): (String, i64, String) = conn
        .query_row(
            "SELECT review_state, is_user_override, routing_tier FROM bundles WHERE bundle_id = 'b1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(b_state, "human_validated");
    assert_eq!(b_override, 1);
    assert_eq!(b_tier, "ConfirmedSpecies");
}

#[test]
fn test_db_backfills_unlinked_hardlink_operations_on_open() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("backfill_manifest.sqlite");

    {
        let db = ManifestDb::open_or_create(&db_path).unwrap();
        db.record_run("run1", "/tmp", "/tmp", false, "{}").unwrap();

        let mut bundle = dummy_bundle();
        bundle.bundle_id = "b1".to_string();
        bundle.source_inode = 12345;
        bundle.original_stem = "1X7A0498".to_string();

        let mut decision = dummy_decision();
        decision.bundle_id = "b1".to_string();

        db.record_bundle("run1", &bundle, &decision).unwrap();
    }

    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        conn.execute(
            "INSERT INTO hardlink_operations (run_id, bundle_id, source_path, dest_path, source_inode, status, operation_type, executed_at)
             VALUES ('run1', NULL, '/photos/Trips/1X7A0498.CR3', '/photos/By_Species/1X7A0498.CR3', 12345, 'linked', 'hardlink', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO hardlink_operations (run_id, bundle_id, source_path, dest_path, source_inode, status, operation_type, executed_at)
             VALUES ('run1', '', '/photos/Trips/1X7A0498_Needs_Review_Sparrow.CR3', '/photos/By_Species/1X7A0498_Needs_Review_Sparrow.CR3', 0, 'renamed', 'in_place_rename', '2026-01-01T00:00:01Z')",
            [],
        )
        .unwrap();
    }

    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let ops = db.get_bundle_operations("b1").unwrap();
    assert_eq!(ops.len(), 2);
    assert!(ops.iter().all(|op| op.bundle_id == "b1"));
    assert_eq!(ops[0].source_inode, 12345);
    assert_eq!(ops[1].source_inode, 0);
}

#[test]
fn test_like_wildcard_escaping_in_child_and_hardlink_queries() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("like_escape.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run("run1", "/tmp", "/tmp", false, "{}").unwrap();

    let mut b1 = dummy_bundle();
    b1.bundle_id = "2024_05_A::b1".to_string();
    b1.trip_folder_name = "2024_05_A".to_string();
    b1.relative_path = Some(PathBuf::from("2024_05_A/DSC_0001.JPG"));
    b1.original_stem = "DSC_0001".to_string();
    b1.primary_image = PathBuf::from("/photos/2024_05_A/DSC_0001.JPG");
    b1.sidecar_files = vec![PathBuf::from("/photos/2024_05_A/IMG.CR2.xmp")];
    let mut d1 = dummy_decision();
    d1.bundle_id = b1.bundle_id.clone();
    db.record_bundle("run1", &b1, &d1).unwrap();
    db.insert_bundle_decision(&d1, &AssetCategory::Bird, None)
        .unwrap();

    let mut b2 = dummy_bundle();
    b2.bundle_id = "2024X05_A::b2".to_string();
    b2.trip_folder_name = "2024X05_A".to_string();
    b2.relative_path = Some(PathBuf::from("2024X05_A/DSCX0001.JPG"));
    b2.original_stem = "DSCX0001".to_string();
    b2.primary_image = PathBuf::from("/photos/2024X05_A/DSCX0001.JPG");
    b2.sidecar_files = vec![PathBuf::from("/photos/2024X05_A/IMG.JPG.xmp")];
    let mut d2 = dummy_decision();
    d2.bundle_id = b2.bundle_id.clone();
    db.record_bundle("run1", &b2, &d2).unwrap();

    db.record_hardlink_operations(&[
        HardlinkOperation {
            op_id: None,
            run_id: "run1".to_string(),
            bundle_id: b1.bundle_id.clone(),
            source_path: PathBuf::from("/photos/2024_05_A/DSC_0001.JPG"),
            dest_path: PathBuf::from("/dest/DSC_0001.JPG"),
            source_inode: 101,
            status: "linked".to_string(),
            operation_type: "hardlink".to_string(),
            executed_at: None,
        },
        HardlinkOperation {
            op_id: None,
            run_id: "run1".to_string(),
            bundle_id: b2.bundle_id.clone(),
            source_path: PathBuf::from("/photos/2024X05_A/DSCX0001.JPG"),
            dest_path: PathBuf::from("/dest/DSCX0001.JPG"),
            source_inode: 102,
            status: "linked".to_string(),
            operation_type: "hardlink".to_string(),
            executed_at: None,
        },
        HardlinkOperation {
            op_id: None,
            run_id: "run1".to_string(),
            bundle_id: b1.bundle_id.clone(),
            source_path: PathBuf::from("/photos/2024_05_A/IMG.CR2.xmp"),
            dest_path: PathBuf::from("/dest/IMG.CR2.xmp"),
            source_inode: 103,
            status: "linked".to_string(),
            operation_type: "hardlink".to_string(),
            executed_at: None,
        },
        HardlinkOperation {
            op_id: None,
            run_id: "run1".to_string(),
            bundle_id: b2.bundle_id.clone(),
            source_path: PathBuf::from("/photos/2024X05_A/IMG.JPG.xmp"),
            dest_path: PathBuf::from("/dest/IMG.JPG.xmp"),
            source_inode: 104,
            status: "linked".to_string(),
            operation_type: "hardlink".to_string(),
            executed_at: None,
        },
    ])
    .unwrap();

    // Underscore in "2024_05_A" must not match "2024X05_A".
    assert_eq!(db.count_child_bundles("2024_05_A").unwrap(), 1);

    // Underscore in "DSC_0001.JPG" must not update "DSCX0001.JPG".
    let updated = db
        .update_hardlink_destination_by_filename(
            &b1.bundle_id,
            "DSC_0001.JPG",
            Path::new("/new/DSC_0001.JPG"),
        )
        .unwrap();
    assert!(updated);

    // Two .xmp files with different stems must not cross-match.
    let updated_xmp = db
        .update_hardlink_destination_by_filename(
            &b1.bundle_id,
            "IMG.CR2.xmp",
            Path::new("/new/IMG.CR2.xmp"),
        )
        .unwrap();
    assert!(updated_xmp);

    // Pruning "2024_05_A" must leave "2024X05_A" intact.
    db.prune_child_records("2024_05_A").unwrap();
    assert_eq!(db.count_child_bundles("2024_05_A").unwrap(), 0);
    assert_eq!(db.count_child_bundles("2024X05_A").unwrap(), 1);
}

#[test]
fn test_import_child_manifest_atomic_rollback_on_missing_child_db() {
    let tmp = tempdir().unwrap();
    let parent_db_path = tmp.path().join("parent.sqlite");
    let db = ManifestDb::open_or_create(&parent_db_path).unwrap();
    db.record_run("run1", "/tmp", "/tmp", false, "{}").unwrap();

    let mut b1 = dummy_bundle();
    b1.bundle_id = "trip_a::b1".to_string();
    b1.trip_folder_name = "trip_a".to_string();
    b1.relative_path = Some(PathBuf::from("trip_a/b1.jpg"));
    let mut d1 = dummy_decision();
    d1.bundle_id = b1.bundle_id.clone();
    db.record_bundle("run1", &b1, &d1).unwrap();
    db.insert_bundle_decision(&d1, &AssetCategory::Bird, None)
        .unwrap();

    let missing_child = tmp.path().join("does_not_exist.sqlite");
    let res = db.import_child_manifest(&missing_child, Path::new("trip_a"));
    assert!(res.is_err());

    // Existing trip_a rows must be preserved atomically.
    assert_eq!(db.count_child_bundles("trip_a").unwrap(), 1);
}

#[test]
fn test_dual_table_parity_and_human_validated_preservation() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("parity.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run("run1", "/tmp", "/tmp", false, "{}").unwrap();

    let mut b1 = dummy_bundle();
    b1.bundle_id = "b1".to_string();
    let mut d1 = dummy_decision();
    d1.bundle_id = "b1".to_string();
    db.record_bundle("run1", &b1, &d1).unwrap();
    db.insert_bundle_decision(&d1, &AssetCategory::Bird, None)
        .unwrap();

    // Validate the bundle -> HumanValidated.
    db.validate_bundle("b1", RoutingTier::ConfirmedSpecies)
        .unwrap();

    // Verify bundles <-> bundle_decisions parity.
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let (b_state, b_override): (String, i64) = conn
        .query_row(
            "SELECT review_state, is_user_override FROM bundles WHERE bundle_id = 'b1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(b_state, "human_validated");
    assert_eq!(b_override, 1);

    // Calling insert_bundle_decision with AI state must NOT overwrite HumanValidated.
    let mut ai_dec = dummy_decision();
    ai_dec.bundle_id = "b1".to_string();
    db.insert_bundle_decision(&ai_dec, &AssetCategory::Bird, None)
        .unwrap();

    let fetched = db
        .get_all_bundles(None)
        .unwrap()
        .into_iter()
        .find(|(_, b)| b.bundle_id == "b1")
        .unwrap();
    assert_eq!(fetched.0.review_state, ReviewState::HumanValidated);

    // update_bundle_cleansed must keep bundles <-> bundle_decisions in sync.
    db.update_bundle_cleansed(
        "b1",
        "Bird",
        "Cardinalis cardinalis",
        RoutingTier::ConfirmedSpecies,
        0.99,
    )
    .unwrap();
    let b_species: String = conn
        .query_row(
            "SELECT assigned_species_slug FROM bundles WHERE bundle_id = 'b1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let d_species: String = conn
        .query_row(
            "SELECT assigned_species_slug FROM bundle_decisions WHERE bundle_id = 'b1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(b_species, "Cardinalis cardinalis");
    assert_eq!(d_species, "Cardinalis cardinalis");
}

#[test]
fn test_rollback_inplace_renames_does_not_clobber_existing_source() {
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("rollback_clobber.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run("run1", "/tmp", "/tmp", false, "{}").unwrap();

    let mut b1 = dummy_bundle();
    b1.bundle_id = "b1".to_string();
    let mut d1 = dummy_decision();
    d1.bundle_id = "b1".to_string();
    db.record_bundle("run1", &b1, &d1).unwrap();
    db.insert_bundle_decision(&d1, &AssetCategory::Bird, None)
        .unwrap();

    let src = tmp.path().join("IMG_0001.JPG");
    let dst = tmp.path().join("IMG_0001_Cardinal.JPG");
    std::fs::write(&src, b"new-source-file").unwrap();
    std::fs::write(&dst, b"renamed-file").unwrap();

    db.record_inplace_rename("run1", &src, &dst).unwrap();

    let rolled_back = db.rollback_inplace_renames("run1").unwrap();
    assert_eq!(rolled_back, 0);
    assert_eq!(std::fs::read(&src).unwrap(), b"new-source-file");
    assert!(dst.exists());
}
