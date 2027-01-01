//! # In-Process Tests for CLI Command Execution (`cli_runtime`)
//!
//! Exercises the `avicull` subcommand implementations directly rather than through
//! subprocess spawning, so command behaviour, error paths, and reporting branches are
//! measured as library code.

use avicull::cli::{
    ArchiveIoArgs, CleanArgs, Commands, CorrectArgs, CreateMockDatasetArgs, LocationArgs,
    ModelsArgs, RelinkArgs, RenderCatalogArgs, ReportArgs, ScanArgs,
};
use avicull::manifest::ManifestDb;
use avicull::types::{AssetBundle, BundleDecision, OrganizationMode, RoutingTier};
use clap::Parser;
use std::fs;
use std::os::unix::fs::MetadataExt;
use tempfile::tempdir;

const MISSING_HINT: &str = "Missing (run 'avicull models update' to install)";
const RUN_ID: &str = "run-cli-runtime";
const SEED_CONFIDENCE: f32 = 0.96;

/// Builds an input tree with the given files and returns its root.
fn make_input(files: &[&str]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempdir().expect("create temp dir");
    let input = dir.path().join("Trips");
    for rel in files {
        let path = input.join(rel);
        fs::create_dir_all(path.parent().expect("file has parent")).unwrap();
        fs::write(&path, b"payload").unwrap();
    }
    (dir, input)
}

/// Creates an empty manifest and returns its path.
fn empty_manifest() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("manifest.sqlite");
    ManifestDb::open_or_create(&db_path).unwrap();
    (dir, db_path)
}

/// Records a run plus one classified bundle for `input` into a manifest under `output`.
fn seed_manifest(input: &std::path::Path, output: &std::path::Path) -> std::path::PathBuf {
    let db_path = avicull::resolve_manifest_db_path(
        None,
        Some(output),
        None,
        Some(OrganizationMode::HierarchicalHardlinkHierarchy),
    );
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(RUN_ID, input, output, false, "{}").unwrap();

    let bundles = avicull::scanner::scan_input_tree(input).unwrap();
    let decisions: Vec<BundleDecision> = bundles
        .iter()
        .map(|bundle| decision_for(&bundle.bundle_id))
        .collect();
    db.record_bundles(RUN_ID, &decisions, &bundles).unwrap();
    db_path
}

