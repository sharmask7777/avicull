#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::todo
)]

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use avicull::db::ManifestDb;
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, OrganizationMode, ReviewState,
    RoutingTier, SpeciesPrediction, CATALOG_FILES_DIR,
};
use avicull_gui::app::{
    ActiveJob, ActiveView, AvicullApp, PendingDirtyRoots, ToastLevel, HTML_SYNC_DEBOUNCE,
    MAX_PENDING_DIRTY_ROOTS,
};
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
    ts_ms: i64,
    category: AssetCategory,
    slug: &str,
    tier: RoutingTier,
    confidence: f32,
    common_name: &str,
) -> (BundleDecision, AssetBundle) {
    let primary = root.join(rel);
    let bundle = AssetBundle {
        bundle_id: bundle_id.to_string(),
        source_inode: inode,
        trip_folder_name: "TripA".to_string(),
        original_stem: stem.to_string(),
        primary_image: primary,
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(ts_ms),
        gps_coords: None,
        resolved_location_name: Some("Leh, Ladakh".to_string()),
        relative_path: Some(PathBuf::from(rel)),
    };
    let decision = BundleDecision {
        bundle_id: bundle_id.to_string(),
        burst_id: None,
        detection_confidence: confidence,
        bbox_xyxy_norm: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: format!("taxon-{slug}"),
            common_name: common_name.to_string(),
            folder_slug: slug.to_string(),
            scientific_name: "Testus species".to_string(),
            visual_prob: confidence,
            geo_prior: 0.9,
            combined_score: confidence,
        }],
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

struct SeedSpec<'a> {
    rel: &'a str,
    bundle_id: &'a str,
    stem: &'a str,
    category: AssetCategory,
    slug: &'a str,
    tier: RoutingTier,
    confidence: f32,
    common: &'a str,
}

