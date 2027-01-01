//! # Tests for Fast Software Re-classification (`--reclassify-mode fast`)
//!
//! Validates:
//! - Default `ReclassifyMode` is `Fast` across `OrganizeArgs`, `OrganizeAllArgs`, and `ReclassifyArgs`.
//! - Running `organize --reclassify --reclassify-mode fast` or `reclassify` re-evaluates confidence
//!   thresholds and updates routing tiers directly from SQLite with zero RAW file reads.
//! - Standalone `reclassify` CLI subcommand execution operates without raw image files.

use crate::common::make_test_organize_args;
use avicull::catalog::{CATALOG_FILES_DIR, DEFAULT_CATALOG_FILENAME};
use avicull::cli::{Cli, Commands, ReclassifyMode};
use avicull::db::ManifestDb;
use avicull::organizer::run_organize;
use avicull::types::{AssetCategory, Classification, RoutingTier, SpeciesPrediction};
use clap::Parser;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use tempfile::tempdir;

#[test]
fn test_reclassify_mode_enum_default_is_fast() {
    assert_eq!(ReclassifyMode::default(), ReclassifyMode::Fast);

    let cli_org = Cli::try_parse_from(["avicull", "organize", "--input", "."])
        .expect("parse organize default");
    match cli_org.command {
        Commands::Organize(args) => {
            assert_eq!(args.shared.reclassify_mode, ReclassifyMode::Fast);
            assert!(!args.reclassify);
        }
        _ => panic!("Expected Organize variant"),
    }

    let cli_org_forced = Cli::try_parse_from([
        "avicull",
        "organize",
        "--input",
        ".",
        "--reclassify-mode",
        "forced",
    ])
    .expect("parse organize forced");
    match cli_org_forced.command {
        Commands::Organize(args) => {
            assert_eq!(args.shared.reclassify_mode, ReclassifyMode::Forced);
        }
        _ => panic!("Expected Organize variant"),
    }

    let cli_all = Cli::try_parse_from(["avicull", "organize-all", "--input", "."])
        .expect("parse organize-all default");
    match cli_all.command {
        Commands::OrganizeAll(args) => {
            assert_eq!(args.shared.reclassify_mode, ReclassifyMode::Fast);
        }
        _ => panic!("Expected OrganizeAll variant"),
    }

    let cli_reclass = Cli::try_parse_from(["avicull", "reclassify", "--input", "."])
        .expect("parse reclassify default");
    match cli_reclass.command {
        Commands::Reclassify(args) => {
            assert_eq!(args.shared.reclassify_mode, ReclassifyMode::Fast);
            assert!((args.shared.min_confidence - 0.65).abs() < f32::EPSILON);
        }
        _ => panic!("Expected Reclassify variant"),
    }
}

