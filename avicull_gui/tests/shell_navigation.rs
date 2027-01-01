#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::todo
)]

use std::path::PathBuf;

use avicull::cli_descriptors::CommandId;
use avicull::db::{ChildSyncRecord, ManifestDb};
use avicull::help::{list_topics, HelpTopic};
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, CancelToken, Classification, ReviewState,
    RoutingTier, SpeciesPrediction, CATALOG_FILES_DIR,
};
use avicull_gui::app::{sanitize_window_size, ActiveJob, ActiveView, AvicullApp, ToastLevel};
use avicull_gui::palette::PaletteItemKind;
use avicull_gui::prefs::GuiPrefs;
use gpui::{size, TestAppContext, VisualTestContext};

fn seed_valid_archive(root: &std::path::Path, with_rollup: bool) {
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("create manifest.sqlite");
    db.record_run("run-1", root, root, false, r#"{"mode":"in-place"}"#)
        .expect("record run");

    let bundle_confirmed = AssetBundle {
        bundle_id: "b-1".to_string(),
        source_inode: 101,
        trip_folder_name: "Leh".to_string(),
        original_stem: "IMG_0001".to_string(),
        primary_image: root.join("Leh/IMG_0001.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_730_000_000_000),
        gps_coords: None,
        resolved_location_name: Some("Leh, Ladakh".to_string()),
        relative_path: Some(PathBuf::from("Leh/IMG_0001.JPG")),
    };
    let decision_confirmed = BundleDecision {
        bundle_id: "b-1".to_string(),
        burst_id: None,
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "blured1".to_string(),
            common_name: "Black Redstart".to_string(),
            folder_slug: "Black_Redstart".to_string(),
            scientific_name: "Phoenicurus ochruros".to_string(),
            visual_prob: 0.94,
            geo_prior: 0.92,
            combined_score: 0.93,
        }],
        frame_confidence: 0.93,
        final_confidence: 0.93,
        classification: Classification::granular(AssetCategory::Bird, "Black_Redstart"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: ReviewState::None,
    };

    let bundle_review = AssetBundle {
        bundle_id: "b-2".to_string(),
        source_inode: 102,
        trip_folder_name: "Leh".to_string(),
        original_stem: "IMG_0002".to_string(),
        primary_image: root.join("Leh/IMG_0002.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_730_000_010_000),
        gps_coords: None,
        resolved_location_name: Some("Leh, Ladakh".to_string()),
        relative_path: Some(PathBuf::from("Leh/IMG_0002.JPG")),
    };
    let decision_review = BundleDecision {
        bundle_id: "b-2".to_string(),
        burst_id: None,
        detection_confidence: 0.62,
        bbox_xyxy_norm: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "comros1".to_string(),
            common_name: "Common Rosefinch".to_string(),
            folder_slug: "Common_Rosefinch".to_string(),
            scientific_name: "Carpodacus erythrinus".to_string(),
            visual_prob: 0.58,
            geo_prior: 0.60,
            combined_score: 0.55,
        }],
        frame_confidence: 0.55,
        final_confidence: 0.55,
        classification: Classification::granular(AssetCategory::Bird, "Common_Rosefinch"),
        routing_tier: RoutingTier::NeedsReview,
        is_user_override: false,
        review_state: ReviewState::None,
    };

    db.record_bundles(
        "run-1",
        &[decision_confirmed, decision_review],
        &[bundle_confirmed, bundle_review],
    )
    .expect("record bundles");

    if with_rollup {
        db.record_child_sync(&ChildSyncRecord {
            child_rel_path: "Leh".to_string(),
            manifest_path: root
                .join("Leh")
                .join(CATALOG_FILES_DIR)
                .join("manifest.sqlite")
                .to_string_lossy()
                .to_string(),
            child_last_run_id: "child-run-1".to_string(),
            imported_at: "2026-12-31T00:00:00Z".to_string(),
            bundle_count: 2,
            deep_mtime_secs: 100,
        })
        .expect("record child sync");
    }
    db.complete_run("run-1").expect("complete run");
}