/// Seeds five bundles with distinct capture dates and three `NeedsReview` rows (`b-2`, `b-3`, `b-4`).
fn seed_archive(root: &Path, mode: OrganizationMode) {
    let mode_str = match mode {
        OrganizationMode::InPlace => "in-place",
        OrganizationMode::InPlaceRename => "in-place-rename",
        OrganizationMode::HierarchicalHardlinkHierarchy => "hierarchy",
    };
    let base_ts = 1_735_689_600_000_i64;
    let day = 86_400_000_i64;
    let specs = [
        SeedSpec {
            rel: "TripA/IMG_0001.JPG",
            bundle_id: "b-1",
            stem: "IMG_0001",
            category: AssetCategory::Bird,
            slug: "Black_Redstart",
            tier: RoutingTier::ConfirmedSpecies,
            confidence: 0.93,
            common: "Black Redstart",
        },
        SeedSpec {
            rel: "TripA/IMG_0002.JPG",
            bundle_id: "b-2",
            stem: "IMG_0002",
            category: AssetCategory::Bird,
            slug: "Common_Rosefinch",
            tier: RoutingTier::NeedsReview,
            confidence: 0.64,
            common: "Common Rosefinch",
        },
        SeedSpec {
            rel: "TripA/IMG_0003.JPG",
            bundle_id: "b-3",
            stem: "IMG_0003",
            category: AssetCategory::Bird,
            slug: "Painted_Stork",
            tier: RoutingTier::NeedsReview,
            confidence: 0.61,
            common: "Painted Stork",
        },
        SeedSpec {
            rel: "TripA/IMG_0004.JPG",
            bundle_id: "b-4",
            stem: "IMG_0004",
            category: AssetCategory::Bird,
            slug: "Mallard",
            tier: RoutingTier::NeedsReview,
            confidence: 0.58,
            common: "Mallard",
        },
        SeedSpec {
            rel: "TripA/IMG_0005.JPG",
            bundle_id: "b-5",
            stem: "IMG_0005",
            category: AssetCategory::Mammalia,
            slug: "Asian_Elephant",
            tier: RoutingTier::ConfirmedSpecies,
            confidence: 0.88,
            common: "Asian Elephant",
        },
    ];

    let mut decisions = Vec::new();
    let mut bundles = Vec::new();
    for (idx, spec) in specs.iter().enumerate() {
        write_image(&root.join(spec.rel), (40 + idx * 30) as u8, 100, 160);
        let (decision, bundle) = make_bundle_pair(
            root,
            spec.rel,
            spec.bundle_id,
            101 + idx as u64,
            spec.stem,
            base_ts + ((4 - idx) as i64) * day,
            spec.category.clone(),
            spec.slug,
            spec.tier,
            spec.confidence,
            spec.common,
        );
        decisions.push(decision);
        bundles.push(bundle);
    }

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
    db.record_bundles("run-1", &decisions, &bundles)
        .expect("record bundles");
    db.complete_run("run-1").expect("complete run");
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

fn wait_until<F>(
    vcx: &mut VisualTestContext,
    window: gpui::WindowHandle<AvicullApp>,
    mut predicate: F,
) where
    F: FnMut(&AvicullApp) -> bool,
{
    for _ in 0..150 {
        vcx.run_until_parked();
        let done = window
            .read_with(vcx, |app, _cx| predicate(app))
            .expect("read app");
        if done {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    vcx.run_until_parked();
    let done = window
        .read_with(vcx, |app, _cx| predicate(app))
        .expect("read app");
    assert!(done, "timed out waiting for async condition");
}

fn open_window_with_loaded_archive(
    cx: &mut TestAppContext,
    root: &Path,
) -> (gpui::WindowHandle<AvicullApp>, VisualTestContext) {
    let (window, mut vcx) = open_window_with_archive(cx, root);
    wait_until(&mut vcx, window, |app| app.snapshot.is_some());
    (window, vcx)
}

fn read_decision(manifest_path: &Path, bundle_id: &str) -> BundleDecision {
    let db = ManifestDb::open(manifest_path).expect("open manifest");
    db.get_bundle_by_id(bundle_id)
        .expect("read bundle")
        .map(|(decision, _)| decision)
        .expect("bundle present")
}

fn read_resolved_primary(manifest_path: &Path, bundle_id: &str) -> PathBuf {
    let db = ManifestDb::open(manifest_path).expect("open manifest");
    let (_, bundle) = db
        .get_bundle_by_id(bundle_id)
        .expect("read bundle")
        .expect("bundle present");
    let mut resolved = bundle.primary_image.clone();
    for op in db.get_bundle_operations(bundle_id).unwrap_or_default() {
        if op.operation_type == "in_place_rename"
            && op.status == "renamed"
            && op.source_path == resolved
        {
            resolved = op.dest_path;
        }
    }
    resolved
}

fn corrupt_manifest(manifest_path: &Path) {
    std::fs::write(manifest_path, b"not a valid sqlite database").expect("corrupt manifest");
    for suffix in ["-wal", "-shm"] {
        let mut os = manifest_path.as_os_str().to_os_string();
        os.push(suffix);
        let sidecar = PathBuf::from(os);
        if sidecar.exists() {
            std::fs::write(&sidecar, b"").expect("clear sqlite sidecar");
        }
    }
}

#[gpui::test]
fn test_inplace_rename_edit_updates_snapshot_row_paths_to_existing_renamed_file(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlaceRename);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let old_path = tmp.path().join("TripA/IMG_0001.JPG");
    let (window, mut vcx) = open_window_with_loaded_archive(cx, tmp.path());

    vcx.simulate_keystrokes("v");
    wait_until(&mut vcx, window, |app| !app.undo_stack.is_empty());

    let renamed_path = read_resolved_primary(&manifest_path, "b-1");
    assert!(renamed_path.exists(), "renamed file must exist on disk");
    assert_ne!(renamed_path, old_path);
    assert!(
        renamed_path.to_string_lossy().contains("Black_Redstart"),
        "expected renamed file containing Black_Redstart, got {}",
        renamed_path.display()
    );

    window
        .read_with(&vcx, |app, _| {
            let snap = app.snapshot.as_ref().expect("snapshot");
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "b-1")
                .expect("row b-1");
            assert_eq!(
                row.current_path, renamed_path,
                "snapshot current_path must point to the renamed file"
            );
            assert_eq!(
                row.active_primary_path(),
                renamed_path.as_path(),
                "Inspector/reveal/Loupe active path must use the renamed file"
            );
            assert!(
                row.active_primary_path().exists(),
                "active path must exist on disk"
            );
            let filename = row
                .active_primary_path()
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            assert!(
                filename.contains("Black_Redstart"),
                "Inspector filename must reflect renamed file, got {filename}"
            );
        })
        .expect("verify updated row paths");
}

#[gpui::test]
fn test_hierarchy_edit_preserves_hardlink_destination_as_current_path(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::HierarchicalHardlinkHierarchy);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let source_path = tmp.path().join("TripA/IMG_0001.JPG");
    let (window, mut vcx) = open_window_with_loaded_archive(cx, tmp.path());

    vcx.simulate_keystrokes("v");
    wait_until(&mut vcx, window, |app| !app.undo_stack.is_empty());

    let db = ManifestDb::open(&manifest_path).expect("open manifest");
    let ops = db.get_bundle_operations("b-1").expect("operations");
    let hardlink_dest = ops
        .iter()
        .find(|op| op.operation_type == "hardlink" && op.status == "linked")
        .map(|op| op.dest_path.clone())
        .expect("validate must record a hardlink operation");
    assert!(hardlink_dest.exists(), "hardlink destination must exist");
    assert_ne!(
        hardlink_dest, source_path,
        "hierarchy mode must keep source and hardlink destination distinct"
    );
    assert_eq!(
        std::fs::metadata(&hardlink_dest).expect("stat dest").ino(),
        std::fs::metadata(&source_path).expect("stat source").ino(),
        "hardlink destination must share the source inode"
    );

    window
        .read_with(&vcx, |app, _| {
            let snap = app.snapshot.as_ref().expect("snapshot");
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "b-1")
                .expect("row b-1");
            assert_eq!(
                row.current_path, hardlink_dest,
                "current_path must remain the hardlink destination, not the source"
            );
            assert_ne!(row.current_path, source_path);
            assert_eq!(row.active_primary_path(), hardlink_dest.as_path());
            assert!(row.active_primary_path().exists());
        })
        .expect("verify hierarchy paths");
}

#[gpui::test]
fn test_search_focus_cleared_on_card_click_view_switch_and_palette_routes_shortcuts(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let (window, mut vcx) = open_window_with_loaded_archive(cx, tmp.path());

    window
        .update(&mut vcx, |app, _w, cx| {
            app.grid.search_focused = true;
            app.handle_grid_card_click(1, false, false, cx);
            assert!(
                !app.grid.search_focused,
                "clicking a grid card must clear hidden search focus"
            );
            let snap = app.snapshot.as_ref().expect("snapshot");
            assert_eq!(
                app.grid.active_row(snap).map(|r| r.bundle_id.as_str()),
                Some("b-2")
            );
        })
        .expect("click grid card");

    vcx.simulate_keystrokes("v");
    wait_until(&mut vcx, window, |app| !app.undo_stack.is_empty());
    window
        .read_with(&vcx, |app, _| {
            assert!(
                app.grid.search_query.is_empty(),
                "V must route to validation after card click, not hidden search"
            );
            assert_eq!(
                read_decision(&manifest_path, "b-2").review_state,
                ReviewState::HumanValidated
            );
        })
        .expect("verify shortcut routing after card click");

    window
        .update(&mut vcx, |app, _w, cx| {
            app.grid.search_focused = true;
            app.set_active_view(ActiveView::SpeciesTally, cx);
            assert!(
                !app.grid.search_focused,
                "switching away from CatalogGrid must clear search focus"
            );
            app.set_active_view(ActiveView::CatalogGrid, cx);
            app.grid.search_focused = true;
            app.open_palette(cx);
            assert!(
                !app.grid.search_focused,
                "opening the command palette must clear grid search focus"
            );
            app.close_palette(cx);
        })
        .expect("verify view switch and palette clear search focus");
}