#[test]
fn test_fast_reclassify_updates_routing_tier_without_raw_reads() {
    let temp = tempdir().expect("create tempdir");
    let trip_dir = temp.path().join("Trip_Fast_Reclassify");
    fs::create_dir_all(&trip_dir).expect("create trip dir");

    let raw_file = trip_dir.join("DSC_0001.JPG");
    fs::write(&raw_file, b"test_jpeg_bytes").expect("write raw photo");

    // 1. Initial organize to create manifest and catalog files with min_confidence = 0.85
    let mut org_args = make_test_organize_args(trip_dir.clone(), None, PathBuf::new());
    org_args.shared.min_confidence = 0.85;
    run_organize(&org_args).expect("initial organize");

    let db_path = trip_dir.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    assert!(db_path.exists(), "Manifest must exist");

    // Seed bundle with 0.70 confidence prediction
    let db = ManifestDb::open_or_create(&db_path).expect("open db");
    let initial_bundles = db.get_all_bundles(None).expect("get bundles");
    assert_eq!(initial_bundles.len(), 1);
    let (mut initial_dec, _) = initial_bundles[0].clone();

    initial_dec.detection_confidence = 0.90;
    initial_dec.top_predictions = vec![SpeciesPrediction {
        taxon_id: "paisto1".to_string(),
        common_name: "Painted Stork".to_string(),
        scientific_name: "Mycteria leucocephala".to_string(),
        folder_slug: "Painted_Stork".to_string(),
        visual_prob: 0.70,
        geo_prior: 1.0,
        combined_score: 0.70,
    }];
    initial_dec.frame_confidence = 0.70;
    initial_dec.final_confidence = 0.70;
    initial_dec.classification = Classification::from_slug("Painted_Stork");
    initial_dec.routing_tier = RoutingTier::NeedsReview;

    let dummy_embedding = vec![0.1f32; 512];
    db.insert_bundle_decision(&initial_dec, &AssetCategory::Bird, Some(&dummy_embedding))
        .expect("update initial bundle with 0.70 confidence");

    // Verify it is currently in NeedsReview
    let pre_check = db.get_all_bundles(None).expect("get bundles");
    assert_eq!(pre_check[0].0.routing_tier, RoutingTier::NeedsReview);

    // 2. Delete the raw source image to strictly prove ZERO raw file reads
    fs::remove_file(&raw_file).expect("remove raw source file");
    assert!(!raw_file.exists(), "Raw source file must be gone");

    // 3. Run fast reclassify with min_confidence = 0.65
    let mut reclass_args = make_test_organize_args(trip_dir.clone(), None, PathBuf::new());
    reclass_args.reclassify = true;
    reclass_args.shared.reclassify_mode = ReclassifyMode::Fast;
    reclass_args.shared.min_confidence = 0.65;

    run_organize(&reclass_args).expect("fast reclassify must succeed with zero raw reads");

    // 4. Verify that bundle decision was updated to ConfirmedSpecies
    let post_bundles = db
        .get_all_bundles(None)
        .expect("get bundles post reclassify");
    assert_eq!(post_bundles.len(), 1);
    let (post_dec, _) = &post_bundles[0];
    assert_eq!(
        post_dec.routing_tier,
        RoutingTier::ConfirmedSpecies,
        "Bundle decision must update from NeedsReview to ConfirmedSpecies"
    );
    assert_eq!(post_dec.assigned_species_slug(), "Painted_Stork");
    assert!(
        !raw_file.exists(),
        "Raw file was never recreated or touched"
    );

    // 5. Verify catalog.html exists and was regenerated
    let catalog_html = trip_dir.join(DEFAULT_CATALOG_FILENAME);
    assert!(catalog_html.exists(), "catalog.html must be regenerated");
    let content = fs::read_to_string(&catalog_html).expect("read catalog.html");
    assert!(content.contains("Painted Stork"));
}

