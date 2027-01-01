//! # Tests for Non-Mutating `preview_reclassify` and `dry_run` Immutability
//!
//! Validates:
//! - `reclassify_from_cached_embeddings` performs zero SQLite writes and skips
//!   catalog regeneration when `dry_run == true`.
//! - `preview_reclassify` reports location-prior changes without mutating SQLite
//!   or creating catalog files.
//! - `preview_reclassify` preserves human-reviewed rows (`HumanCorrected` and
//!   `HumanValidated`) and flags rows lacking a valid 512-d embedding with
//!   `missing_embedding == true` and `changed == false`.

use avicull::catalog::DEFAULT_CATALOG_FILENAME;
use avicull::classifier::{write_region_cache, RegionCacheEntry};
use avicull::cli::{OrganizeArgs, ReclassifyMode};
use avicull::db::ManifestDb;
use avicull::organizer::{
    preview_reclassify, reclassify_from_cached_embeddings, ReclassifyDiffRow,
};
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, GpsCoordinate, LocationSource,
    OrganizeConfig, ReviewState, RoutingTier, SpeciesPrediction,
};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tempfile::tempdir;

type TableSnapshot = (Vec<String>, Vec<String>);

fn snapshot_db(db: &ManifestDb) -> TableSnapshot {
    let conn = db.raw_conn().lock().expect("lock db");
    let bundles = query_table_rows(&conn, "bundles");
    let decisions = query_table_rows(&conn, "bundle_decisions");
    (bundles, decisions)
}

fn query_table_rows(conn: &rusqlite::Connection, table: &str) -> Vec<String> {
    let exists = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
            [table],
            |_| Ok(()),
        )
        .is_ok();
    if !exists {
        return Vec::new();
    }

    let sql = format!("SELECT * FROM {table} ORDER BY bundle_id ASC");
    let mut stmt = conn.prepare(&sql).expect("prepare snapshot query");
    let col_count = stmt.column_count();
    stmt.query_map([], |row| {
        let mut cols = Vec::with_capacity(col_count);
        for idx in 0..col_count {
            let val = row.get_ref(idx)?;
            cols.push(format!("{val:?}"));
        }
        Ok(cols.join("|"))
    })
    .expect("run snapshot query")
    .collect::<Result<Vec<_>, _>>()
    .expect("collect snapshot rows")
}

fn make_models_dir_with_in_rj_cache(root: &Path) -> std::path::PathBuf {
    let models_dir = root.join("models");
    fs::create_dir_all(models_dir.join("region_cache")).expect("create region_cache dir");
    fs::write(
        models_dir.join("taxonomy.json"),
        avicull::types::raw_taxonomy_json(),
    )
    .expect("write taxonomy");
    let fresh = RegionCacheEntry {
        region_code: "IN-RJ".to_string(),
        taxon_ids: vec!["mamm_chinkara1".to_string(), "crseag1".to_string()],
        source: "ebird".to_string(),
        fetched_at_unix_secs: chrono::Utc::now().timestamp().max(0) as u64,
    };
    write_region_cache(&models_dir.join("region_cache").join("IN-RJ.json"), &fresh)
        .expect("write IN-RJ region cache");
    models_dir
}

fn make_bundle(dir: &Path, id: &str, stem: &str, rel_path: Option<&str>) -> AssetBundle {
    let img = dir.join(format!("{stem}.JPG"));
    fs::write(&img, b"fake-jpeg-bytes").expect("write fake jpeg");
    AssetBundle {
        bundle_id: id.to_string(),
        source_inode: fs::metadata(&img).expect("stat img").ino(),
        trip_folder_name: "Ranthambore".to_string(),
        original_stem: stem.to_string(),
        primary_image: img,
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_700_000_000_000),
        gps_coords: Some(GpsCoordinate {
            latitude: 26.0173,
            longitude: 76.5026,
            source: LocationSource::ExifGps,
        }),
        resolved_location_name: Some("Ranthambore".to_string()),
        relative_path: rel_path.map(std::path::PathBuf::from),
    }
}

