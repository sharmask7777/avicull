//! # Progress Reporting and Cooperative Cancellation Tests
//!
//! Validates that the shared organize/reclassify core and `run_command_with_progress`
//! dispatch thread progress events and cancellation through long-running pipelines:
//! - Pre-cancelled runs fail before touching the manifest.
//! - Progress observers can cancel runs promptly without leaving partial DB/mutation state.
//! - Progress events are monotonic per stage and carry stage names.
//! - `run_command_with_progress` forwards tokens to `organize-all`, `report`, and
//!   `render-catalog`.

use crate::common::{make_test_organize_all_args, make_test_organize_args};
use avicull::catalog::CATALOG_FILES_DIR;
use avicull::cli::{ArchiveIoArgs, Commands, RenderCatalogArgs, ReportArgs};
use avicull::cli_runtime::run_command_with_progress;
use avicull::db::ManifestDb;
use avicull::organizer::{run_organize, run_organize_with_options};
use avicull::types::{
    AssetCategory, CancelToken, Classification, ProgressEvent, ProgressSink, ReclassifyMode,
    RoutingTier, SpeciesPrediction,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

fn write_trip_bundle(trip: &Path, stem: &str) {
    fs::create_dir_all(trip).expect("create trip dir");
    fs::write(trip.join(format!("{stem}.JPG")), b"fake_jpeg_payload").expect("write fixture jpg");
}

fn recording_sink() -> (Arc<Mutex<Vec<ProgressEvent>>>, ProgressSink) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
    });
    (events, sink)
}

fn seed_reclassifiable_decisions(trip: &Path, stems: &[&str]) {
    let db_path = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open manifest");
    let bundles = db.get_all_bundles(None).expect("load bundles");
    assert_eq!(bundles.len(), stems.len());
    let embedding = vec![0.1_f32; 512];
    for (mut decision, _bundle) in bundles {
        decision.detection_confidence = 0.90;
        decision.top_predictions = vec![SpeciesPrediction {
            taxon_id: "paisto1".to_string(),
            common_name: "Painted Stork".to_string(),
            scientific_name: "Mycteria leucocephala".to_string(),
            folder_slug: "Painted_Stork".to_string(),
            visual_prob: 0.70,
            geo_prior: 1.0,
            combined_score: 0.70,
        }];
        decision.frame_confidence = 0.70;
        decision.final_confidence = 0.70;
        decision.classification = Classification::from_slug("Painted_Stork");
        decision.routing_tier = RoutingTier::NeedsReview;
        decision.is_user_override = false;
        db.insert_bundle_decision(&decision, &AssetCategory::Bird, Some(&embedding))
            .expect("seed decision");
    }
}

#[test]
fn test_organize_cancel_before_start_returns_error_without_db_writes() {
    let temp = tempdir().expect("create tempdir");
    let trip = temp.path().join("Trip_Cancel");
    write_trip_bundle(&trip, "DSC_0001");

    let args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    let cancel = CancelToken::new();
    cancel.cancel();
    let (events, sink) = recording_sink();

    let err = run_organize_with_options(&args, None, Some(&sink), Some(&cancel))
        .expect_err("pre-cancelled organize must stop");
    assert!(
        err.to_string().to_lowercase().contains("cancel"),
        "unexpected error: {err}"
    );
    assert!(
        events.lock().unwrap().is_empty(),
        "pre-cancelled organize should not emit progress events"
    );
    let db_path = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    assert!(
        !db_path.exists(),
        "pre-cancelled organize must not create the manifest database"
    );
}

#[test]
fn test_organize_progress_observer_cancel_after_first_event_stops_without_db_writes() {
    let temp = tempdir().expect("create tempdir");
    let trip = temp.path().join("Trip_Observer_Cancel");
    write_trip_bundle(&trip, "DSC_0001");

    let args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    let cancel = CancelToken::new();
    let cancel_for_sink = cancel.clone();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
        cancel_for_sink.cancel();
    });

    let err = run_organize_with_options(&args, None, Some(&sink), Some(&cancel))
        .expect_err("progress observer cancellation must stop organize");
    assert!(
        err.to_string().to_lowercase().contains("cancel"),
        "unexpected error: {err}"
    );
    let recorded = events.lock().unwrap();
    assert_eq!(
        recorded.len(),
        1,
        "organize must stop after the first emitted progress event, got {recorded:?}"
    );
    assert_eq!(recorded[0].stage, "organize");
    drop(recorded);

    let db_path = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    assert!(
        !db_path.exists(),
        "cancellation after the start event must precede manifest writes"
    );
}