#[gpui::test]
fn test_filtered_view_validate_and_advance_does_not_skip_next_row(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_loaded_archive(cx, tmp.path());

    window
        .update(&mut vcx, |app, _w, cx| {
            app.set_grid_status_filter(StatusFilter::NeedsReview, cx);
            let snap = app.snapshot.clone().expect("snapshot");
            let ids: Vec<&str> = app
                .grid
                .filtered_indices
                .iter()
                .map(|&idx| snap.rows[idx].bundle_id.as_str())
                .collect();
            assert_eq!(ids, vec!["b-2", "b-3", "b-4"]);
            assert_eq!(
                app.grid.active_row(&snap).map(|r| r.bundle_id.as_str()),
                Some("b-2")
            );
            app.apply_species_correction("Bird", "Mallard", true, cx);
        })
        .expect("correct first filtered row");

    wait_until(&mut vcx, window, |app| !app.undo_stack.is_empty());
    window
        .read_with(&vcx, |app, _| {
            let snap = app.snapshot.as_ref().expect("snapshot");
            let ids: Vec<&str> = app
                .grid
                .filtered_indices
                .iter()
                .map(|&idx| snap.rows[idx].bundle_id.as_str())
                .collect();
            assert_eq!(ids, vec!["b-3", "b-4"]);
            assert_eq!(
                app.grid.active_row(snap).map(|r| r.bundle_id.as_str()),
                Some("b-3"),
                "save-and-next in filtered view must land on the next row, not skip it"
            );
        })
        .expect("verify cursor after filtered correction+advance");
}

#[gpui::test]
fn test_edit_completion_refreshes_row_locality_flags(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_loaded_archive(cx, tmp.path());

    window
        .update(&mut vcx, |app, _w, cx| {
            let arc = app.snapshot.as_mut().expect("snapshot");
            let snap = Arc::make_mut(arc);
            let row = snap
                .rows
                .iter_mut()
                .find(|r| r.bundle_id == "b-1")
                .expect("b-1 row");
            // Simulate stale dataless flags left over from a prior path/state.
            row.is_local = false;
            row.is_evicted = true;
            let idx = snap
                .rows
                .iter()
                .position(|r| r.bundle_id == "b-1")
                .expect("b-1 index");
            let snap_handle = app.snapshot.clone().expect("snapshot handle");
            app.grid.select_single(idx, &snap_handle);
            app.apply_species_correction("Bird", "Mallard", false, cx);
        })
        .expect("apply correction over stale locality flags");

    wait_until(&mut vcx, window, |app| !app.undo_stack.is_empty());
    window
        .read_with(&vcx, |app, _| {
            let snap = app.snapshot.as_ref().expect("snapshot");
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "b-1")
                .expect("b-1 row");
            assert!(
                row.is_local,
                "edit completion must refresh is_local from the updated path"
            );
            assert!(
                !row.is_evicted,
                "edit completion must refresh is_evicted from the updated path"
            );
        })
        .expect("verify refreshed locality flags");
}

#[gpui::test]
fn test_recompute_preserves_next_nearest_row_when_active_is_filtered_out(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_loaded_archive(cx, tmp.path());

    window
        .update(&mut vcx, |app, _w, cx| {
            app.set_grid_status_filter(StatusFilter::NeedsReview, cx);
            let snap = app.snapshot.clone().expect("snapshot");
            assert_eq!(
                app.grid.active_row(&snap).map(|r| r.bundle_id.as_str()),
                Some("b-2")
            );
            app.grid.select_single(1, &snap);
            assert_eq!(
                app.grid.active_row(&snap).map(|r| r.bundle_id.as_str()),
                Some("b-3")
            );
            // Correcting without advancing removes b-3 from the NeedsReview filter; the
            // cursor should preserve its index position (now b-4), not jump back to row 0.
            app.apply_species_correction("Bird", "Mallard", false, cx);
            assert_eq!(
                app.grid.active_row(&snap).map(|r| r.bundle_id.as_str()),
                Some("b-4"),
                "recompute must preserve the next nearest active row at the same index"
            );
        })
        .expect("correct middle filtered row");
    wait_until(&mut vcx, window, |app| !app.undo_stack.is_empty());
}

#[gpui::test]
fn test_inspector_requests_missing_grid_preview_when_grid_is_hidden(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_loaded_archive(cx, tmp.path());

    window
        .update(&mut vcx, |app, _w, cx| {
            // Non-grid, non-Help view keeps the inspector visible while the grid is not rendered.
            app.set_active_view(ActiveView::SpeciesTally, cx);
            app.grid_cache.reset();
            app.grid.viewport_generation = app.grid.viewport_generation.wrapping_add(1);
            app.grid_cache
                .set_viewport_generation(app.grid.viewport_generation);
        })
        .expect("hide grid");
    vcx.update(|window, _cx| window.refresh());
    vcx.run_until_parked();

    wait_until(&mut vcx, window, |app| {
        app.grid_cache.get("grid:b-1").is_some()
    });
    window
        .read_with(&vcx, |app, _| {
            assert!(
                app.grid_cache.get("grid:b-1").is_some(),
                "render_inspector must request the missing grid thumbnail"
            );
        })
        .expect("verify inspector requested preview");
}