fn make_saiga_vs_chinkara_decision(
    bundle_id: &str,
    review_state: ReviewState,
    is_user_override: bool,
) -> BundleDecision {
    BundleDecision {
        bundle_id: bundle_id.to_string(),
        burst_id: None,
        detection_confidence: 0.90,
        bbox_xyxy_norm: None,
        top_predictions: vec![
            SpeciesPrediction {
                taxon_id: "mamm_saiga1".to_string(),
                common_name: "Saiga Antelope".to_string(),
                scientific_name: "Saiga tatarica".to_string(),
                folder_slug: "Saiga_Antelope".to_string(),
                visual_prob: 0.6655,
                geo_prior: 1.0,
                combined_score: 0.6655,
            },
            SpeciesPrediction {
                taxon_id: "mamm_chinkara1".to_string(),
                common_name: "Chinkara".to_string(),
                scientific_name: "Gazella bennettii".to_string(),
                folder_slug: "Chinkara".to_string(),
                visual_prob: 0.0372,
                geo_prior: 1.0,
                combined_score: 0.0372,
            },
        ],
        frame_confidence: 0.6655,
        final_confidence: 0.6655,
        classification: Classification::granular(AssetCategory::Mammalia, "Saiga_Antelope"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override,
        review_state,
    }
}

fn valid_embedding() -> Vec<f32> {
    vec![0.1f32; 512]
}

#[test]
fn test_reclassify_dry_run_makes_zero_db_writes() {
    let temp = tempdir().expect("create tempdir");
    let trip_dir = temp.path().join("Ranthambore");
    fs::create_dir_all(&trip_dir).expect("create trip dir");
    let models_dir = make_models_dir_with_in_rj_cache(temp.path());

    let db_path = trip_dir
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().expect("parent")).expect("create catalog dir");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");
    db.record_run("run_init", &trip_dir, &trip_dir, false, "{}")
        .expect("record run");

    let bundle = make_bundle(&trip_dir, "b_dry_1", "DSC_0001", Some("DSC_0001.JPG"));
    let dec = BundleDecision {
        bundle_id: "b_dry_1".to_string(),
        burst_id: None,
        detection_confidence: 0.90,
        bbox_xyxy_norm: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "paisto1".to_string(),
            common_name: "Painted Stork".to_string(),
            scientific_name: "Mycteria leucocephala".to_string(),
            folder_slug: "Painted_Stork".to_string(),
            visual_prob: 0.70,
            geo_prior: 1.0,
            combined_score: 0.70,
        }],
        frame_confidence: 0.70,
        final_confidence: 0.70,
        classification: Classification::granular(AssetCategory::Bird, "Painted_Stork"),
        routing_tier: RoutingTier::NeedsReview,
        is_user_override: false,
        review_state: ReviewState::None,
    };

    db.record_bundles(
        "run_init",
        std::slice::from_ref(&dec),
        std::slice::from_ref(&bundle),
    )
    .expect("record bundle");
    let emb = valid_embedding();
    db.insert_bundle_decision(&dec, &AssetCategory::Bird, Some(&emb))
        .expect("insert decision with embedding");

    let before = snapshot_db(&db);

    let cfg = OrganizeConfig {
        input: trip_dir.clone(),
        output: None,
        dry_run: true,
        reclassify: true,
        reclassify_mode: ReclassifyMode::Fast,
        min_confidence: 0.50,
        models_dir: Some(models_dir),
        no_prompt: true,
        ..Default::default()
    };

    reclassify_from_cached_embeddings(&db, &trip_dir, &cfg)
        .expect("dry_run reclassify must succeed");

    let after = snapshot_db(&db);
    assert_eq!(
        before, after,
        "dry_run = true must perform zero writes to bundles or bundle_decisions"
    );
    assert!(
        !trip_dir.join(DEFAULT_CATALOG_FILENAME).exists(),
        "dry_run = true must not regenerate catalog.html"
    );
}