#[test]
fn test_organize_progress_observer_cancel_during_persist_rolls_back_decisions() {
    let temp = tempdir().expect("create tempdir");
    let trip = temp.path().join("Trip_Persist_Cancel");
    write_trip_bundle(&trip, "DSC_0001");
    write_trip_bundle(&trip, "DSC_0002");

    let args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    let cancel = CancelToken::new();
    let cancel_for_sink = cancel.clone();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
        if evt.stage == "persist" && evt.current >= 1 {
            cancel_for_sink.cancel();
        }
    });

    let err = run_organize_with_options(&args, None, Some(&sink), Some(&cancel))
        .expect_err("progress observer cancellation must stop organize during persist");
    assert!(
        err.to_string().to_lowercase().contains("cancel"),
        "unexpected error: {err}"
    );

    let recorded = events.lock().unwrap().clone();
    assert!(
        recorded
            .iter()
            .any(|e| e.stage == "persist" && e.current >= 1),
        "expected persist progress before cancellation, got {recorded:?}"
    );

    let db_path = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open manifest");
    let bundles = db.get_all_bundles(None).expect("load bundles");
    assert!(
        bundles.is_empty(),
        "cancelled persist must roll back all bundle decisions, found {bundles:?}"
    );
}

#[test]
fn test_up_to_date_catalog_progress_observer_cancel_avoids_catalog_regeneration() {
    let temp = tempdir().expect("create tempdir");
    let trip = temp.path().join("Trip_UpToDate_Cancel");
    write_trip_bundle(&trip, "DSC_0001");

    let initial_args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    run_organize(&initial_args).expect("initial organize");

    let catalog_path = trip.join("catalog.html");
    let sentinel = "<html><!-- sentinel: must not be regenerated --></html>";
    fs::write(&catalog_path, sentinel).expect("write sentinel catalog");

    let mut args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    args.shared.update_region_cache = true;
    let cancel = CancelToken::new();
    let cancel_for_sink = cancel.clone();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
        if evt.stage == "catalog" && evt.current == 0 {
            cancel_for_sink.cancel();
        }
    });

    let err = run_organize_with_options(&args, None, Some(&sink), Some(&cancel))
        .expect_err("observer cancellation must stop catalog regeneration");
    assert!(
        err.to_string().to_lowercase().contains("cancel"),
        "unexpected error: {err}"
    );
    let regenerated = fs::read_to_string(&catalog_path).expect("read catalog");
    assert!(
        regenerated == sentinel,
        "cancelled up-to-date run must not regenerate catalog.html"
    );
    let recorded = events.lock().unwrap().clone();
    assert!(
        recorded
            .iter()
            .any(|e| e.stage == "catalog" && e.current == 0),
        "expected catalog start progress, got {recorded:?}"
    );
    assert!(
        !recorded
            .iter()
            .any(|e| e.stage == "catalog" && e.current >= 1),
        "catalog completion progress must not be emitted after cancellation: {recorded:?}"
    );
}