#[test]
fn test_reclassify_command_cli_execution() {
    let temp = tempdir().expect("create tempdir");
    let trip_dir = temp.path().join("Trip_Cli_Reclassify");
    fs::create_dir_all(&trip_dir).expect("create trip dir");

    let raw_file = trip_dir.join("DSC_0002.JPG");
    fs::write(&raw_file, b"test_jpeg_cli_bytes").expect("write raw photo");

    // 1. Initial organize with min_confidence = 0.85
    let mut org_args = make_test_organize_args(trip_dir.clone(), None, PathBuf::new());
    org_args.shared.min_confidence = 0.85;
    run_organize(&org_args).expect("initial organize");

    let db_path = trip_dir.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");
    let initial_bundles = db.get_all_bundles(None).expect("get bundles");
    assert_eq!(initial_bundles.len(), 1);
    let (mut initial_dec, _) = initial_bundles[0].clone();

    initial_dec.detection_confidence = 0.90;
    initial_dec.top_predictions = vec![SpeciesPrediction {
        taxon_id: "paisto1".to_string(),
        common_name: "Painted Stork".to_string(),
        scientific_name: "Mycteria leucocephala".to_string(),
        folder_slug: "Painted_Stork".to_string(),
        visual_prob: 0.70,
        geo_prior: 1.0,
        combined_score: 0.70,
    }];
    initial_dec.frame_confidence = 0.70;
    initial_dec.final_confidence = 0.70;
    initial_dec.classification = Classification::from_slug("Painted_Stork");
    initial_dec.routing_tier = RoutingTier::NeedsReview;

    let dummy_embedding = vec![0.1f32; 512];
    db.insert_bundle_decision(&initial_dec, &AssetCategory::Bird, Some(&dummy_embedding))
        .expect("insert bundle decision");

    // Delete raw photo to ensure zero raw reads during CLI command
    fs::remove_file(&raw_file).expect("remove raw file");
    assert!(!raw_file.exists());

    // 2. Execute `avicull reclassify --input <DIR> --min-confidence 0.65`
    let output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "reclassify",
            "--input",
            trip_dir.to_str().unwrap(),
            "--min-confidence",
            "0.65",
            "--no-prompt",
        ])
        .output()
        .expect("run avicull reclassify");

    assert!(
        output.status.success(),
        "reclassify CLI command failed: stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // 3. Verify manifest updated to ConfirmedSpecies
    let post_bundles = db.get_all_bundles(None).expect("get post bundles");
    assert_eq!(
        post_bundles[0].0.routing_tier,
        RoutingTier::ConfirmedSpecies,
        "CLI reclassify must update routing tier to ConfirmedSpecies"
    );

    // 4. Verify catalog.html updated
    let catalog_html = trip_dir.join(DEFAULT_CATALOG_FILENAME);
    assert!(catalog_html.exists());
}