#[gpui::test]
fn test_pending_dirty_roots_do_not_replay_on_drain_or_archive_switch(cx: &mut TestAppContext) {
    let tmp_a = tempfile::tempdir().expect("tempdir a");
    let tmp_b = tempfile::tempdir().expect("tempdir b");
    seed_archive(tmp_a.path(), OrganizationMode::InPlace);
    seed_archive(tmp_b.path(), OrganizationMode::InPlace);
    let root_a = tmp_a.path().to_path_buf();
    let root_b = tmp_b.path().to_path_buf();
    let (window, mut vcx) = open_window_with_loaded_archive(cx, &root_a);

    window
        .update(&mut vcx, |app, _w, cx| {
            app.grid
                .select_single(0, app.snapshot.as_ref().expect("snapshot"));
            app.validate_active_bundle(false, cx);
        })
        .expect("validate in A");
    wait_until(&mut vcx, window, |app| {
        !app.undo_stack.is_empty() && app.html_sync.is_dirty(&root_a)
    });

    window
        .update(&mut vcx, |app, _w, _cx| {
            assert_eq!(
                app.pending_dirty_root_count(),
                0,
                "completion handler must acknowledge worker dirty roots"
            );
            let due = app.html_sync.take_due(Duration::ZERO);
            assert!(due.contains(&root_a), "root A should be due: {due:?}");
            assert!(!app.html_sync.is_dirty(&root_a));

            // A barrier after the debounced render consumed A must not re-mark it dirty.
            app.drain_db_writer();
            assert!(
                !app.html_sync.is_dirty(&root_a),
                "drain_db_writer must not replay previously rendered dirty roots"
            );
            assert_eq!(app.pending_dirty_root_count(), 0);
            assert_eq!(app.html_sync.dirty_count(), 0);
        })
        .expect("drain after debounce");

    window
        .update(&mut vcx, |app, _w, cx| {
            app.open_archive(root_b.clone(), cx);
        })
        .expect("open archive B");
    wait_until(&mut vcx, window, |app| {
        app.active_archive.as_deref() == Some(root_b.as_path())
    });
    window
        .update(&mut vcx, |app, _w, cx| {
            assert!(!app.html_sync.is_dirty(&root_a));
            assert!(!app.html_sync.is_dirty(&root_b));
            app.drain_db_writer();
            assert!(!app.html_sync.is_dirty(&root_a));

            app.open_archive(root_a.clone(), cx);
            assert!(!app.html_sync.is_dirty(&root_a));
        })
        .expect("switch archives");
    wait_until(&mut vcx, window, |app| {
        app.active_archive.as_deref() == Some(root_a.as_path())
    });
    window
        .update(&mut vcx, |app, _w, _cx| {
            app.drain_db_writer();
            assert!(
                !app.html_sync.is_dirty(&root_a),
                "switching back to A must not trigger repeated renders"
            );
        })
        .expect("verify clean after switching back");
}

#[gpui::test]
fn test_partial_undo_failure_surfaces_partial_state_and_drops_batch(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlaceRename);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let root = tmp.path().to_path_buf();
    let (window, mut vcx) = open_window_with_loaded_archive(cx, &root);

    window
        .update(&mut vcx, |app, _w, cx| {
            let snap = app.snapshot.clone().expect("snapshot");
            app.grid.select_single(0, &snap);
            app.grid.toggle_select(1, &snap);
            assert_eq!(app.grid.selected_bundle_ids.len(), 2);
            app.apply_species_correction_to_selected("Bird", "Mallard", cx);
        })
        .expect("apply batch correction");
    wait_until(&mut vcx, window, |app| {
        app.undo_stack.len() == 1 && app.undo_stack[0].edits.len() == 2
    });

    let entries = window
        .read_with(&vcx, |app, _| app.undo_stack[0].edits.clone())
        .expect("read undo entries");
    let failing_entry = entries[0].clone();
    let reverted_entry = entries[1].clone();

    // Reverse-order rollback attempts entries[1] first, then entries[0]. Mutate entries[0]'s
    // expected inode so its verification fails after entries[1] already reverted.
    window
        .update(&mut vcx, |app, _w, cx| {
            app.undo_stack[0].edits[0].new_primary_inode =
                failing_entry.new_primary_inode.wrapping_add(1);
            app.toasts.clear();
            app.undo_last_edit(cx);
        })
        .expect("undo batch with failing entry");
    wait_until(&mut vcx, window, |app| {
        app.toasts
            .iter()
            .any(|t| t.level == ToastLevel::Error && t.message.contains("Undo failed"))
    });

    window
        .read_with(&vcx, |app, _| {
            assert!(
                app.undo_stack.is_empty(),
                "partially reverted batch must be dropped, not retried blindly"
            );
            let toast = app
                .toasts
                .iter()
                .find(|t| t.level == ToastLevel::Error && t.message.contains("Undo failed"))
                .expect("undo failure toast");
            let detail = toast.detail.clone().unwrap_or_default().to_lowercase();
            assert!(
                detail.contains("partial"),
                "undo failure detail must name partial rollback: {detail}"
            );
            assert!(
                detail.contains(&failing_entry.bundle_id),
                "undo failure detail must name failed bundle: {detail}"
            );
            let snap = app.snapshot.as_ref().expect("snapshot");
            let reverted_row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == reverted_entry.bundle_id)
                .expect("reverted row");
            let expected_slug = if reverted_entry.bundle_id == "b-1" {
                "Black_Redstart"
            } else {
                "Common_Rosefinch"
            };
            assert_eq!(
                reverted_row.assigned_species_slug, expected_slug,
                "reverted entry must be restored in the snapshot"
            );
            let failed_row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == failing_entry.bundle_id)
                .expect("failed row");
            assert_eq!(
                failed_row.assigned_species_slug, "Mallard",
                "failed entry must remain in its edited state in the snapshot"
            );
            assert!(
                app.html_sync.is_dirty(&root),
                "successful partial rollback must mark affected root dirty"
            );
        })
        .expect("verify partial undo state");

    let reverted_slug_expected = if reverted_entry.bundle_id == "b-1" {
        "Black_Redstart"
    } else {
        "Common_Rosefinch"
    };
    assert_eq!(
        read_decision(&manifest_path, &reverted_entry.bundle_id).assigned_species_slug(),
        reverted_slug_expected
    );
    assert_eq!(
        read_decision(&manifest_path, &failing_entry.bundle_id).assigned_species_slug(),
        "Mallard"
    );

    // A second undo must be a no-op and must not retry the already-reverted entry.
    window
        .update(&mut vcx, |app, _w, cx| app.undo_last_edit(cx))
        .expect("second undo no-op");
    vcx.run_until_parked();
    assert_eq!(
        read_decision(&manifest_path, &reverted_entry.bundle_id).assigned_species_slug(),
        reverted_slug_expected
    );
}

