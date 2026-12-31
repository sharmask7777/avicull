//! # Integration Tests for Shared GUI Core Hooks & Read-Only Controls
//!
//! Verifies the additive library contracts added for the desktop shell:
//! - Cooperative `CancelToken` and `ProgressEvent`/`ProgressSink` primitives.
//! - Read-only update check evaluation without touching executables.
//! - `reclassify --db` path preservation via `resolve_reclassify_paths`.
//! - Cancellable opt-in hydration (`hydrate_dataless_files`).
//! - Lightweight manifest reads (`list_runs`, `get_all_bundles_lightweight`,
//!   `list_directory_location_entries`, `list_bundle_location_entries`,
//!   `get_child_sync_records`, `find_owning_child_for_bundle`).
//! - `run_command_with_progress` cancellation and progress reporting.

use avicull::cli::{Commands, ReclassifyArgs, ScanArgs};
use avicull::cli_runtime::{resolve_reclassify_paths, run_command_with_progress};
use avicull::db::{ChildSyncRecord, HardlinkOperation, ManifestDb};
use avicull::location::resolver::ResolvedLocation;
use avicull::storage::cloud::hydrate_dataless_files;
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, CancelToken, Classification, OrganizationMode,
    ProgressEvent, ProgressSink, ReviewState, RoutingTier, SpeciesPrediction,
};
use avicull::update::{evaluate_update_check, ReleaseInfo};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

fn make_bundle(
    bundle_id: &str,
    trip_folder: &str,
    stem: &str,
    relative_path: Option<&str>,
) -> AssetBundle {
    let rel = relative_path.map(PathBuf::from);
    AssetBundle {
        bundle_id: bundle_id.to_string(),
        source_inode: 1001,
        trip_folder_name: trip_folder.to_string(),
        original_stem: stem.to_string(),
        primary_image: rel
            .clone()
            .unwrap_or_else(|| PathBuf::from(format!("{trip_folder}/{stem}.ARW"))),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_700_000_000_000),
        gps_coords: None,
        resolved_location_name: None,
        relative_path: rel,
    }
}

fn make_decision(bundle_id: &str, slug: &str) -> BundleDecision {
    BundleDecision {
        bundle_id: bundle_id.to_string(),
        burst_id: Some("burst-1".to_string()),
        detection_confidence: 0.92,
        bbox_xyxy_norm: Some([0.1, 0.2, 0.8, 0.9]),
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "paisto1".to_string(),
            common_name: "Painted Stork".to_string(),
            folder_slug: slug.to_string(),
            scientific_name: "Mycteria leucocephala".to_string(),
            visual_prob: 0.91,
            geo_prior: 0.85,
            combined_score: 0.88,
        }],
        frame_confidence: 0.88,
        final_confidence: 0.89,
        classification: Classification::from_db_fields(AssetCategory::Bird, slug),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: ReviewState::None,
    }
}

fn sample_location(name: &str, region: &str) -> ResolvedLocation {
    ResolvedLocation {
        name: name.to_string(),
        region_code: region.to_string(),
        latitude: 34.1526,
        longitude: 77.5771,
        source: "override".to_string(),
    }
}

#[test]
fn test_cancel_token_propagates_across_clones() {
    let token = CancelToken::new();
    let cloned = token.clone();
    assert!(!token.is_cancelled());
    assert!(!cloned.is_cancelled());

    token.cancel();
    assert!(token.is_cancelled());
    assert!(cloned.is_cancelled());
}

#[test]
fn test_list_runs_returns_counts_and_mode() {
    let tmp = tempdir().unwrap();
    let db = ManifestDb::open_or_create(&tmp.path().join("manifest.sqlite")).unwrap();

    db.record_run(
        "run-1",
        tmp.path(),
        tmp.path(),
        false,
        r#"{"mode":"in_place"}"#,
    )
    .unwrap();
    let b1 = make_bundle("b1", "Trip_A", "IMG_001", Some("Trip_A/IMG_001.ARW"));
    let d1 = make_decision("b1", "Painted_Stork");
    db.record_bundle("run-1", &b1, &d1).unwrap();
    db.record_hardlink_operations(&[HardlinkOperation {
        op_id: None,
        run_id: "run-1".to_string(),
        bundle_id: "b1".to_string(),
        source_path: PathBuf::from("Trip_A/IMG_001.ARW"),
        dest_path: PathBuf::from("Painted_Stork/IMG_001.ARW"),
        source_inode: 1001,
        status: "linked".to_string(),
        operation_type: "hardlink".to_string(),
        executed_at: None,
    }])
    .unwrap();
    db.complete_run("run-1").unwrap();

    // Ensure distinct RFC3339 ordering between run-1 and run-2.
    std::thread::sleep(std::time::Duration::from_millis(15));

    db.record_run(
        "run-2",
        tmp.path(),
        tmp.path(),
        true,
        r#"{"mode":"hierarchy"}"#,
    )
    .unwrap();
    let b2 = make_bundle("b2", "Trip_B", "IMG_002", Some("Trip_B/IMG_002.ARW"));
    let b3 = make_bundle("b3", "Trip_B", "IMG_003", Some("Trip_B/IMG_003.ARW"));
    db.record_bundles(
        "run-2",
        &[
            make_decision("b2", "Painted_Stork"),
            make_decision("b3", "Painted_Stork"),
        ],
        &[b2, b3],
    )
    .unwrap();

    let runs = db.list_runs().unwrap();
    assert_eq!(runs.len(), 2);

    // Most recent run first.
    assert_eq!(runs[0].run_id, "run-2");
    assert_eq!(
        runs[0].mode,
        Some(OrganizationMode::HierarchicalHardlinkHierarchy)
    );
    assert!(runs[0].dry_run);
    assert!(runs[0].completed_at.is_none());
    assert_eq!(runs[0].bundle_count, 2);
    assert_eq!(runs[0].op_count, 0);

    assert_eq!(runs[1].run_id, "run-1");
    assert_eq!(runs[1].mode, Some(OrganizationMode::InPlace));
    assert!(!runs[1].dry_run);
    assert!(runs[1].completed_at.is_some());
    assert_eq!(runs[1].bundle_count, 1);
    assert_eq!(runs[1].op_count, 1);
}