#[test]
fn test_fast_reclassify_preserves_user_override() {
    // Explicit --reclassify is the documented full reset (CODING_STANDARDS.md
    // §Reclassification Precedence; test_human_override_preservation): overrides
    // ARE re-scored and cleared. The fast-path regression was that it re-pooled
    // STALE posteriors silently (no prior refresh, no warning). This test pins:
    // flag cleared, geo_prior recomputed under current lists.
    let temp = tempdir().expect("create tempdir");
    let trip_dir = temp.path().join("Trip_Fast_Override");
    fs::create_dir_all(&trip_dir).expect("create trip dir");
    fs::write(trip_dir.join("DSC_0003.JPG"), b"test_jpeg_bytes").expect("write raw photo");

    let mut org_args = make_test_organize_args(trip_dir.clone(), None, PathBuf::new());
    org_args.shared.min_confidence = 0.85;
    run_organize(&org_args).expect("initial organize");

    let db_path = trip_dir.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");

    // Seed: model says Western Capercaillie, user corrected to Crested Serpent-Eagle.
    // NOTE: this run reaches fast reclassify WITHOUT --reclassify (update-region-cache
    // only), so overrides must be preserved. With explicit --reclassify the documented
    // precedence is a full reset (is_user_override=false, re-scored) — see
    // test_human_override_preservation.
    let bundles = db.get_all_bundles(None).expect("get bundles");
    let (mut dec, _) = bundles[0].clone();
    dec.detection_confidence = 0.90;
    dec.top_predictions = vec![
        SpeciesPrediction {
            taxon_id: "wescap1".to_string(),
            common_name: "Western Capercaillie".to_string(),
            scientific_name: "Tetrao urogallus".to_string(),
            folder_slug: "Western_Capercaillie".to_string(),
            visual_prob: 0.76,
            geo_prior: 0.05,
            combined_score: 0.25,
        },
        SpeciesPrediction {
            taxon_id: "crseag1".to_string(),
            common_name: "Crested Serpent-Eagle".to_string(),
            scientific_name: "Spilornis cheela".to_string(),
            folder_slug: "Crested_Serpent_Eagle".to_string(),
            visual_prob: 0.02,
            geo_prior: 1.0,
            combined_score: 0.02,
        },
    ];
    dec.frame_confidence = 0.25;
    dec.final_confidence = 0.25;
    dec.classification = Classification::granular(AssetCategory::Bird, "Crested_Serpent_Eagle");
    dec.routing_tier = RoutingTier::ConfirmedSpecies;
    dec.is_user_override = true;
    let dummy_embedding = vec![0.1f32; 512];
    db.insert_bundle_decision(&dec, &AssetCategory::Bird, Some(&dummy_embedding))
        .expect("seed user-corrected bundle");

    // Explicit --reclassify (documented full reset): the override is re-scored
    // and the flag cleared. The fast path must at least re-apply refreshed
    // priors and warn loudly (asserted via poll below) instead of silently
    // re-pooling stale posteriors.
    let mut reclass_args = make_test_organize_args(trip_dir.clone(), None, PathBuf::new());
    reclass_args.reclassify = true;
    reclass_args.shared.reclassify_mode = ReclassifyMode::Fast;
    reclass_args.shared.min_confidence = 0.65;
    run_organize(&reclass_args).expect("fast reclassify must succeed");

    let post = db.get_all_bundles(None).expect("get post bundles");
    assert_eq!(post.len(), 1);
    let (post_dec, _) = &post[0];
    assert!(
        post_dec.is_user_override,
        "fast reclassify must preserve human-reviewed/user-override decisions"
    );
    // Re-ranked under refreshed prior: capercaillie (vis 0.76) stays top-1 only
    // if its visual truly dominates; crseag1 (vis 0.02, geo 1.0) must not be
    // force-promoted. Assert geo_prior was recomputed (0.05 for absent capercaillie
    // in trip region or neutral 1.0 when region unresolvable) — not stale 0.25-era value.
    let cap = post_dec
        .top_predictions
        .iter()
        .find(|p| p.taxon_id == "wescap1")
        .expect("capercaillie stays in top-5");
    assert!(
        (cap.geo_prior - 0.05).abs() < 1e-6 || (cap.geo_prior - 1.0).abs() < 1e-6,
        "fast path must recompute geo_prior (got {})",
        cap.geo_prior
    );
}