#[test]
fn test_fast_reclassify_progress_includes_terminal_organize_event() {
    let temp = tempdir().expect("create tempdir");
    let trip = temp.path().join("Trip_Fast_Reclassify_Progress");
    write_trip_bundle(&trip, "DSC_0001");

    let initial_args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    run_organize(&initial_args).expect("initial organize");
    seed_reclassifiable_decisions(&trip, &["DSC_0001"]);

    let mut reclassify_args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    reclassify_args.reclassify = true;
    reclassify_args.shared.reclassify_mode = ReclassifyMode::Fast;
    reclassify_args.shared.min_confidence = 0.65;
    reclassify_args.burst_window_ms = 1;

    let cancel = CancelToken::new();
    let (events, sink) = recording_sink();
    run_organize_with_options(&reclassify_args, None, Some(&sink), Some(&cancel))
        .expect("fast reclassify with progress sink must succeed");

    let recorded = events.lock().unwrap().clone();
    let organize_events: Vec<_> = recorded
        .iter()
        .filter(|evt| evt.stage == "organize")
        .collect();
    assert!(
        organize_events.first().is_some_and(|evt| evt.current == 0),
        "fast reclassify must emit organize start progress: {recorded:?}"
    );
    assert!(
        organize_events.last().is_some_and(|evt| evt.current == 1),
        "fast reclassify must emit terminal organize progress: {recorded:?}"
    );
}

#[test]
fn test_organize_progress_events_are_monotonic_and_stage_named() {
    let temp = tempdir().expect("create tempdir");
    let trip = temp.path().join("Trip_Progress");
    write_trip_bundle(&trip, "DSC_0001");
    write_trip_bundle(&trip, "DSC_0002");
    write_trip_bundle(&trip, "DSC_0003");

    let args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    let cancel = CancelToken::new();
    let (events, sink) = recording_sink();

    run_organize_with_options(&args, None, Some(&sink), Some(&cancel))
        .expect("organize with progress sink must succeed");

    let recorded = events.lock().unwrap().clone();
    assert!(!recorded.is_empty(), "organize must emit progress events");

    let mut last_by_stage: BTreeMap<String, usize> = BTreeMap::new();
    for evt in &recorded {
        assert!(
            !evt.stage.is_empty(),
            "progress events must carry a stage name: {evt:?}"
        );
        if let Some(total) = evt.total {
            assert!(
                evt.current <= total,
                "progress current {} exceeded total {} in stage {}",
                evt.current,
                total,
                evt.stage
            );
        }
        if let Some(previous) = last_by_stage.get(&evt.stage) {
            assert!(
                evt.current >= *previous,
                "stage {} regressed from {} to {}",
                evt.stage,
                previous,
                evt.current
            );
        }
        last_by_stage.insert(evt.stage.clone(), evt.current);
    }

    for required_stage in ["organize", "scan", "classify", "catalog"] {
        assert!(
            last_by_stage.contains_key(required_stage),
            "missing required progress stage '{required_stage}'; emitted stages: {:?}",
            last_by_stage.keys().collect::<Vec<_>>()
        );
    }
}

#[test]
fn test_fast_reclassify_progress_observer_cancel_rolls_back_partial_decisions() {
    let temp = tempdir().expect("create tempdir");
    let trip = temp.path().join("Trip_Reclassify_Cancel");
    write_trip_bundle(&trip, "DSC_0001");
    write_trip_bundle(&trip, "DSC_0002");

    let initial_args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    run_organize(&initial_args).expect("initial organize");
    seed_reclassifiable_decisions(&trip, &["DSC_0001", "DSC_0002"]);

    let mut reclassify_args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    reclassify_args.reclassify = true;
    reclassify_args.shared.reclassify_mode = ReclassifyMode::Fast;
    reclassify_args.shared.min_confidence = 0.65;
    reclassify_args.burst_window_ms = 1;

    let cancel = CancelToken::new();
    let cancel_for_sink = cancel.clone();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
        if evt.stage == "reclassify-write" && evt.current >= 1 {
            cancel_for_sink.cancel();
        }
    });

    let err = run_organize_with_options(&reclassify_args, None, Some(&sink), Some(&cancel))
        .expect_err("progress observer cancellation must stop fast reclassify");
    assert!(
        err.to_string().to_lowercase().contains("cancel"),
        "unexpected error: {err}"
    );

    let recorded = events.lock().unwrap().clone();
    assert!(
        recorded
            .iter()
            .any(|e| e.stage == "reclassify-write" && e.current >= 1),
        "expected reclassify-write progress before cancellation, got {recorded:?}"
    );

    let db_path = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open manifest");
    let bundles = db.get_all_bundles(None).expect("load bundles");
    assert_eq!(bundles.len(), 2);
    for (decision, _bundle) in bundles {
        assert_eq!(
            decision.routing_tier,
            RoutingTier::NeedsReview,
            "cancelled reclassify must roll back partial decisions for {}",
            decision.bundle_id
        );
    }
}