#[gpui::test]
fn test_failed_validation_and_correction_writes_leave_html_sync_clean(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let root = tmp.path().to_path_buf();
    let (window, mut vcx) = open_window_with_loaded_archive(cx, &root);

    corrupt_manifest(&manifest_path);

    window
        .update(&mut vcx, |app, _w, cx| {
            app.toasts.clear();
            app.validate_active_bundle(false, cx);
        })
        .expect("failing validation");
    wait_until(&mut vcx, window, |app| {
        app.toasts
            .iter()
            .any(|t| t.level == ToastLevel::Error && t.message.contains("Validation failed"))
    });
    window
        .read_with(&vcx, |app, _| {
            assert!(
                !app.html_sync.is_dirty(&root),
                "failed validation must not leave root dirty"
            );
            assert!(app.undo_stack.is_empty());
        })
        .expect("verify failed validation dirty state");

    window
        .update(&mut vcx, |app, _w, cx| {
            app.toasts.clear();
            app.apply_species_correction("Bird", "Wood Duck", false, cx);
        })
        .expect("failing correction");
    wait_until(&mut vcx, window, |app| {
        app.toasts
            .iter()
            .any(|t| t.level == ToastLevel::Error && t.message.contains("Correction failed"))
    });
    window
        .read_with(&vcx, |app, _| {
            assert!(
                !app.html_sync.is_dirty(&root),
                "failed correction must not leave root dirty"
            );
            let snap = app.snapshot.as_ref().expect("snapshot");
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "b-1")
                .expect("row b-1");
            assert_eq!(
                row.assigned_species_slug, "Black_Redstart",
                "failed correction must roll back optimistic row"
            );
        })
        .expect("verify failed correction dirty state");
}

#[gpui::test]
fn test_failed_undo_write_leaves_html_sync_clean(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlaceRename);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let root = tmp.path().to_path_buf();
    let (window, mut vcx) = open_window_with_loaded_archive(cx, &root);

    vcx.simulate_keystrokes("v");
    wait_until(&mut vcx, window, |app| !app.undo_stack.is_empty());
    window
        .update(&mut vcx, |app, _w, _cx| {
            app.flush_html_now()
                .expect("flush before corrupting manifest");
            assert!(!app.html_sync.is_dirty(&root));
        })
        .expect("flush html");
    corrupt_manifest(&manifest_path);

    window
        .update(&mut vcx, |app, _w, cx| {
            app.toasts.clear();
            app.undo_last_edit(cx);
        })
        .expect("failing undo");
    wait_until(&mut vcx, window, |app| {
        app.toasts
            .iter()
            .any(|t| t.level == ToastLevel::Error && t.message.contains("Undo failed"))
    });
    window
        .read_with(&vcx, |app, _| {
            assert!(
                !app.html_sync.is_dirty(&root),
                "failed undo must not prematurely mark root dirty"
            );
            assert!(
                !app.toasts
                    .iter()
                    .any(|t| t.level == ToastLevel::Success && t.message.contains("Undid")),
                "failed undo must not emit success toast"
            );
        })
        .expect("verify failed undo dirty state");
}

#[gpui::test]
fn test_background_html_render_failure_marks_dirty_and_retries(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let root = tmp.path().to_path_buf();
    let (window, mut vcx) = open_window_with_loaded_archive(cx, &root);
    let manifest_backup = std::fs::read(&manifest_path).expect("read manifest backup");

    vcx.simulate_keystrokes("v");
    wait_until(&mut vcx, window, |app| {
        !app.undo_stack.is_empty() && app.html_sync.is_dirty(&root)
    });

    corrupt_manifest(&manifest_path);
    window
        .update(&mut vcx, |app, _w, _cx| app.toasts.clear())
        .expect("clear toasts");

    // Fire the debounce timer; the background render must fail.
    vcx.executor()
        .advance_clock(HTML_SYNC_DEBOUNCE + Duration::from_millis(1));
    wait_until(&mut vcx, window, |app| {
        app.toasts.iter().any(|t| {
            t.level == ToastLevel::Error && t.message.contains("Background HTML refresh failed")
        })
    });
    window
        .read_with(&vcx, |app, _| {
            assert!(
                app.html_sync.is_dirty(&root),
                "failed background render must keep root dirty for retry"
            );
        })
        .expect("verify dirty after failed render");

    // Repair the manifest and let the bounded retry timer fire again.
    std::fs::write(&manifest_path, &manifest_backup).expect("restore manifest");
    vcx.executor().advance_clock(Duration::from_secs(60));
    wait_until(&mut vcx, window, |app| !app.html_sync.is_dirty(&root));
}