#[test]
fn test_get_all_bundles_lightweight_matches_decisions_without_blob() {
    let tmp = tempdir().unwrap();
    let db = ManifestDb::open_or_create(&tmp.path().join("manifest.sqlite")).unwrap();

    db.record_run("run-emb", tmp.path(), tmp.path(), false, "{}")
        .unwrap();
    let bundle = make_bundle("b-emb", "Leh", "IMG_100", Some("Leh/IMG_100.ARW"));
    let decision = make_decision("b-emb", "Painted_Stork");
    db.record_bundle("run-emb", &bundle, &decision).unwrap();

    // Persist a 512-d embedding BLOB alongside the decision row.
    let embedding: Vec<f32> = (0..512).map(|i| i as f32 * 0.001).collect();
    db.insert_bundle_decision(&decision, &AssetCategory::Bird, Some(&embedding))
        .unwrap();

    let full = db.get_all_bundles(Some("run-emb")).unwrap();
    let light = db.get_all_bundles_lightweight(Some("run-emb")).unwrap();
    assert_eq!(full.len(), 1);
    assert_eq!(light, full);
    assert_eq!(db.get_all_bundles_lightweight(None).unwrap(), full);
}

#[test]
fn test_location_and_child_sync_listing_helpers() {
    let tmp = tempdir().unwrap();
    let db = ManifestDb::open_or_create(&tmp.path().join("manifest.sqlite")).unwrap();

    db.set_directory_location("2026_Leh", &sample_location("Leh", "IN-LA"))
        .unwrap();
    db.set_directory_location("2025_Bharatpur", &sample_location("Bharatpur", "IN-RJ"))
        .unwrap();
    db.set_bundle_location("b-2", &sample_location("Shey Marshes", "IN-LA"))
        .unwrap();
    db.set_bundle_location("b-1", &sample_location("Keoladeo", "IN-RJ"))
        .unwrap();

    let dir_entries = db.list_directory_location_entries().unwrap();
    assert_eq!(dir_entries.len(), 2);
    assert_eq!(dir_entries[0].0, "2025_Bharatpur");
    assert_eq!(dir_entries[1].0, "2026_Leh");

    let bundle_entries = db.list_bundle_location_entries().unwrap();
    assert_eq!(bundle_entries.len(), 2);
    assert_eq!(bundle_entries[0].0, "b-1");
    assert_eq!(bundle_entries[1].0, "b-2");

    let sync = ChildSyncRecord {
        child_rel_path: "2026_Leh".to_string(),
        manifest_path: "/tmp/2026_Leh/avicull_catalog_files/manifest.sqlite".to_string(),
        child_last_run_id: "r1".to_string(),
        imported_at: "2026-01-01T00:00:00Z".to_string(),
        bundle_count: 5,
        deep_mtime_secs: 42,
    };
    db.record_child_sync(&sync).unwrap();
    assert_eq!(db.get_child_sync_records().unwrap(), vec![sync]);
}

#[test]
fn test_find_owning_child_for_bundle_matches_nested_subdir() {
    let tmp = tempdir().unwrap();
    let db = ManifestDb::open_or_create(&tmp.path().join("manifest.sqlite")).unwrap();

    db.record_child_sync(&ChildSyncRecord {
        child_rel_path: "2026_Leh".to_string(),
        manifest_path: "/archive/2026_Leh/avicull_catalog_files/manifest.sqlite".to_string(),
        child_last_run_id: "r1".to_string(),
        imported_at: "2026-01-01T00:00:00Z".to_string(),
        bundle_count: 10,
        deep_mtime_secs: 100,
    })
    .unwrap();

    let nested = make_bundle(
        "b-nested",
        "day1",
        "IMG_001",
        Some("2026_Leh/day1/IMG_001.ARW"),
    );
    let owner = db.find_owning_child_for_bundle(&nested).unwrap();
    assert_eq!(
        owner.map(|rec| rec.child_rel_path),
        Some("2026_Leh".to_string())
    );

    // Prefix collision must not falsely match "2026_Leh".
    let sibling = make_bundle(
        "b-sibling",
        "2026_Leh_Extra",
        "IMG_002",
        Some("2026_Leh_Extra/IMG_002.ARW"),
    );
    assert!(db.find_owning_child_for_bundle(&sibling).unwrap().is_none());
}