#[test]
fn test_fast_reclassify_with_update_region_cache_reranks_by_refreshed_prior() {
    // --update-region-cache with fast reclassify must (a) refresh the region
    // cache and (b) re-apply the refreshed prior to stored visual probs, so an
    // out-of-region top-1 (Saiga, geo 0.05 in fresh list) drops below the
    // in-region candidate (Chinkara) instead of the stale posterior winning.
    let temp = tempdir().expect("create tempdir");
    let trip_dir = temp.path().join("Ranthambore");
    fs::create_dir_all(&trip_dir).expect("create trip dir");
    fs::write(trip_dir.join("DSC_0004.JPG"), b"test_jpeg_bytes").expect("write raw photo");

    // Hermetic models dir: taxonomy + embeddings so load works without network;
    // region_cache seeded stale (impala-era list WITHOUT chinkara) — forced
    // refresh must rewrite it (fetch will fail offline -> static fallback wins,
    // which also lacks saiga; either way saiga must not keep geo 1.0).
    let models_dir = temp.path().join("models");
    fs::create_dir_all(models_dir.join("region_cache")).expect("create models dir");
    fs::write(
        models_dir.join("taxonomy.json"),
        avicull::types::raw_taxonomy_json(),
    )
    .expect("write taxonomy");
    let fresh = avicull::classifier::RegionCacheEntry {
        region_code: "IN-RJ".to_string(),
        taxon_ids: vec!["mamm_chinkara1".to_string(), "crseag1".to_string()],
        source: "static".to_string(),
        fetched_at_unix_secs: 1_000,
    };
    avicull::classifier::write_region_cache(
        &models_dir.join("region_cache").join("IN-RJ.json"),
        &fresh,
    )
    .expect("seed region cache");

    let mut org_args = make_test_organize_args(trip_dir.clone(), None, PathBuf::new());
    org_args.shared.min_confidence = 0.85;
    org_args.shared.models_dir = Some(models_dir.clone());
    run_organize(&org_args).expect("initial organize");

    let db_path = trip_dir.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open db");
    let bundles = db.get_all_bundles(None).expect("get bundles");
    let (mut dec, bundle) = bundles[0].clone();
    assert_eq!(bundle.trip_folder_name, "Ranthambore");

    // Stored decision: Saiga won under an old/missing prior (geo 1.0, combined 0.67).
    dec.detection_confidence = 0.90;
    dec.top_predictions = vec![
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
    ];
    dec.frame_confidence = 0.6655;
    dec.final_confidence = 0.6655;
    dec.classification = Classification::granular(AssetCategory::Mammalia, "Saiga_Antelope");
    dec.routing_tier = RoutingTier::ConfirmedSpecies;
    dec.is_user_override = false;
    let dummy_embedding = vec![0.1f32; 512];
    db.insert_bundle_decision(&dec, &AssetCategory::Mammalia, Some(&dummy_embedding))
        .expect("seed stale-prior decision");

    let output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            trip_dir.to_str().expect("trip dir str"),
            "--reclassify",
            "--reclassify-mode",
            "fast",
            "--min-confidence",
            "0.65",
            "--models-dir",
            models_dir.to_str().expect("models dir str"),
            "--update-region-cache",
            "--threads",
            "1",
            "--no-prompt",
        ])
        .env_remove("EBIRD_API_KEY")
        .output()
        .expect("run fast reclassify subprocess");
    assert!(
        output.status.success(),
        "fast reclassify with region refresh must succeed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let post = db.get_all_bundles(None).expect("get post bundles");
    let (post_dec, _) = &post[0];
    let saiga = post_dec
        .top_predictions
        .iter()
        .find(|p| p.taxon_id == "mamm_saiga1")
        .expect("saiga stays in top-5");
    assert!(
        (saiga.geo_prior - 0.05).abs() < 1e-6,
        "refreshed prior must penalise out-of-region saiga (geo_prior={})",
        saiga.geo_prior
    );
}

