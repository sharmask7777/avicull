#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::todo
)]

use std::path::{Path, PathBuf};

use avicull::db::{ChildSyncRecord, ManifestDb};
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, OrganizationMode, ReviewState,
    RoutingTier, SpeciesPrediction, CATALOG_FILES_DIR,
};
use avicull_gui::app::AvicullApp;
use avicull_gui::catalog_grid::StatusFilter;
use avicull_gui::prefs::GuiPrefs;
use gpui::{size, TestAppContext, VisualTestContext};

fn make_jpeg_bytes(r: u8, g: u8, b: u8) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(16, 16, image::Rgb([r, g, b]));
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Jpeg)
        .expect("encode jpeg");
    buf.into_inner()
}

fn write_image(path: &Path, r: u8, g: u8, b: u8) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("mkdir parent");
    }
    std::fs::write(path, make_jpeg_bytes(r, g, b)).expect("write image");
}

#[allow(clippy::too_many_arguments)]
fn make_bundle_pair(
    root: &Path,
    rel: &str,
    bundle_id: &str,
    inode: u64,
    stem: &str,
    trip: &str,
    ts_ms: i64,
    location: Option<&str>,
    burst_id: Option<&str>,
    category: AssetCategory,
    slug: &str,
    tier: RoutingTier,
    confidence: f32,
    top_predictions: Vec<SpeciesPrediction>,
) -> (BundleDecision, AssetBundle) {
    let primary = root.join(rel);
    let bundle = AssetBundle {
        bundle_id: bundle_id.to_string(),
        source_inode: inode,
        trip_folder_name: trip.to_string(),
        original_stem: stem.to_string(),
        primary_image: primary,
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(ts_ms),
        gps_coords: None,
        resolved_location_name: location.map(str::to_string),
        relative_path: Some(PathBuf::from(rel)),
    };
    let decision = BundleDecision {
        bundle_id: bundle_id.to_string(),
        burst_id: burst_id.map(str::to_string),
        detection_confidence: if tier == RoutingTier::NoBirdDetected {
            0.05
        } else {
            confidence
        },
        bbox_xyxy_norm: None,
        top_predictions,
        frame_confidence: confidence,
        final_confidence: confidence,
        classification: if slug.is_empty() {
            Classification::top_level(category)
        } else {
            Classification::granular(category, slug)
        },
        routing_tier: tier,
        is_user_override: false,
        review_state: ReviewState::None,
    };
    (decision, bundle)
}

fn pred(taxon_id: &str, common: &str, slug: &str, sci: &str, score: f32) -> SpeciesPrediction {
    SpeciesPrediction {
        taxon_id: taxon_id.to_string(),
        common_name: common.to_string(),
        folder_slug: slug.to_string(),
        scientific_name: sci.to_string(),
        visual_prob: score,
        geo_prior: 0.9,
        combined_score: score,
    }
}