#[test]
fn test_hydrate_dataless_files_respects_cancel_token() {
    let tmp = tempdir().unwrap();
    let file_a = tmp.path().join("photo_a.jpg");
    let file_b = tmp.path().join("photo_b.jpg");
    fs::write(&file_a, b"jpeg-bytes-a").unwrap();
    fs::write(&file_b, b"jpeg-bytes-b").unwrap();

    let cancelled = CancelToken::new();
    cancelled.cancel();

    let events: Arc<Mutex<Vec<ProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
    });

    let cancel_stats = hydrate_dataless_files(
        &[file_a.clone(), file_b.clone()],
        Some(&sink),
        Some(&cancelled),
    )
    .unwrap();
    assert!(cancel_stats.cancelled);
    assert_eq!(cancel_stats.hydrated, 0);
    assert_eq!(cancel_stats.skipped, 0);
    assert_eq!(cancel_stats.failed, 0);

    let ok_token = CancelToken::new();
    let ok_stats = hydrate_dataless_files(&[file_a], Some(&sink), Some(&ok_token)).unwrap();
    assert!(!ok_stats.cancelled);
    assert_eq!(ok_stats.hydrated, 1);
    assert_eq!(ok_stats.skipped, 0);
    assert_eq!(ok_stats.failed, 0);
    assert!(!events.lock().unwrap().is_empty());
}

#[test]
fn test_reclassify_preserves_explicit_db_path() {
    let tmp = tempdir().unwrap();
    let input_dir = tmp.path().join("trip_input");
    let shadow_root = tmp.path().join("shadow");
    let explicit_db = shadow_root
        .join("avicull_catalog_files")
        .join("manifest.sqlite");

    let args = ReclassifyArgs {
        input: input_dir.clone(),
        output: None,
        burst_window_ms: 3000,
        confidence_mode: "burst-consensus".to_string(),
        mode: Some(OrganizationMode::InPlace),
        db: Some(explicit_db.clone()),
        geo_prior_weight: 1.0,
        location: None,
        shared: Default::default(),
    };

    let (operating_root, resolved_db) = resolve_reclassify_paths(&args);
    assert_eq!(operating_root, shadow_root);
    assert_eq!(resolved_db, Some(explicit_db));
    assert_ne!(operating_root, input_dir);

    let implicit_args = ReclassifyArgs { db: None, ..args };
    let (implicit_root, implicit_db) = resolve_reclassify_paths(&implicit_args);
    assert_eq!(implicit_root, input_dir);
    assert_eq!(implicit_db, None);
}

#[test]
fn test_check_latest_release_readonly_does_not_touch_executable() {
    let release = ReleaseInfo {
        tag_name: "v1.2.3".to_string(),
        tarball_url: "https://example.com/avicull.tar.gz".to_string(),
        sha256_url: "https://example.com/avicull.tar.gz.sha256".to_string(),
    };

    let newer = evaluate_update_check("0.2.82", &release);
    assert!(newer.update_available);
    assert_eq!(newer.current_version, "0.2.82");
    assert_eq!(newer.latest_version, "v1.2.3");
    assert_eq!(
        newer.download_url.as_deref(),
        Some("https://example.com/avicull.tar.gz")
    );

    let equal = evaluate_update_check("1.2.3", &release);
    assert!(!equal.update_available);

    let invalid = evaluate_update_check("not-semver", &release);
    assert!(!invalid.update_available);

    let invalid_release = ReleaseInfo {
        tag_name: "nightly-bad".to_string(),
        tarball_url: "https://example.com/avicull.tar.gz".to_string(),
        sha256_url: "https://example.com/avicull.tar.gz.sha256".to_string(),
    };
    assert!(!evaluate_update_check("0.2.82", &invalid_release).update_available);
}

#[test]
fn test_run_command_with_progress_honors_cancel_token() {
    let tmp = tempdir().unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();

    let events: Arc<Mutex<Vec<ProgressEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
    });

    let err = run_command_with_progress(
        Commands::Scan(ScanArgs {
            input: tmp.path().to_path_buf(),
            output: None,
            locations_file: None,
            default_lat: None,
            default_lon: None,
            verbose: false,
        }),
        Some(&sink),
        Some(&cancel),
    )
    .expect_err("pre-cancelled command should stop");

    assert!(err.to_string().to_lowercase().contains("cancel"));
}