#[gpui::test]
fn test_open_html_render_failure_restores_dirty_state(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let manifest_path = tmp.path().join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let root = tmp.path().to_path_buf();
    let (window, mut vcx) = open_window_with_loaded_archive(cx, &root);

    vcx.simulate_keystrokes("v");
    wait_until(&mut vcx, window, |app| {
        !app.undo_stack.is_empty() && app.html_sync.is_dirty(&root)
    });
    corrupt_manifest(&manifest_path);
    window
        .update(&mut vcx, |app, _w, cx| {
            app.toasts.clear();
            app.open_html_catalog(cx);
        })
        .expect("open html with failing render");
    wait_until(&mut vcx, window, |app| {
        app.toasts.iter().any(|t| {
            t.level == ToastLevel::Error && t.message.contains("Failed to refresh catalog.html")
        })
    });
    window
        .read_with(&vcx, |app, _| {
            assert!(
                app.html_sync.is_dirty(&root),
                "open_html_catalog render failure must restore dirty state"
            );
        })
        .expect("verify dirty restored");
}

#[test]
fn test_pending_dirty_roots_queue_is_bounded_and_never_drops_newest_on_overflow() {
    let mut queue = PendingDirtyRoots::default();
    for idx in 0..MAX_PENDING_DIRTY_ROOTS {
        queue.record(&[PathBuf::from(format!("/archive-{idx}"))]);
    }
    assert_eq!(queue.len(), MAX_PENDING_DIRTY_ROOTS);
    assert!(!queue.is_empty());

    let newest = PathBuf::from("/archive-newest");
    queue.record(std::slice::from_ref(&newest));
    assert_eq!(
        queue.len(),
        MAX_PENDING_DIRTY_ROOTS,
        "queue must stay bounded at capacity"
    );

    let taken = queue.take();
    assert_eq!(taken.len(), MAX_PENDING_DIRTY_ROOTS);
    assert!(
        taken.contains(&newest),
        "newest dirty root must never be silently dropped on overflow"
    );
    assert!(
        !taken.iter().any(|root| root == Path::new("/archive-0")),
        "oldest cold root is evicted instead of the new root"
    );
    assert!(
        taken.iter().any(|root| root == Path::new("/archive-1")),
        "remaining recent roots stay queued"
    );
    assert_eq!(queue.len(), 0);
    assert!(queue.is_empty());

    queue.record(&[PathBuf::from("/dup"), PathBuf::from("/dup")]);
    assert_eq!(queue.len(), 1, "duplicate roots must coalesce");
}

#[gpui::test]
fn test_archive_reload_preserves_monotonic_viewport_generation_and_loupe_request(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let root = tmp.path().to_path_buf();
    let (window, mut vcx) = open_window_with_loaded_archive(cx, &root);

    window
        .update(&mut vcx, |app, _w, cx| {
            app.set_active_view(ActiveView::SpeciesTally, cx);
            app.grid.bump_viewport_if_changed(0..1, &app.grid_cache);
            let before_gen = app.grid.viewport_generation;
            assert!(before_gen > 0, "viewport bump must advance generation");
            app.open_archive(root.clone(), cx);
        })
        .expect("start reload");
    wait_until(&mut vcx, window, |app| {
        !app.is_loading_archive && app.snapshot.is_some()
    });

    window
        .read_with(&vcx, |app, _| {
            assert!(
                app.grid.viewport_generation >= 1,
                "reload must not reset viewport_generation below previous generation"
            );
            let snap = app.snapshot.as_ref().expect("snapshot");
            let row = snap.rows[0].clone();
            let cancelled_before = app.loupe_cache.stats().cancelled_count;
            app.loupe_cache.request(
                format!("loupe:{}", row.bundle_id),
                row,
                snap.archive_root.clone(),
                true,
                app.grid.viewport_generation,
            );
            assert_eq!(
                app.loupe_cache.stats().cancelled_count,
                cancelled_before,
                "loupe high-res request after archive reset must not be rejected as stale"
            );
        })
        .expect("verify generation after reload");
}

#[gpui::test]
fn test_open_archive_flushes_dirty_previous_catalog_before_switching(cx: &mut TestAppContext) {
    let tmp_a = tempfile::tempdir().expect("tempdir a");
    let tmp_b = tempfile::tempdir().expect("tempdir b");
    seed_archive(tmp_a.path(), OrganizationMode::InPlace);
    seed_archive(tmp_b.path(), OrganizationMode::InPlace);
    let root_a = tmp_a.path().to_path_buf();
    let root_b = tmp_b.path().to_path_buf();
    let (window, mut vcx) = open_window_with_loaded_archive(cx, &root_a);

    window
        .update(&mut vcx, |app, _w, cx| {
            app.validate_active_bundle(false, cx);
        })
        .expect("validate in A");
    wait_until(&mut vcx, window, |app| app.html_sync.is_dirty(&root_a));

    window
        .update(&mut vcx, |app, _w, cx| {
            app.open_archive(root_b.clone(), cx);
        })
        .expect("switch to B");
    wait_until(&mut vcx, window, |app| {
        app.active_archive.as_deref() == Some(root_b.as_path()) && !app.is_loading_archive
    });
    assert!(
        root_a.join("catalog.html").exists(),
        "dirty catalog for archive A must be flushed before switching to B"
    );
    window
        .read_with(&vcx, |app, _| {
            assert!(
                !app.html_sync.is_dirty(&root_a),
                "successful pre-switch flush must clear archive A dirty state"
            );
        })
        .expect("verify A dirty cleared");
}