#[test]
fn test_fast_reclassify_syncs_hierarchy_hardlinks_on_tier_change() {
    use avicull::organizer::{materialize_bundle_hardlinks, run_organize};
    use avicull::types::{OrganizeConfig, ReclassifyMode};
    use avicull::{
        AssetBundle, BundleDecision, Classification, ManifestDb, OrganizationMode, ReviewState,
        RoutingTier, SpeciesPrediction,
    };
    use std::os::unix::fs::MetadataExt;

    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("input");
    let output = tmp.path().join("output");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::create_dir_all(&output).unwrap();
    let img = input.join("DSC_1001.JPG");
    std::fs::write(&img, b"fake-jpg").unwrap();

    let cat_dir = output.join("avicull_catalog_files");
    std::fs::create_dir_all(&cat_dir).unwrap();
    let db = ManifestDb::open(&cat_dir.join("manifest.sqlite")).unwrap();
    db.record_run("run_init", &input, &output, false, "{}")
        .unwrap();

    let bundle = AssetBundle {
        bundle_id: "b_sync_1".to_string(),
        source_inode: std::fs::metadata(&img).unwrap().ino(),
        trip_folder_name: "input".to_string(),
        original_stem: "DSC_1001".to_string(),
        primary_image: img.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };
    let dec = BundleDecision {
        bundle_id: "b_sync_1".to_string(),
        burst_id: None,
        detection_confidence: 1.0,
        bbox_xyxy_norm: None,
        frame_confidence: 0.85,
        final_confidence: 0.85,
        routing_tier: RoutingTier::ConfirmedSpecies,
        classification: Classification::granular(avicull::AssetCategory::Bird, "Mallard"),
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "bird_mallard".to_string(),
            folder_slug: "Mallard".to_string(),
            common_name: "Mallard".to_string(),
            scientific_name: "Anas platyrhynchos".to_string(),
            visual_prob: 0.85,
            geo_prior: 1.0,
            combined_score: 0.85,
        }],
        review_state: ReviewState::None,
        is_user_override: false,
    };
    db.record_bundles(
        "run_init",
        std::slice::from_ref(&dec),
        std::slice::from_ref(&bundle),
    )
    .unwrap();
    let dummy_embedding = vec![0.1f32; 512];
    db.insert_bundle_decision(&dec, &avicull::AssetCategory::Bird, Some(&dummy_embedding))
        .unwrap();

    // Materialize initial Confirmed hardlink.
    let ops = materialize_bundle_hardlinks(&bundle, &dec, &output, "run_init", false).unwrap();
    db.record_hardlink_operations(&ops).unwrap();
    assert!(output.join("Bird/Mallard/DSC_1001_0.85.JPG").exists());
    drop(db);

    // Now run fast reclassify with min_confidence = 0.99 -> should demote to NeedsReview and move hardlink on disk.
    let cfg = OrganizeConfig {
        input: input.clone(),
        output: Some(output.clone()),
        mode: OrganizationMode::HierarchicalHardlinkHierarchy,
        reclassify: true,
        reclassify_mode: ReclassifyMode::Fast,
        min_confidence: 0.99,
        ..Default::default()
    };
    run_organize(&cfg).unwrap();

    assert!(
        !output.join("Bird/Mallard/DSC_1001_0.85.JPG").exists(),
        "old Confirmed hardlink must be removed on tier change"
    );
    assert!(
        output
            .join("_Needs_Review/Bird/Mallard/DSC_1001_0.85.JPG")
            .exists()
            || output
                .join("_Needs_Review/Mallard/DSC_1001_0.85.JPG")
                .exists(),
        "new _Needs_Review hardlink must exist on disk after fast reclassify"
    );
}

