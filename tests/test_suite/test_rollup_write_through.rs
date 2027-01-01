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
    apply_bundle_correction_ext, apply_bundle_validation_ext, apply_location_ext,
    revert_edit_undo_entries, revert_edit_undo_entries_report, revert_location_entries,
    revert_location_entries_report, run_organize, run_parent_rollup, EditOptions,
    LocationUndoEntry,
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
        no_prompt: true,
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
    assert_eq!(
        outcome.updated[0].1.primary_image.canonicalize().ok(),
        after_child_files[0].canonicalize().ok(),
        "updated pair must carry the post-rename active path for in-place-rename"
    );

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
    assert_eq!(
        outcome.updated[0].1.primary_image.canonicalize().ok(),
        parent_links[0].canonicalize().ok(),
        "updated pair must carry the hardlink destination as the active path"
    );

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
             WHEN NEW.is_user_override = 1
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

#[test]
fn test_rollup_correction_disk_failure_rolls_back_manifest() {
    let (_temp, root, _trip, parent_op_root, child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(
            OrganizationMode::HierarchicalHardlinkHierarchy,
            "Trip_CorrFail",
            "IMG_9001.JPG",
        );

    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let child_db = ManifestDb::open(&child_db_path).expect("open child db");
    let (before_child_dec, child_bundle) = child_db.get_all_bundles(None).unwrap().remove(0);
    let (before_parent_dec, _) = parent_db.get_all_bundles(None).unwrap().remove(0);
    let bundle_id = child_bundle.bundle_id.clone();
    let child_ops_before = child_db.get_bundle_operations(&bundle_id).unwrap();
    let link_op = child_ops_before
        .iter()
        .find(|op| op.operation_type == "hardlink" && op.status == "linked")
        .expect("child hardlink op");
    let old_dest = link_op.dest_path.clone();
    let old_ino = fs::metadata(&old_dest).unwrap().ino();
    drop(child_db);

    let target_dir = avicull::organizer::build_output_destination_path(
        &child_op_root,
        "Bird",
        "Mallard",
        RoutingTier::ConfirmedSpecies,
    );
    fs::create_dir_all(&target_dir).unwrap();
    let conflict_path = target_dir.join(old_dest.file_name().unwrap());
    fs::create_dir_all(&conflict_path).expect("create conflicting dir at target file path");

    let err = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::HierarchicalHardlinkHierarchy,
        "Trip_CorrFail/IMG_9001",
        "Bird",
        "Mallard",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect_err("disk failure must abort correction");
    assert!(
        err.to_string().contains("Failed to move hard link"),
        "unexpected error: {err}"
    );

    let child_db_after = ManifestDb::open(&child_db_path).expect("reopen child db");
    let (after_child_dec, _) = child_db_after.get_all_bundles(None).unwrap().remove(0);
    assert_eq!(
        after_child_dec.assigned_species_slug(),
        before_child_dec.assigned_species_slug()
    );
    assert_eq!(after_child_dec.routing_tier, before_child_dec.routing_tier);
    assert_eq!(after_child_dec.review_state, before_child_dec.review_state);
    assert_eq!(
        after_child_dec.has_user_override(),
        before_child_dec.has_user_override()
    );
    let child_ops_after = child_db_after.get_bundle_operations(&bundle_id).unwrap();
    assert_eq!(child_ops_after, child_ops_before);
    assert!(
        old_dest.exists(),
        "old hardlink must remain at pre-edit path"
    );
    assert_eq!(fs::metadata(&old_dest).unwrap().ino(), old_ino);
    assert!(conflict_path.is_dir(), "conflicting path must be untouched");

    let (after_parent_dec, _) = parent_db.get_all_bundles(None).unwrap().remove(0);
    assert_eq!(
        after_parent_dec.assigned_species_slug(),
        before_parent_dec.assigned_species_slug()
    );
    assert_eq!(
        after_parent_dec.routing_tier,
        before_parent_dec.routing_tier
    );
    assert_eq!(
        after_parent_dec.review_state,
        before_parent_dec.review_state
    );
}

#[test]
fn test_rollup_validation_db_failure_rolls_back_disk_and_manifest() {
    let (_temp, root, _trip, parent_op_root, child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(
            OrganizationMode::HierarchicalHardlinkHierarchy,
            "Trip_ValFail",
            "IMG_9101.JPG",
        );

    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let child_db = ManifestDb::open(&child_db_path).expect("open child db");
    let (orig_dec, bundle) = child_db.get_all_bundles(None).unwrap().remove(0);
    let bundle_id = bundle.bundle_id.clone();
    let slug = orig_dec.assigned_species_slug().to_string();
    let category = orig_dec.category().as_str().to_string();
    let ops_before_seed = child_db.get_bundle_operations(&bundle_id).unwrap();
    let link_op = ops_before_seed
        .iter()
        .find(|op| op.operation_type == "hardlink" && op.status == "linked")
        .expect("child hardlink op");
    let old_dest = link_op.dest_path.clone();
    let old_ino = fs::metadata(&old_dest).unwrap().ino();

    let review_dir = child_op_root.join("_Needs_Review").join(&slug);
    fs::create_dir_all(&review_dir).unwrap();
    let staged_dest = review_dir.join(old_dest.file_name().unwrap());
    fs::rename(&old_dest, &staged_dest).unwrap();
    child_db
        .update_operation_dest(link_op.op_id.unwrap(), &staged_dest)
        .unwrap();
    {
        let conn = child_db.raw_conn().lock().unwrap();
        conn.execute(
            "UPDATE bundles SET routing_tier = 'NeedsReview', review_state = 'none', is_user_override = 0 WHERE bundle_id = ?1",
            rusqlite::params![bundle_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE bundle_decisions SET routing_tier = 'NeedsReview', review_state = 'none', is_user_override = 0 WHERE bundle_id = ?1",
            rusqlite::params![bundle_id],
        )
        .unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fail_validation BEFORE UPDATE OF review_state ON bundles
             WHEN NEW.review_state = 'human_validated'
             BEGIN SELECT RAISE(ABORT, 'forced validation failure'); END;",
        )
        .unwrap();
    }
    let staged_ops_before = child_db.get_bundle_operations(&bundle_id).unwrap();
    let (parent_dec_before, parent_bundle_before) =
        parent_db.get_all_bundles(None).unwrap().remove(0);
    drop(child_db);

    let promoted_dir = avicull::organizer::build_output_destination_path(
        &child_op_root,
        &category,
        &slug,
        RoutingTier::ConfirmedSpecies,
    );
    let promoted_dest = promoted_dir.join(old_dest.file_name().unwrap());
    assert_ne!(promoted_dest, staged_dest);

    let err = apply_bundle_validation_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::HierarchicalHardlinkHierarchy,
        "Trip_ValFail/IMG_9101",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect_err("validation DB failure must abort");
    assert!(
        err.to_string().contains("forced validation failure"),
        "unexpected error: {err}"
    );

    let child_db_after = ManifestDb::open(&child_db_path).expect("reopen child db");
    let (after_dec, _) = child_db_after.get_all_bundles(None).unwrap().remove(0);
    assert_eq!(after_dec.routing_tier, RoutingTier::NeedsReview);
    assert_eq!(after_dec.review_state, ReviewState::None);
    assert!(!after_dec.has_user_override());
    let ops_after = child_db_after.get_bundle_operations(&bundle_id).unwrap();
    assert_eq!(ops_after, staged_ops_before);
    assert!(
        staged_dest.exists(),
        "validation failure must move hardlink back to pre-edit path"
    );
    assert_eq!(fs::metadata(&staged_dest).unwrap().ino(), old_ino);
    assert!(
        !promoted_dest.exists(),
        "promoted destination must not remain after rollback"
    );

    let (after_parent_dec, after_parent_bundle) =
        parent_db.get_bundle_by_id(&bundle_id).unwrap().unwrap();
    assert_eq!(
        after_parent_dec.assigned_species_slug(),
        parent_dec_before.assigned_species_slug()
    );
    assert_eq!(
        after_parent_dec.review_state,
        parent_dec_before.review_state
    );
    assert_eq!(
        after_parent_bundle.primary_image,
        parent_bundle_before.primary_image
    );
}

#[test]
fn test_rollup_parent_mirror_failure_restores_child_and_parent() {
    let (_temp, _root, trip, parent_op_root, child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(
            OrganizationMode::HierarchicalHardlinkHierarchy,
            "Trip_ParentPartial",
            "IMG_9201.JPG",
        );
    let _ = _root;
    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let child_db = ManifestDb::open(&child_db_path).expect("open child db");
    let (child_dec_before, child_bundle_before) = child_db.get_all_bundles(None).unwrap().remove(0);
    let bundle_id = child_bundle_before.bundle_id.clone();
    let child_ops_before = child_db.get_bundle_operations(&bundle_id).unwrap();
    let child_link_before = child_ops_before
        .iter()
        .find(|op| op.operation_type == "hardlink" && op.status == "linked")
        .expect("child hardlink op")
        .dest_path
        .clone();
    let child_link_ino = fs::metadata(&child_link_before).unwrap().ino();
    drop(child_db);

    let source = trip.join("IMG_9201.JPG");
    let source_ino = fs::metadata(&source).unwrap().ino();
    let parent_old_dir = parent_op_root.join("_Needs_Review").join("Initial");
    fs::create_dir_all(&parent_old_dir).unwrap();
    let parent_old_link = parent_old_dir.join("IMG_9201.JPG");
    fs::hard_link(&source, &parent_old_link).unwrap();
    let parent_run_id = parent_db.get_latest_run_id().unwrap().unwrap();
    parent_db
        .record_hardlink_operations(&[avicull::db::HardlinkOperation {
            op_id: None,
            run_id: parent_run_id,
            bundle_id: bundle_id.clone(),
            source_path: source.clone(),
            dest_path: parent_old_link.clone(),
            source_inode: source_ino,
            status: "linked".to_string(),
            operation_type: "hardlink".to_string(),
            executed_at: None,
        }])
        .unwrap();
    let (parent_dec_before, parent_bundle_before) =
        parent_db.get_all_bundles(None).unwrap().remove(0);
    let parent_ops_before = parent_db.get_bundle_operations(&bundle_id).unwrap();
    {
        let conn = parent_db.raw_conn().lock().unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fail_parent_mirror BEFORE UPDATE ON bundles
             WHEN NEW.is_user_override = 1
             BEGIN SELECT RAISE(ABORT, 'forced parent mirror failure'); END;",
        )
        .unwrap();
    }

    let child_new_dir = avicull::organizer::build_output_destination_path(
        &child_op_root,
        "Bird",
        "Mallard",
        RoutingTier::ConfirmedSpecies,
    );
    let parent_new_dir = avicull::organizer::build_output_destination_path(
        &parent_op_root,
        "Bird",
        "Mallard",
        RoutingTier::ConfirmedSpecies,
    );

    let err = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::HierarchicalHardlinkHierarchy,
        "Trip_ParentPartial/IMG_9201",
        "Bird",
        "Mallard",
        Some(&_root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect_err("parent mirror failure must error");
    let msg = err.to_string();
    assert!(
        msg.contains("forced parent mirror failure"),
        "unexpected error: {msg}"
    );
    assert!(
        !msg.contains("CRITICAL"),
        "clean rollback must not report CRITICAL: {msg}"
    );

    let child_db_after = ManifestDb::open(&child_db_path).expect("reopen child db");
    let (child_dec_after, child_bundle_after) =
        child_db_after.get_all_bundles(None).unwrap().remove(0);
    assert_eq!(
        child_dec_after.assigned_species_slug(),
        child_dec_before.assigned_species_slug()
    );
    assert_eq!(child_dec_after.routing_tier, child_dec_before.routing_tier);
    assert_eq!(child_dec_after.review_state, child_dec_before.review_state);
    assert_eq!(
        child_bundle_after.primary_image,
        child_bundle_before.primary_image
    );
    assert_eq!(
        child_db_after.get_bundle_operations(&bundle_id).unwrap(),
        child_ops_before
    );
    assert!(child_link_before.exists());
    assert_eq!(
        fs::metadata(&child_link_before).unwrap().ino(),
        child_link_ino
    );
    assert!(!child_new_dir.join("IMG_9201.JPG").exists());

    let (parent_dec_after, parent_bundle_after) =
        parent_db.get_all_bundles(None).unwrap().remove(0);
    assert_eq!(
        parent_dec_after.assigned_species_slug(),
        parent_dec_before.assigned_species_slug()
    );
    assert_eq!(
        parent_dec_after.routing_tier,
        parent_dec_before.routing_tier
    );
    assert_eq!(
        parent_dec_after.review_state,
        parent_dec_before.review_state
    );
    assert_eq!(
        parent_bundle_after.primary_image,
        parent_bundle_before.primary_image
    );
    assert_eq!(
        parent_db.get_bundle_operations(&bundle_id).unwrap(),
        parent_ops_before
    );
    assert!(
        parent_old_link.exists(),
        "parent old hardlink must be restored"
    );
    assert_eq!(fs::metadata(&parent_old_link).unwrap().ino(), source_ino);
    assert!(!parent_new_dir.join("IMG_9201.JPG").exists());
    assert!(source.exists());
    assert_eq!(fs::metadata(&source).unwrap().ino(), source_ino);
}

#[test]
fn test_rollup_parent_sync_failure_reports_critical_when_parent_cleanup_fails() {
    let (_temp, root, _trip, parent_op_root, _child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_Critical", "IMG_9301.JPG");
    let child_db = ManifestDb::open(&child_db_path).unwrap();
    let (child_dec_before, _) = child_db.get_all_bundles(None).unwrap().remove(0);
    drop(child_db);

    let parent_db = ManifestDb::open(&parent_db_path).unwrap();
    {
        let conn = parent_db.raw_conn().lock().unwrap();
        conn.execute_batch(
            "CREATE TRIGGER fail_parent_cleanup BEFORE UPDATE ON bundles
             BEGIN SELECT RAISE(ABORT, 'forced parent cleanup failure'); END;",
        )
        .unwrap();
    }

    let err = apply_bundle_correction_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::InPlace,
        "Trip_Critical/IMG_9301.JPG",
        "Bird",
        "Mallard",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect_err("parent cleanup failure must error");
    let msg = err.to_string();
    assert!(msg.contains("CRITICAL"), "must escalate loudly: {msg}");
    assert!(
        msg.contains(&child_db_path.display().to_string()),
        "must name child manifest: {msg}"
    );
    assert!(
        msg.contains(&parent_db_path.display().to_string()),
        "must name parent manifest: {msg}"
    );
    assert!(
        msg.contains("forced parent cleanup failure"),
        "must report failed parent cleanup step: {msg}"
    );

    let child_db_after = ManifestDb::open(&child_db_path).unwrap();
    let (child_dec_after, _) = child_db_after.get_all_bundles(None).unwrap().remove(0);
    assert_eq!(
        child_dec_after.assigned_species_slug(),
        child_dec_before.assigned_species_slug()
    );
    assert_eq!(child_dec_after.review_state, child_dec_before.review_state);
}

#[test]
fn test_rollup_human_validated_mirror_persists_full_classification() {
    let (_temp, root, _trip, parent_op_root, _child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_ValidDiv", "IMG_9401.JPG");

    let parent_db = ManifestDb::open(&parent_db_path).unwrap();
    let (_, parent_bundle) = parent_db.get_all_bundles(None).unwrap().remove(0);
    let bundle_id = parent_bundle.bundle_id.clone();
    let (parent_dec_before, _) = parent_db.get_bundle_by_id(&bundle_id).unwrap().unwrap();
    assert_ne!(
        parent_dec_before.assigned_species_slug(),
        "Snow_Leopard",
        "precondition: parent starts with different classification"
    );

    let child_db = ManifestDb::open(&child_db_path).unwrap();
    {
        let conn = child_db.raw_conn().lock().unwrap();
        for table in ["bundles", "bundle_decisions"] {
            conn.execute(
                &format!(
                    "UPDATE {table} SET category = 'Mammalia', assigned_species_slug = 'Snow_Leopard',
                     routing_tier = 'NeedsReview', final_conf = 0.42, is_user_override = 0,
                     review_state = 'none' WHERE bundle_id = ?1"
                ),
                rusqlite::params![bundle_id],
            )
            .unwrap();
        }
    }
    drop(child_db);

    apply_bundle_validation_ext(
        &parent_db,
        &parent_op_root,
        OrganizationMode::InPlace,
        "Trip_ValidDiv/IMG_9401.JPG",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("validation rollup must succeed");

    let (parent_dec, _) = parent_db.get_bundle_by_id(&bundle_id).unwrap().unwrap();
    assert_eq!(parent_dec.classification.category, AssetCategory::Mammalia);
    assert_eq!(parent_dec.assigned_species_slug(), "Snow_Leopard");
    assert_eq!(parent_dec.routing_tier, RoutingTier::ConfirmedSpecies);
    assert!((parent_dec.final_confidence - 1.0).abs() < 1e-6);
    assert!(parent_dec.has_user_override());
    assert_eq!(parent_dec.review_state, ReviewState::HumanValidated);

    {
        let conn = parent_db.raw_conn().lock().unwrap();
        for table in ["bundles", "bundle_decisions"] {
            let row: (String, String, String, f64, i64, String) = conn
                .query_row(
                    &format!(
                        "SELECT category, assigned_species_slug, routing_tier, final_conf,
                                is_user_override, review_state FROM {table} WHERE bundle_id = ?1"
                    ),
                    rusqlite::params![bundle_id],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    },
                )
                .unwrap();
            assert_eq!(row.0, "Mammalia", "table {table} category");
            assert_eq!(row.1, "Snow_Leopard", "table {table} species slug");
            assert_eq!(row.2, "ConfirmedSpecies", "table {table} tier");
            assert!((row.3 - 1.0).abs() < 1e-6, "table {table} confidence");
            assert_eq!(row.4, 1, "table {table} override");
            assert_eq!(row.5, "human_validated", "table {table} review state");
        }
    }

    let child_db_after = ManifestDb::open(&child_db_path).unwrap();
    let (child_dec, _) = child_db_after
        .get_bundle_by_id(&bundle_id)
        .unwrap()
        .unwrap();
    assert_eq!(child_dec.classification.category, AssetCategory::Mammalia);
    assert_eq!(child_dec.assigned_species_slug(), "Snow_Leopard");
    assert_eq!(child_dec.review_state, ReviewState::HumanValidated);
}

#[test]
fn test_import_child_manifest_failure_rolls_back_all_rows() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();
    let trip = root.join("Trip_ImportFail");
    fs::create_dir_all(&trip).unwrap();
    let img = trip.join("IMG_9601.JPG");
    fs::write(&img, b"child image").unwrap();

    let child_db_path = trip.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let child_db = ManifestDb::open_or_create(&child_db_path).unwrap();
    child_db
        .record_run(
            "r-child-fail",
            &trip,
            &trip,
            false,
            r#"{"mode":"in_place"}"#,
        )
        .unwrap();
    let bundle = avicull::types::AssetBundle {
        bundle_id: "b-import-fail".to_string(),
        source_inode: fs::metadata(&img).unwrap().ino(),
        trip_folder_name: "Trip_ImportFail".to_string(),
        original_stem: "IMG_9601".to_string(),
        primary_image: img.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("IMG_9601.JPG")),
    };
    let dec = avicull::types::BundleDecision {
        bundle_id: "b-import-fail".to_string(),
        burst_id: None,
        detection_confidence: 0.9,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.9,
        final_confidence: 0.9,
        classification: avicull::types::Classification::granular(AssetCategory::Bird, "Mallard"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: ReviewState::None,
    };
    child_db
        .record_bundle("r-child-fail", &bundle, &dec)
        .unwrap();
    child_db.complete_run("r-child-fail").unwrap();
    let loc = ResolvedLocation {
        name: "Keoladeo".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override".to_string(),
    };
    child_db.set_directory_location(".", &loc).unwrap();
    child_db
        .set_bundle_location(&bundle.bundle_id, &loc)
        .unwrap();
    child_db
        .mark_directory_location_skipped("skipped_child")
        .unwrap();
    child_db
        .store_thumbnail(&bundle.bundle_id, "data:image/jpeg;base64,CHILD")
        .unwrap();
    child_db
        .insert_bundle_decision(&dec, &AssetCategory::Bird, None)
        .unwrap();
    {
        let conn = child_db.raw_conn().lock().unwrap();
        conn.execute(
            "UPDATE bundle_locations SET latitude = 'not-a-float' WHERE bundle_id = ?1",
            rusqlite::params![bundle.bundle_id],
        )
        .unwrap();
    }
    assert!(
        child_db.list_bundle_location_entries().is_err(),
        "precondition: malformed child bundle_locations row must fail query"
    );
    drop(child_db);

    let parent_db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let parent_db = ManifestDb::open_or_create(&parent_db_path).unwrap();

    let res =
        parent_db.import_child_manifest(&child_db_path, std::path::Path::new("Trip_ImportFail"));
    assert!(res.is_err(), "malformed child import must fail");

    assert!(
        parent_db
            .get_child_sync("Trip_ImportFail")
            .unwrap()
            .is_none(),
        "no parent_child_sync row may survive failed import"
    );
    assert!(parent_db.get_all_bundles(None).unwrap().is_empty());
    assert!(parent_db.list_runs().unwrap().is_empty());
    assert!(parent_db.get_all_directory_locations().unwrap().is_empty());
    assert!(parent_db.get_all_bundle_locations().unwrap().is_empty());
    assert!(parent_db
        .get_all_skipped_directory_locations()
        .unwrap()
        .is_empty());
    assert!(parent_db.get_all_thumbnails().unwrap().is_empty());

    let child_db_restore = ManifestDb::open(&child_db_path).unwrap();
    {
        let conn = child_db_restore.raw_conn().lock().unwrap();
        conn.execute(
            "UPDATE bundle_locations SET latitude = 27.16 WHERE bundle_id = ?1",
            rusqlite::params![bundle.bundle_id],
        )
        .unwrap();
    }
    drop(child_db_restore);

    let imported = parent_db
        .import_child_manifest(&child_db_path, std::path::Path::new("Trip_ImportFail"))
        .expect("retry after restoring child must succeed");
    assert_eq!(imported, 1);
    assert_eq!(parent_db.get_all_bundles(None).unwrap().len(), 1);
    assert_eq!(parent_db.list_runs().unwrap().len(), 1);
    assert_eq!(parent_db.get_all_directory_locations().unwrap().len(), 1);
    assert_eq!(parent_db.get_all_bundle_locations().unwrap().len(), 1);
    assert!(parent_db
        .get_child_sync("Trip_ImportFail")
        .unwrap()
        .is_some());
}

fn assert_restored_child_snapshot(
    restored_dec: &avicull::types::BundleDecision,
    restored_bundle: &avicull::types::AssetBundle,
    before_dec: &avicull::types::BundleDecision,
    before_bundle: &avicull::types::AssetBundle,
) {
    assert_eq!(
        restored_dec.assigned_species_slug(),
        before_dec.assigned_species_slug()
    );
    assert_eq!(restored_dec.routing_tier, before_dec.routing_tier);
    assert_eq!(restored_dec.review_state, before_dec.review_state);
    assert_eq!(
        restored_dec.classification.category,
        before_dec.classification.category
    );
    assert_eq!(restored_bundle.primary_image, before_bundle.primary_image);
    assert_eq!(
        restored_bundle.companion_images,
        before_bundle.companion_images
    );
    assert_eq!(restored_bundle.sidecar_files, before_bundle.sidecar_files);
}

fn assert_restored_parent_snapshot(
    restored_dec: &avicull::types::BundleDecision,
    restored_bundle: &avicull::types::AssetBundle,
    before_bundle: &avicull::types::AssetBundle,
) {
    assert_eq!(restored_dec.classification.category, AssetCategory::Scenery);
    assert_eq!(restored_dec.assigned_species_slug(), "Mountain");
    assert_eq!(restored_dec.routing_tier, RoutingTier::NeedsReview);
    assert!((restored_dec.final_confidence - 0.33).abs() < 1e-6);
    assert!(!restored_dec.has_user_override());
    assert_eq!(restored_dec.review_state, ReviewState::None);
    assert_eq!(restored_bundle.primary_image, before_bundle.primary_image);
    assert_eq!(
        restored_bundle.companion_images,
        before_bundle.companion_images
    );
    assert_eq!(restored_bundle.sidecar_files, before_bundle.sidecar_files);
}

fn assert_parent_decision_rows_restored(parent_db: &ManifestDb, bundle_id: &str) {
    let conn = parent_db.raw_conn().lock().unwrap();
    for table in ["bundles", "bundle_decisions"] {
        let row: (String, String, String, f64, i64, String) = conn
            .query_row(
                &format!(
                    "SELECT category, assigned_species_slug, routing_tier, final_conf,
                            is_user_override, review_state FROM {table} WHERE bundle_id = ?1"
                ),
                rusqlite::params![bundle_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(row.0, "Scenery", "table {table} category");
        assert_eq!(row.1, "Mountain", "table {table} slug");
        assert_eq!(row.2, "NeedsReview", "table {table} tier");
        assert!((row.3 - 0.33).abs() < 1e-6, "table {table} confidence");
        assert_eq!(row.4, 0, "table {table} override");
        assert_eq!(row.5, "none", "table {table} review state");
    }
}

#[test]
fn test_rollup_undo_restores_divergent_parent_decision() {
    let (_temp, root, trip, parent_op_root, _child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlaceRename, "Trip_Div", "IMG_9501.JPG");

    let parent_db = ManifestDb::open(&parent_db_path).unwrap();
    let (_, parent_bundle_seed) = parent_db.get_all_bundles(None).unwrap().remove(0);
    let bundle_id = parent_bundle_seed.bundle_id.clone();
    {
        let conn = parent_db.raw_conn().lock().unwrap();
        for table in ["bundles", "bundle_decisions"] {
            conn.execute(
                &format!(
                    "UPDATE {table} SET category = 'Scenery', assigned_species_slug = 'Mountain',
                     routing_tier = 'NeedsReview', final_conf = 0.33, is_user_override = 0,
                     review_state = 'none' WHERE bundle_id = ?1"
                ),
                rusqlite::params![bundle_id],
            )
            .unwrap();
        }
    }
    let (parent_dec_before, parent_bundle_before) =
        parent_db.get_bundle_by_id(&bundle_id).unwrap().unwrap();
    assert_eq!(
        parent_dec_before.classification.category,
        AssetCategory::Scenery
    );
    assert_eq!(parent_dec_before.assigned_species_slug(), "Mountain");
    assert_eq!(parent_dec_before.routing_tier, RoutingTier::NeedsReview);
    let child_db = ManifestDb::open(&child_db_path).unwrap();
    let (child_dec_before, child_bundle_before) = child_db.get_all_bundles(None).unwrap().remove(0);
    drop(child_db);

    let orig_files: Vec<PathBuf> = fs::read_dir(&trip)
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
        "Trip_Div/IMG_9501",
        "Bird",
        "Mallard",
        Some(&root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("divergent parent correction must succeed");
    assert_eq!(outcome.undo_entries.len(), 1);
    let entry = &outcome.undo_entries[0];
    assert_eq!(entry.previous_parent_category.as_deref(), Some("Scenery"));
    assert_eq!(
        entry.previous_parent_species_slug.as_deref(),
        Some("Mountain")
    );
    let captured_parent = entry
        .previous_parent_decision
        .as_ref()
        .expect("parent prior decision snapshot must be captured");
    assert_eq!(
        captured_parent.classification.category,
        AssetCategory::Scenery
    );
    assert_eq!(captured_parent.assigned_species_slug(), "Mountain");
    assert_eq!(captured_parent.routing_tier, RoutingTier::NeedsReview);

    let (edited_parent_dec, _) = parent_db.get_bundle_by_id(&bundle_id).unwrap().unwrap();
    assert_eq!(edited_parent_dec.assigned_species_slug(), "Mallard");

    revert_edit_undo_entries(&outcome.undo_entries).expect("undo must succeed");

    assert!(orig_path.exists(), "original file name must be restored");
    assert_eq!(fs::metadata(&orig_path).unwrap().ino(), orig_ino);

    let (restored_child_dec, restored_child_bundle) = ManifestDb::open(&child_db_path)
        .unwrap()
        .get_bundle_by_id(&bundle_id)
        .unwrap()
        .unwrap();
    assert_restored_child_snapshot(
        &restored_child_dec,
        &restored_child_bundle,
        &child_dec_before,
        &child_bundle_before,
    );

    let (restored_parent_dec, restored_parent_bundle) =
        parent_db.get_bundle_by_id(&bundle_id).unwrap().unwrap();
    assert_restored_parent_snapshot(
        &restored_parent_dec,
        &restored_parent_bundle,
        &parent_bundle_before,
    );
    assert_parent_decision_rows_restored(&parent_db, &bundle_id);
}

#[test]
fn test_rollup_standalone_undo_entry_sets_parent_specific_fields_none() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();
    let trip = root.join("Trip_Standalone");
    fs::create_dir_all(&trip).unwrap();
    let img = trip.join("IMG_9701.JPG");
    fs::write(&img, b"standalone").unwrap();

    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run("r-standalone", root, root, false, r#"{"mode":"in_place"}"#)
        .unwrap();
    let bundle = avicull::types::AssetBundle {
        bundle_id: "b-standalone".to_string(),
        source_inode: fs::metadata(&img).unwrap().ino(),
        trip_folder_name: "Trip_Standalone".to_string(),
        original_stem: "IMG_9701".to_string(),
        primary_image: img,
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("Trip_Standalone/IMG_9701.JPG")),
    };
    let dec = avicull::types::BundleDecision {
        bundle_id: "b-standalone".to_string(),
        burst_id: None,
        detection_confidence: 0.9,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.9,
        final_confidence: 0.9,
        classification: avicull::types::Classification::granular(AssetCategory::Bird, "Mallard"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: ReviewState::None,
    };
    db.record_bundle("r-standalone", &bundle, &dec).unwrap();

    let outcome = apply_bundle_correction_ext(
        &db,
        root,
        OrganizationMode::InPlace,
        "Trip_Standalone/IMG_9701.JPG",
        "Bird",
        "Painted Stork",
        Some(root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("standalone correction must succeed");
    assert_eq!(outcome.undo_entries.len(), 1);
    let entry = &outcome.undo_entries[0];
    assert!(entry.previous_parent_decision.is_none());
    assert!(entry.previous_parent_category.is_none());
    assert!(entry.previous_parent_species_slug.is_none());
}

#[test]
fn test_revert_edit_undo_entries_continues_after_entry_failure() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();
    let trip = root.join("Trip_ContinueUndo");
    fs::create_dir_all(&trip).unwrap();
    let img_a = trip.join("IMG_9801.JPG");
    let img_b = trip.join("IMG_9802.JPG");
    fs::write(&img_a, b"image a").unwrap();
    fs::write(&img_b, b"image b").unwrap();

    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(
        "r-continue",
        root,
        root,
        false,
        r#"{"mode":"in_place_rename"}"#,
    )
    .unwrap();
    for (bundle_id, stem, path) in [
        ("b-continue-a", "IMG_9801", &img_a),
        ("b-continue-b", "IMG_9802", &img_b),
    ] {
        let bundle = avicull::types::AssetBundle {
            bundle_id: bundle_id.to_string(),
            source_inode: fs::metadata(path).unwrap().ino(),
            trip_folder_name: "Trip_ContinueUndo".to_string(),
            original_stem: stem.to_string(),
            primary_image: path.clone(),
            companion_images: vec![],
            sidecar_files: vec![],
            capture_timestamp_ms: None,
            gps_coords: None,
            resolved_location_name: None,
            relative_path: Some(PathBuf::from(format!("Trip_ContinueUndo/{stem}.JPG"))),
        };
        let dec = avicull::types::BundleDecision {
            bundle_id: bundle_id.to_string(),
            burst_id: None,
            detection_confidence: 0.9,
            bbox_xyxy_norm: None,
            top_predictions: vec![],
            frame_confidence: 0.9,
            final_confidence: 0.9,
            classification: avicull::types::Classification::granular(
                AssetCategory::Bird,
                "Mallard",
            ),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: false,
            review_state: ReviewState::None,
        };
        db.record_bundle("r-continue", &bundle, &dec).unwrap();
    }

    let opts = EditOptions {
        no_prompt: true,
        refresh_catalog: false,
        propagate_burst: false,
    };
    let first = apply_bundle_correction_ext(
        &db,
        root,
        OrganizationMode::InPlaceRename,
        "Trip_ContinueUndo/IMG_9801.JPG",
        "Bird",
        "Painted Stork",
        Some(root),
        opts,
    )
    .expect("first correction must succeed");
    let second = apply_bundle_correction_ext(
        &db,
        root,
        OrganizationMode::InPlaceRename,
        "Trip_ContinueUndo/IMG_9802.JPG",
        "Bird",
        "Mallard",
        Some(root),
        opts,
    )
    .expect("second correction must succeed");

    let first_renamed = first.undo_entries[0].new_primary_path.clone();
    let second_renamed = second.undo_entries[0].new_primary_path.clone();
    fs::remove_file(&second_renamed).expect("remove second renamed file");
    fs::write(&second_renamed, b"external replacement").expect("replace second renamed file");

    let entries = [
        first.undo_entries[0].clone(),
        second.undo_entries[0].clone(),
    ];
    let report = revert_edit_undo_entries_report(&entries);
    assert_eq!(
        report.reverted_indices,
        vec![0],
        "earlier entry must succeed even when later entry fails"
    );
    assert_eq!(report.failures.len(), 1, "one entry must fail");
    assert_eq!(report.failures[0].entry_index, 1);
    assert!(
        report.failures[0].message.to_lowercase().contains("inode"),
        "unexpected revert failure: {}",
        report.failures[0].message
    );
    assert!(
        !report.dirty_roots.is_empty(),
        "successful rollback must report its dirty roots even on partial failure"
    );
    let revert_err =
        revert_edit_undo_entries(&entries).expect_err("failed entry must still surface an error");
    assert!(
        revert_err.to_string().to_lowercase().contains("inode")
            || revert_err.to_string().to_lowercase().contains("bundle"),
        "unexpected revert error: {revert_err}"
    );
    assert!(
        img_a.exists() && !first_renamed.exists(),
        "earlier entry must still be reverted after later entry failure"
    );
    assert_eq!(
        fs::read(&second_renamed).unwrap(),
        b"external replacement",
        "externally replaced file must remain untouched"
    );
    let (restored_first, _) = db.get_bundle_by_id("b-continue-a").unwrap().unwrap();
    assert_eq!(restored_first.assigned_species_slug(), "Mallard");
    assert!(!restored_first.has_user_override());
}

#[test]
fn test_revert_edit_report_records_dirty_root_when_manifest_restore_fails_after_rename() {
    let temp = tempdir().expect("create tempdir");
    let root = temp.path();
    let trip = root.join("Trip_PartialDirty");
    fs::create_dir_all(&trip).unwrap();
    let img = trip.join("IMG_9901.JPG");
    fs::write(&img, b"image payload").unwrap();

    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run(
        "r-partial-dirty",
        root,
        root,
        false,
        r#"{"mode":"in_place_rename"}"#,
    )
    .unwrap();
    let bundle = avicull::types::AssetBundle {
        bundle_id: "b-partial-dirty".to_string(),
        source_inode: fs::metadata(&img).unwrap().ino(),
        trip_folder_name: "Trip_PartialDirty".to_string(),
        original_stem: "IMG_9901".to_string(),
        primary_image: img.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("Trip_PartialDirty/IMG_9901.JPG")),
    };
    let decision = avicull::types::BundleDecision {
        bundle_id: "b-partial-dirty".to_string(),
        burst_id: None,
        detection_confidence: 0.9,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.9,
        final_confidence: 0.9,
        classification: avicull::types::Classification::granular(AssetCategory::Bird, "Mallard"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: ReviewState::None,
    };
    db.record_bundle("r-partial-dirty", &bundle, &decision)
        .unwrap();
    drop(db);

    let db = ManifestDb::open(&db_path).unwrap();
    let outcome = apply_bundle_correction_ext(
        &db,
        root,
        OrganizationMode::InPlaceRename,
        "Trip_PartialDirty/IMG_9901.JPG",
        "Bird",
        "Painted Stork",
        Some(root),
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("correction must succeed");
    let renamed = outcome.undo_entries[0].new_primary_path.clone();
    assert!(renamed.exists());

    // Force the manifest decision restore to fail after the disk rename has already reverted.
    let conn = rusqlite::Connection::open(&db_path).expect("open sqlite");
    conn.execute_batch(
        "CREATE TRIGGER fail_bundle_restore BEFORE UPDATE ON bundles \
         BEGIN SELECT RAISE(ABORT, 'restore blocked'); END;",
    )
    .expect("create failing trigger");
    drop(conn);

    let report = revert_edit_undo_entries_report(&outcome.undo_entries);
    assert!(
        report.reverted_indices.is_empty(),
        "entry must not be reported fully reverted when DB restore fails"
    );
    assert_eq!(report.failures.len(), 1);
    assert!(
        report.failures[0].message.contains("restore blocked"),
        "unexpected failure: {}",
        report.failures[0].message
    );
    assert!(
        img.exists() && !renamed.exists(),
        "disk rename must have completed before manifest restore failed"
    );
    assert!(
        report.dirty_roots.iter().any(|r| r == root),
        "dirty root must be recorded for a partially mutated entry: {:?}",
        report.dirty_roots
    );
}

#[test]
fn test_directory_location_refresh_catalog_regenerates_child_and_parent() {
    let (_temp, _root, trip, parent_op_root, child_op_root, parent_db_path, _child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_Refresh", "IMG_3201.JPG");
    let db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let resolved = ResolvedLocation {
        name: "Keoladeo".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override".to_string(),
    };
    let outcome = apply_location_ext(
        &db,
        &parent_db_path,
        "Trip_Refresh",
        None,
        &resolved,
        EditOptions {
            no_prompt: true,
            refresh_catalog: true,
            propagate_burst: false,
        },
    )
    .expect("directory location refresh must succeed");

    let parent_catalog = parent_op_root.join(DEFAULT_CATALOG_FILENAME);
    let child_catalog = child_op_root.join(DEFAULT_CATALOG_FILENAME);
    assert_eq!(
        outcome.catalog_path.as_deref(),
        Some(parent_catalog.as_path()),
        "directory refresh must return the parent/standalone catalog path"
    );
    let parent_html = fs::read_to_string(&parent_catalog).expect("parent catalog exists");
    let child_html = fs::read_to_string(&child_catalog).expect("child catalog exists");
    assert!(
        parent_html.contains("Keoladeo"),
        "parent catalog must reflect the directory override"
    );
    assert!(
        child_html.contains("Keoladeo"),
        "child catalog must reflect the directory override"
    );
    assert!(outcome.dirty_catalog_roots.contains(&trip));
    assert!(outcome.dirty_catalog_roots.contains(&parent_op_root));
}

#[test]
fn test_directory_location_refresh_catalog_false_writes_no_catalogs() {
    let (_temp, _root, trip, parent_op_root, child_op_root, parent_db_path, _child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_Deferred", "IMG_3202.JPG");
    let parent_catalog = parent_op_root.join(DEFAULT_CATALOG_FILENAME);
    let child_catalog = child_op_root.join(DEFAULT_CATALOG_FILENAME);
    if parent_catalog.exists() {
        fs::remove_file(&parent_catalog).expect("remove parent catalog");
    }
    if child_catalog.exists() {
        fs::remove_file(&child_catalog).expect("remove child catalog");
    }
    fs::write(&parent_catalog, b"sentinel-parent").expect("write parent sentinel");
    fs::write(&child_catalog, b"sentinel-child").expect("write child sentinel");

    let db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let resolved = ResolvedLocation {
        name: "Keoladeo".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override".to_string(),
    };
    let outcome = apply_location_ext(
        &db,
        &parent_db_path,
        "Trip_Deferred",
        None,
        &resolved,
        EditOptions {
            no_prompt: true,
            refresh_catalog: false,
            propagate_burst: false,
        },
    )
    .expect("deferred directory location update must succeed");

    assert_eq!(outcome.catalog_path, None);
    assert_eq!(
        fs::read(&parent_catalog).expect("parent catalog readable"),
        b"sentinel-parent",
        "parent catalog must not be modified when refresh is disabled"
    );
    assert_eq!(
        fs::read(&child_catalog).expect("child catalog readable"),
        b"sentinel-child",
        "child catalog must not be modified when refresh is disabled"
    );
    assert!(outcome.dirty_catalog_roots.contains(&trip));
    assert!(outcome.dirty_catalog_roots.contains(&parent_op_root));
}

#[test]
fn test_directory_location_refresh_catalog_propagates_child_failure() {
    let (_temp, _root, _trip, _parent_op_root, child_op_root, parent_db_path, _child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_RefreshErr", "IMG_3203.JPG");
    let child_catalog = child_op_root.join(DEFAULT_CATALOG_FILENAME);
    if child_catalog.exists() {
        fs::remove_file(&child_catalog).expect("remove existing child catalog");
    }
    fs::create_dir(&child_catalog).expect("block child catalog path with directory");

    let db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let resolved = ResolvedLocation {
        name: "Keoladeo".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override".to_string(),
    };
    let err = apply_location_ext(
        &db,
        &parent_db_path,
        "Trip_RefreshErr",
        None,
        &resolved,
        EditOptions {
            no_prompt: true,
            refresh_catalog: true,
            propagate_burst: false,
        },
    )
    .expect_err("child catalog failure must propagate instead of being swallowed");
    let chain = format!("{err:#}");
    assert!(
        chain.to_lowercase().contains("catalog"),
        "unexpected error chain: {chain}"
    );
}

fn location_record_bundle(
    db: &ManifestDb,
    root: &std::path::Path,
    trip: &str,
    filename: &str,
    bundle_id: &str,
) {
    use avicull::types::{AssetBundle, BundleDecision, Classification};

    let img = root.join(trip).join(filename);
    fs::create_dir_all(img.parent().unwrap()).unwrap();
    fs::write(&img, b"payload").unwrap();
    let bundle = AssetBundle {
        bundle_id: bundle_id.to_string(),
        source_inode: fs::metadata(&img).unwrap().ino(),
        trip_folder_name: trip.to_string(),
        original_stem: filename.split('.').next().unwrap_or(filename).to_string(),
        primary_image: img,
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from(format!("{trip}/{filename}"))),
    };
    let decision = BundleDecision {
        bundle_id: bundle_id.to_string(),
        burst_id: None,
        detection_confidence: 0.9,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.9,
        final_confidence: 0.9,
        classification: Classification::granular(AssetCategory::Bird, "Mallard"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: ReviewState::None,
    };
    db.record_bundle("r-loc-undo", &bundle, &decision).unwrap();
}

#[test]
fn test_revert_location_entries_standalone_bundle_and_directory() {
    let temp = tempdir().expect("tempdir");
    let root = temp.path().to_path_buf();
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run("r-loc-undo", &root, &root, false, r#"{"mode":"in_place"}"#)
        .unwrap();
    location_record_bundle(&db, &root, "Trip_Undo", "IMG_9001.JPG", "b-loc-undo");

    let opts = EditOptions {
        no_prompt: true,
        refresh_catalog: false,
        propagate_burst: false,
    };
    let loc_a = ResolvedLocation {
        name: "First Place".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.9,
        longitude: 77.5,
        source: "override".to_string(),
    };
    let loc_b = ResolvedLocation {
        name: "Second Place".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 13.0,
        longitude: 77.6,
        source: "override".to_string(),
    };

    let dir_a = apply_location_ext(&db, &db_path, "Trip_Undo", None, &loc_a, opts)
        .expect("first directory override");
    let dir_b = apply_location_ext(&db, &db_path, "Trip_Undo", None, &loc_b, opts)
        .expect("second directory override");
    assert_eq!(
        db.get_directory_location("Trip_Undo").unwrap(),
        Some(loc_b.clone())
    );
    let undo_b = dir_b.location_undo.clone().expect("undo B");
    let dirty = revert_location_entries(&[undo_b]).expect("directory undo B");
    assert!(dirty.iter().any(|p| p == &root), "dirty roots: {dirty:?}");
    assert_eq!(
        db.get_directory_location("Trip_Undo").unwrap(),
        Some(loc_a.clone())
    );
    let undo_a = dir_a.location_undo.clone().expect("undo A");
    revert_location_entries(&[undo_a]).expect("directory undo A");
    assert_eq!(db.get_directory_location("Trip_Undo").unwrap(), None);

    let bundle_a = apply_location_ext(
        &db,
        &db_path,
        "Trip_Undo",
        Some("Trip_Undo/IMG_9001.JPG"),
        &loc_a,
        opts,
    )
    .expect("first bundle override");
    let bundle_b = apply_location_ext(
        &db,
        &db_path,
        "Trip_Undo",
        Some("Trip_Undo/IMG_9001.JPG"),
        &loc_b,
        opts,
    )
    .expect("second bundle override");
    assert_eq!(db.get_bundle_location("b-loc-undo").unwrap(), Some(loc_b));
    revert_location_entries(&[bundle_b.location_undo.clone().expect("bundle undo B")])
        .expect("bundle undo B");
    assert_eq!(db.get_bundle_location("b-loc-undo").unwrap(), Some(loc_a));
    revert_location_entries(&[bundle_a.location_undo.clone().expect("bundle undo A")])
        .expect("bundle undo A");
    assert_eq!(db.get_bundle_location("b-loc-undo").unwrap(), None);
}

#[test]
fn test_bundle_location_refresh_catalog_preserves_child_error_tolerance() {
    let (_temp, _root, _trip, parent_op_root, child_op_root, parent_db_path, _child_db_path) =
        setup_single_child_rollup(
            OrganizationMode::InPlace,
            "Trip_BundleRefresh",
            "IMG_3204.JPG",
        );
    let parent_catalog = parent_op_root.join(DEFAULT_CATALOG_FILENAME);
    let child_catalog = child_op_root.join(DEFAULT_CATALOG_FILENAME);
    for catalog in [&parent_catalog, &child_catalog] {
        if catalog.exists() {
            fs::remove_file(catalog).expect("remove existing catalog");
        }
        fs::create_dir(catalog).expect("block catalog path with directory");
    }

    let db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let resolved = ResolvedLocation {
        name: "Keoladeo".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override".to_string(),
    };
    let outcome = apply_location_ext(
        &db,
        &parent_db_path,
        "Trip_BundleRefresh",
        Some("Trip_BundleRefresh/IMG_3204.JPG"),
        &resolved,
        EditOptions {
            no_prompt: true,
            refresh_catalog: true,
            propagate_burst: false,
        },
    )
    .expect("bundle refresh must tolerate catalog regeneration failures after manifests commit");
    assert_eq!(
        outcome.catalog_path, None,
        "blocked bundle catalog refresh should not surface a catalog path"
    );
    assert!(outcome.location_undo.is_some());
    assert!(outcome.dirty_catalog_roots.contains(&parent_op_root));
}

#[test]
fn test_revert_location_entries_reverts_in_reverse_order() {
    let temp = tempdir().expect("tempdir");
    let root = temp.path().to_path_buf();
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run("r-loc-undo", &root, &root, false, r#"{"mode":"in_place"}"#)
        .unwrap();
    location_record_bundle(&db, &root, "Trip_Order", "IMG_9201.JPG", "b-loc-order");
    let opts = EditOptions {
        no_prompt: true,
        refresh_catalog: false,
        propagate_burst: false,
    };
    let older = ResolvedLocation {
        name: "Older Place".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.9,
        longitude: 77.5,
        source: "override".to_string(),
    };
    let middle = ResolvedLocation {
        name: "Middle Place".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 13.0,
        longitude: 77.6,
        source: "override".to_string(),
    };
    let newer = ResolvedLocation {
        name: "Newer Place".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 13.1,
        longitude: 77.7,
        source: "override".to_string(),
    };
    db.set_bundle_location("b-loc-order", &older).unwrap();

    let older_entry = apply_location_ext(
        &db,
        &db_path,
        "Trip_Order",
        Some("Trip_Order/IMG_9201.JPG"),
        &middle,
        opts,
    )
    .expect("middle override")
    .location_undo
    .expect("older undo entry")
    .clone();
    let newer_entry = apply_location_ext(
        &db,
        &db_path,
        "Trip_Order",
        Some("Trip_Order/IMG_9201.JPG"),
        &newer,
        opts,
    )
    .expect("newer override")
    .location_undo
    .expect("newer undo entry")
    .clone();
    assert_eq!(db.get_bundle_location("b-loc-order").unwrap(), Some(newer));

    revert_location_entries(&[older_entry, newer_entry]).expect("reverse-order revert");
    assert_eq!(
        db.get_bundle_location("b-loc-order").unwrap(),
        Some(older),
        "reverse-order revert must apply newer entry first and finish at the older entry's prior state"
    );
}

#[test]
fn test_standalone_directory_refresh_catalog_without_manifest_path_errors() {
    let db =
        ManifestDb::open_or_create(std::path::Path::new(":memory:")).expect("open in-memory db");
    let resolved = ResolvedLocation {
        name: "Keoladeo".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override".to_string(),
    };
    let err = apply_location_ext(
        &db,
        std::path::Path::new(""),
        "Trip_Memory",
        None,
        &resolved,
        EditOptions {
            no_prompt: true,
            refresh_catalog: true,
            propagate_burst: false,
        },
    )
    .expect_err("standalone directory refresh without a manifest path must fail explicitly");
    let chain = format!("{err:#}").to_lowercase();
    assert!(
        chain.contains("catalog") && chain.contains("manifest"),
        "unexpected error chain: {chain}"
    );
    assert_eq!(
        db.get_directory_location("Trip_Memory")
            .expect("read directory location after rejected refresh"),
        None,
        "failed standalone catalog refresh must not commit the directory location"
    );
    assert!(
        db.get_all_directory_locations()
            .expect("list directory locations after rejected refresh")
            .is_empty(),
        "failed standalone catalog refresh must leave directory locations empty"
    );
}

#[test]
fn test_revert_location_entries_standalone_ignores_parent_previous_location() {
    let temp = tempdir().expect("tempdir");
    let root = temp.path().to_path_buf();
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let existing = ResolvedLocation {
        name: "Existing".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.9,
        longitude: 77.5,
        source: "override".to_string(),
    };
    let stale_parent_previous = ResolvedLocation {
        name: "Stale Parent Previous".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 13.0,
        longitude: 77.6,
        source: "override".to_string(),
    };
    db.set_bundle_location("b-standalone", &existing).unwrap();
    let entry = LocationUndoEntry {
        directory_key: None,
        bundle_id: Some("b-standalone".to_string()),
        previous_location: None,
        parent_previous_location: Some(stale_parent_previous),
        child_manifest_path: None,
        child_directory_key: None,
        parent_manifest_path: Some(db_path),
    };
    revert_location_entries(&[entry]).expect("standalone undo");
    assert_eq!(
        db.get_bundle_location("b-standalone").unwrap(),
        None,
        "standalone undo must restore from previous_location only and delete when it is None"
    );
}

#[test]
fn test_revert_location_entries_rollup_directory_restores_child_and_parent() {
    let (_temp, _root, trip, parent_op_root, _child_op_root, parent_db_path, child_db_path) =
        setup_single_child_rollup(OrganizationMode::InPlace, "Trip_LocUndo", "IMG_3101.JPG");
    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let opts = EditOptions {
        no_prompt: true,
        refresh_catalog: false,
        propagate_burst: false,
    };
    let loc_a = ResolvedLocation {
        name: "First Place".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.16,
        longitude: 77.52,
        source: "override".to_string(),
    };
    let loc_b = ResolvedLocation {
        name: "Second Place".to_string(),
        region_code: "IN-RJ".to_string(),
        latitude: 27.2,
        longitude: 77.6,
        source: "override".to_string(),
    };

    let first = apply_location_ext(
        &parent_db,
        &parent_db_path,
        "Trip_LocUndo",
        None,
        &loc_a,
        opts,
    )
    .expect("first rollup directory override");
    let second = apply_location_ext(
        &parent_db,
        &parent_db_path,
        "Trip_LocUndo",
        None,
        &loc_b,
        opts,
    )
    .expect("second rollup directory override");

    let dirty =
        revert_location_entries(&[second.location_undo.clone().expect("second undo entry")])
            .expect("rollup directory undo second");
    assert!(dirty.iter().any(|p| p == &trip), "dirty roots: {dirty:?}");
    assert!(
        dirty.iter().any(|p| p == &parent_op_root),
        "dirty roots: {dirty:?}"
    );
    let child_db = ManifestDb::open(&child_db_path).expect("open child db");
    assert_eq!(
        child_db.get_directory_location(".").unwrap(),
        Some(loc_a.clone())
    );
    assert_eq!(
        parent_db.get_directory_location("Trip_LocUndo").unwrap(),
        Some(loc_a)
    );
    drop(child_db);

    revert_location_entries(&[first.location_undo.clone().expect("first undo entry")])
        .expect("rollup directory undo first");
    let child_db = ManifestDb::open(&child_db_path).expect("reopen child db");
    assert_eq!(child_db.get_directory_location(".").unwrap(), None);
    assert_eq!(
        parent_db.get_directory_location("Trip_LocUndo").unwrap(),
        None
    );
}

#[test]
fn test_revert_location_entries_attempts_all_and_aggregates_errors() {
    let temp = tempdir().expect("tempdir");
    let root = temp.path().to_path_buf();
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let loc = ResolvedLocation {
        name: "Existing".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.9,
        longitude: 77.5,
        source: "override".to_string(),
    };
    db.set_bundle_location("b-valid", &loc).unwrap();
    db.set_bundle_location("b-one", &loc).unwrap();

    let valid = LocationUndoEntry {
        directory_key: None,
        bundle_id: Some("b-valid".to_string()),
        previous_location: None,
        parent_previous_location: None,
        child_manifest_path: None,
        child_directory_key: None,
        parent_manifest_path: Some(db_path.clone()),
    };
    let missing_child = root.join("missing-child").join("manifest.sqlite");
    let fail_one = LocationUndoEntry {
        directory_key: None,
        bundle_id: Some("b-one".to_string()),
        previous_location: None,
        parent_previous_location: None,
        child_manifest_path: Some(missing_child.clone()),
        child_directory_key: None,
        parent_manifest_path: Some(db_path.clone()),
    };
    let missing_parent = root.join("missing-parent").join("manifest.sqlite");
    let fail_two = LocationUndoEntry {
        directory_key: None,
        bundle_id: Some("b-two".to_string()),
        previous_location: None,
        parent_previous_location: None,
        child_manifest_path: None,
        child_directory_key: None,
        parent_manifest_path: Some(missing_parent.clone()),
    };

    let report =
        revert_location_entries_report(&[valid.clone(), fail_one.clone(), fail_two.clone()]);
    assert_eq!(
        report.reverted_indices,
        vec![0],
        "valid entry must be reverted even when later entries fail"
    );
    assert_eq!(report.failures.len(), 2, "both missing manifests must fail");
    let failures = report
        .failures
        .iter()
        .map(|failure| failure.message.clone())
        .collect::<Vec<_>>()
        .join("; ");
    assert!(
        failures.contains(&missing_child.display().to_string()),
        "failure must name missing child: {failures}"
    );
    assert!(
        failures.contains(&missing_parent.display().to_string()),
        "failure must name missing parent: {failures}"
    );
    assert_eq!(
        db.get_bundle_location("b-valid").unwrap(),
        None,
        "earlier valid entries must still be reverted after later failures"
    );
    let err = revert_location_entries(&[valid, fail_one, fail_two])
        .expect_err("missing manifests must surface an error");
    let message = format!("{err:#}");
    assert!(
        message.contains(&missing_child.display().to_string()),
        "error must name missing child: {message}"
    );
}
