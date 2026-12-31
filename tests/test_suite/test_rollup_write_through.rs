//! # Integration Tests for Parent Rollup Write-Through, Deferred HTML & Undo Snapshots
//!
//! Validates:
//! - Child-first write-through across `in-place`, `in-place-rename`, and `hierarchy` modes
//!   via both `apply_bundle_correction_ext` / `apply_location_ext` and CLI `run_command`.
//! - Overrides persist in child manifest and survive `run_parent_rollup` (normal & forced).
//! - Missing/corrupt child manifests fail explicitly without mutating the parent manifest.
//! - Parent sync failures roll back child mutations cleanly.
//! - Undo snapshots revert child & parent DBs and files, refusing external inode clobber.
//! - `no_prompt: true` fails fast with disambiguation paths without touching stdin.
//! - `refresh_catalog: false` skips HTML regeneration and returns dirty catalog roots.

use crate::common::{make_test_organize_all_args, make_test_organize_args};
use avicull::catalog::{CATALOG_FILES_DIR, DEFAULT_CATALOG_FILENAME};
use avicull::cli::{ArchiveIoArgs, Commands, CorrectArgs};
use avicull::cli_runtime::run_command;
use avicull::db::ManifestDb;
use avicull::location::resolver::ResolvedLocation;
use avicull::organizer::{
    apply_bundle_correction_ext, apply_location_ext, revert_edit_undo_entries, run_organize,
    run_parent_rollup, EditOptions,
};
use avicull::types::{AssetCategory, OrganizationMode, ReviewState, RoutingTier};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use tempfile::tempdir;

