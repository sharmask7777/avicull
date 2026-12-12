//! # Integration & Unit Tests for `organize-all` CLI Subcommand
//!
//! Validates argument parsing, defaults, flag overrides, and execution behavior
//! for the `organize-all` batch orchestration command.

use avicull::cli::{Cli, Commands};
use clap::Parser;
use std::path::PathBuf;

#[test]
fn test_cli_parse_organize_all_defaults() {
    let args = Cli::try_parse_from(["avicull", "organize-all"]).unwrap();
    match args.command {
        Commands::OrganizeAll(all_args) => {
            assert_eq!(all_args.input, PathBuf::from("."));
            assert_eq!(all_args.output, None);
            assert!(!all_args.no_parent_catalog);
            assert_eq!(all_args.mode, avicull::types::OrganizationMode::InPlace);
            assert!(!all_args.shared.no_prompt);
            assert!(!all_args.force);
            assert!(!all_args.shared.verbose);
            assert_eq!(all_args.shared.threads, None);
            assert_eq!(all_args.shared.models_dir, None);
            assert_eq!(all_args.shared.default_lat, None);
            assert_eq!(all_args.shared.default_lon, None);
            assert_eq!(all_args.shared.locations_file, None);
            assert!((all_args.shared.min_confidence - 0.65).abs() < f32::EPSILON);
            assert!((all_args.shared.min_detect - 0.25).abs() < f32::EPSILON);
        }
        _ => panic!("Expected Commands::OrganizeAll"),
    }
}

#[test]
fn test_cli_parse_organize_all_custom_arguments() {
    let args = Cli::try_parse_from([
        "avicull",
        "organize-all",
        "--input",
        "/custom/photos",
        "--output",
        "/custom/output",
        "--no-parent-catalog",
        "--mode",
        "hierarchy",
        "--no-prompt",
        "--force",
        "--verbose",
        "--threads",
        "8",
        "--models-dir",
        "/custom/models",
        "--default-lat",
        "34.15",
        "--default-lon",
        "77.57",
        "--locations-file",
        "/custom/locations.toml",
        "--min-confidence",
        "0.85",
        "--min-detect",
        "0.40",
    ])
    .unwrap();

    match args.command {
        Commands::OrganizeAll(all_args) => {
            assert_eq!(all_args.input, PathBuf::from("/custom/photos"));
            assert_eq!(all_args.output, Some(PathBuf::from("/custom/output")));
            assert!(all_args.no_parent_catalog);
            assert_eq!(
                all_args.mode,
                avicull::types::OrganizationMode::HierarchicalHardlinkHierarchy
            );
            assert!(all_args.shared.no_prompt);
            assert!(all_args.force);
            assert!(all_args.shared.verbose);
            assert_eq!(all_args.shared.threads, Some(8));
            assert_eq!(
                all_args.shared.models_dir,
                Some(PathBuf::from("/custom/models"))
            );
            assert_eq!(all_args.shared.default_lat, Some(34.15));
            assert_eq!(all_args.shared.default_lon, Some(77.57));
            assert_eq!(
                all_args.shared.locations_file,
                Some(PathBuf::from("/custom/locations.toml"))
            );
            assert!((all_args.shared.min_confidence - 0.85).abs() < 1e-5);
            assert!((all_args.shared.min_detect - 0.40).abs() < 1e-5);
        }
        _ => panic!("Expected Commands::OrganizeAll"),
    }
}

#[test]
fn test_cli_parse_organize_all_shorthands() {
    let args = Cli::try_parse_from([
        "avicull",
        "organize-all",
        "-i",
        "my_input",
        "-o",
        "my_output",
        "-v",
    ])
    .unwrap();

    match args.command {
        Commands::OrganizeAll(all_args) => {
            assert_eq!(all_args.input, PathBuf::from("my_input"));
            assert_eq!(all_args.output, Some(PathBuf::from("my_output")));
            assert!(all_args.shared.verbose);
        }
        _ => panic!("Expected Commands::OrganizeAll"),
    }
}

#[test]
fn test_run_organize_function_interface() {
    let temp = tempfile::tempdir().unwrap();
    let args =
        crate::common::make_test_organize_args(temp.path().to_path_buf(), None, PathBuf::new());
    avicull::organizer::run_organize(&args).unwrap();
    assert!(temp
        .path()
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite")
        .exists());
    assert!(temp.path().join("catalog.html").exists());
}