#[gpui::test]
fn test_empty_launch_shows_open_archive_prompt(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, cx| AvicullApp::with_prefs(GuiPrefs::default(), false, cx));

    window
        .read_with(cx, |app, _| {
            assert!(app.snapshot.is_none());
            assert!(app.active_archive.is_none());
            assert!(app.prefs.recent_archives.is_empty());
            assert_eq!(app.active_view, ActiveView::CatalogGrid);
            assert!(app.error_banner.is_none());
            assert!(!app.palette.is_open);
            assert_eq!(app.commands.len(), 15);
        })
        .expect("read window");
}

#[gpui::test]
fn test_open_corrupt_manifest_surfaces_error_toast_without_panic(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let catalog_dir = tmp.path().join(CATALOG_FILES_DIR);
    std::fs::create_dir_all(&catalog_dir).expect("mkdir catalog dir");
    std::fs::write(
        catalog_dir.join("manifest.sqlite"),
        b"definitely not a valid sqlite database file",
    )
    .expect("write corrupt manifest");

    let window = cx.add_window(|_, cx| AvicullApp::with_prefs(GuiPrefs::default(), false, cx));
    window
        .update(cx, |app, _window, cx| {
            app.open_archive(tmp.path().to_path_buf(), cx);
            assert!(app.is_loading_archive);
        })
        .expect("start async open");

    cx.run_until_parked();

    window
        .update(cx, |app, _window, cx| {
            assert!(!app.is_loading_archive);
            assert!(app.snapshot.is_none());
            assert!(app.error_banner.is_some());
            assert!(app.toasts.iter().any(|t| t.level == ToastLevel::Error));

            // App stays responsive: view switching and error dismissal still work.
            app.set_active_view(ActiveView::HelpGuide, cx);
            assert_eq!(app.active_view, ActiveView::HelpGuide);
            app.dismiss_error_banner(cx);
            assert!(app.error_banner.is_none());
        })
        .expect("verify async error state");
}

#[gpui::test]
fn test_sidebar_collapse_and_view_switching(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_valid_archive(tmp.path(), true);

    let window = cx.add_window(|_, cx| AvicullApp::with_prefs(GuiPrefs::default(), false, cx));
    window
        .update(cx, |app, _window, cx| {
            assert!(app.prefs.left_sidebar_open);
            app.open_archive(tmp.path().to_path_buf(), cx);
        })
        .expect("start async open");

    cx.run_until_parked();

    window
        .update(cx, |app, _window, cx| {
            assert!(!app.is_loading_archive);
            assert!(app.snapshot.is_some());

            let counts = app.view_counts();
            assert_eq!(counts.total, 2);
            assert_eq!(counts.needs_review, 1);
            assert_eq!(counts.species, 2);
            assert!(counts.has_rollup);
            assert_eq!(app.active_mode_badge(), Some("in-place"));
            assert_eq!(
                app.active_location_summary().as_deref(),
                Some("Leh, Ladakh")
            );

            app.toggle_sidebar(cx);
            assert!(!app.prefs.left_sidebar_open);
            app.toggle_sidebar(cx);
            assert!(app.prefs.left_sidebar_open);

            app.set_active_view(ActiveView::SpeciesTally, cx);
            assert_eq!(app.active_view, ActiveView::SpeciesTally);

            app.set_active_view(ActiveView::HelpGuide, cx);
            assert_eq!(app.active_view, ActiveView::HelpGuide);

            // All 9 HelpTopic manuals are available in the Help Guide.
            assert_eq!(app.help_state.filtered_topics().len(), list_topics().len());
            assert_eq!(list_topics().len(), 9);
            app.open_help_topic(HelpTopic::Organize, cx);
            assert_eq!(app.help_state.selected_topic, HelpTopic::Organize);

            app.set_active_view(ActiveView::CatalogGrid, cx);
            assert_eq!(app.active_view, ActiveView::CatalogGrid);
        })
        .expect("update window");
}