fn seed_curation_archive(root: &Path, mode: OrganizationMode) -> Vec<String> {
    let mode_str = match mode {
        OrganizationMode::InPlace => "in-place",
        OrganizationMode::InPlaceRename => "in-place-rename",
        OrganizationMode::HierarchicalHardlinkHierarchy => "hierarchy",
    };

    let p1 = root.join("TripA/IMG_0001.JPG");
    let p2 = root.join("TripA/IMG_0002.JPG");
    let p3 = root.join("TripA/IMG_0003.JPG");
    let p4 = root.join("TripB/IMG_0004.JPG");
    let p5 = root.join("TripB/IMG_0005.JPG");
    write_image(&p1, 200, 80, 40);
    write_image(&p2, 40, 140, 200);
    write_image(&p3, 50, 150, 210);
    write_image(&p4, 80, 180, 90);
    write_image(&p5, 160, 160, 160);

    let (d1, b1) = make_bundle_pair(
        root,
        "TripA/IMG_0001.JPG",
        "b-1",
        101,
        "IMG_0001",
        "TripA",
        1_730_000_050_000,
        Some("Leh, Ladakh"),
        None,
        AssetCategory::Bird,
        "Black_Redstart",
        RoutingTier::ConfirmedSpecies,
        0.92,
        vec![
            pred(
                "blured1",
                "Black Redstart",
                "Black_Redstart",
                "Phoenicurus ochruros",
                0.92,
            ),
            pred(
                "comros1",
                "Common Rosefinch",
                "Common_Rosefinch",
                "Carpodacus erythrinus",
                0.61,
            ),
        ],
    );
    let (d2, b2) = make_bundle_pair(
        root,
        "TripA/IMG_0002.JPG",
        "b-2",
        102,
        "IMG_0002",
        "TripA",
        1_730_000_040_000,
        Some("Leh, Ladakh"),
        Some("burst-1"),
        AssetCategory::Bird,
        "Common_Rosefinch",
        RoutingTier::NeedsReview,
        0.58,
        vec![
            pred(
                "paisto1",
                "Painted Stork",
                "Painted_Stork",
                "Mycteria leucocephala",
                0.58,
            ),
            pred("mallar3", "Mallard", "Mallard", "Anas platyrhynchos", 0.42),
        ],
    );
    let (d3, b3) = make_bundle_pair(
        root,
        "TripA/IMG_0003.JPG",
        "b-3",
        103,
        "IMG_0003",
        "TripA",
        1_730_000_030_000,
        Some("Leh, Ladakh"),
        Some("burst-1"),
        AssetCategory::Bird,
        "Common_Rosefinch",
        RoutingTier::NeedsReview,
        0.54,
        vec![pred(
            "paisto1",
            "Painted Stork",
            "Painted_Stork",
            "Mycteria leucocephala",
            0.54,
        )],
    );
    let (d4, b4) = make_bundle_pair(
        root,
        "TripB/IMG_0004.JPG",
        "b-4",
        104,
        "IMG_0004",
        "TripB",
        1_730_000_020_000,
        Some("Chilika, Odisha"),
        None,
        AssetCategory::Mammalia,
        "Asian_Elephant",
        RoutingTier::ConfirmedSpecies,
        0.88,
        vec![],
    );
    let (d5, b5) = make_bundle_pair(
        root,
        "TripB/IMG_0005.JPG",
        "b-5",
        105,
        "IMG_0005",
        "TripB",
        1_730_000_010_000,
        Some("Chilika, Odisha"),
        None,
        AssetCategory::NoSubjectDetected,
        RoutingTier::SENTINEL_NO_BIRD_DETECTED,
        RoutingTier::NoBirdDetected,
        0.10,
        vec![],
    );

    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("create manifest.sqlite");
    db.record_run(
        "run-1",
        root,
        root,
        false,
        &format!(r#"{{"mode":"{mode_str}"}}"#),
    )
    .expect("record run");
    db.record_bundles("run-1", &[d1, d2, d3, d4, d5], &[b1, b2, b3, b4, b5])
        .expect("record bundles");
    db.complete_run("run-1").expect("complete run");

    vec![
        "b-1".to_string(),
        "b-2".to_string(),
        "b-3".to_string(),
        "b-4".to_string(),
        "b-5".to_string(),
    ]
}

fn seed_parent_rollup(parent_root: &Path) -> (PathBuf, PathBuf) {
    let child_root = parent_root.join("ChildTrip");
    let child_img = child_root.join("IMG_1001.JPG");
    write_image(&child_img, 180, 90, 40);

    let child_db_path = child_root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let child_db = ManifestDb::open_or_create(&child_db_path).expect("create child manifest");
    child_db
        .record_run(
            "child-run-1",
            &child_root,
            &child_root,
            false,
            r#"{"mode":"in-place-rename"}"#,
        )
        .expect("record child run");
    let (cd, cb) = make_bundle_pair(
        &child_root,
        "IMG_1001.JPG",
        "child-b-1",
        201,
        "IMG_1001",
        "ChildTrip",
        1_730_100_000_000,
        Some("Bharatpur"),
        None,
        AssetCategory::Bird,
        "Black_Redstart",
        RoutingTier::NeedsReview,
        0.65,
        vec![pred(
            "paisto1",
            "Painted Stork",
            "Painted_Stork",
            "Mycteria leucocephala",
            0.70,
        )],
    );
    child_db
        .record_bundles("child-run-1", std::slice::from_ref(&cd), &[cb])
        .expect("record child bundle");
    child_db
        .complete_run("child-run-1")
        .expect("complete child run");

    let parent_db_path = parent_root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let parent_db = ManifestDb::open_or_create(&parent_db_path).expect("create parent manifest");
    parent_db
        .record_run(
            "parent-run-1",
            parent_root,
            parent_root,
            false,
            r#"{"mode":"in-place-rename"}"#,
        )
        .expect("record parent run");
    let (pd, pb) = make_bundle_pair(
        parent_root,
        "ChildTrip/IMG_1001.JPG",
        "child-b-1",
        201,
        "IMG_1001",
        "ChildTrip",
        1_730_100_000_000,
        Some("Bharatpur"),
        None,
        AssetCategory::Bird,
        "Black_Redstart",
        RoutingTier::NeedsReview,
        0.65,
        cd.top_predictions,
    );
    parent_db
        .record_bundles("parent-run-1", &[pd], &[pb])
        .expect("record parent bundle");
    parent_db
        .record_child_sync(&ChildSyncRecord {
            child_rel_path: "ChildTrip".to_string(),
            manifest_path: child_db_path.to_string_lossy().to_string(),
            child_last_run_id: "child-run-1".to_string(),
            imported_at: "2026-12-31T00:00:00Z".to_string(),
            bundle_count: 1,
            deep_mtime_secs: 100,
        })
        .expect("record child sync");
    parent_db
        .complete_run("parent-run-1")
        .expect("complete parent run");

    (child_root, child_db_path)
}

fn open_window_with_archive(
    cx: &mut TestAppContext,
    root: &Path,
) -> (gpui::WindowHandle<AvicullApp>, VisualTestContext) {
    let window = cx.add_window(|window, cx| {
        let app = AvicullApp::with_prefs(GuiPrefs::default(), false, cx);
        let focus = app.focus_handle.clone();
        window.focus(&focus, cx);
        app
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.update(|window, _cx| {
        window.resize(size(gpui::px(1440.0), gpui::px(900.0)));
        window.refresh();
    });
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_archive(root.to_path_buf(), cx);
        })
        .expect("open archive");
    vcx.run_until_parked();
    window
        .update(&mut vcx, |app, window, cx| {
            let focus = app.focus_handle.clone();
            window.focus(&focus, cx);
        })
        .expect("focus root");
    (window, vcx)
}

fn read_bundle_decision(
    manifest_path: &Path,
    bundle_id: &str,
) -> (BundleDecision, AssetBundle, PathBuf) {
    let db = ManifestDb::open(manifest_path).expect("open manifest");
    let (dec, bundle) = db
        .get_all_bundles(None)
        .expect("list bundles")
        .into_iter()
        .find(|(_, b)| b.bundle_id == bundle_id)
        .expect("bundle present");
    let ops = db.get_bundle_operations(bundle_id).unwrap_or_default();
    let mut resolved_primary = bundle.primary_image.clone();
    for op in ops {
        if op.operation_type == "in_place_rename"
            && op.status == "renamed"
            && op.source_path == resolved_primary
        {
            resolved_primary = op.dest_path;
        }
    }
    (dec, bundle, resolved_primary)
}

#[gpui::test]
fn test_search_status_category_filters_and_multiselect(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_curation_archive(tmp.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_archive(cx, tmp.path());

    window
        .update(&mut vcx, |app, _window, cx| {
            let snap = app.snapshot.clone().expect("snapshot loaded");
            assert_eq!(app.grid.filtered_indices.len(), 5);

            let counts = app.grid.status_counts(&snap);
            assert_eq!(counts.all, 5);
            assert_eq!(counts.confirmed, 2);
            assert_eq!(counts.needs_review, 2);
            assert_eq!(counts.no_subject, 1);
            assert_eq!(counts.human_validated, 0);
            assert_eq!(counts.human_corrected, 0);

            app.set_grid_status_filter(StatusFilter::NeedsReview, cx);
            assert_eq!(app.grid.filtered_indices.len(), 2);
            assert_eq!(
                app.grid
                    .filtered_indices
                    .iter()
                    .map(|&i| snap.rows[i].bundle_id.as_str())
                    .collect::<Vec<_>>(),
                vec!["b-2", "b-3"]
            );

            app.set_grid_status_filter(StatusFilter::NoSubject, cx);
            assert_eq!(app.grid.filtered_indices.len(), 1);
            assert_eq!(snap.rows[app.grid.filtered_indices[0]].bundle_id, "b-5");

            app.set_grid_status_filter(StatusFilter::All, cx);
            app.set_grid_category_filter(Some(AssetCategory::Mammalia), cx);
            assert_eq!(app.grid.filtered_indices.len(), 1);
            assert_eq!(snap.rows[app.grid.filtered_indices[0]].bundle_id, "b-4");

            app.set_grid_category_filter(None, cx);
            app.set_grid_search_query("Chilika".to_string(), cx);
            assert_eq!(app.grid.filtered_indices.len(), 2);

            app.set_grid_search_query(String::new(), cx);
            app.set_grid_subdirectory_filter(Some("TripA".to_string()), cx);
            assert_eq!(app.grid.filtered_indices.len(), 3);

            // Multi-select: single, shift range, cmd toggle, select all, clear.
            app.grid.select_single(0, &snap);
            assert_eq!(app.grid.selected_bundle_ids.len(), 1);
            app.grid.extend_select(2, &snap);
            assert_eq!(app.grid.selected_bundle_ids.len(), 3);
            app.grid.toggle_select(1, &snap);
            assert_eq!(app.grid.selected_bundle_ids.len(), 2);
            app.grid.clear_selection();
            assert!(app.grid.selected_bundle_ids.is_empty());

            app.set_grid_subdirectory_filter(None, cx);
        })
        .expect("verify filters");

    // Verify cmd-a selects all filtered items via real keystroke dispatch.
    vcx.simulate_keystrokes("cmd-a");
    window
        .read_with(&vcx, |app, _| {
            assert_eq!(app.grid.selected_bundle_ids.len(), 5);
        })
        .expect("verify cmd-a");
}

#[gpui::test]
fn test_rapid_curation_v_1_c_b_and_undo(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_curation_archive(tmp.path(), OrganizationMode::InPlaceRename);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let (window, mut vcx) = open_window_with_archive(cx, tmp.path());

    // Initial active row is b-1 (newest capture timestamp).
    window
        .read_with(&vcx, |app, _| {
            let snap = app.snapshot.as_ref().expect("snapshot");
            assert_eq!(
                app.grid.active_row(snap).map(|r| r.bundle_id.as_str()),
                Some("b-1")
            );
        })
        .expect("check initial row");

    // 1. Press `V`: validates b-1 and advances selection to b-2.
    vcx.simulate_keystrokes("v");
    vcx.run_until_parked();
    window
        .read_with(&vcx, |app, _| {
            let snap = app.snapshot.as_ref().expect("snapshot");
            assert_eq!(
                app.grid.active_row(snap).map(|r| r.bundle_id.as_str()),
                Some("b-2"),
                "V should advance to next photo"
            );
            assert!(!app.undo_stack.is_empty());
        })
        .expect("after V");
    let (d1, _b1, p1_resolved) = read_bundle_decision(&manifest_path, "b-1");
    assert_eq!(d1.review_state, ReviewState::HumanValidated);
    assert!(d1.is_user_override);
    assert!(
        p1_resolved.exists(),
        "renamed primary exists on disk: resolved={} original={} files={:?}",
        p1_resolved.display(),
        _b1.primary_image.display(),
        std::fs::read_dir(tmp.path().join("TripA")).map(|it| it
            .filter_map(|e| e.ok().map(|e| e.file_name()))
            .collect::<Vec<_>>())
    );

    // 2. Press `B` to enable burst propagation, then press `1` to apply top-1 candidate (Painted Stork)
    //    to b-2 AND its burst mate b-3!
    vcx.simulate_keystrokes("b");
    window
        .read_with(&vcx, |app, _| {
            assert!(
                app.inspector.propagate_burst,
                "B should toggle burst propagation on"
            );
        })
        .expect("burst toggled");
    vcx.simulate_keystrokes("1");
    vcx.run_until_parked();

    let (d2, _b2, p2_resolved) = read_bundle_decision(&manifest_path, "b-2");
    let (d3, _b3, p3_resolved) = read_bundle_decision(&manifest_path, "b-3");
    assert_eq!(d2.assigned_species_slug(), "Painted_Stork");
    assert_eq!(d2.review_state, ReviewState::HumanCorrected);
    assert!(p2_resolved.to_string_lossy().contains("Painted_Stork"));
    assert!(p2_resolved.exists());
    assert_eq!(
        d3.assigned_species_slug(),
        "Painted_Stork",
        "burst propagation should update b-3"
    );
    assert!(p3_resolved.exists());

    // 3. Undo burst correction with cmd-z -> reverts both b-2 and b-3 on SQLite and disk.
    vcx.simulate_keystrokes("cmd-z");
    vcx.run_until_parked();
    let (d2_undo, _, _) = read_bundle_decision(&manifest_path, "b-2");
    let (d3_undo, _, _) = read_bundle_decision(&manifest_path, "b-3");
    assert_eq!(d2_undo.assigned_species_slug(), "Common_Rosefinch");
    assert_eq!(d2_undo.review_state, ReviewState::None);
    assert_eq!(d3_undo.assigned_species_slug(), "Common_Rosefinch");
    assert_eq!(d3_undo.review_state, ReviewState::None);

    // 4. Press `C` to focus species autocomplete, type "Mallard", confirm with Enter.
    vcx.simulate_keystrokes("c");
    window
        .read_with(&vcx, |app, _| {
            assert!(app.inspector.species_input_focused);
        })
        .expect("species focused");
    vcx.simulate_input("Mallard");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();

    // Active row should now be updated to Mallard (check whichever row `1` left active, i.e. b-2 or b-3).
    let (d2_mallard, _b2_mallard, p2_mallard) = read_bundle_decision(&manifest_path, "b-2");
    let (d3_mallard, _, _) = read_bundle_decision(&manifest_path, "b-3");
    assert_eq!(d2_mallard.assigned_species_slug(), "Mallard");
    assert_eq!(d3_mallard.assigned_species_slug(), "Mallard");
    assert_eq!(d2_mallard.review_state, ReviewState::HumanCorrected);
    assert!(p2_mallard.exists());

    // 5. Undo the Mallard edit via cmd-z.
    vcx.simulate_keystrokes("cmd-z");
    vcx.run_until_parked();
    let (d2_after, _, _) = read_bundle_decision(&manifest_path, "b-2");
    assert_eq!(d2_after.assigned_species_slug(), "Common_Rosefinch");
}

#[gpui::test]
fn test_parent_rollup_edit_writes_through_to_child_and_marks_both_dirty(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (child_root, child_db_path) = seed_parent_rollup(tmp.path());
    let parent_db_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let (window, mut vcx) = open_window_with_archive(cx, tmp.path());

    window
        .read_with(&vcx, |app, _| {
            let snap = app.snapshot.as_ref().expect("snapshot");
            assert!(snap.owning_child_for("child-b-1").is_some());
        })
        .expect("rollup detected");

    // Apply top-1 candidate (Painted Stork) via keystroke `1`.
    vcx.simulate_keystrokes("1");
    vcx.run_until_parked();

    window
        .read_with(&vcx, |app, _| {
            assert!(
                app.html_sync.is_dirty(tmp.path()),
                "parent root must be marked dirty"
            );
            assert!(
                app.html_sync.is_dirty(&child_root),
                "child root must be marked dirty"
            );
        })
        .expect("both roots dirty");

    let (parent_dec, parent_bundle, _) = read_bundle_decision(&parent_db_path, "child-b-1");
    let (child_dec, _child_bundle, child_resolved) =
        read_bundle_decision(&child_db_path, "child-b-1");
    assert_eq!(parent_dec.assigned_species_slug(), "Painted_Stork");
    assert_eq!(child_dec.assigned_species_slug(), "Painted_Stork");
    assert_eq!(parent_dec.review_state, ReviewState::HumanCorrected);
    assert_eq!(child_dec.review_state, ReviewState::HumanCorrected);
    assert!(
        child_resolved.exists(),
        "child_resolved={} parent_primary={} files={:?}",
        child_resolved.display(),
        parent_bundle.primary_image.display(),
        std::fs::read_dir(&child_root).map(|it| it
            .filter_map(|e| e.ok().map(|e| e.file_name()))
            .collect::<Vec<_>>())
    );
    assert!(child_resolved.to_string_lossy().contains("Painted_Stork"));
    assert!(parent_bundle.primary_image.exists());
}

#[gpui::test]
fn test_open_html_flushes_dirty_catalog_synchronously(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_curation_archive(tmp.path(), OrganizationMode::InPlace);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let (window, mut vcx) = open_window_with_archive(cx, tmp.path());

    // Rapid edits: validate b-1, then apply candidate 1 (Painted Stork) to b-2.
    vcx.simulate_keystrokes("v");
    vcx.simulate_keystrokes("1");
    vcx.run_until_parked();

    window
        .update(&mut vcx, |app, _window, _cx| {
            assert!(app.html_sync.is_dirty(tmp.path()));
            let flushed = app.flush_html_now().expect("synchronous flush");
            assert_eq!(flushed, vec![tmp.path().to_path_buf()]);
            assert!(!app.html_sync.is_dirty(tmp.path()));
        })
        .expect("flush html now");

    let html_path = tmp.path().join("catalog.html");
    assert!(html_path.exists(), "catalog.html must exist after flush");
    let html = std::fs::read_to_string(&html_path).expect("read catalog.html");
    assert!(
        html.contains("Painted Stork"),
        "rendered catalog.html should reflect the Painted Stork correction"
    );
    let (d2, _, _) = read_bundle_decision(&manifest_path, "b-2");
    assert_eq!(d2.assigned_species_slug(), "Painted_Stork");
}

#[gpui::test]
fn test_loupe_opens_steps_and_closes_with_escape(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_curation_archive(tmp.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_archive(cx, tmp.path());

    vcx.simulate_keystrokes("space");
    window
        .read_with(&vcx, |app, _| {
            let loupe = app.loupe.as_ref().expect("loupe open");
            assert_eq!(loupe.bundle_id, "b-1");
        })
        .expect("loupe opened");

    // Step forward with right arrow.
    vcx.simulate_keystrokes("right");
    window
        .read_with(&vcx, |app, _| {
            let loupe = app.loupe.as_ref().expect("loupe still open");
            assert_eq!(loupe.bundle_id, "b-2");
        })
        .expect("loupe stepped right");

    // Pressing `i` while loupe is open must NOT toggle the inspector drawer.
    let inspector_before = window
        .read_with(&vcx, |app, _| app.prefs.right_inspector_open)
        .expect("read inspector pref");
    vcx.simulate_keystrokes("i");
    window
        .read_with(&vcx, |app, _| {
            assert_eq!(app.prefs.right_inspector_open, inspector_before);
        })
        .expect("inspector guarded while loupe open");

    // Step back with left arrow.
    vcx.simulate_keystrokes("left");
    window
        .read_with(&vcx, |app, _| {
            let loupe = app.loupe.as_ref().expect("loupe still open");
            assert_eq!(loupe.bundle_id, "b-1");
        })
        .expect("loupe stepped left");

    // Close with escape.
    vcx.simulate_keystrokes("escape");
    window
        .read_with(&vcx, |app, _| {
            assert!(app.loupe.is_none(), "escape should close loupe");
        })
        .expect("loupe closed");

    // Re-open loupe on b-1, press `v` (validate & advance) -> BOTH grid and loupe advance to b-2.
    vcx.simulate_keystrokes("space");
    vcx.simulate_keystrokes("v");
    vcx.run_until_parked();
    window
        .read_with(&vcx, |app, _| {
            let snap = app.snapshot.as_ref().expect("snapshot");
            assert_eq!(
                app.grid.active_row(snap).map(|r| r.bundle_id.as_str()),
                Some("b-2"),
                "grid should advance to b-2 on V inside loupe"
            );
            assert_eq!(
                app.loupe.as_ref().map(|l| l.bundle_id.as_str()),
                Some("b-2"),
                "loupe must stay in sync with grid after V"
            );
        })
        .expect("loupe synced after V");
    vcx.simulate_keystrokes("escape");

    // Pressing `v` in HelpGuide must NOT validate or mutate any bundle.
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    window
        .update(&mut vcx, |app, _window, cx| {
            app.set_active_view(avicull_gui::app::ActiveView::HelpGuide, cx);
        })
        .expect("switch to help guide");
    vcx.simulate_keystrokes("v");
    vcx.run_until_parked();
    let (d2_after, _, _) = read_bundle_decision(&manifest_path, "b-2");
    assert_eq!(
        d2_after.review_state,
        ReviewState::None,
        "V in HelpGuide must not validate b-2"
    );

    // Verify `i` is also guarded when an action sheet is open.
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(avicull::cli_descriptors::CommandId::Scan, cx);
        })
        .expect("open action sheet");
    vcx.simulate_keystrokes("i");
    window
        .read_with(&vcx, |app, _| {
            assert_eq!(app.prefs.right_inspector_open, inspector_before);
        })
        .expect("inspector guarded while action sheet open");
}

#[gpui::test]
fn test_multiselect_species_correction_updates_all_selected(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_curation_archive(tmp.path(), OrganizationMode::InPlace);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let (window, mut vcx) = open_window_with_archive(cx, tmp.path());

    window
        .update(&mut vcx, |app, _window, cx| {
            let snap = app.snapshot.clone().expect("snapshot loaded");
            // Select b-1 and b-2 (2 items).
            app.grid.select_single(0, &snap);
            app.grid.extend_select(1, &snap);
            assert_eq!(app.grid.selected_bundle_ids.len(), 2);

            // Simulate clicking an autocomplete suggestion via the shared helper.
            app.inspector.species_input_focused = true;
            app.inspector.species_query = "Mall".to_string();
            app.apply_species_correction_to_selection_or_active("Bird", "Mallard", false, cx);
            assert!(app.inspector.species_query.is_empty());
            assert!(app.inspector.taxonomy_suggestions.is_empty());
            assert!(!app.inspector.species_input_focused);
        })
        .expect("apply multiselect species correction");
    vcx.run_until_parked();

    let (d1, _, _) = read_bundle_decision(&manifest_path, "b-1");
    let (d2, _, _) = read_bundle_decision(&manifest_path, "b-2");
    let (d3, _, _) = read_bundle_decision(&manifest_path, "b-3");
    assert_eq!(d1.assigned_species_slug(), "Mallard");
    assert_eq!(d1.review_state, ReviewState::HumanCorrected);
    assert_eq!(d2.assigned_species_slug(), "Mallard");
    assert_eq!(d2.review_state, ReviewState::HumanCorrected);
    assert_eq!(
        d3.assigned_species_slug(),
        "Common_Rosefinch",
        "unselected b-3 must remain unchanged"
    );
    // Multi-select correction pushes ONE undo entry containing both bundles.
    window
        .update(&mut vcx, |app, _window, _cx| {
            assert_eq!(app.undo_stack.len(), 1);
            assert_eq!(app.undo_stack[0].len(), 2);
        })
        .expect("check single undo entry for CorrectBatch");
}

#[gpui::test]
fn test_validate_batch_single_undo_and_cmd_keys_blocked_behind_sheet(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_curation_archive(tmp.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_archive(cx, tmp.path());

    window
        .update(&mut vcx, |app, _window, cx| {
            let snap = app.snapshot.clone().expect("snapshot loaded");
            app.grid.select_single(0, &snap);
            app.grid.extend_select(1, &snap);
            app.validate_selected_bundles(cx);
        })
        .expect("validate batch");
    vcx.run_until_parked();

    window
        .update(&mut vcx, |app, _window, cx| {
            assert_eq!(app.undo_stack.len(), 1);
            assert_eq!(app.undo_stack[0].len(), 2);

            // Open an action sheet and verify Cmd+Z and Cmd+A are ignored behind the modal.
            app.grid.clear_selection();
            app.open_action_sheet(avicull::cli_descriptors::CommandId::Scan, cx);
            assert!(app.active_action_sheet.is_some());
        })
        .expect("open action sheet");

    vcx.simulate_keystrokes("cmd-z");
    vcx.simulate_keystrokes("cmd-a");
    vcx.run_until_parked();

    window
        .update(&mut vcx, |app, _window, _cx| {
            assert_eq!(
                app.undo_stack.len(),
                1,
                "cmd-z must be blocked behind sheet"
            );
            assert!(
                app.grid.selected_bundle_ids.is_empty(),
                "cmd-a must be blocked behind sheet"
            );
        })
        .expect("verify modal key guards");
}

#[gpui::test]
fn test_stale_archive_load_gen_drops_async_completion(cx: &mut TestAppContext) {
    let tmp_a = tempfile::tempdir().expect("tempdir a");
    let tmp_b = tempfile::tempdir().expect("tempdir b");
    seed_curation_archive(tmp_a.path(), OrganizationMode::InPlace);
    seed_curation_archive(tmp_b.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_archive(cx, tmp_a.path());

    window
        .update(&mut vcx, |app, _window, cx| {
            app.grid.select_single(0, app.snapshot.as_ref().unwrap());
            app.validate_active_bundle(false, cx);
            // Switch archive before the async DB completion updates UI state.
            app.open_archive(tmp_b.path().to_path_buf(), cx);
        })
        .expect("trigger stale validate + archive switch");
    vcx.run_until_parked();

    window
        .update(&mut vcx, |app, _window, _cx| {
            assert_eq!(
                app.active_archive.as_deref(),
                Some(tmp_b.path()),
                "active archive should be B"
            );
            assert!(
                app.undo_stack.is_empty(),
                "stale validation from archive A must not push onto archive B undo stack"
            );
        })
        .expect("verify stale completion dropped");
}

#[gpui::test]
fn test_enqueue_then_immediate_flush_html_now_regenerates_catalog(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_curation_archive(tmp.path(), OrganizationMode::InPlace);
    let catalog_path = tmp.path().join("catalog.html");
    assert!(
        !catalog_path.exists(),
        "catalog.html should not exist before flush"
    );

    let (window, mut vcx) = open_window_with_archive(cx, tmp.path());
    window
        .update(&mut vcx, |app, _window, cx| {
            app.grid.select_single(0, app.snapshot.as_ref().unwrap());
            app.validate_active_bundle(false, cx);
            let flushed = app.flush_html_now().expect("flush html immediately");
            assert!(
                flushed.contains(&tmp.path().to_path_buf()),
                "immediate flush after enqueue must include active archive root: {flushed:?}"
            );
        })
        .expect("enqueue and flush immediately");
    assert!(
        catalog_path.exists(),
        "catalog.html must be regenerated when flushing immediately after enqueue"
    );
}

#[gpui::test]
fn test_rapid_curation_v_shortcut_works_in_needs_review(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_curation_archive(tmp.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_archive(cx, tmp.path());

    window
        .update(&mut vcx, |app, _window, cx| {
            app.set_active_view(avicull_gui::app::ActiveView::NeedsReview, cx);
            assert_eq!(app.active_view, avicull_gui::app::ActiveView::NeedsReview);
            assert!(
                app.grid
                    .active_row(app.snapshot.as_ref().unwrap())
                    .is_some(),
                "NeedsReview view should have an active row"
            );
        })
        .expect("switch to NeedsReview");

    vcx.simulate_keystrokes("v");
    vcx.run_until_parked();

    window
        .read_with(&vcx, |app, _cx| {
            assert_eq!(
                app.undo_stack.len(),
                1,
                "pressing 'v' in NeedsReview must trigger validation"
            );
        })
        .expect("verify validation triggered in NeedsReview");
}

#[gpui::test]
fn test_save_and_next_with_empty_species_validates_and_advances(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_curation_archive(tmp.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_archive(cx, tmp.path());

    let initial_bundle_id = window
        .read_with(&vcx, |app, _cx| {
            let snap = app.snapshot.as_ref().expect("snapshot loaded");
            assert!(app.inspector.species_query.is_empty());
            app.grid
                .active_row(snap)
                .expect("active row")
                .bundle_id
                .clone()
        })
        .expect("read initial bundle");

    // Non-advancing commit with empty input must remain a no-op.
    window
        .update(&mut vcx, |app, _window, cx| {
            app.commit_inspector_species(false, cx);
        })
        .expect("non-advancing empty commit");
    vcx.run_until_parked();
    window
        .read_with(&vcx, |app, _cx| {
            assert_eq!(
                app.undo_stack.len(),
                0,
                "commit_inspector_species(false) with empty input must not mutate state"
            );
        })
        .expect("verify non-advancing no-op");

    // Advancing commit ("Save & Next") with empty input must validate, confirm via toast, and advance.
    window
        .update(&mut vcx, |app, _window, cx| {
            app.commit_inspector_species(true, cx);
        })
        .expect("Save & Next with empty input");
    vcx.run_until_parked();

    window
        .read_with(&vcx, |app, _cx| {
            let snap = app.snapshot.as_ref().expect("snapshot loaded");
            assert_eq!(
                app.undo_stack.len(),
                1,
                "Save & Next with empty input must record a validation edit"
            );
            let next_bundle_id = app
                .grid
                .active_row(snap)
                .expect("next active row")
                .bundle_id
                .clone();
            assert_ne!(
                next_bundle_id, initial_bundle_id,
                "Save & Next must advance selection to the next bundle"
            );
            assert!(
                !app.toasts.is_empty(),
                "Save & Next must emit a confirmation toast"
            );
        })
        .expect("verify validation and advance");

    let db = ManifestDb::open(&tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite"))
        .expect("open manifest");
    let (decision, _) = db
        .get_bundle_by_id(&initial_bundle_id)
        .expect("query bundle")
        .expect("bundle exists");
    assert_eq!(
        decision.review_state,
        ReviewState::HumanValidated,
        "Save & Next must persist HumanValidated to SQLite"
    );
    assert!(decision.is_user_override);
}