#[test]
fn test_organize_all_mock_directory_structure() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();

    // Create mock directories
    let trip_a = root.join("Trip Alpha");
    let trip_b = root.join("Trip Beta");
    let empty_trip = root.join("Empty Trip");
    let skipped_hier = root.join("birds_hierarchy");
    let skipped_hidden = root.join(".hidden_trip");
    let skipped_photoslib = root.join("Test.photoslibrary");
    let skipped_eadir = root.join("@eaDir");

    for d in [
        &trip_a,
        &trip_b,
        &empty_trip,
        &skipped_hier,
        &skipped_hidden,
        &skipped_photoslib,
        &skipped_eadir,
    ] {
        std::fs::create_dir_all(d).unwrap();
    }

    // Copy fixture samples into trip_a and trip_b
    std::fs::write(trip_a.join("photo1.jpg"), b"fake_jpeg_1").unwrap();
    std::fs::write(trip_b.join("photo2.jpg"), b"fake_jpeg_2").unwrap();

    let mut all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    all_args.shared.verbose = true;

    avicull::organizer::run_organize_all(&all_args).unwrap();

    // Verify child outputs
    assert!(trip_a
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite")
        .exists());
    assert!(trip_a.join("catalog.html").exists());
    assert!(trip_b
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite")
        .exists());
    assert!(trip_b.join("catalog.html").exists());
    assert!(empty_trip
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite")
        .exists());
    assert!(empty_trip.join("catalog.html").exists());

    // Verify skipped directories were untouched
    assert!(!skipped_hier.join(avicull::CATALOG_FILES_DIR).exists());
    assert!(!skipped_hidden.join(avicull::CATALOG_FILES_DIR).exists());
    assert!(!skipped_photoslib.join(avicull::CATALOG_FILES_DIR).exists());
    assert!(!skipped_eadir.join(avicull::CATALOG_FILES_DIR).exists());

    // Verify root rollup catalog
    assert!(root
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite")
        .exists());
    assert!(root.join("catalog.html").exists());

    // Verify idempotent re-run
    avicull::organizer::run_organize_all(&all_args).unwrap();
}

#[test]
fn test_organize_all_fault_tolerance_on_child_error() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();

    // Directory A: normal valid trip
    let trip_a = root.join("Trip Good");
    // Directory B: will be simulated as an invalid child (e.g. unreadable file or permission issues)
    let trip_b = root.join("Trip Failing");
    // Directory C: normal valid trip after the failing one
    let trip_c = root.join("Trip Also Good");

    std::fs::create_dir_all(&trip_a).unwrap();
    std::fs::create_dir_all(&trip_b).unwrap();
    std::fs::create_dir_all(&trip_c).unwrap();

    std::fs::write(trip_a.join("photo_a.jpg"), b"fake_jpeg_a").unwrap();
    std::fs::write(trip_c.join("photo_c.jpg"), b"fake_jpeg_c").unwrap();

    // In trip_b, create a directory with the name avicull_catalog_files that is actually a file,
    // or remove write permissions so run_organize will fail.
    // Creating a regular file named `avicull_catalog_files` inside `trip_b` causes `fs::create_dir_all` inside
    // `ManifestDb::open` or bundle processing to fail.
    std::fs::write(trip_b.join(avicull::CATALOG_FILES_DIR), b"not a directory").unwrap();

    let all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);

    // Should succeed overall because trip_a and trip_c succeed, even though trip_b fails
    let res = avicull::organizer::run_organize_all(&all_args);
    assert!(
        res.is_ok(),
        "Expected organize_all to tolerate child failure, but failed: {res:?}"
    );

    // Trip A and Trip C should have catalogs and manifests
    assert!(trip_a
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite")
        .exists());
    assert!(trip_a.join("catalog.html").exists());
    assert!(trip_c
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite")
        .exists());
    assert!(trip_c.join("catalog.html").exists());

    // Root parent catalog should also have been created
    assert!(root
        .join(avicull::CATALOG_FILES_DIR)
        .join("manifest.sqlite")
        .exists());
    assert!(root.join("catalog.html").exists());
}