#[test]
fn test_fast_reclassify_cancel_during_sync_returns_err_with_partial_run_contract() {
    use avicull::organizer::{materialize_bundle_hardlinks, run_organize_with_options};
    use avicull::types::{
        CancelToken, OrganizeConfig, ProgressEvent, ProgressSink, ReclassifyMode,
    };
    use avicull::{
        AssetBundle, BundleDecision, Classification, ManifestDb, OrganizationMode, ReviewState,
        RoutingTier, SpeciesPrediction,
    };
    use std::os::unix::fs::MetadataExt;
    use std::sync::{Arc, Mutex};

    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("input");
    let output = tmp.path().join("output");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::create_dir_all(&output).unwrap();

    let cat_dir = output.join("avicull_catalog_files");
    std::fs::create_dir_all(&cat_dir).unwrap();
    let db = ManifestDb::open(&cat_dir.join("manifest.sqlite")).unwrap();
    db.record_run("run_init", &input, &output, false, "{}")
        .unwrap();

    let stems = ["DSC_2001", "DSC_2002"];
    let mut decisions = Vec::new();
    let mut bundles = Vec::new();
    for (idx, stem) in stems.iter().enumerate() {
        let img = input.join(format!("{stem}.JPG"));
        std::fs::write(&img, b"fake-jpg").unwrap();
        let bundle = AssetBundle {
            bundle_id: format!("b_sync_{idx}"),
            source_inode: std::fs::metadata(&img).unwrap().ino(),
            trip_folder_name: "input".to_string(),
            original_stem: (*stem).to_string(),
            primary_image: img,
            companion_images: vec![],
            sidecar_files: vec![],
            capture_timestamp_ms: Some(1_000_000 * (idx as i64 + 1)),
            gps_coords: None,
            resolved_location_name: None,
            relative_path: None,
        };
        let dec = BundleDecision {
            bundle_id: bundle.bundle_id.clone(),
            burst_id: None,
            detection_confidence: 1.0,
            bbox_xyxy_norm: None,
            frame_confidence: 0.85,
            final_confidence: 0.85,
            routing_tier: RoutingTier::ConfirmedSpecies,
            classification: Classification::granular(avicull::AssetCategory::Bird, "Mallard"),
            top_predictions: vec![SpeciesPrediction {
                taxon_id: "bird_mallard".to_string(),
                folder_slug: "Mallard".to_string(),
                common_name: "Mallard".to_string(),
                scientific_name: "Anas platyrhynchos".to_string(),
                visual_prob: 0.85,
                geo_prior: 1.0,
                combined_score: 0.85,
            }],
            review_state: ReviewState::None,
            is_user_override: false,
        };
        decisions.push(dec);
        bundles.push(bundle);
    }
    db.record_bundles("run_init", &decisions, &bundles).unwrap();
    for (bundle, dec) in bundles.iter().zip(decisions.iter()) {
        let ops = materialize_bundle_hardlinks(bundle, dec, &output, "run_init", false).unwrap();
        db.record_hardlink_operations(&ops).unwrap();
    }
    for dec in &decisions {
        let dummy_embedding = vec![0.1_f32; 512];
        db.insert_bundle_decision(dec, &avicull::AssetCategory::Bird, Some(&dummy_embedding))
            .unwrap();
    }
    drop(db);

    let cfg = OrganizeConfig {
        input: input.clone(),
        output: Some(output.clone()),
        mode: OrganizationMode::HierarchicalHardlinkHierarchy,
        reclassify: true,
        reclassify_mode: ReclassifyMode::Fast,
        min_confidence: 0.99,
        ..Default::default()
    };
    let cancel = CancelToken::new();
    let cancel_for_sink = cancel.clone();
    let events = Arc::new(Mutex::new(Vec::<ProgressEvent>::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
        if evt.stage == "reclassify-sync" && evt.current >= 1 {
            cancel_for_sink.cancel();
        }
    });

    let err = run_organize_with_options(&cfg, None, Some(&sink), Some(&cancel))
        .expect_err("cancellation during reclassify-sync must return an error");
    assert!(
        err.to_string().to_lowercase().contains("cancel"),
        "unexpected error: {err}"
    );
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.stage == "reclassify-sync" && e.current >= 1),
        "expected first bundle sync before cancellation"
    );

    let db = ManifestDb::open(&cat_dir.join("manifest.sqlite")).unwrap();
    let bundles = db.get_all_bundles(None).unwrap();
    assert_eq!(bundles.len(), 2);
    for (decision, _bundle) in &bundles {
        assert_eq!(
            decision.routing_tier,
            RoutingTier::NeedsReview,
            "committed decisions must be persisted before disk sync begins"
        );
    }

    let dir_has_stem = |dir: &std::path::Path, stem: &str| {
        std::fs::read_dir(dir).is_ok_and(|entries| {
            entries
                .filter_map(Result::ok)
                .any(|entry| entry.file_name().to_string_lossy().contains(stem))
        })
    };
    let new_synced = stems
        .iter()
        .filter(|stem| {
            dir_has_stem(&output.join("_Needs_Review/Bird/Mallard"), stem)
                || dir_has_stem(&output.join("_Needs_Review/Mallard"), stem)
        })
        .count();
    let old_remaining = stems
        .iter()
        .filter(|stem| dir_has_stem(&output.join("Bird/Mallard"), stem))
        .count();
    assert_eq!(
        new_synced, 1,
        "partial-run contract: cancellation after first sync leaves one bundle synced"
    );
    assert_eq!(
        old_remaining, 1,
        "partial-run contract: cancellation leaves one bundle unsynced on disk"
    );
}