fn setup_single_child_rollup(
    mode: OrganizationMode,
    trip_name: &str,
    filename: &str,
) -> (
    tempfile::TempDir,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
) {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path().to_path_buf();
    let trip = root.join(trip_name);
    fs::create_dir_all(&trip).expect("create trip dir");
    let img_path = trip.join(filename);
    fs::write(&img_path, b"fake_image_payload").expect("write photo");

    let (output_opt, parent_op_root, child_op_root) = match mode {
        OrganizationMode::HierarchicalHardlinkHierarchy => {
            let out_root = root.join("birds_hierarchy");
            let child_out = out_root.join(trip_name);
            (Some(child_out.clone()), out_root, child_out)
        }
        OrganizationMode::InPlace | OrganizationMode::InPlaceRename => {
            (None, root.clone(), trip.clone())
        }
    };

    let mut org_args = make_test_organize_args(trip.clone(), None, PathBuf::new());
    org_args.mode = mode;
    org_args.output = output_opt;
    run_organize(&org_args).expect("organize child trip");

    let mut all_args = make_test_organize_all_args(
        root.clone(),
        if mode == OrganizationMode::HierarchicalHardlinkHierarchy {
            Some(parent_op_root.clone())
        } else {
            None
        },
    );
    all_args.mode = mode;
    run_parent_rollup(&all_args, std::slice::from_ref(&trip)).expect("initial parent rollup");

    let child_db_path = child_op_root
        .join(CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let parent_db_path = parent_op_root
        .join(CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    assert!(child_db_path.exists(), "child manifest must exist");
    assert!(parent_db_path.exists(), "parent manifest must exist");

    (
        temp,
        root,
        trip,
        parent_op_root,
        child_op_root,
        parent_db_path,
        child_db_path,
    )
}

#[test]
fn test_rollup_correct_in_place_writes_child_and_parent_and_survives_organize_all() {
    let (_temp, root, trip_a, parent_op_root, _child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_A", "IMG_0001.JPG");

    // Add a second trip so we can verify both API and CLI correct write-through.
    let trip_b = root.join("Trip_B");
    fs::create_dir_all(&trip_b).expect("create trip_b");
    fs::write(trip_b.join("IMG_0002.JPG"), b"fake_image_b").expect("write photo b");
    let mut org_b = make_test_organize_args(trip_b.clone(), None, PathBuf::new());
    org_b.mode = OrganizationMode::InPlace;
    run_organize(&org_b).expect("organize trip_b");

    let mut all_args = make_test_organize_all_args(root.clone(), None);
    all_args.mode = OrganizationMode::InPlace;
    run_parent_rollup(&all_args, &[trip_a.clone(), trip_b.clone()]).expect("rollup both trips");

    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");

    // 1. Correction via apply_bundle_correction_ext on Trip_A/IMG_0001.JPG
    let outcome = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::InPlace,
        "Trip_A/IMG_0001.JPG",
        "Bird",
        "Painted Stork",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: true,
            propagate_burst: false,
        },
    )
    .expect("apply_bundle_correction_ext must succeed");
    assert_eq!(outcome.updated.len(), 1);
    assert_eq!(outcome.undo_entries.len(), 1);
    drop(parent_db);

    // 2. Correction via CLI run_command(Commands::Correct(...)) on Trip_B/IMG_0002.JPG
    run_command(Commands::Correct(CorrectArgs {
        io: ArchiveIoArgs {
            input: Some(root.clone()),
            output: None,
            db: Some(parent_db_path.clone()),
        },
        file: "Trip_B/IMG_0002.JPG".to_string(),
        species: "Mallard".to_string(),
        category: "Bird".to_string(),
        validate: false,
        mode: Some(OrganizationMode::InPlace),
        propagate_burst: false,
    }))
    .expect("CLI correct on parent rollup must succeed");

    let assert_state = |db_path: &PathBuf, stem: &str, slug: &str| {
        let db = ManifestDb::open(db_path).expect("open db");
        let (dec, _) = db
            .get_all_bundles(None)
            .expect("get bundles")
            .into_iter()
            .find(|(_, b)| b.original_stem == stem)
            .expect("bundle must exist");
        assert_eq!(dec.assigned_species_slug(), slug);
        assert_eq!(dec.review_state, ReviewState::HumanCorrected);
        assert!(dec.has_user_override(), "is_user_override must be true");
        assert_eq!(dec.routing_tier, RoutingTier::ConfirmedSpecies);
    };

    let child_b_db_path = trip_b.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    assert_state(&child_db_path, "IMG_0001", "Painted_Stork");
    assert_state(&parent_db_path, "IMG_0001", "Painted_Stork");
    assert_state(&child_b_db_path, "IMG_0002", "Mallard");
    assert_state(&parent_db_path, "IMG_0002", "Mallard");

    // 3. Forced re-import rollup must preserve both human overrides from child manifests.
    all_args.force = true;
    run_parent_rollup(&all_args, &[trip_a, trip_b]).expect("forced parent rollup");
    assert_state(&parent_db_path, "IMG_0001", "Painted_Stork");
    assert_state(&parent_db_path, "IMG_0002", "Mallard");
}

#[test]
fn test_rollup_correct_in_place_rename_renames_child_disk_and_updates_both_dbs() {
    let (_temp, root, trip, parent_op_root, _child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(
            OrganizationMode::InPlaceRename,
            "Trip_Rename",
            "DSC_1001.JPG",
        );

    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let before_child_files: Vec<_> = fs::read_dir(&trip)
        .expect("read trip dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("jpg"))
        })
        .collect();
    assert_eq!(before_child_files.len(), 1);
    let old_ino = fs::metadata(&before_child_files[0]).unwrap().ino();

    let outcome = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::InPlaceRename,
        "Trip_Rename/DSC_1001",
        "Bird",
        "Painted Stork",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: true,
            propagate_burst: false,
        },
    )
    .expect("in-place-rename rollup correction must succeed");

    assert_eq!(outcome.updated.len(), 1);
    assert_eq!(outcome.undo_entries.len(), 1);

    let after_child_files: Vec<_> = fs::read_dir(&trip)
        .expect("read trip dir after rename")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("jpg"))
        })
        .collect();
    assert_eq!(after_child_files.len(), 1);
    let new_name = after_child_files[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    assert!(
        new_name.contains("Painted_Stork"),
        "expected renamed file containing Painted_Stork, got '{new_name}'"
    );
    assert_eq!(fs::metadata(&after_child_files[0]).unwrap().ino(), old_ino);

    for db_path in [&child_db_path, &parent_db_path] {
        let db = ManifestDb::open(db_path).expect("open db");
        let (dec, _) = db.get_all_bundles(None).unwrap().remove(0);
        assert_eq!(dec.assigned_species_slug(), "Painted_Stork");
        assert_eq!(dec.review_state, ReviewState::HumanCorrected);
        assert!(dec.has_user_override());
    }
}