#[gpui::test]
fn test_open_archive_refuses_switch_while_non_cancellable_action_running(cx: &mut TestAppContext) {
    use avicull::cli_descriptors::CommandId;

    let tmp_a = tempfile::tempdir().expect("tempdir a");
    let tmp_b = tempfile::tempdir().expect("tempdir b");
    seed_archive(tmp_a.path(), OrganizationMode::InPlace);
    seed_archive(tmp_b.path(), OrganizationMode::InPlace);
    let root_a = tmp_a.path().to_path_buf();
    let root_b = tmp_b.path().to_path_buf();
    let (window, mut vcx) = open_window_with_loaded_archive(cx, &root_a);

    window
        .update(&mut vcx, |app, _w, cx| {
            app.open_action_sheet(CommandId::CreateMockDataset, cx);
            let (_done_tx, done_rx) = std::sync::mpsc::channel();
            app.action_worker_done = Some(done_rx);
            let sheet = app.action_sheet.as_mut().expect("create mock sheet");
            sheet.running = true;
            sheet.cancel = None;
            app.toasts.clear();
            app.open_archive(root_b.clone(), cx);
        })
        .expect("attempt archive switch");
    window
        .read_with(&vcx, |app, _| {
            assert_eq!(
                app.active_archive.as_deref(),
                Some(root_a.as_path()),
                "archive switch must be refused while non-cancellable worker runs"
            );
            assert!(!app.is_loading_archive);
            assert_eq!(app.active_action_sheet, Some(CommandId::CreateMockDataset));
            assert!(
                app.action_sheet.as_ref().is_some_and(|sheet| sheet.running),
                "sheet must remain open and running"
            );
            assert!(
                app.action_worker_done.is_some(),
                "live worker tracking must be preserved across refused switch"
            );
            assert!(
                app.toasts.iter().any(|toast| {
                    toast.level == ToastLevel::Warning
                        && toast.message.to_lowercase().contains("non-cancellable")
                }),
                "switch refusal should explain the non-cancellable job: {:?}",
                app.toasts
            );
        })
        .expect("verify refused switch");
}

#[gpui::test]
fn test_prepare_for_quit_non_cancellable_job_logs_neutral_state(cx: &mut TestAppContext) {
    use avicull::cli_descriptors::CommandId;
    use gpui::{size, VisualTestContext};

    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let window = cx.add_window(|window, cx| {
        let app = AvicullApp::with_prefs(GuiPrefs::default(), false, cx);
        let focus = app.focus_handle.clone();
        window.focus(&focus, cx);
        app
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.update(|window, _cx| {
        window.resize(size(gpui::px(1280.0), gpui::px(820.0)));
        window.refresh();
    });

    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::CreateMockDataset, cx);
            let sheet = app.action_sheet.as_mut().expect("create mock sheet");
            sheet.running = true;
            sheet.cancel = None;
            let shutdown = app.prepare_for_quit(cx);
            shutdown.detach();
        })
        .expect("prepare quit with non-cancellable sheet");

    window
        .read_with(&vcx, |app, _| {
            let sheet = app.action_sheet.as_ref().expect("sheet still tracked");
            assert!(!sheet.running);
            assert!(sheet.cancel.is_none());
            assert!(
                sheet
                    .log_lines
                    .iter()
                    .any(|line| line.to_lowercase().contains("still running")),
                "quit should use neutral wording for non-cancellable work: {:?}",
                sheet.log_lines
            );
            assert!(
                !sheet
                    .log_lines
                    .iter()
                    .any(|line| line.to_lowercase().contains("cancelled")),
                "quit must not claim a non-cancellable worker was cancelled: {:?}",
                sheet.log_lines
            );
        })
        .expect("verify neutral quit log");
}

#[gpui::test]
fn test_prepare_for_quit_waits_for_tracked_live_worker_and_skips_catalog_render(
    cx: &mut TestAppContext,
) {
    use avicull::cli_descriptors::CommandId;
    use gpui::{size, VisualTestContext};

    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let root = tmp.path().to_path_buf();
    let window = cx.add_window(|window, cx| {
        let app = AvicullApp::with_prefs(GuiPrefs::default(), false, cx);
        let focus = app.focus_handle.clone();
        window.focus(&focus, cx);
        app
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.update(|window, _cx| {
        window.resize(size(gpui::px(1280.0), gpui::px(820.0)));
        window.refresh();
    });

    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::CreateMockDataset, cx);
            let sheet = app.action_sheet.as_mut().expect("create mock sheet");
            sheet.running = true;
            sheet.cancel = None;
            app.action_worker_done = Some(done_rx);
            app.html_sync.mark_dirty(root.clone());
            let shutdown = app.prepare_for_quit(cx);
            shutdown.detach();
        })
        .expect("prepare quit with live tracked worker");
    // Keep the worker-done sender alive so the bounded wait times out.
    let _keep_tx_alive = done_tx;
    for _ in 0..20 {
        vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !root.join("catalog.html").exists(),
        "prepare_for_quit must skip catalog rendering while a tracked worker is still live"
    );
    window
        .read_with(&vcx, |app, _| {
            let sheet = app.action_sheet.as_ref().expect("sheet retained");
            assert!(!sheet.running);
            assert!(app.action_worker_done.is_none());
            assert!(
                sheet
                    .log_lines
                    .iter()
                    .any(|line| line.to_lowercase().contains("still running")),
                "neutral wording expected: {:?}",
                sheet.log_lines
            );
        })
        .expect("verify tracked worker state");
}