#[test]
fn test_run_command_with_progress_cancels_organize_all_between_trips() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().join("Trips");
    let trip_a = root.join("Trip_A");
    let trip_b = root.join("Trip_B");
    write_trip_bundle(&trip_a, "DSC_0001");
    write_trip_bundle(&trip_b, "DSC_0002");

    let all_args = make_test_organize_all_args(root.clone(), None);
    let cancel = CancelToken::new();
    let cancel_for_sink = cancel.clone();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
        if evt.stage == "organize-all" && evt.current >= 1 {
            cancel_for_sink.cancel();
        }
    });

    let err =
        run_command_with_progress(Commands::OrganizeAll(all_args), Some(&sink), Some(&cancel))
            .expect_err("organize-all must stop when cancelled between child trips");
    assert!(
        err.to_string().to_lowercase().contains("cancel"),
        "unexpected error: {err}"
    );

    let recorded = events.lock().unwrap().clone();
    assert!(
        recorded.iter().any(|e| e.stage == "organize-all"),
        "organize-all must emit progress events, got {recorded:?}"
    );
    assert!(
        recorded
            .iter()
            .any(|e| e.stage == "organize-all" && e.current >= 1),
        "organize-all must emit per-trip progress, got {recorded:?}"
    );

    assert!(
        trip_a
            .join(CATALOG_FILES_DIR)
            .join("manifest.sqlite")
            .exists(),
        "first trip should have completed before cancellation"
    );
    assert!(
        !trip_b
            .join(CATALOG_FILES_DIR)
            .join("manifest.sqlite")
            .exists(),
        "second trip must not be organized after cancellation"
    );
}

#[test]
fn test_run_command_with_progress_cancels_report_with_progress_emitted() {
    let temp = tempdir().expect("create tempdir");
    let db_path = temp.path().join("manifest.sqlite");
    ManifestDb::open_or_create(&db_path).expect("create manifest");

    let cancel = CancelToken::new();
    let cancel_for_sink = cancel.clone();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
        cancel_for_sink.cancel();
    });

    let err = run_command_with_progress(
        Commands::Report(ReportArgs {
            io: ArchiveIoArgs {
                input: None,
                output: None,
                db: Some(db_path),
            },
            run_id: None,
            format: "json".to_string(),
        }),
        Some(&sink),
        Some(&cancel),
    )
    .expect_err("report must stop when observer cancels progress");

    assert!(
        err.to_string().to_lowercase().contains("cancel"),
        "unexpected error: {err}"
    );
    let recorded = events.lock().unwrap().clone();
    assert!(
        recorded.iter().any(|e| e.stage == "report"),
        "report must emit progress events, got {recorded:?}"
    );
}

#[test]
fn test_run_command_with_progress_cancels_render_catalog_with_progress_emitted() {
    let temp = tempdir().expect("create tempdir");
    let trip = temp.path().join("Trip_Render_Cancel");
    write_trip_bundle(&trip, "DSC_0001");

    let initial_args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    run_organize(&initial_args).expect("initial organize");

    let cancel = CancelToken::new();
    let cancel_for_sink = cancel.clone();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let sink: ProgressSink = Arc::new(move |evt| {
        sink_events.lock().unwrap().push(evt.clone());
        cancel_for_sink.cancel();
    });

    let err = run_command_with_progress(
        Commands::RenderCatalog(RenderCatalogArgs {
            input: trip,
            output_file: None,
            trip_name: None,
            mode: None,
            no_thumbnails: true,
        }),
        Some(&sink),
        Some(&cancel),
    )
    .expect_err("render-catalog must stop when observer cancels progress");

    assert!(
        err.to_string().to_lowercase().contains("cancel"),
        "unexpected error: {err}"
    );
    let recorded = events.lock().unwrap().clone();
    assert!(
        recorded.iter().any(|e| e.stage == "render-catalog"),
        "render-catalog must emit progress events, got {recorded:?}"
    );
}
