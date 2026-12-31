use std::path::PathBuf;

use avicull::cli_descriptors::CommandId;
use avicull::db::{ChildSyncRecord, ManifestDb};
use avicull::help::{list_topics, HelpTopic};
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, ReviewState, RoutingTier,
    SpeciesPrediction, CATALOG_FILES_DIR,
};
use avicull_gui::app::{sanitize_window_size, ActiveView, AvicullApp, ToastLevel};
use avicull_gui::palette::PaletteItemKind;
use avicull_gui::prefs::GuiPrefs;
use gpui::TestAppContext;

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
            let loaded = app.open_archive(tmp.path().to_path_buf(), cx);
            assert!(!loaded);
            assert!(app.snapshot.is_none());
            assert!(app.error_banner.is_some());
            assert!(app.toasts.iter().any(|t| t.level == ToastLevel::Error));

            // App stays responsive: view switching and error dismissal still work.
            app.set_active_view(ActiveView::HelpGuide, cx);
            assert_eq!(app.active_view, ActiveView::HelpGuide);
            app.dismiss_error_banner(cx);
            assert!(app.error_banner.is_none());
        })
        .expect("update window");
}

#[gpui::test]
fn test_sidebar_collapse_and_view_switching(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_valid_archive(tmp.path(), true);

    let window = cx.add_window(|_, cx| AvicullApp::with_prefs(GuiPrefs::default(), false, cx));
    window
        .update(cx, |app, _window, cx| {
            assert!(app.prefs.left_sidebar_open);
            assert!(app.open_archive(tmp.path().to_path_buf(), cx));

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