#[test]
fn test_rollup_correct_hierarchy_relinks_child_and_parent() {
    let (_temp, root, trip, parent_op_root, child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(
            OrganizationMode::HierarchicalHardlinkHierarchy,
            "Trip_Hier",
            "DSC_2001.JPG",
        );

    let src_ino = fs::metadata(trip.join("DSC_2001.JPG")).unwrap().ino();
    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");

    // Seed a direct hardlink in parent hierarchy too to confirm parent link relocation when present.
    let child_db = ManifestDb::open(&child_db_path).expect("open child db");
    let (orig_dec, orig_bundle) = child_db.get_all_bundles(None).unwrap().remove(0);
    let parent_old_dir = parent_op_root.join("_Needs_Review").join("Initial");
    fs::create_dir_all(&parent_old_dir).unwrap();
    let parent_old_link = parent_old_dir.join("DSC_2001.JPG");
    fs::hard_link(trip.join("DSC_2001.JPG"), &parent_old_link).unwrap();
    let parent_run_id = parent_db.get_latest_run_id().unwrap().unwrap();
    parent_db
        .record_hardlink_operations(&[avicull::db::HardlinkOperation {
            op_id: None,
            run_id: parent_run_id,
            bundle_id: orig_bundle.bundle_id.clone(),
            source_path: trip.join("DSC_2001.JPG"),
            dest_path: parent_old_link.clone(),
            source_inode: src_ino,
            status: "linked".to_string(),
            operation_type: "hardlink".to_string(),
            executed_at: None,
        }])
        .unwrap();
    let _ = orig_dec;
    drop(child_db);

    let outcome = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::HierarchicalHardlinkHierarchy,
        "Trip_Hier/DSC_2001.JPG",
        "Bird",
        "Painted Stork",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: true,
            propagate_burst: false,
        },
    )
    .expect("hierarchy rollup correction must succeed");
    assert_eq!(outcome.updated.len(), 1);

    // Child hardlink relocated with inode equality.
    let child_new_dir = child_op_root.join("Bird").join("Painted_Stork");
    let child_links: Vec<_> = fs::read_dir(&child_new_dir)
        .expect("child Bird/Painted_Stork must exist")
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(child_links.len(), 1);
    assert_eq!(fs::metadata(&child_links[0]).unwrap().ino(), src_ino);

    // Parent hardlink relocated with inode equality.
    let parent_new_dir = parent_op_root.join("Bird").join("Painted_Stork");
    let parent_links: Vec<_> = fs::read_dir(&parent_new_dir)
        .expect("parent Bird/Painted_Stork must exist")
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(parent_links.len(), 1);
    assert_eq!(fs::metadata(&parent_links[0]).unwrap().ino(), src_ino);
    assert!(!parent_old_link.exists(), "old parent link must be moved");

    let source_primary = trip.join("DSC_2001.JPG");
    for db_path in [&child_db_path, &parent_db_path] {
        let db = ManifestDb::open(db_path).expect("open db");
        let (dec, bundle) = db.get_all_bundles(None).unwrap().remove(0);
        assert_eq!(dec.assigned_species_slug(), "Painted_Stork");
        assert_eq!(dec.review_state, ReviewState::HumanCorrected);
        assert!(dec.has_user_override());
        assert_eq!(
            bundle.primary_image.canonicalize().ok(),
            source_primary.canonicalize().ok(),
            "primary_image in {} must remain the source file, not hardlink dest (got {:?})",
            db_path.display(),
            bundle.primary_image
        );
    }

    // Undo hierarchy rollup edit and confirm parent decision + primary_image and links revert.
    revert_edit_undo_entries(&outcome.undo_entries).expect("hierarchy undo must succeed");
    assert!(parent_old_link.exists(), "old parent link must be restored");
    for db_path in [&child_db_path, &parent_db_path] {
        let db = ManifestDb::open(db_path).expect("open db after undo");
        let (dec, bundle) = db.get_all_bundles(None).unwrap().remove(0);
        assert_ne!(dec.assigned_species_slug(), "Painted_Stork");
        assert!(!dec.has_user_override());
        assert_eq!(
            bundle.primary_image.canonicalize().ok(),
            source_primary.canonicalize().ok(),
            "primary_image in {} must still be the source file after undo",
            db_path.display()
        );
    }
}