/// Builds the seeded decision used by [`seed_manifest`] and the report tests.
fn decision_for(bundle_id: &str) -> BundleDecision {
    BundleDecision {
        bundle_id: bundle_id.to_string(),
        burst_id: None,
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: SEED_CONFIDENCE,
        final_confidence: SEED_CONFIDENCE,
        classification: avicull::types::Classification::from_slug("Painted_Stork"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    }
}

/// Creates a trip tree under `root` with one bundle and returns `root`.
fn seed_project_input(root: &std::path::Path) -> std::path::PathBuf {
    let trip = root.join("Trip_A");
    fs::create_dir_all(&trip).unwrap();
    fs::write(trip.join("DSC_0001.JPG"), b"payload").unwrap();
    root.to_path_buf()
}

/// Builds a synthetic bundle for formatting assertions that need no filesystem.
fn synthetic_pair() -> (BundleDecision, AssetBundle) {
    let bundle = AssetBundle {
        bundle_id: "bundle-synthetic".to_string(),
        source_inode: 0,
        trip_folder_name: "Trip_A".to_string(),
        original_stem: "DSC_0001".to_string(),
        primary_image: std::path::PathBuf::from("Trip_A/DSC_0001.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(std::path::PathBuf::from("Trip_A/DSC_0001.JPG")),
    };
    (decision_for(&bundle.bundle_id), bundle)
}

#[test]
fn test_run_command_rejects_process_lifetime_daemons() {
    let mount = avicull::cli::Cli::try_parse_from(["avicull", "mount", "."]).unwrap();
    let unmount = avicull::cli::Cli::try_parse_from(["avicull", "unmount", "/tmp/x"]).unwrap();

    for command in [mount.command, unmount.command] {
        let error = avicull::cli_runtime::run_command(command)
            .expect_err("mount/unmount must be owned by the binary entry point");
        assert!(
            error.to_string().contains("own the process lifetime"),
            "unexpected error: {error}"
        );
    }
}

#[test]
fn test_scan_command_writes_nothing_to_input_or_output() {
    let (dir, input) = make_input(&["Trip_A/DSC_0001.JPG", "Trip_A/DSC_0001.xmp"]);
    let output = dir.path().join("hierarchy");
    fs::create_dir_all(&output).unwrap();

    avicull::cli_runtime::run_command(Commands::Scan(ScanArgs {
        input: input.clone(),
        output: Some(output.clone()),
        locations_file: None,
        default_lat: Some(12.5),
        default_lon: Some(77.5),
        verbose: false,
    }))
    .expect("scan must succeed");

    // Scan is read-only: nothing may be created in the custom output directory, and the
    // input tree keeps exactly the files that were placed there.
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    let mut input_entries: Vec<String> = fs::read_dir(&input)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    input_entries.sort();
    assert_eq!(input_entries, vec!["Trip_A".to_string()]);
    let trip_entries = fs::read_dir(input.join("Trip_A")).unwrap().count();
    assert_eq!(trip_entries, 2, "scan must not add or remove source files");
}

#[test]
fn test_render_report_formats_produce_distinct_output() {
    let (decision, bundle) = synthetic_pair();
    let cached = vec![(decision, bundle)];

    let json = avicull::cli_runtime::render_report(&cached, "json").unwrap();
    let csv = avicull::cli_runtime::render_report(&cached, "csv").unwrap();
    let table = avicull::cli_runtime::render_report(&cached, "table").unwrap();

    assert!(json.trim_start().starts_with('['), "json: {json}");
    assert!(json.contains("\"assigned_species_slug\": \"Painted_Stork\""));
    assert!(
        csv.starts_with("bundle_id,trip_folder,original_stem,species,final_conf,routing_tier\n"),
        "csv header missing: {csv}"
    );
    assert!(csv.contains("Painted_Stork"), "csv row missing: {csv}");
    assert!(
        table.contains("Species Slug"),
        "table header missing: {table}"
    );
    assert!(
        table.contains("Painted_Stork"),
        "table row missing: {table}"
    );

    let unknown = avicull::cli_runtime::render_report(&cached, "yaml").unwrap();
    assert_eq!(unknown, json, "unrecognised format must fall back to json");
}

#[test]
fn test_render_report_handles_empty_dataset() {
    assert_eq!(
        avicull::cli_runtime::render_report(&[], "json").unwrap(),
        "[]\n"
    );
    assert!(avicull::cli_runtime::render_report(&[], "table")
        .unwrap()
        .contains("Total Bundles: 0"));
}

#[test]
fn test_report_command_accepts_json_csv_and_table_formats() {
    let (dir, input) = make_input(&["Trip_A/DSC_0001.JPG"]);
    let output = dir.path().join("hierarchy");
    fs::create_dir_all(&output).unwrap();
    let db_path = seed_manifest(&input, &output);

    for format in ["json", "csv", "table", "yaml"] {
        avicull::cli_runtime::run_command(Commands::Report(ReportArgs {
            io: ArchiveIoArgs {
                input: None,
                output: None,
                db: Some(db_path.clone()),
            },
            run_id: Some(RUN_ID.to_string()),
            format: format.to_string(),
        }))
        .unwrap_or_else(|e| panic!("report --format {format} failed: {e}"));
    }
}

#[test]
fn test_report_command_without_any_run_lists_empty_dataset() {
    let (_dir, db_path) = empty_manifest();

    avicull::cli_runtime::run_command(Commands::Report(ReportArgs {
        io: ArchiveIoArgs {
            input: None,
            output: None,
            db: Some(db_path),
        },
        run_id: None,
        format: "table".to_string(),
    }))
    .expect("reporting an empty manifest must succeed");
}

#[test]
fn test_relink_command_rematerializes_hardlinks() {
    let (dir, input) = make_input(&["Trip_A/DSC_0001.JPG"]);
    let output = dir.path().join("hierarchy");
    fs::create_dir_all(&output).unwrap();
    let db_path = seed_manifest(&input, &output);

    let source = input.join("Trip_A/DSC_0001.JPG");
    let source_inode = fs::metadata(&source).unwrap().ino();

    avicull::cli_runtime::run_command(Commands::Relink(RelinkArgs {
        io: ArchiveIoArgs {
            input: Some(input),
            output: Some(output.clone()),
            db: Some(db_path),
        },
        min_confidence: 0.65,
        run_id: None,
        verbose: true,
    }))
    .expect("relink must succeed");

    let linked: Vec<_> = fs::read_dir(output.join("Bird/Painted_Stork"))
        .expect("species directory must exist")
        .flatten()
        .collect();
    assert_eq!(linked.len(), 1, "one hard link must be materialized");
    assert_eq!(
        fs::metadata(linked[0].path()).unwrap().ino(),
        source_inode,
        "relink must create a zero-byte hard link, not a copy"
    );
    assert!(source.exists(), "relink must leave the source in place");
}

#[test]
fn test_relink_and_clean_reject_manifest_without_runs() {
    let (_dir, db_path) = empty_manifest();
    let expected = format!(
        "No existing run found in manifest.sqlite at '{}'",
        db_path.display()
    );

    let relink = avicull::cli_runtime::run_command(Commands::Relink(RelinkArgs {
        io: ArchiveIoArgs {
            input: None,
            output: None,
            db: Some(db_path.clone()),
        },
        min_confidence: 0.65,
        run_id: None,
        verbose: false,
    }));
    let relink_error = relink.expect_err("relink without any recorded run must fail");
    assert_eq!(relink_error.to_string(), expected);

    let clean = avicull::cli_runtime::run_command(Commands::Clean(CleanArgs {
        io: ArchiveIoArgs {
            input: None,
            output: None,
            db: Some(db_path),
        },
        run_id: None,
        verbose: false,
    }));
    let clean_error = clean.expect_err("clean without any recorded run must fail");
    assert_eq!(clean_error.to_string(), expected);
}

#[test]
fn test_clean_command_removes_materialized_links() {
    let (dir, input) = make_input(&["Trip_A/DSC_0001.JPG"]);
    let output = dir.path().join("hierarchy");
    fs::create_dir_all(&output).unwrap();
    let db_path = seed_manifest(&input, &output);

    avicull::cli_runtime::run_command(Commands::Relink(RelinkArgs {
        io: ArchiveIoArgs {
            input: Some(input),
            output: Some(output.clone()),
            db: Some(db_path.clone()),
        },
        min_confidence: 0.65,
        run_id: Some(RUN_ID.to_string()),
        verbose: false,
    }))
    .expect("relink must succeed");

    let linked_path = output.join(format!(
        "Bird/Painted_Stork/DSC_0001_{SEED_CONFIDENCE:.2}.JPG"
    ));
    assert!(
        linked_path.exists(),
        "relink must materialize the link before clean removes it"
    );

    avicull::cli_runtime::run_command(Commands::Clean(CleanArgs {
        io: ArchiveIoArgs {
            input: None,
            output: None,
            db: Some(db_path),
        },
        run_id: Some(RUN_ID.to_string()),
        verbose: false,
    }))
    .expect("clean must succeed");

    assert!(
        !linked_path.exists(),
        "clean must unlink the generated hard link"
    );
}

#[test]
fn test_correct_command_requires_an_existing_manifest() {
    let dir = tempdir().unwrap();
    let missing_db = dir.path().join("absent").join("manifest.sqlite");

    let result = avicull::cli_runtime::run_command(Commands::Correct(CorrectArgs {
        io: ArchiveIoArgs {
            input: None,
            output: None,
            db: Some(missing_db),
        },
        file: "DSC_0001".to_string(),
        species: "Painted_Stork".to_string(),
        category: "Bird".to_string(),
        mode: None,
        propagate_burst: false,
        validate: false,
        no_prompt: false,
    }));

    let error = result.expect_err("correct without a manifest must fail");
    assert!(
        error.to_string().contains("Manifest database not found"),
        "unexpected error: {error}"
    );
}

#[test]
fn test_location_command_requires_an_existing_manifest() {
    let dir = tempdir().unwrap();
    let missing_db = dir.path().join("absent").join("manifest.sqlite");

    let result = avicull::cli_runtime::run_command(Commands::Location(LocationArgs {
        io: ArchiveIoArgs {
            input: None,
            output: None,
            db: Some(missing_db),
        },
        dir: Some("Trip_A".to_string()),
        file: None,
        location: "34.1526, 77.5771".to_string(),
        reclassify: false,
    }));

    let error = result.expect_err("location without a manifest must fail");
    assert!(
        error.to_string().contains("Manifest database not found"),
        "unexpected error: {error}"
    );
}

#[test]
fn test_location_command_assigns_coordinates_and_rejects_unknown_bundle() {
    // In-process counterpart of `test_cli_location`; keeps the library path covered without
    // paying for a subprocess spawn.
    let (_dir, db_path) = empty_manifest();

    avicull::cli_runtime::run_command(Commands::Location(LocationArgs {
        io: ArchiveIoArgs {
            input: None,
            output: None,
            db: Some(db_path.clone()),
        },
        dir: Some("Trip_A".to_string()),
        file: None,
        location: "34.1526, 77.5771".to_string(),
        reclassify: false,
    }))
    .expect("coordinate override must succeed");

    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let stored = db
        .get_directory_location("Trip_A")
        .unwrap()
        .expect("directory location must be recorded");
    assert!((stored.latitude - 34.1526).abs() < 1e-4);
    assert!((stored.longitude - 77.5771).abs() < 1e-4);

    let missing_bundle = avicull::cli_runtime::run_command(Commands::Location(LocationArgs {
        io: ArchiveIoArgs {
            input: None,
            output: None,
            db: Some(db_path),
        },
        dir: None,
        file: Some("no_such_bundle".to_string()),
        location: "34.1526, 77.5771".to_string(),
        reclassify: false,
    }));

    let error = missing_bundle.expect_err("unknown photo bundle must fail");
    assert!(
        error.to_string().contains("not found in database"),
        "unexpected error: {error}"
    );
}

#[test]
fn test_render_models_status_distinguishes_missing_and_present_artifacts() {
    let dir = tempdir().unwrap();
    let cache_dir = dir.path().join("cache");

    let missing = avicull::cli_runtime::render_models_status(&cache_dir);
    assert_eq!(
        missing.matches(MISSING_HINT).count(),
        2,
        "both artifacts must be reported missing: {missing}"
    );
    assert!(!missing.contains("Last Updated"));

    fs::create_dir_all(&cache_dir).unwrap();
    fs::write(cache_dir.join("taxonomy.json"), b"{}").unwrap();
    fs::write(cache_dir.join("species_embeddings.safetensors"), b"emb").unwrap();
    fs::write(cache_dir.join("manifest.json"), b"{}").unwrap();

    let present = avicull::cli_runtime::render_models_status(&cache_dir);
    assert!(
        !present.contains(MISSING_HINT),
        "nothing may be missing: {present}"
    );
    assert_eq!(present.matches("Present (").count(), 2);
    assert!(
        present.contains("Last Updated:"),
        "manifest age must be shown: {present}"
    );
}

#[test]
fn test_models_status_command_accepts_missing_and_populated_caches() {
    let dir = tempdir().unwrap();
    let cache_dir = dir.path().join("cache");
    fs::create_dir_all(&cache_dir).unwrap();

    avicull::cli_runtime::run_command(Commands::Models(ModelsArgs {
        action: "status".to_string(),
        cache_dir: Some(cache_dir.clone()),
    }))
    .expect("models status on a missing cache must succeed");

    fs::write(cache_dir.join("taxonomy.json"), b"{}").unwrap();
    avicull::cli_runtime::run_command(Commands::Models(ModelsArgs {
        action: "status".to_string(),
        cache_dir: Some(cache_dir),
    }))
    .expect("models status on a populated cache must succeed");
}

#[test]
fn test_create_mock_dataset_command_copies_curated_samples() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("user_photos");
    for sample in avicull::dataset::default_curated_samples() {
        let image = source.join(&sample.image_rel_path);
        fs::create_dir_all(image.parent().unwrap()).unwrap();
        fs::write(&image, b"jpeg").unwrap();
        if let Some(sidecar) = &sample.sidecar_rel_path {
            fs::write(source.join(sidecar), b"xmp").unwrap();
        }
    }
    let target = dir.path().join("mini_dataset");

    avicull::cli_runtime::run_command(Commands::CreateMockDataset(CreateMockDatasetArgs {
        source,
        target: Some(target.clone()),
        force: true,
    }))
    .expect("create-mock-dataset must succeed");

    let samples = avicull::dataset::default_curated_samples();
    assert!(!samples.is_empty(), "the fixture set must not be empty");
    for sample in &samples {
        assert!(
            target.join(&sample.image_rel_path).exists(),
            "missing copied image {}",
            sample.image_rel_path.display()
        );
        if let Some(sidecar) = &sample.sidecar_rel_path {
            assert!(
                target.join(sidecar).exists(),
                "missing copied sidecar {}",
                sidecar.display()
            );
        }
    }
}

#[test]
fn test_render_catalog_command_writes_html_from_manifest() {
    let (dir, input) = make_input(&["Trip_A/DSC_0001.JPG"]);
    let output = dir.path().join("hierarchy");
    fs::create_dir_all(&output).unwrap();
    seed_manifest(&input, &output);
    let html = dir.path().join("catalog.html");

    avicull::cli_runtime::run_command(Commands::RenderCatalog(RenderCatalogArgs {
        input: output,
        output_file: Some(html.clone()),
        trip_name: Some("Runtime Catalog".to_string()),
        mode: Some(OrganizationMode::HierarchicalHardlinkHierarchy),
        no_thumbnails: true,
    }))
    .expect("render-catalog must succeed");

    let rendered = fs::read_to_string(&html).expect("catalog html must exist");
    assert!(rendered.contains("Runtime Catalog"));
}

#[test]
fn test_render_correction_summary_reports_each_override() {
    let (mut decision, bundle) = synthetic_pair();
    decision.routing_tier = RoutingTier::ConfirmedSpecies;
    let summary = avicull::cli_runtime::render_correction_summary(&[(decision, bundle)]);

    assert_eq!(
        summary.lines().count(),
        1,
        "one line per correction: {summary}"
    );
    assert!(
        summary.contains("Reclassified 'DSC_0001' to 'Painted_Stork'"),
        "{summary}"
    );
    assert!(summary.contains("is_user_override: 1"), "{summary}");
    assert_eq!(avicull::cli_runtime::render_correction_summary(&[]), "");
}

#[test]
fn test_apply_location_assigns_photo_and_rewrites_project_catalog() {
    let dir = tempdir().unwrap();
    let input = seed_project_input(&dir.path().join("Photos"));
    let photo = input.join("Trip_A/DSC_0001.JPG");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(RUN_ID, &input, &input, false, "{}").unwrap();
    let mut bundle = synthetic_pair().1;
    bundle.bundle_id = "bundle-runtime".to_string();
    bundle.trip_folder_name = "Trip_A".to_string();
    bundle.original_stem = "DSC_0001".to_string();
    bundle.primary_image = photo.clone();
    bundle.relative_path = Some(std::path::PathBuf::from("Trip_A/DSC_0001.JPG"));
    db.record_bundle(RUN_ID, &bundle, &decision_for("bundle-runtime"))
        .unwrap();

    let resolved = avicull::location::resolver::ResolvedLocation {
        name: "Keoladeo".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override_coord".to_string(),
    };

    let outcome =
        avicull::cli_runtime::apply_location(&db, ".", &Some("DSC_0001".to_string()), &resolved)
            .expect("photo override must succeed");

    assert!(
        outcome.summary.starts_with("✓ Set photo 'DSC_0001'"),
        "summary must name the photo: {}",
        outcome.summary
    );
    assert!(outcome.summary.contains("Keoladeo"), "{}", outcome.summary);
    assert!(outcome.summary.contains("IN-RJ"), "{}", outcome.summary);
    let catalog = outcome
        .catalog_path
        .expect("the project directory exists, so a catalog must be written");
    assert!(
        catalog.exists(),
        "catalog must be written at {}",
        catalog.display()
    );
    assert_eq!(catalog.parent(), Some(input.as_path()));

    let stored = db
        .find_bundle_by_query("DSC_0001")
        .unwrap()
        .expect("bundle must remain indexed");
    assert_eq!(stored.bundle_id, "bundle-runtime");
    let html = fs::read_to_string(&catalog).unwrap();
    assert!(
        html.contains(r#""location_name":"Keoladeo""#),
        "the updated catalog must carry the override in its payload: {} bytes",
        html.len()
    );
}

#[test]
fn test_confirm_location_reports_the_applied_override() {
    let dir = tempdir().unwrap();
    let project_root = seed_project_input(&dir.path().join("Project/Trip_A"));
    let db_path = project_root.join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let args = LocationArgs {
        io: ArchiveIoArgs {
            input: None,
            output: None,
            db: Some(db_path.clone()),
        },
        dir: Some("Trip_A".to_string()),
        file: None,
        location: "27.16, 77.52".to_string(),
        reclassify: false,
    };

    let block = avicull::cli_runtime::confirm_location(&db, &db_path, args).unwrap();

    let lines: Vec<&str> = block.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("✓ Set directory 'Trip_A' location to 'Keoladeo"));
    assert!(lines[0].contains("(region: 'IN-RJ')"));
    assert!(lines[1].starts_with("✓ Wrote catalog with updated locations to"));
}

const LEGACY_APPLY_LOCATION_CHILD_ENV: &str = "AVICULL_LEGACY_APPLY_LOCATION_CHILD";

#[test]
fn test_legacy_apply_location_ambiguous_query_child() {
    if std::env::var(LEGACY_APPLY_LOCATION_CHILD_ENV)
        .ok()
        .as_deref()
        != Some("1")
    {
        return;
    }
    let dir = tempdir().expect("create tempdir");
    let root = dir.path();
    let db = ManifestDb::open_or_create(&root.join("manifest.sqlite")).expect("open db");
    db.record_run("run-legacy", root, root, false, "{}")
        .expect("record run");

    for (id, trip) in [("bundle-a", "Trip_A"), ("bundle-b", "Trip_B")] {
        let trip_dir = root.join(trip);
        fs::create_dir_all(&trip_dir).expect("create trip dir");
        let img = trip_dir.join("DSC_0001.JPG");
        fs::write(&img, b"payload").expect("write image");
        let mut bundle = synthetic_pair().1;
        bundle.bundle_id = id.to_string();
        bundle.trip_folder_name = trip.to_string();
        bundle.original_stem = "DSC_0001".to_string();
        bundle.source_inode = fs::metadata(&img).expect("stat image").ino();
        bundle.primary_image = img;
        bundle.relative_path = Some(std::path::PathBuf::from(format!("{trip}/DSC_0001.JPG")));
        db.record_bundle("run-legacy", &bundle, &decision_for(id))
            .expect("record bundle");
    }

    let resolved = avicull::location::resolver::ResolvedLocation {
        name: "Keoladeo".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override_coord".to_string(),
    };
    let err =
        avicull::cli_runtime::apply_location(&db, ".", &Some("DSC_0001".to_string()), &resolved)
            .expect_err("ambiguous query must fail without stdin");
    let msg = err.to_string();
    assert!(
        msg.contains("Multiple photo bundles matched query 'DSC_0001'"),
        "ambiguous query must report non-interactive disambiguation, got: {msg}"
    );
    assert!(
        msg.contains("Trip_A/DSC_0001.JPG") && msg.contains("Trip_B/DSC_0001.JPG"),
        "error must list disambiguation paths, got: {msg}"
    );
}

#[test]
fn test_legacy_apply_location_ambiguous_query_returns_error_without_stdin() {
    let exe = std::env::current_exe().expect("resolve current test executable");
    let output = std::process::Command::new(exe)
        .args([
            "--exact",
            "test_cli_runtime::test_legacy_apply_location_ambiguous_query_child",
            "--nocapture",
        ])
        .env("AVICULL_FORCE_INTERACTIVE", "1")
        .env(LEGACY_APPLY_LOCATION_CHILD_ENV, "1")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("spawn child test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "child test failed: stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("1 passed"),
        "child test filter did not execute the target test: stdout={stdout} stderr={stderr}"
    );
}

#[test]
fn test_apply_location_to_directory_writes_catalog() {
    // The project root is the manifest's own directory, which exists, so the refresh path runs.
    let dir = tempdir().unwrap();
    let project_root = seed_project_input(&dir.path().join("Project/Trip_A"));
    let db_path = project_root.join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let resolved = avicull::location::resolver::ResolvedLocation {
        name: "Keoladeo".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override_coord".to_string(),
    };

    let project_root = db_path.parent().unwrap().to_path_buf();
    let outcome = avicull::cli_runtime::apply_location(&db, "Trip_A", &None, &resolved)
        .expect("directory override must succeed");

    assert_eq!(
        outcome.summary,
        "✓ Set directory 'Trip_A' location to 'Keoladeo' (region: 'IN-RJ')"
    );
    let catalog = outcome
        .catalog_path
        .expect("directory override with refresh_catalog must write the project catalog");
    assert_eq!(
        catalog.parent().and_then(|p| p.canonicalize().ok()),
        project_root.canonicalize().ok()
    );
    assert!(
        catalog.exists(),
        "catalog must exist at {}",
        catalog.display()
    );
    let stored = db
        .get_directory_location("Trip_A")
        .unwrap()
        .expect("directory location must be recorded");
    assert_eq!(stored.name, "Keoladeo");

    let html = fs::read_to_string(&catalog).unwrap();
    let payload = html
        .split(r#"<script id="catalog-data" type="application/json">"#)
        .nth(1)
        .expect("catalog must embed its JSON payload");
    let data: serde_json::Value = serde_json::from_str(
        payload
            .split("</script>")
            .next()
            .expect("payload must be closed"),
    )
    .expect("catalog payload must be valid JSON");
    assert_eq!(data["trip_name"], "Trip_A");
    assert_eq!(
        data["items"].as_array().map(Vec::len),
        Some(0),
        "a directory override rewrites no bundle rows"
    );
}

#[test]
fn test_refresh_catalog_after_location_skips_missing_project_root() {
    let dir = tempdir().unwrap();
    let (_state_dir, db_path) = empty_manifest();
    let db = ManifestDb::open_or_create(&db_path).unwrap();

    let absent = dir.path().join("no_such_project");
    assert_eq!(
        avicull::cli_runtime::refresh_catalog_after_location(&db, &absent),
        None
    );
}

#[test]
fn test_scan_command_with_no_output_does_not_create_birds_hierarchy() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("photos");
    fs::create_dir_all(input.join("TripA")).unwrap();
    fs::write(input.join("TripA/IMG_001.JPG"), b"fake jpeg").unwrap();

    let cmd = avicull::cli::Commands::Scan(avicull::cli::ScanArgs {
        input: input.clone(),
        output: None,
        locations_file: None,
        default_lat: None,
        default_lon: None,
        verbose: false,
    });
    avicull::cli_runtime::run_command(cmd).expect("scan should succeed");

    assert!(
        !input.join("birds_hierarchy").exists(),
        "read-only scan with output=None must not create <input>/birds_hierarchy"
    );
}

#[test]
fn test_location_command_reclassify_flag_triggers_reclassification() {
    let dir = tempdir().unwrap();
    let project_root = dir.path().join("photos");
    let trip_dir = project_root.join("TripA");
    fs::create_dir_all(&trip_dir).unwrap();
    let photo = trip_dir.join("IMG_001.JPG");
    fs::write(&photo, b"fake jpeg").unwrap();

    let db_path = project_root.join(".avicull/manifest.db");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let bundle_b1 = AssetBundle {
        bundle_id: "b1".to_string(),
        source_inode: 1,
        trip_folder_name: "TripA".to_string(),
        original_stem: "IMG_001".to_string(),
        primary_image: photo.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(std::path::PathBuf::from("TripA/IMG_001.JPG")),
    };
    let decision_b1 = decision_for("b1");
    db.record_run("run-1", &project_root, &project_root, false, "{}")
        .unwrap();
    db.record_bundle("run-1", &bundle_b1, &decision_b1).unwrap();
    drop(db);

    let cmd = avicull::cli::Commands::Location(avicull::cli::LocationArgs {
        io: avicull::cli::ArchiveIoArgs {
            input: Some(project_root.clone()),
            output: None,
            db: Some(db_path),
        },
        dir: None,
        file: Some("b1".to_string()),
        location: "Keoladeo".to_string(),
        reclassify: true,
    });

    // With reclassify=true and no python/model in test env, or if wired, it should attempt reclassification
    // rather than silently ignoring `reclassify: true` and returning Ok(()).
    let res = avicull::cli_runtime::run_command(cmd);
    assert!(
        res.is_err(),
        "LocationArgs {{ reclassify: true }} must actually invoke reclassification (which fails here without ML models), not silently ignore the flag"
    );
}

#[test]
fn test_write_catalog_for_bundle_resolves_nested_root() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("archive");
    let nested_dir = root.join("trip/sub1/sub2");
    fs::create_dir_all(&nested_dir).unwrap();
    let photo = nested_dir.join("IMG.JPG");
    fs::write(&photo, b"fake jpeg").unwrap();

    let db_path = root.join("avicull_catalog_files/manifest.db");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let bundle = AssetBundle {
        bundle_id: "b_nested".to_string(),
        source_inode: 2,
        trip_folder_name: "trip".to_string(),
        original_stem: "IMG".to_string(),
        primary_image: photo.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(std::path::PathBuf::from("trip/sub1/sub2/IMG.JPG")),
    };
    let decision = decision_for("b_nested");
    db.record_run("run-1", &root, &root, false, "{}").unwrap();
    db.record_bundle("run-1", &bundle, &decision).unwrap();
    drop(db);

    let cmd = avicull::cli::Commands::Location(avicull::cli::LocationArgs {
        io: avicull::cli::ArchiveIoArgs {
            input: None,
            output: None,
            db: Some(db_path),
        },
        dir: None,
        file: Some("b_nested".to_string()),
        location: "Keoladeo".to_string(),
        reclassify: false,
    });
    avicull::cli_runtime::run_command(cmd).expect("location update should succeed");

    assert!(
        root.join("catalog.html").exists(),
        "nested bundle <root>/trip/sub1/sub2/IMG.JPG must resolve catalog refresh to <root>/catalog.html"
    );
}