#[test]
fn test_preview_reclassify_reports_changes_without_mutating_db() {
    let temp = tempdir().expect("create tempdir");
    let trip_dir = temp.path().join("Ranthambore");
    fs::create_dir_all(&trip_dir).expect("create trip dir");
    let models_dir = make_models_dir_with_in_rj_cache(temp.path());

    let db_path = trip_dir
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().expect("parent")).expect("create catalog dir");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");
    db.record_run("run_init", &trip_dir, &trip_dir, false, "{}")
        .expect("record run");

    let bundle = make_bundle(
        &trip_dir,
        "b_prior_1",
        "DSC_0002",
        Some("Ranthambore/DSC_0002.JPG"),
    );
    let dec = make_saiga_vs_chinkara_decision("b_prior_1", ReviewState::None, false);

    db.record_bundles(
        "run_init",
        std::slice::from_ref(&dec),
        std::slice::from_ref(&bundle),
    )
    .expect("record bundle");
    let emb = valid_embedding();
    db.insert_bundle_decision(&dec, &AssetCategory::Mammalia, Some(&emb))
        .expect("insert decision with embedding");

    let before = snapshot_db(&db);

    let mut args = OrganizeArgs {
        input: trip_dir.clone(),
        reclassify: true,
        ..Default::default()
    };
    args.shared.reclassify_mode = ReclassifyMode::Fast;
    args.shared.min_confidence = 0.65;
    args.shared.models_dir = Some(models_dir);
    args.shared.no_prompt = true;

    let rows: Vec<ReclassifyDiffRow> =
        preview_reclassify(&db, &trip_dir, &args).expect("preview_reclassify must succeed");

    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.bundle_id, "b_prior_1");
    assert_eq!(row.original_stem, "DSC_0002");
    assert_eq!(
        row.relative_path.as_deref(),
        Some("Ranthambore/DSC_0002.JPG")
    );
    assert_eq!(row.current_category, AssetCategory::Mammalia);
    assert_eq!(row.current_species_slug, "Saiga_Antelope");
    assert_eq!(row.proposed_species_slug, "Chinkara");
    assert!(!row.is_human_reviewed);
    assert!(!row.missing_embedding);
    assert!(
        row.changed,
        "location prior rerank must report changed == true"
    );

    let after = snapshot_db(&db);
    assert_eq!(
        before, after,
        "preview_reclassify must not mutate bundles or bundle_decisions"
    );
    assert!(
        !trip_dir.join(DEFAULT_CATALOG_FILENAME).exists(),
        "preview_reclassify must not create catalog.html"
    );
}