#[gpui::test]
fn test_cmd_k_palette_filters_commands_and_help_topics(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, cx| AvicullApp::with_prefs(GuiPrefs::default(), false, cx));
    window
        .update(cx, |app, _window, cx| {
            app.open_palette(cx);
            assert!(app.palette.is_open);

            app.palette.set_query("reclass");
            let matches = app.palette.filtered_items();
            let has_reclassify_action = matches
                .iter()
                .any(|(_, item)| item.kind == PaletteItemKind::Action(CommandId::Reclassify));
            let has_organize_help = matches
                .iter()
                .any(|(_, item)| item.kind == PaletteItemKind::Help(HelpTopic::Organize));
            assert!(
                has_reclassify_action,
                "expected Reclassify action to match 'reclass'"
            );
            assert!(
                has_organize_help,
                "expected organize help topic to match 'reclass'"
            );

            // Selecting Help topic item switches to HelpGuide on that topic and closes palette.
            let org_help = matches
                .iter()
                .find(|(_, item)| item.kind == PaletteItemKind::Help(HelpTopic::Organize))
                .map(|(_, item)| (*item).clone())
                .expect("organize help item");
            app.execute_palette_item(&org_help, cx);
            assert!(!app.palette.is_open);
            assert_eq!(app.active_view, ActiveView::HelpGuide);
            assert_eq!(app.help_state.selected_topic, HelpTopic::Organize);
        })
        .expect("update window");
}

#[gpui::test]
fn test_palette_body_does_not_fuzzy_subsequence_match_and_title_outranks_body(
    cx: &mut TestAppContext,
) {
    let window = cx.add_window(|_, cx| AvicullApp::with_prefs(GuiPrefs::default(), false, cx));
    window
        .update(cx, |app, _window, _cx| {
            // Scattered characters appearing in order across HelpTopic::All content
            // (e.g. "b" in bird, "q" in quick, "w" in window, "k" in keep, "z" in zero)
            // must NOT match body text as a subsequence.
            let scattered = "yqz";
            assert!(!HelpTopic::All.content().to_lowercase().contains(scattered));
            app.palette.set_query(scattered);
            let matches = app.palette.filtered_items();
            assert!(
                !matches
                    .iter()
                    .any(|(_, item)| item.kind == PaletteItemKind::Help(HelpTopic::All)),
                "scattered subsequence should not match HelpTopic::All body text"
            );

            // A query matching an action title ("reclass" -> Reclassify) must outrank
            // a body-only substring match (HelpTopic::Organize).
            app.palette.set_query("reclass");
            let reclass_matches = app.palette.filtered_items();
            let reclass_pos = reclass_matches
                .iter()
                .position(|(_, item)| item.kind == PaletteItemKind::Action(CommandId::Reclassify))
                .expect("Reclassify present");
            let help_pos = reclass_matches
                .iter()
                .position(|(_, item)| item.kind == PaletteItemKind::Help(HelpTopic::Organize))
                .expect("Organize help present");
            assert!(
                reclass_pos < help_pos,
                "title match Reclassify ({reclass_pos}) should outrank body match Organize help ({help_pos})"
            );
        })
        .expect("verify palette scoring");
}

#[gpui::test]
fn test_rapid_archive_switch_discards_stale_load(cx: &mut TestAppContext) {
    let tmp_a = tempfile::tempdir().expect("tempdir a");
    let tmp_b = tempfile::tempdir().expect("tempdir b");
    seed_valid_archive(tmp_a.path(), false);
    seed_valid_archive(tmp_b.path(), true);

    let window = cx.add_window(|_, cx| AvicullApp::with_prefs(GuiPrefs::default(), false, cx));
    window
        .update(cx, |app, _window, cx| {
            app.open_archive(tmp_a.path().to_path_buf(), cx);
            app.open_archive(tmp_b.path().to_path_buf(), cx);
        })
        .expect("rapid open");

    cx.run_until_parked();

    window
        .read_with(cx, |app, _| {
            assert_eq!(app.active_archive.as_deref(), Some(tmp_b.path()));
            assert!(app.view_counts().has_rollup);
            assert!(!app.is_loading_archive);
        })
        .expect("verify winning archive");
}