#[test]
fn test_rollup_location_writes_through_to_child_and_parent() {
    let (_temp, root, trip, _parent_op_root, _child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_Loc", "IMG_3001.JPG");

    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let dir_loc = ResolvedLocation {
        name: "Keoladeo".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override".to_string(),
    };
    let dir_outcome = apply_location_ext(
        &parent_db,
        &parent_db_path,
        "Trip_Loc",
        None,
        &dir_loc,
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("directory location write-through must succeed");
    assert!(dir_outcome.location_undo.is_some());
    assert!(dir_outcome.dirty_catalog_roots.contains(&trip));

    let bundle_loc = ResolvedLocation {
        name: "Leh".to_string(),
        region_code: "IN-LA".to_string(),
        latitude: 34.1526,
        longitude: 77.5771,
        source: "override".to_string(),
    };
    let bundle_outcome = apply_location_ext(
        &parent_db,
        &parent_db_path,
        ".",
        Some("Trip_Loc/IMG_3001.JPG"),
        &bundle_loc,
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("bundle location write-through must succeed");
    assert!(bundle_outcome.location_undo.is_some());
    assert!(bundle_outcome.dirty_catalog_roots.contains(&trip));

    let bundle_id = parent_db.get_all_bundles(None).unwrap()[0]
        .1
        .bundle_id
        .clone();
    drop(parent_db);

    let child_db = ManifestDb::open(&child_db_path).expect("open child db");
    assert_eq!(
        child_db
            .get_directory_location(".")
            .unwrap()
            .expect("child dir loc")
            .name,
        "Keoladeo"
    );
    assert_eq!(
        child_db
            .get_bundle_location(&bundle_id)
            .unwrap()
            .expect("child bundle loc")
            .name,
        "Leh"
    );
    drop(child_db);

    // Forced rollup re-import must preserve both directory & bundle locations from child.
    let mut all_args = make_test_organize_all_args(root, None);
    all_args.force = true;
    run_parent_rollup(&all_args, &[trip]).expect("forced rollup after location override");

    let parent_db_after = ManifestDb::open(&parent_db_path).expect("reopen parent db");
    assert_eq!(
        parent_db_after
            .get_directory_location("Trip_Loc")
            .unwrap()
            .expect("parent dir loc survives rollup")
            .name,
        "Keoladeo"
    );
    assert_eq!(
        parent_db_after
            .get_bundle_location(&bundle_id)
            .unwrap()
            .expect("parent bundle loc survives rollup")
            .name,
        "Leh"
    );
}

#[test]
fn test_rollup_missing_child_manifest_fails_without_mutating_parent() {
    let (_temp, root, _trip, parent_op_root, _child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_Missing", "IMG_4001.JPG");

    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let before = parent_db.get_all_bundles(None).unwrap();
    let before_dec = before[0].0.clone();

    // Remove child manifest before editing parent.
    fs::remove_file(&child_db_path).expect("delete child manifest");

    let err = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::InPlace,
        "Trip_Missing/IMG_4001.JPG",
        "Bird",
        "Painted Stork",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect_err("missing child manifest must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("manifest.sqlite") || msg.contains("Trip_Missing"),
        "error should name missing child manifest: {msg}"
    );

    let after_dec = parent_db.get_all_bundles(None).unwrap()[0].0.clone();
    assert_eq!(
        after_dec.assigned_species_slug(),
        before_dec.assigned_species_slug()
    );
    assert_eq!(after_dec.review_state, before_dec.review_state);
    assert_eq!(
        after_dec.has_user_override(),
        before_dec.has_user_override()
    );
}

#[test]
fn test_undo_reverts_child_and_parent_and_refuses_external_clobber() {
    let (_temp, root, trip, parent_op_root, _child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlaceRename, "Trip_Undo", "IMG_5001.JPG");

    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let (before_dec, _) = parent_db.get_all_bundles(None).unwrap().remove(0);
    let orig_files: Vec<_> = fs::read_dir(&trip)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("jpg"))
        })
        .collect();
    assert_eq!(orig_files.len(), 1);
    let orig_path = orig_files[0].clone();
    let orig_ino = fs::metadata(&orig_path).unwrap().ino();

    let outcome = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::InPlaceRename,
        "Trip_Undo/IMG_5001",
        "Bird",
        "Painted Stork",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("correction should succeed");
    assert_eq!(outcome.undo_entries.len(), 1);

    // 1. Normal undo restores filename, inode, child DB, and parent DB.
    let dirty = revert_edit_undo_entries(&outcome.undo_entries).expect("undo must succeed");
    assert!(!dirty.is_empty());
    assert!(orig_path.exists(), "original filename must be restored");
    assert_eq!(fs::metadata(&orig_path).unwrap().ino(), orig_ino);

    for db_path in [&child_db_path, &parent_db_path] {
        let db = ManifestDb::open(db_path).unwrap();
        let (dec, _) = db.get_all_bundles(None).unwrap().remove(0);
        assert_eq!(
            dec.assigned_species_slug(),
            before_dec.assigned_species_slug()
        );
        assert_eq!(dec.review_state, before_dec.review_state);
        assert_eq!(dec.has_user_override(), before_dec.has_user_override());
    }

    // 2. Apply correction again, then externally replace the file with a different inode.
    let outcome2 = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::InPlaceRename,
        "Trip_Undo/IMG_5001",
        "Bird",
        "Mallard",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("second correction should succeed");
    let renamed_path = outcome2.undo_entries[0].new_primary_path.clone();
    fs::remove_file(&renamed_path).expect("remove renamed file");
    fs::write(&renamed_path, b"external_replacement_content").expect("write external file");

    let clobber_err = revert_edit_undo_entries(&outcome2.undo_entries)
        .expect_err("undo must refuse to clobber externally replaced file");
    assert!(
        clobber_err.to_string().to_lowercase().contains("inode")
            || clobber_err.to_string().to_lowercase().contains("clobber")
            || clobber_err.to_string().to_lowercase().contains("replaced"),
        "unexpected clobber error message: {clobber_err}"
    );
    assert_eq!(
        fs::read(&renamed_path).unwrap(),
        b"external_replacement_content",
        "external file must remain intact"
    );
}

#[test]
fn test_no_prompt_ambiguous_query_returns_error_without_stdin() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();
    let db = ManifestDb::open_or_create(&root.join(CATALOG_FILES_DIR).join("manifest.sqlite"))
        .expect("open db");
    db.record_run("run-ambig", root, root, false, "{}").unwrap();

    for (id, trip) in [("b-a", "Trip_A"), ("b-b", "Trip_B")] {
        let dir = root.join(trip);
        fs::create_dir_all(&dir).unwrap();
        let img = dir.join("DSC_9999.JPG");
        fs::write(&img, id.as_bytes()).unwrap();
        let bundle = avicull::types::AssetBundle {
            bundle_id: id.to_string(),
            source_inode: fs::metadata(&img).unwrap().ino(),
            trip_folder_name: trip.to_string(),
            original_stem: "DSC_9999".to_string(),
            primary_image: img,
            companion_images: vec![],
            sidecar_files: vec![],
            capture_timestamp_ms: None,
            gps_coords: None,
            resolved_location_name: None,
            relative_path: Some(PathBuf::from(format!("{trip}/DSC_9999.JPG"))),
        };
        let dec = avicull::types::BundleDecision {
            bundle_id: id.to_string(),
            burst_id: None,
            detection_confidence: 0.9,
            bbox_xyxy_norm: None,
            top_predictions: vec![],
            frame_confidence: 0.9,
            final_confidence: 0.9,
            classification: avicull::types::Classification::granular(
                AssetCategory::Bird,
                "House_Sparrow",
            ),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: false,
            review_state: ReviewState::None,
        };
        db.record_bundle("run-ambig", &bundle, &dec).unwrap();
    }

    let err = apply_bundle_correction_ext(
        &db,
        root,
        OrganizationMode::InPlace,
        "DSC_9999",
        "Bird",
        "Painted Stork",
        Some(root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect_err("ambiguous bare query with no_prompt must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("Trip_A/DSC_9999.JPG") && msg.contains("Trip_B/DSC_9999.JPG"),
        "error must list disambiguation paths: {msg}"
    );
}

#[test]
fn test_deferred_refresh_catalog_false_skips_html_write_and_returns_dirty_roots() {
    let (_temp, root, trip, parent_op_root, _child_op_root, parent_db_path, _child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_Defer", "IMG_6001.JPG");

    let parent_catalog = parent_op_root.join(DEFAULT_CATALOG_FILENAME);
    let child_catalog = trip.join(DEFAULT_CATALOG_FILENAME);
    assert!(parent_catalog.exists());
    assert!(child_catalog.exists());

    // Push mtimes slightly back so we can detect any rewrite even on coarse filesystems.
    let old_time = SystemTime::now() - Duration::from_secs(10);
    let _ = fs::File::open(&parent_catalog)
        .unwrap()
        .set_modified(old_time);
    let _ = fs::File::open(&child_catalog)
        .unwrap()
        .set_modified(old_time);
    let parent_mtime_before = fs::metadata(&parent_catalog).unwrap().modified().unwrap();
    let child_mtime_before = fs::metadata(&child_catalog).unwrap().modified().unwrap();

    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let outcome = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::InPlace,
        "Trip_Defer/IMG_6001.JPG",
        "Bird",
        "Painted Stork",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("deferred correction must succeed");

    assert!(
        outcome.dirty_catalog_roots.contains(&trip),
        "dirty roots must include child root: {:?}",
        outcome.dirty_catalog_roots
    );
    assert!(
        outcome.dirty_catalog_roots.contains(&parent_op_root),
        "dirty roots must include parent root: {:?}",
        outcome.dirty_catalog_roots
    );
    assert_eq!(
        fs::metadata(&parent_catalog).unwrap().modified().unwrap(),
        parent_mtime_before,
        "parent catalog.html must not be rewritten when refresh_catalog is false"
    );
    assert_eq!(
        fs::metadata(&child_catalog).unwrap().modified().unwrap(),
        child_mtime_before,
        "child catalog.html must not be rewritten when refresh_catalog is false"
    );
}

#[test]
fn test_rollup_parent_failure_rolls_back_child() {
    let (_temp, root, _trip, parent_op_root, _child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_Rb", "IMG_7001.JPG");

    let child_db_before = ManifestDb::open(&child_db_path).unwrap();
    let before_dec = child_db_before.get_all_bundles(None).unwrap()[0].0.clone();
    drop(child_db_before);

    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    {
        let conn = parent_db.raw_conn().lock().unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fail_parent_update BEFORE UPDATE ON bundles
             BEGIN SELECT RAISE(ABORT, 'forced parent failure'); END;",
        )
        .unwrap();
    }

    let err = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::InPlace,
        "Trip_Rb/IMG_7001.JPG",
        "Bird",
        "Painted Stork",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect_err("forced parent failure must error");
    let err_msg = err.to_string();
    assert!(
        err_msg.contains("forced parent failure"),
        "unexpected error: {err_msg}"
    );
    assert!(
        err_msg.contains("rolled back child manifest"),
        "error must confirm child rollback succeeded: {err_msg}"
    );
    assert!(
        !err_msg.contains("CRITICAL"),
        "error must NOT report CRITICAL when child rollback succeeded: {err_msg}"
    );

    let child_db_after = ManifestDb::open(&child_db_path).unwrap();
    let after_dec = child_db_after.get_all_bundles(None).unwrap()[0].0.clone();
    assert_eq!(
        after_dec.assigned_species_slug(),
        before_dec.assigned_species_slug(),
        "child must be rolled back after parent sync failure"
    );
    assert_eq!(after_dec.review_state, before_dec.review_state);
    assert_eq!(
        after_dec.has_user_override(),
        before_dec.has_user_override()
    );
}

#[test]
fn test_find_owning_child_ignores_trip_folder_when_relative_path_unmatched() {
    let temp = tempdir().expect("create tempdir");
    let db = ManifestDb::open_or_create(&temp.path().join("manifest.sqlite")).expect("open db");
    db.record_child_sync(&avicull::db::ChildSyncRecord {
        child_rel_path: "Trip_A".to_string(),
        manifest_path: "/archive/Trip_A/avicull_catalog_files/manifest.sqlite".to_string(),
        child_last_run_id: "r1".to_string(),
        imported_at: "2026-01-01T00:00:00Z".to_string(),
        bundle_count: 1,
        deep_mtime_secs: 1,
    })
    .unwrap();

    // Unmatched nested relative_path must NOT fall back to trip_folder_name.
    let unmatched = avicull::types::AssetBundle {
        bundle_id: "b-unmatched".to_string(),
        source_inode: 1,
        trip_folder_name: "Trip_A".to_string(),
        original_stem: "IMG_1".to_string(),
        primary_image: PathBuf::from("Trip_B/IMG_1.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("Trip_B/IMG_1.JPG")),
    };
    assert!(db
        .find_owning_child_for_bundle(&unmatched)
        .unwrap()
        .is_none());

    // Absent relative_path still falls back to exact trip_folder_name match.
    let no_rel = avicull::types::AssetBundle {
        relative_path: None,
        ..unmatched
    };
    assert_eq!(
        db.find_owning_child_for_bundle(&no_rel)
            .unwrap()
            .map(|r| r.child_rel_path),
        Some("Trip_A".to_string())
    );
}

#[test]
fn test_rollup_inplace_rename_companion_sidecar_updates_and_undoes_parent_bundle_json() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();
    let trip = root.join("Trip_Pair");
    fs::create_dir_all(&trip).unwrap();
    let primary = trip.join("DSC_3001.CR2");
    let companion = trip.join("DSC_3001.JPG");
    let sidecar = trip.join("DSC_3001.CR2.xmp");
    fs::write(&primary, b"cr2").unwrap();
    fs::write(&companion, b"jpg").unwrap();
    fs::write(&sidecar, b"xmp").unwrap();

    let child_db_path = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let parent_db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let child_db = ManifestDb::open_or_create(&child_db_path).unwrap();
    let run_cfg = r#"{"mode":"in_place_rename"}"#;
    child_db
        .record_run("r-child", &trip, &trip, false, run_cfg)
        .unwrap();
    let orig_bundle = avicull::types::AssetBundle {
        bundle_id: "b-pair".to_string(),
        source_inode: fs::metadata(&primary).unwrap().ino(),
        trip_folder_name: "Trip_Pair".to_string(),
        original_stem: "DSC_3001".to_string(),
        primary_image: primary.clone(),
        companion_images: vec![companion.clone()],
        sidecar_files: vec![sidecar.clone()],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("DSC_3001.CR2")),
    };
    let orig_dec = avicull::types::BundleDecision {
        bundle_id: "b-pair".to_string(),
        burst_id: None,
        detection_confidence: 0.9,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.9,
        final_confidence: 0.9,
        classification: avicull::types::Classification::granular(
            AssetCategory::Bird,
            "House_Sparrow",
        ),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: ReviewState::None,
    };
    child_db
        .record_bundle("r-child", &orig_bundle, &orig_dec)
        .unwrap();
    drop(child_db);

    let parent_db = ManifestDb::open_or_create(&parent_db_path).unwrap();
    parent_db
        .import_child_manifest(&child_db_path, std::path::Path::new("Trip_Pair"))
        .unwrap();

    let outcome = apply_bundle_correction_ext(
        &parent_db,
        root,
        OrganizationMode::InPlaceRename,
        "Trip_Pair/DSC_3001",
        "Bird",
        "Painted Stork",
        Some(root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("in-place-rename pair edit should succeed");

    let (_, after_parent_bundle) = parent_db.get_bundle_by_id("b-pair").unwrap().unwrap();
    assert!(after_parent_bundle
        .primary_image
        .to_string_lossy()
        .contains("Painted_Stork"));
    assert_eq!(after_parent_bundle.companion_images.len(), 1);
    assert!(after_parent_bundle.companion_images[0]
        .to_string_lossy()
        .contains("Painted_Stork"));
    assert_eq!(after_parent_bundle.sidecar_files.len(), 1);
    assert!(after_parent_bundle.sidecar_files[0]
        .to_string_lossy()
        .contains("Painted_Stork"));

    revert_edit_undo_entries(&outcome.undo_entries).expect("undo pair rename should succeed");
    assert!(primary.exists() && companion.exists() && sidecar.exists());
    let (restored_dec, restored_parent_bundle) =
        parent_db.get_bundle_by_id("b-pair").unwrap().unwrap();
    assert_eq!(restored_dec.assigned_species_slug(), "House_Sparrow");
    assert!(!restored_dec.has_user_override());
    assert_eq!(restored_parent_bundle.primary_image, primary);
    assert_eq!(
        restored_parent_bundle.companion_images,
        vec![companion.clone()]
    );
    assert_eq!(restored_parent_bundle.sidecar_files, vec![sidecar.clone()]);

    let child_db_reopened = ManifestDb::open(&child_db_path).expect("reopen child db");
    let (restored_child_dec, restored_child_bundle) = child_db_reopened
        .get_bundle_by_id("b-pair")
        .unwrap()
        .unwrap();
    assert_eq!(restored_child_dec.assigned_species_slug(), "House_Sparrow");
    assert!(!restored_child_dec.has_user_override());
    assert_eq!(restored_child_bundle.primary_image, primary);
    assert_eq!(restored_child_bundle.companion_images, vec![companion]);
    assert_eq!(restored_child_bundle.sidecar_files, vec![sidecar]);
}

#[test]
fn test_rollup_partial_burst_failure_rolls_back_earlier_bundle() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();
    let trip = root.join("Trip_Burst");
    fs::create_dir_all(&trip).unwrap();

    let child_db_path = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let parent_db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let child_db = ManifestDb::open_or_create(&child_db_path).unwrap();
    child_db
        .record_run("r-burst", &trip, &trip, false, r#"{"mode":"in_place"}"#)
        .unwrap();

    for (id, stem) in [("b-1", "IMG_8001"), ("b-2", "IMG_8002")] {
        let img = trip.join(format!("{stem}.JPG"));
        fs::write(&img, id.as_bytes()).unwrap();
        let bundle = avicull::types::AssetBundle {
            bundle_id: id.to_string(),
            source_inode: fs::metadata(&img).unwrap().ino(),
            trip_folder_name: "Trip_Burst".to_string(),
            original_stem: stem.to_string(),
            primary_image: img,
            companion_images: vec![],
            sidecar_files: vec![],
            capture_timestamp_ms: None,
            gps_coords: None,
            resolved_location_name: None,
            relative_path: Some(PathBuf::from(format!("{stem}.JPG"))),
        };
        let dec = avicull::types::BundleDecision {
            bundle_id: id.to_string(),
            burst_id: Some("burst-42".to_string()),
            detection_confidence: 0.9,
            bbox_xyxy_norm: None,
            top_predictions: vec![],
            frame_confidence: 0.9,
            final_confidence: 0.9,
            classification: avicull::types::Classification::granular(
                AssetCategory::Bird,
                "House_Sparrow",
            ),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: false,
            review_state: ReviewState::None,
        };
        child_db.record_bundle("r-burst", &bundle, &dec).unwrap();
    }

    // Fail override updates only on bundle #2 inside child DB (do not block schema open migrations).
    {
        let conn = child_db.raw_conn().lock().unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fail_second_burst_bundle BEFORE UPDATE ON bundles
             WHEN NEW.bundle_id = 'b-2' AND NEW.is_user_override = 1
             BEGIN SELECT RAISE(ABORT, 'forced second child failure'); END;",
        )
        .unwrap();
    }
    drop(child_db);

    let parent_db = ManifestDb::open_or_create(&parent_db_path).unwrap();
    parent_db
        .import_child_manifest(&child_db_path, std::path::Path::new("Trip_Burst"))
        .unwrap();

    let err = apply_bundle_correction_ext(
        &parent_db,
        root,
        OrganizationMode::InPlace,
        "Trip_Burst/IMG_8001.JPG",
        "Bird",
        "Painted Stork",
        Some(root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: true,
        },
    )
    .expect_err("partial burst failure must error");
    assert!(
        err.to_string().contains("rolled back 1 earlier bundle"),
        "expected rollback confirmation, got: {err}"
    );

    let child_db_after = ManifestDb::open(&child_db_path).unwrap();
    for db in [&child_db_after, &parent_db] {
        for id in ["b-1", "b-2"] {
            let (dec, _) = db.get_bundle_by_id(id).unwrap().unwrap();
            assert_eq!(dec.assigned_species_slug(), "House_Sparrow");
            assert!(!dec.has_user_override());
            assert_eq!(dec.review_state, ReviewState::None);
        }
    }
}