#[test]
fn test_preview_reclassify_preserves_human_reviewed_and_flags_missing_embedding() {
    let temp = tempdir().expect("create tempdir");
    let trip_dir = temp.path().join("Ranthambore");
    fs::create_dir_all(&trip_dir).expect("create trip dir");
    let models_dir = make_models_dir_with_in_rj_cache(temp.path());

    let db_path = trip_dir
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().expect("parent")).expect("create catalog dir");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");
    db.record_run("run_init", &trip_dir, &trip_dir, false, "{}")
        .expect("record run");

    let b_human = make_bundle(&trip_dir, "b_human", "DSC_0010", Some("DSC_0010.JPG"));
    let d_human = make_saiga_vs_chinkara_decision("b_human", ReviewState::HumanCorrected, true);

    let b_validated = make_bundle(&trip_dir, "b_validated", "DSC_0011", Some("DSC_0011.JPG"));
    let d_validated =
        make_saiga_vs_chinkara_decision("b_validated", ReviewState::HumanValidated, false);

    let b_no_emb = make_bundle(&trip_dir, "b_no_emb", "DSC_0012", Some("DSC_0012.JPG"));
    let d_no_emb = make_saiga_vs_chinkara_decision("b_no_emb", ReviewState::None, false);

    db.record_bundles(
        "run_init",
        &[d_human.clone(), d_validated.clone(), d_no_emb.clone()],
        &[b_human, b_validated, b_no_emb],
    )
    .expect("record bundles");
    let emb = valid_embedding();
    db.insert_bundle_decision(&d_human, &AssetCategory::Mammalia, Some(&emb))
        .expect("insert human decision with embedding");
    db.insert_bundle_decision(&d_validated, &AssetCategory::Mammalia, Some(&emb))
        .expect("insert validated decision with embedding");
    // Intentionally omit embedding for b_no_emb.

    let before = snapshot_db(&db);

    let cfg = OrganizeConfig {
        input: trip_dir.clone(),
        reclassify: true,
        reclassify_mode: ReclassifyMode::Fast,
        min_confidence: 0.65,
        models_dir: Some(models_dir),
        no_prompt: true,
        ..Default::default()
    };

    let rows = preview_reclassify(&db, &trip_dir, &cfg).expect("preview_reclassify must succeed");
    assert_eq!(rows.len(), 3);

    let row_human = rows
        .iter()
        .find(|r| r.bundle_id == "b_human")
        .expect("human row");
    assert!(row_human.is_human_reviewed);
    assert!(!row_human.missing_embedding);
    assert!(!row_human.changed);
    assert_eq!(
        row_human.proposed_species_slug,
        row_human.current_species_slug
    );
    assert_eq!(row_human.proposed_tier, row_human.current_tier);

    let row_val = rows
        .iter()
        .find(|r| r.bundle_id == "b_validated")
        .expect("validated row");
    assert!(row_val.is_human_reviewed);
    assert!(!row_val.missing_embedding);
    assert!(!row_val.changed);
    assert_eq!(row_val.proposed_species_slug, row_val.current_species_slug);

    let row_no_emb = rows
        .iter()
        .find(|r| r.bundle_id == "b_no_emb")
        .expect("missing embedding row");
    assert!(!row_no_emb.is_human_reviewed);
    assert!(row_no_emb.missing_embedding);
    assert!(!row_no_emb.changed);
    assert_eq!(
        row_no_emb.proposed_species_slug,
        row_no_emb.current_species_slug
    );
    assert_eq!(row_no_emb.proposed_tier, row_no_emb.current_tier);

    let after = snapshot_db(&db);
    assert_eq!(before, after, "preview_reclassify must not mutate DB");
}