#[gpui::test]
fn test_prefs_toggle_persists_through_background_writer_and_flush(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let prefs_path = tmp.path().join("nested").join("gui_state.json");
    let window = cx.add_window(|_, cx| {
        AvicullApp::with_prefs_file(GuiPrefs::default(), prefs_path.clone(), cx)
    });
    window
        .update(cx, |app, _window, cx| {
            assert!(app.prefs.left_sidebar_open);
            app.toggle_sidebar(cx);
            assert!(!app.prefs.left_sidebar_open);
            app.flush_prefs_persistence();
        })
        .expect("toggle sidebar and flush prefs");
    let persisted = GuiPrefs::load_from(&prefs_path);
    assert!(
        !persisted.left_sidebar_open,
        "toggle_sidebar must persist through PrefsWriter"
    );
}

#[gpui::test]
fn test_open_html_catalog_missing_html_surfaces_async_warning(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let root = tmp.path().to_path_buf();
    let (window, mut vcx) = open_window_with_loaded_archive(cx, &root);
    assert!(!root.join("catalog.html").exists());

    window
        .update(&mut vcx, |app, _w, cx| {
            app.toasts.clear();
            app.open_html_catalog(cx);
        })
        .expect("open html without catalog");
    wait_until(&mut vcx, window, |app| {
        app.toasts.iter().any(|toast| {
            toast.level == ToastLevel::Warning && toast.message.contains("catalog.html not found")
        })
    });
    window
        .read_with(&vcx, |app, _| {
            assert!(!app.html_sync.is_dirty(&root));
        })
        .expect("verify clean dirty state");
}

#[gpui::test]
fn test_prepare_for_quit_cancels_action_and_active_jobs_and_flushes_dirty_html(
    cx: &mut TestAppContext,
) {
    use avicull::cli_descriptors::CommandId;
    use avicull::types::CancelToken;
    use gpui::{size, VisualTestContext};

    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let root = tmp.path().to_path_buf();
    let window = cx.add_window(|window, cx| {
        let app = AvicullApp::with_prefs(GuiPrefs::default(), false, cx);
        let focus = app.focus_handle.clone();
        window.focus(&focus, cx);
        app
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.update(|window, _cx| {
        window.resize(size(gpui::px(1280.0), gpui::px(820.0)));
        window.refresh();
    });

    let sheet_token = CancelToken::new();
    let job_token = CancelToken::new();
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::Scan, cx);
            let sheet = app.action_sheet.as_mut().expect("scan sheet");
            sheet.running = true;
            sheet.cancel = Some(sheet_token.clone());
            app.active_job = Some(ActiveJob {
                label: "Hydrating".to_string(),
                stage: "hydrate".to_string(),
                current: 0,
                total: Some(1),
                message: String::new(),
                cancel: job_token.clone(),
            });
            app.html_sync.mark_dirty(root.clone());
            let shutdown = app.prepare_for_quit(cx);
            shutdown.detach();
            assert!(
                app.action_sheet
                    .as_ref()
                    .is_some_and(|s| !s.running && s.cancel.is_none()),
                "prepare_for_quit must clear running/cancel action-sheet state"
            );
            assert!(app.active_job.is_none());
        })
        .expect("prepare quit");
    assert!(sheet_token.is_cancelled());
    assert!(job_token.is_cancelled());

    wait_until(&mut vcx, window, |_app| root.join("catalog.html").exists());
}

#[gpui::test]
fn test_sticky_operation_flags_reset_on_open_and_preserve_active_job_safety(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_archive(tmp.path(), OrganizationMode::InPlace);
    let (window, mut vcx) = open_window_with_loaded_archive(cx, tmp.path());

    window
        .update(&mut vcx, |app, _w, cx| {
            app.review_diff.is_loading = true;
            app.review_diff.is_applying = true;
            app.locations.is_applying = true;
            app.evicted.is_hydrating = true;
            app.active_job = Some(ActiveJob {
                label: "Stale".to_string(),
                stage: "stale".to_string(),
                current: 0,
                total: None,
                message: String::new(),
                cancel: avicull::types::CancelToken::default(),
            });
            let dst = tmp.path().join("switch_target");
            seed_archive(&dst, OrganizationMode::InPlace);
            app.open_archive(dst, cx);
        })
        .expect("open new archive with stale flags");
    wait_until(&mut vcx, window, |app| {
        app.active_archive.as_deref() == Some(tmp.path().join("switch_target").as_path())
            && !app.is_loading_archive
    });
    window
        .read_with(&vcx, |app, _| {
            assert!(!app.review_diff.is_loading);
            assert!(!app.review_diff.is_applying);
            assert!(!app.locations.is_applying);
            assert!(!app.evicted.is_hydrating);
            assert!(app.active_job.is_none());
            assert!(app.undo_stack.is_empty());
        })
        .expect("verify reset flags");

    // New archive controls remain usable: review diff preview can start and finish.
    window
        .update(&mut vcx, |app, _w, cx| {
            app.set_active_view(ActiveView::ReviewDiff, cx);
            app.load_review_diff_preview(cx);
        })
        .expect("load preview on new archive");
    wait_until(&mut vcx, window, |app| {
        !app.review_diff.is_loading && app.review_diff.error.is_none()
    });
}