#[test]
fn test_organize_all_all_children_failing_returns_error() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();

    let trip_fail1 = root.join("Fail1");
    let trip_fail2 = root.join("Fail2");
    std::fs::create_dir_all(&trip_fail1).unwrap();
    std::fs::create_dir_all(&trip_fail2).unwrap();

    std::fs::write(
        trip_fail1.join(avicull::CATALOG_FILES_DIR),
        b"not a directory",
    )
    .unwrap();
    std::fs::write(
        trip_fail2.join(avicull::CATALOG_FILES_DIR),
        b"not a directory",
    )
    .unwrap();

    let all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);

    let res = avicull::organizer::run_organize_all(&all_args);
    assert!(
        res.is_err(),
        "Expected organize_all to fail when ALL child directories fail"
    );
}

#[test]
fn test_help_includes_organize_all() {
    let help = avicull::help::render_help(None);
    assert!(
        help.contains("organize-all"),
        "Expected CLI help reference to document 'organize-all', but got:\n{help}"
    );
}

#[test]
fn test_parent_rollup_saves_manifest_in_delete_journal_mode() {
    use avicull::organizer::batch::run_parent_rollup;
    use rusqlite::Connection;
    use tempfile::tempdir;

    let dir = tempdir().expect("tempdir");
    let input = dir.path().join("Photos");
    std::fs::create_dir_all(&input).expect("create input");

    let child = input.join("Trip1");
    std::fs::create_dir_all(&child).expect("create child");
    let child_db_path = child.join("avicull_catalog_files").join("manifest.sqlite");
    {
        let db = avicull::db::ManifestDb::open_or_create(&child_db_path).expect("create child db");
        db.record_run("run_1", &child, &child, false, "{}")
            .expect("record run");
    }

    let mut all_args = crate::common::make_test_organize_all_args(input.clone(), None);
    all_args.view_only = true;
    all_args.shared.threads = None;

    run_parent_rollup(&all_args, &[child]).expect("run_parent_rollup");

    let parent_manifest = input.join("avicull_catalog_files").join("manifest.sqlite");
    assert!(parent_manifest.exists(), "Parent manifest must exist");

    // Inspect journal mode directly via rusqlite
    let conn = Connection::open(&parent_manifest).expect("open parent manifest");
    let journal_mode: String = conn
        .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
        .expect("query journal_mode");
    assert_eq!(
        journal_mode.to_lowercase(),
        "delete",
        "Rolled-up parent manifest must be in DELETE journal mode for NFS compatibility"
    );

    // Verify WAL and SHM files do not exist
    assert!(!input
        .join("avicull_catalog_files")
        .join("manifest.sqlite-wal")
        .exists());
    assert!(!input
        .join("avicull_catalog_files")
        .join("manifest.sqlite-shm")
        .exists());
}

#[test]
fn test_organize_all_invalidates_probe_when_mode_or_update_region_cache_changes() {
    use avicull::organizer::run_organize_all;
    use avicull::types::OrganizeAllConfig;
    use avicull::OrganizationMode;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("trips");
    let trip = root.join("Trip_One");
    std::fs::create_dir_all(&trip).unwrap();
    std::fs::write(trip.join("IMG_1.JPG"), b"fake").unwrap();

    // First run in-place.
    let cfg1 = OrganizeAllConfig {
        input: root.clone(),
        mode: OrganizationMode::InPlace,
        no_prompt: true,
        ..Default::default()
    };
    run_organize_all(&cfg1).unwrap();

    // Second run switches to hierarchy without --force -> must NOT skip child dir.
    let out = tmp.path().join("hierarchy_out");
    let cfg2 = OrganizeAllConfig {
        input: root.clone(),
        output: Some(out.clone()),
        mode: OrganizationMode::HierarchicalHardlinkHierarchy,
        no_prompt: true,
        ..Default::default()
    };
    run_organize_all(&cfg2).unwrap();
    let trip_out = out.join("Trip_One");
    let lane = |base: &std::path::Path| {
        base.join("_No_Subject_Detected").exists()
            || base.join("_No_Bird_Detected").exists()
            || base.join("Bird/_No_Subject_Detected").exists()
    };
    assert!(
        lane(&out) || lane(&trip_out) || trip_out.exists(),
        "switching mode from in-place to hierarchy must invalidate probe and materialize hierarchy (out={out:?}, trip_out={trip_out:?})"
    );
}