#[test]
fn test_reclassify_apply_preserves_missing_and_zero_embeddings_like_preview() {
    let temp = tempdir().expect("create tempdir");
    let trip_dir = temp.path().join("Ranthambore");
    fs::create_dir_all(&trip_dir).expect("create trip dir");
    let models_dir = make_models_dir_with_in_rj_cache(temp.path());

    let db_path = trip_dir
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().expect("parent")).expect("create catalog dir");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");
    db.record_run("run_init", &trip_dir, &trip_dir, false, "{}")
        .expect("record run");

    let b_missing = make_bundle(&trip_dir, "b_missing", "DSC_0020", Some("DSC_0020.JPG"));
    let d_missing = make_saiga_vs_chinkara_decision("b_missing", ReviewState::None, false);

    let b_zero = make_bundle(&trip_dir, "b_zero", "DSC_0021", Some("DSC_0021.JPG"));
    let d_zero = make_saiga_vs_chinkara_decision("b_zero", ReviewState::None, false);

    let b_valid = make_bundle(&trip_dir, "b_valid", "DSC_0022", Some("DSC_0022.JPG"));
    let d_valid = make_saiga_vs_chinkara_decision("b_valid", ReviewState::None, false);

    db.record_bundles(
        "run_init",
        &[d_missing, d_zero.clone(), d_valid.clone()],
        &[b_missing, b_zero, b_valid],
    )
    .expect("record bundles");

    let zero_blob = vec![0u8; 2048];
    let valid_emb = valid_embedding();
    db.insert_bundle_decision(&d_zero, &AssetCategory::Mammalia, None)
        .expect("insert zero-embedding decision row");
    db.raw_conn()
        .lock()
        .expect("lock")
        .execute(
            "UPDATE bundle_decisions SET visual_embedding = ?1 WHERE bundle_id = 'b_zero'",
            [zero_blob.as_slice()],
        )
        .expect("seed raw 2048-byte all-zero embedding blob");
    db.insert_bundle_decision(&d_valid, &AssetCategory::Mammalia, Some(&valid_emb))
        .expect("insert valid embedding");

    let cfg = OrganizeConfig {
        input: trip_dir.clone(),
        dry_run: false,
        reclassify: true,
        reclassify_mode: ReclassifyMode::Fast,
        min_confidence: 0.65,
        models_dir: Some(models_dir),
        no_prompt: true,
        ..Default::default()
    };

    let preview = preview_reclassify(&db, &trip_dir, &cfg).expect("preview must succeed");
    assert!(
        !preview
            .iter()
            .find(|r| r.bundle_id == "b_missing")
            .unwrap()
            .changed
    );
    assert!(
        preview
            .iter()
            .find(|r| r.bundle_id == "b_missing")
            .unwrap()
            .missing_embedding
    );
    assert!(
        !preview
            .iter()
            .find(|r| r.bundle_id == "b_zero")
            .unwrap()
            .changed
    );
    assert!(
        preview
            .iter()
            .find(|r| r.bundle_id == "b_zero")
            .unwrap()
            .missing_embedding
    );
    assert!(
        preview
            .iter()
            .find(|r| r.bundle_id == "b_valid")
            .unwrap()
            .changed
    );

    reclassify_from_cached_embeddings(&db, &trip_dir, &cfg).expect("apply must succeed");

    let bundles = db.get_all_bundles(None).expect("load bundles");
    let by_id: std::collections::HashMap<_, _> = bundles
        .into_iter()
        .map(|(d, _)| (d.bundle_id.clone(), d))
        .collect();
    assert_eq!(by_id["b_missing"].assigned_species_slug(), "Saiga_Antelope");
    assert_eq!(by_id["b_zero"].assigned_species_slug(), "Saiga_Antelope");
    assert_eq!(by_id["b_valid"].assigned_species_slug(), "Chinkara");

    let zero_blob_len: Option<usize> = db
        .raw_conn()
        .lock()
        .expect("lock")
        .query_row(
            "SELECT LENGTH(visual_embedding) FROM bundle_decisions WHERE bundle_id = 'b_zero'",
            [],
            |row| row.get(0),
        )
        .expect("query zero embedding length");
    assert_eq!(
        zero_blob_len,
        Some(2048),
        "apply must preserve existing all-zero embedding blob rather than clearing it to NULL"
    );
}

fn seed_single_bundle_reclassify_db(root: &Path) -> (ManifestDb, PathBuf) {
    let trip_dir = root.join("Ranthambore");
    fs::create_dir_all(&trip_dir).expect("create trip dir");
    let db_path = trip_dir
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().expect("parent")).expect("create catalog dir");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");
    db.record_run("run_init", &trip_dir, &trip_dir, false, "{}")
        .expect("record run");

    let bundle = make_bundle(&trip_dir, "b_models_1", "DSC_0040", Some("DSC_0040.JPG"));
    let dec = make_saiga_vs_chinkara_decision("b_models_1", ReviewState::None, false);
    db.record_bundles(
        "run_init",
        std::slice::from_ref(&dec),
        std::slice::from_ref(&bundle),
    )
    .expect("record bundle");
    let emb = valid_embedding();
    db.insert_bundle_decision(&dec, &AssetCategory::Mammalia, Some(&emb))
        .expect("insert decision");
    (db, trip_dir)
}