#[gpui::test]
fn test_render_and_keystroke_dispatch_cmd_k_type_escape_and_cmd_b(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_valid_archive(tmp.path(), true);

    let window = cx.add_window(|window, cx| {
        let app = AvicullApp::with_prefs(GuiPrefs::default(), false, cx);
        let focus = app.focus_handle.clone();
        window.focus(&focus, cx);
        app
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);

    // Trigger an initial full layout/prepaint/paint pass on empty state.
    vcx.update(|window, cx| {
        window.resize(size(gpui::px(1280.0), gpui::px(800.0)));
        window.refresh();
        let _ = cx;
    });
    vcx.run_until_parked();

    // Load archive asynchronously and re-render with populated sidebar + title bar.
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_archive(tmp.path().to_path_buf(), cx);
        })
        .expect("open archive");
    vcx.run_until_parked();

    // Ensure root focus before dispatching real keystrokes.
    window
        .update(&mut vcx, |app, window, cx| {
            let focus = app.focus_handle.clone();
            window.focus(&focus, cx);
        })
        .expect("focus root");

    // cmd-k opens the Command Palette.
    vcx.simulate_keystrokes("cmd-k");
    window
        .read_with(&vcx, |app, _| {
            assert!(app.palette.is_open, "cmd-k should open palette");
        })
        .expect("palette open");

    // Typing filters the palette live, and ArrowDown moves selection.
    vcx.simulate_input("reclass");
    vcx.simulate_keystrokes("down");
    window
        .read_with(&vcx, |app, _| {
            assert_eq!(app.palette.query, "reclass");
            assert!(app.palette.selected_index >= 1);
            let matches = app.palette.filtered_items();
            assert!(matches
                .iter()
                .any(|(_, item)| item.kind == PaletteItemKind::Action(CommandId::Reclassify)));
            assert!(matches
                .iter()
                .any(|(_, item)| item.kind == PaletteItemKind::Help(HelpTopic::Organize)));
        })
        .expect("palette filtered");

    // escape closes the palette.
    vcx.simulate_keystrokes("escape");
    window
        .read_with(&vcx, |app, _| {
            assert!(!app.palette.is_open, "escape should close palette");
        })
        .expect("palette closed");

    // cmd-b collapses the left sidebar.
    vcx.simulate_keystrokes("cmd-b");
    window
        .read_with(&vcx, |app, _| {
            assert!(
                !app.prefs.left_sidebar_open,
                "cmd-b should collapse sidebar"
            );
        })
        .expect("sidebar collapsed");

    // Re-open palette and draw a wide 1728x1117 frame to verify no layout/paint panics.
    vcx.simulate_keystrokes("cmd-k");
    vcx.update(|window, _cx| {
        window.resize(size(gpui::px(1728.0), gpui::px(1117.0)));
        window.refresh();
    });
    vcx.run_until_parked();
}