fn dir_immutability_snapshot(dir: &Path) -> Vec<(String, u64, Option<SystemTime>)> {
    let mut rows: Vec<(String, u64, Option<SystemTime>)> = fs::read_dir(dir)
        .expect("read dir")
        .flatten()
        .map(|entry| {
            let meta = entry.metadata().expect("metadata");
            (
                entry.file_name().to_string_lossy().to_string(),
                meta.len(),
                meta.modified().ok(),
            )
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

fn write_sentinel(models_dir: &Path) -> PathBuf {
    let sentinel = models_dir.join("sentinel.bin");
    fs::write(&sentinel, b"sentinel-content").expect("write sentinel");
    let old_time = SystemTime::now() - Duration::from_secs(30);
    let _ = fs::File::open(&sentinel)
        .expect("open sentinel")
        .set_modified(old_time);
    sentinel
}

#[test]
fn test_preview_reclassify_does_not_mutate_models_directory() {
    let temp = tempdir().expect("create tempdir");
    let (db, trip_dir) = seed_single_bundle_reclassify_db(temp.path());
    let models_dir = temp.path().join("models_readonly");
    fs::create_dir_all(&models_dir).expect("create models dir");
    let sentinel = write_sentinel(&models_dir);

    let entries_before = dir_immutability_snapshot(&models_dir);
    let sentinel_mtime_before = fs::metadata(&sentinel)
        .expect("stat sentinel")
        .modified()
        .expect("sentinel mtime");
    let db_before = snapshot_db(&db);

    let cfg = OrganizeConfig {
        input: trip_dir.clone(),
        dry_run: true,
        reclassify: true,
        reclassify_mode: ReclassifyMode::Fast,
        min_confidence: 0.65,
        models_dir: Some(models_dir.clone()),
        no_prompt: true,
        ..Default::default()
    };
    preview_reclassify(&db, &trip_dir, &cfg).expect("preview must succeed");

    assert!(
        !models_dir.join("regional_checklists.json").exists(),
        "preview_reclassify must not extract regional_checklists.json"
    );
    assert_eq!(
        dir_immutability_snapshot(&models_dir),
        entries_before,
        "preview_reclassify must leave models directory contents and mtimes unchanged"
    );
    assert_eq!(
        fs::metadata(&sentinel)
            .expect("stat sentinel")
            .modified()
            .expect("sentinel mtime"),
        sentinel_mtime_before,
        "preview_reclassify must not touch sentinel mtime"
    );
    assert_eq!(
        snapshot_db(&db),
        db_before,
        "preview_reclassify must not mutate SQLite"
    );
}

#[test]
fn test_reclassify_dry_run_does_not_mutate_models_directory_and_apply_refreshes_checklist() {
    let temp = tempdir().expect("create tempdir");
    let (db, trip_dir) = seed_single_bundle_reclassify_db(temp.path());
    let models_dir = temp.path().join("models_dry");
    fs::create_dir_all(&models_dir).expect("create models dir");
    let sentinel = write_sentinel(&models_dir);

    let entries_before = dir_immutability_snapshot(&models_dir);
    let sentinel_mtime_before = fs::metadata(&sentinel)
        .expect("stat sentinel")
        .modified()
        .expect("sentinel mtime");
    let db_before = snapshot_db(&db);

    let mut cfg = OrganizeConfig {
        input: trip_dir.clone(),
        dry_run: true,
        reclassify: true,
        reclassify_mode: ReclassifyMode::Fast,
        min_confidence: 0.65,
        models_dir: Some(models_dir.clone()),
        no_prompt: true,
        ..Default::default()
    };
    reclassify_from_cached_embeddings(&db, &trip_dir, &cfg).expect("dry run must succeed");

    assert!(
        !models_dir.join("regional_checklists.json").exists(),
        "dry-run reclassify must not extract regional_checklists.json"
    );
    assert_eq!(
        dir_immutability_snapshot(&models_dir),
        entries_before,
        "dry-run reclassify must leave models directory contents and mtimes unchanged"
    );
    assert_eq!(
        fs::metadata(&sentinel)
            .expect("stat sentinel")
            .modified()
            .expect("sentinel mtime"),
        sentinel_mtime_before,
        "dry-run reclassify must not touch sentinel mtime"
    );
    assert_eq!(
        snapshot_db(&db),
        db_before,
        "dry-run reclassify must not mutate SQLite"
    );

    cfg.dry_run = false;
    reclassify_from_cached_embeddings(&db, &trip_dir, &cfg)
        .expect("non-dry-run reclassify must succeed");
    let checklist = models_dir.join("regional_checklists.json");
    assert!(
        checklist.exists(),
        "normal non-dry-run reclassify must still refresh regional_checklists.json"
    );
    assert_eq!(
        fs::read(&checklist).expect("read checklist"),
        avicull::classifier::EMBEDDED_REGIONAL_CHECKLISTS_JSON.as_bytes(),
        "refreshed checklist must match embedded asset"
    );
}

#[test]
fn test_preview_and_dry_run_do_not_create_missing_models_directory() {
    let temp = tempdir().expect("create tempdir");
    let (db, trip_dir) = seed_single_bundle_reclassify_db(temp.path());
    let missing_models_dir = temp.path().join("does_not_exist").join("models");

    let cfg = OrganizeConfig {
        input: trip_dir.clone(),
        dry_run: true,
        reclassify: true,
        reclassify_mode: ReclassifyMode::Fast,
        min_confidence: 0.65,
        models_dir: Some(missing_models_dir.clone()),
        no_prompt: true,
        ..Default::default()
    };

    preview_reclassify(&db, &trip_dir, &cfg).expect("preview must succeed with missing models dir");
    assert!(
        !missing_models_dir.exists(),
        "preview_reclassify must not create a nonexistent requested models directory"
    );

    reclassify_from_cached_embeddings(&db, &trip_dir, &cfg)
        .expect("dry run must succeed with missing models dir");
    assert!(
        !missing_models_dir.exists(),
        "dry-run reclassify must not create a nonexistent requested models directory"
    );
}

#[test]
fn test_preview_reclassify_propagates_corrupt_embedding_error() {
    let temp = tempdir().expect("create tempdir");
    let trip_dir = temp.path().join("Ranthambore");
    fs::create_dir_all(&trip_dir).expect("create trip dir");
    let models_dir = make_models_dir_with_in_rj_cache(temp.path());

    let db_path = trip_dir
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().expect("parent")).expect("create catalog dir");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");
    db.record_run("run_init", &trip_dir, &trip_dir, false, "{}")
        .expect("record run");

    let bundle = make_bundle(&trip_dir, "b_corrupt", "DSC_0030", Some("DSC_0030.JPG"));
    let dec = make_saiga_vs_chinkara_decision("b_corrupt", ReviewState::None, false);
    db.record_bundles(
        "run_init",
        std::slice::from_ref(&dec),
        std::slice::from_ref(&bundle),
    )
    .expect("record bundle");
    let emb = valid_embedding();
    db.insert_bundle_decision(&dec, &AssetCategory::Mammalia, Some(&emb))
        .expect("insert decision");

    db.raw_conn()
        .lock()
        .expect("lock")
        .execute(
            "UPDATE bundle_decisions SET visual_embedding = X'01020304' WHERE bundle_id = 'b_corrupt'",
            [],
        )
        .expect("corrupt embedding blob");

    let cfg = OrganizeConfig {
        input: trip_dir.clone(),
        reclassify: true,
        reclassify_mode: ReclassifyMode::Fast,
        models_dir: Some(models_dir),
        no_prompt: true,
        ..Default::default()
    };

    let err = preview_reclassify(&db, &trip_dir, &cfg)
        .expect_err("corrupt embedding blob must surface an error");
    assert!(
        err.to_string().contains("b_corrupt"),
        "error should identify bundle id, got: {err}"
    );
}