fn wait_until_shell<F>(
    cx: &mut TestAppContext,
    window: gpui::WindowHandle<AvicullApp>,
    mut predicate: F,
) where
    F: FnMut(&AvicullApp) -> bool,
{
    for _ in 0..150 {
        cx.run_until_parked();
        let done = window
            .read_with(cx, |app, _| predicate(app))
            .expect("read app");
        if done {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    cx.run_until_parked();
    let done = window
        .read_with(cx, |app, _| predicate(app))
        .expect("read app");
    assert!(done, "timed out waiting for async condition");
}

fn seed_stale_operation_flags(app: &mut AvicullApp) {
    app.review_diff.is_loading = true;
    app.review_diff.is_applying = true;
    app.locations.is_applying = true;
    app.evicted.is_hydrating = true;
    app.active_job = Some(ActiveJob {
        label: "Slow stale job".to_string(),
        stage: "stale".to_string(),
        current: 0,
        total: Some(1),
        message: String::new(),
        cancel: CancelToken::default(),
    });
}

#[gpui::test]
fn test_failed_archive_load_resets_operation_flags_and_keeps_previous_archive_usable(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_valid_archive(tmp.path(), false);
    let window = cx.add_window(|_, cx| AvicullApp::with_prefs(GuiPrefs::default(), false, cx));
    window
        .update(cx, |app, _window, cx| {
            app.open_archive(tmp.path().to_path_buf(), cx);
        })
        .expect("open valid archive");
    wait_until_shell(cx, window, |app| app.snapshot.is_some());

    window
        .update(cx, |app, _window, cx| {
            seed_stale_operation_flags(app);
            app.open_archive(tmp.path().join("does-not-exist"), cx);
        })
        .expect("open missing archive");

    wait_until_shell(cx, window, |app| {
        !app.is_loading_archive && app.error_banner.is_some()
    });
    window
        .read_with(cx, |app, _| {
            assert_eq!(
                app.active_archive.as_deref(),
                Some(tmp.path()),
                "failed load must keep previous archive snapshot usable"
            );
            assert!(!app.review_diff.is_loading);
            assert!(!app.review_diff.is_applying);
            assert!(!app.locations.is_applying);
            assert!(!app.evicted.is_hydrating);
            assert!(app.active_job.is_none());
        })
        .expect("verify failed load flags");

    // Controls must remain runnable on the previous archive after the failed load.
    window
        .update(cx, |app, _window, cx| {
            app.load_review_diff_preview(cx);
        })
        .expect("load preview after failed archive open");
    wait_until_shell(cx, window, |app| {
        !app.review_diff.is_loading && app.review_diff.error.is_none()
    });
}

#[gpui::test]
fn test_archive_switch_resets_sticky_flags_and_superseded_completions_do_not_wedge(
    cx: &mut TestAppContext,
) {
    let tmp_a = tempfile::tempdir().expect("tempdir a");
    let tmp_b = tempfile::tempdir().expect("tempdir b");
    seed_valid_archive(tmp_a.path(), false);
    seed_valid_archive(tmp_b.path(), false);
    let window = cx.add_window(|_, cx| AvicullApp::with_prefs(GuiPrefs::default(), false, cx));
    window
        .update(cx, |app, _window, cx| {
            app.open_archive(tmp_a.path().to_path_buf(), cx);
        })
        .expect("open A");
    wait_until_shell(cx, window, |app| app.snapshot.is_some());

    window
        .update(cx, |app, _window, cx| {
            seed_stale_operation_flags(app);
            // Start a real slow operation on A, then immediately supersede with archive B.
            app.load_review_diff_preview(cx);
            app.open_archive(tmp_b.path().to_path_buf(), cx);
        })
        .expect("switch archive with in-flight operation");
    wait_until_shell(cx, window, |app| {
        app.active_archive.as_deref() == Some(tmp_b.path()) && !app.is_loading_archive
    });
    window
        .read_with(cx, |app, _| {
            assert!(!app.review_diff.is_loading);
            assert!(!app.review_diff.is_applying);
            assert!(!app.locations.is_applying);
            assert!(!app.evicted.is_hydrating);
            assert!(app.active_job.is_none());
        })
        .expect("verify flags reset on new archive");

    window
        .update(cx, |app, _window, cx| {
            app.set_active_view(ActiveView::ReviewDiff, cx);
            app.load_review_diff_preview(cx);
        })
        .expect("start preview on B");
    wait_until_shell(cx, window, |app| {
        !app.review_diff.is_loading && app.review_diff.error.is_none()
    });
}

#[gpui::test]
fn test_sanitize_window_size_handles_invalid_and_tiny_values(_cx: &mut TestAppContext) {
    assert_eq!(sanitize_window_size(None), (1280.0, 800.0));
    assert_eq!(
        sanitize_window_size(Some((f32::NAN, 800.0))),
        (1280.0, 800.0)
    );
    assert_eq!(
        sanitize_window_size(Some((1280.0, f32::INFINITY))),
        (1280.0, 800.0)
    );
    assert_eq!(sanitize_window_size(Some((-100.0, 900.0))), (1280.0, 800.0));
    assert_eq!(sanitize_window_size(Some((300.0, 200.0))), (1280.0, 800.0));
    assert_eq!(
        sanitize_window_size(Some((1728.0, 1117.0))),
        (1728.0, 1117.0)
    );
}

#[gpui::test]
fn test_needs_review_view_filters_grid_to_needs_review_rows(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_valid_archive(tmp.path(), false);

    let window = cx.add_window(|_, cx| AvicullApp::with_prefs(GuiPrefs::default(), false, cx));
    window
        .update(cx, |app, _window, cx| {
            app.open_archive(tmp.path().to_path_buf(), cx);
        })
        .expect("open archive");
    cx.run_until_parked();

    window
        .update(cx, |app, _window, cx| {
            app.set_active_view(ActiveView::NeedsReview, cx);
            assert_eq!(app.active_view, ActiveView::NeedsReview);
            assert_eq!(
                app.grid.status_filter,
                avicull_gui::catalog_grid::StatusFilter::NeedsReview
            );
            let snap = app.snapshot.as_ref().expect("snapshot loaded");
            assert!(!app.grid.filtered_indices.is_empty());
            for &idx in app.grid.filtered_indices.iter() {
                assert_eq!(
                    snap.rows[idx].routing_tier,
                    avicull::types::RoutingTier::NeedsReview
                );
            }
        })
        .expect("verify needs review view");

    // Verify rendering succeeds (no panic) on NeedsReview view.
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
}
