#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::todo
)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use avicull::catalog::resolve_manifest_db_path;
use avicull::cli_descriptors::{all_command_descriptors, CommandId};
use avicull::db::ManifestDb;
use avicull::organizer::materialize_bundle_hardlinks;
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, OrganizationMode, ReviewState,
    RoutingTier, SpeciesPrediction, CATALOG_FILES_DIR,
};
use avicull_gui::action_sheet::{
    build_cli_command, safety_badge_label, ActionSheetState, ReportSortColumn,
};
use avicull_gui::app::{ActiveView, AvicullApp};
use avicull_gui::palette::PaletteItem;
use avicull_gui::prefs::GuiPrefs;
use gpui::{px, size, TestAppContext, VisualTestContext, WindowHandle};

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

fn seed_archive_with_run(root: &Path, run_id: &str) -> (PathBuf, PathBuf) {
    let trip_dir = root.join("Day1");
    let img_path = trip_dir.join("DSC_0001.JPG");
    write_image(&img_path, 40, 110, 180);

    let db_path = resolve_manifest_db_path(None, None, Some(root), Some(OrganizationMode::InPlace));
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent).expect("mkdir catalog files");
    }
    let db = ManifestDb::open_or_create(&db_path).expect("create manifest");
    db.record_run(run_id, root, root, false, "{\"mode\":\"in-place\"}")
        .expect("start run");

    let bundle = AssetBundle {
        bundle_id: "b-1".to_string(),
        source_inode: 1001,
        trip_folder_name: "Day1".to_string(),
        original_stem: "DSC_0001".to_string(),
        primary_image: img_path,
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_700_000_000_000),
        gps_coords: None,
        resolved_location_name: Some("Leh".to_string()),
        relative_path: Some(PathBuf::from("Day1/DSC_0001.JPG")),
    };
    let decision = BundleDecision {
        bundle_id: "b-1".to_string(),
        burst_id: None,
        detection_confidence: 0.92,
        bbox_xyxy_norm: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "sp-1".to_string(),
            common_name: "Indian Roller".to_string(),
            folder_slug: "Indian_Roller".to_string(),
            scientific_name: "Coracias benghalensis".to_string(),
            visual_prob: 0.91,
            geo_prior: 0.9,
            combined_score: 0.91,
        }],
        frame_confidence: 0.91,
        final_confidence: 0.91,
        classification: Classification::granular(AssetCategory::Bird, "Indian_Roller"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: ReviewState::default(),
    };
    db.record_bundle(run_id, &bundle, &decision)
        .expect("record bundle");

    let preview_dir = root.join(CATALOG_FILES_DIR).join("previews");
    std::fs::create_dir_all(&preview_dir).expect("mkdir previews");
    write_image(&preview_dir.join("b-1.jpg"), 40, 110, 180);

    db.complete_run(run_id).expect("complete run");
    (db_path, root.join("catalog.html"))
}

fn build_test_app(cx: &mut TestAppContext) -> (WindowHandle<AvicullApp>, VisualTestContext) {
    let window = cx.add_window(|window, cx| {
        let app = AvicullApp::with_prefs(GuiPrefs::default(), false, cx);
        let focus = app.focus_handle.clone();
        window.focus(&focus, cx);
        app
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.update(|window, _cx| {
        window.resize(size(px(1280.0), px(820.0)));
        window.refresh();
    });
    (window, vcx)
}

fn wait_until<F>(vcx: &mut VisualTestContext, window: WindowHandle<AvicullApp>, mut predicate: F)
where
    F: FnMut(&AvicullApp) -> bool,
{
    for _ in 0..200 {
        vcx.run_until_parked();
        let done = window
            .read_with(vcx, |app, _cx| predicate(app))
            .expect("read app");
        if done {
            return;
        }
        vcx.background_executor
            .advance_clock(Duration::from_millis(20));
        std::thread::sleep(Duration::from_millis(15));
    }
    vcx.run_until_parked();
    let done = window
        .read_with(vcx, |app, _cx| predicate(app))
        .expect("read app");
    assert!(done, "timed out waiting for async condition");
}

#[gpui::test]
fn test_every_active_command_descriptor_opens_and_renders_cli_preview(cx: &mut TestAppContext) {
    let descriptors = all_command_descriptors();
    assert_eq!(descriptors.len(), 15);

    let (window, mut vcx) = build_test_app(cx);
    for desc in &descriptors {
        window
            .update(&mut vcx, |app, _window, cx| {
                app.open_action_sheet(desc.id, cx);
                if desc.id == CommandId::Help {
                    assert_eq!(app.active_view, ActiveView::HelpGuide);
                    assert!(app.active_action_sheet.is_none());
                    assert!(app.action_sheet.is_none());
                } else {
                    assert_eq!(app.active_action_sheet, Some(desc.id));
                    let sheet = app
                        .action_sheet
                        .as_ref()
                        .expect("action sheet state should be open");
                    assert_eq!(sheet.command_id, desc.id);
                    assert!(!desc.title.is_empty());
                    assert!(!desc.description.is_empty());
                    assert!(!safety_badge_label(desc, &sheet.values).is_empty());
                    assert!(
                        sheet
                            .cli_preview
                            .starts_with(&format!("avicull {}", desc.cli_name)),
                        "expected preview '{}' to start with 'avicull {}'",
                        sheet.cli_preview,
                        desc.cli_name
                    );
                }
            })
            .expect("update window");
    }
}

#[gpui::test]
fn test_organize_mode_cards_and_reset_defaults_update_preview(cx: &mut TestAppContext) {
    let (window, mut vcx) = build_test_app(cx);
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::Organize, cx);
            let sheet = app.action_sheet.as_mut().expect("organize sheet open");
            let desc = app
                .commands
                .iter()
                .find(|d| d.id == CommandId::Organize)
                .expect("organize descriptor")
                .clone();

            sheet.set_field("input", "/tmp/sample_trip", &desc);
            sheet.set_organization_mode("hierarchy", &desc);
            assert!(
                sheet.cli_preview.contains("--mode hierarchy"),
                "preview should reflect hierarchy mode: {}",
                sheet.cli_preview
            );
            assert_eq!(safety_badge_label(&desc, &sheet.values), "Hard Links");

            sheet.set_organization_mode("in-place-rename", &desc);
            assert!(
                sheet.cli_preview.contains("--mode in-place-rename"),
                "preview should reflect in-place-rename mode: {}",
                sheet.cli_preview
            );
            assert_eq!(
                safety_badge_label(&desc, &sheet.values),
                "Modifies Filenames"
            );

            sheet.set_reclassify_card("forced-all", &desc);
            assert!(
                sheet.cli_preview.contains("--reclassify-mode forced-all"),
                "preview should reflect forced-all mode: {}",
                sheet.cli_preview
            );
            assert_eq!(safety_badge_label(&desc, &sheet.values), "Overwrites Edits");

            sheet.set_field("min_confidence", "0.82", &desc);
            assert!(sheet.cli_preview.contains("--min-confidence 0.82"));

            sheet.reset_defaults(&desc, None);
            assert!(!sheet.cli_preview.contains("0.82"));
            assert!(!sheet.cli_preview.contains("forced-all"));
            assert!(!sheet.cli_preview.contains("in-place-rename"));
        })
        .expect("update organize sheet");
}

#[gpui::test]
fn test_scan_and_render_catalog_execute_and_display_results(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (_db_path, catalog_path) = seed_archive_with_run(tmp.path(), "run-scan-render");
    let (window, mut vcx) = build_test_app(cx);

    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::Scan, cx);
            let desc = app
                .commands
                .iter()
                .find(|d| d.id == CommandId::Scan)
                .unwrap()
                .clone();
            let sheet = app.action_sheet.as_mut().unwrap();
            sheet.set_field("input", tmp.path().to_string_lossy().as_ref(), &desc);
            app.run_active_action_sheet(cx);
        })
        .expect("run scan");

    wait_until(&mut vcx, window, |app| {
        app.action_sheet
            .as_ref()
            .is_some_and(|s| !s.running && s.last_result.is_some())
    });

    window
        .read_with(&vcx, |app, _cx| {
            let sheet = app.action_sheet.as_ref().expect("scan sheet");
            assert!(
                matches!(sheet.last_result, Some(Ok(_))),
                "scan failed: {:?}",
                sheet.last_result
            );
            assert!(
                !sheet.log_lines.is_empty(),
                "expected progress log lines from scan"
            );
        })
        .expect("assert scan result");

    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::RenderCatalog, cx);
            let desc = app
                .commands
                .iter()
                .find(|d| d.id == CommandId::RenderCatalog)
                .unwrap()
                .clone();
            let sheet = app.action_sheet.as_mut().unwrap();
            sheet.set_field("input", tmp.path().to_string_lossy().as_ref(), &desc);
            app.run_active_action_sheet(cx);
        })
        .expect("run render-catalog");

    wait_until(&mut vcx, window, |app| {
        app.action_sheet
            .as_ref()
            .is_some_and(|s| !s.running && s.last_result.is_some())
    });

    window
        .read_with(&vcx, |app, _cx| {
            let sheet = app.action_sheet.as_ref().expect("render sheet");
            assert!(
                matches!(sheet.last_result, Some(Ok(_))),
                "render-catalog failed: {:?}",
                sheet.last_result
            );
        })
        .expect("assert render result");
    assert!(
        catalog_path.exists(),
        "expected catalog.html to be generated at {}",
        catalog_path.display()
    );
}

#[gpui::test]
fn test_clean_requires_explicit_confirmation_before_rollback(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (db_path, _catalog_path) = seed_archive_with_run(tmp.path(), "run-clean-test");

    let db = ManifestDb::open(&db_path).expect("open db");
    let src_file = tmp.path().join("Day1/DSC_0001.JPG");
    let cached = db.get_all_bundles(Some("run-clean-test")).expect("bundles");
    let (dec, bundle) = &cached[0];
    let ops = materialize_bundle_hardlinks(
        bundle,
        dec,
        &tmp.path().join("birds_hierarchy"),
        "run-clean-test",
        false,
    )
    .expect("materialize test hardlink");
    assert_eq!(ops.len(), 1);
    let dst_link = ops[0].dest_path.clone();
    db.record_hardlink_operations(&ops).expect("record op");
    drop(db);

    let (window, mut vcx) = build_test_app(cx);
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_archive(tmp.path().to_path_buf(), cx);
        })
        .expect("open archive");

    wait_until(&mut vcx, window, |app| app.snapshot.is_some());

    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::Clean, cx);
            let desc = app
                .commands
                .iter()
                .find(|d| d.id == CommandId::Clean)
                .unwrap()
                .clone();
            let sheet = app.action_sheet.as_mut().unwrap();
            assert_eq!(sheet.run_options.len(), 1);
            assert_eq!(sheet.run_options[0].run_id, "run-clean-test");
            assert_eq!(sheet.run_options[0].op_count, 1);
            sheet.set_field("input", tmp.path().to_string_lossy().as_ref(), &desc);
            sheet.set_field("run_id", "run-clean-test", &desc);

            // First trigger arms explicit confirmation without touching disk.
            app.run_active_action_sheet(cx);
        })
        .expect("arm clean confirmation");

    assert!(
        dst_link.exists(),
        "hardlink must NOT be unlinked before explicit confirmation"
    );
    window
        .read_with(&vcx, |app, _cx| {
            let sheet = app.action_sheet.as_ref().unwrap();
            assert!(sheet.clean_confirm_pending);
            assert!(!sheet.running);
        })
        .expect("verify confirmation pending");

    // Second trigger executes the rollback after confirmation.
    window
        .update(&mut vcx, |app, _window, cx| {
            app.run_active_action_sheet(cx);
        })
        .expect("confirm clean");

    wait_until(&mut vcx, window, |app| {
        app.action_sheet
            .as_ref()
            .is_some_and(|s| !s.running && s.last_result.is_some())
    });

    assert!(
        !dst_link.exists(),
        "hardlink should be unlinked after explicit clean confirmation"
    );
    assert!(src_file.exists(), "source photo must remain untouched");
}

#[gpui::test]
fn test_update_check_never_calls_self_replace(cx: &mut TestAppContext) {
    let (window, mut vcx) = build_test_app(cx);
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::Update, cx);
            let sheet = app.action_sheet.as_ref().expect("update sheet");
            assert!(
                sheet.cli_preview.contains("--check"),
                "update preview must always include --check: {}",
                sheet.cli_preview
            );
            let desc = app
                .commands
                .iter()
                .find(|d| d.id == CommandId::Update)
                .unwrap();
            assert!(desc.check_only, "update descriptor must be check_only");
            assert_eq!(safety_badge_label(desc, &sheet.values), "Network");

            // Even if someone forces values["check"] = "false", build_cli_command must keep check: true.
            let mut tampered = sheet.values.clone();
            tampered.insert("check".to_string(), "false".to_string());
            let built =
                build_cli_command(CommandId::Update, &tampered).expect("update command builds");
            match built {
                avicull::cli::Commands::Update(args) => {
                    assert!(
                        args.check,
                        "desktop GUI must never construct Commands::Update with check=false (#116)"
                    );
                }
                other => panic!("unexpected command variant: {other:?}"),
            }
        })
        .expect("verify update check-only guard");

    // Verify ActionSheetState report sorting helper compiles & behaves deterministically.
    let desc = all_command_descriptors()
        .into_iter()
        .find(|d| d.id == CommandId::Report)
        .unwrap();
    let mut state = ActionSheetState::new(&desc, None, None);
    state.set_report_sort(ReportSortColumn::Count);
    assert!(state.report_sort_asc);
}

#[test]
fn test_malformed_numeric_fields_return_validation_error() {
    let mut values = std::collections::BTreeMap::new();
    values.insert("input".to_string(), "/tmp/trip".to_string());
    values.insert("min_confidence".to_string(), "not-a-float".to_string());
    let err = build_cli_command(CommandId::Organize, &values)
        .expect_err("malformed min_confidence should fail");
    let msg = err.to_string();
    assert!(
        msg.contains("min_confidence") && msg.contains("not-a-float"),
        "unexpected error message: {msg}"
    );

    values.remove("min_confidence");
    values.insert("threads".to_string(), "abc".to_string());
    let err =
        build_cli_command(CommandId::Organize, &values).expect_err("malformed threads should fail");
    assert!(err.to_string().contains("threads") && err.to_string().contains("abc"));

    values.remove("threads");
    values.insert("burst_window_ms".to_string(), "1.5".to_string());
    let err = build_cli_command(CommandId::Organize, &values)
        .expect_err("malformed burst_window_ms should fail");
    assert!(err.to_string().contains("burst_window_ms") && err.to_string().contains("1.5"));

    values.remove("burst_window_ms");
    values.insert("default_lat".to_string(), "north".to_string());
    let err =
        build_cli_command(CommandId::Scan, &values).expect_err("malformed default_lat should fail");
    assert!(err.to_string().contains("default_lat") && err.to_string().contains("north"));
}

#[gpui::test]
fn test_open_action_sheet_blocked_while_running(cx: &mut TestAppContext) {
    let (window, mut vcx) = build_test_app(cx);
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::Scan, cx);
            assert_eq!(app.active_action_sheet, Some(CommandId::Scan));
            app.action_sheet.as_mut().unwrap().running = true;

            // Attempting to open another sheet while running must be blocked.
            app.open_action_sheet(CommandId::Organize, cx);
            assert_eq!(app.active_action_sheet, Some(CommandId::Scan));
            assert!(app
                .toasts
                .back()
                .is_some_and(|t| t.message.contains("Cancel the active job")));

            // Help must not bypass the running-job guard and drop worker cancellation tracking.
            app.toasts.clear();
            app.open_action_sheet(CommandId::Help, cx);
            assert_eq!(app.active_action_sheet, Some(CommandId::Scan));
            assert_eq!(app.active_view, ActiveView::CatalogGrid);
            assert!(app
                .toasts
                .back()
                .is_some_and(|t| t.message.contains("Cancel the active job")));
        })
        .expect("verify open_action_sheet guard");
}

#[gpui::test]
fn test_palette_help_while_action_running_preserves_tracked_worker(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let trip = tmp.path().join("trip");
    std::fs::create_dir_all(&trip).expect("mkdir trip");
    let (window, mut vcx) = build_test_app(cx);

    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::Scan, cx);
            let desc = app
                .commands
                .iter()
                .find(|d| d.id == CommandId::Scan)
                .expect("scan descriptor")
                .clone();
            let sheet = app.action_sheet.as_mut().expect("scan sheet");
            sheet.set_field("input", trip.to_string_lossy().as_ref(), &desc);
            app.run_active_action_sheet(cx);

            let token = app
                .action_sheet
                .as_ref()
                .and_then(|s| s.cancel.clone())
                .expect("running scan token");
            assert!(
                app.action_worker_done.is_some(),
                "running scan must be tracked before Help"
            );
            app.toasts.clear();

            let help_item = app
                .commands
                .iter()
                .find(|d| d.id == CommandId::Help)
                .map(PaletteItem::action)
                .expect("help palette item");
            app.execute_palette_item(&help_item, cx);

            assert_eq!(
                app.active_action_sheet,
                Some(CommandId::Scan),
                "Help via palette must not clear a running action sheet"
            );
            assert_eq!(app.active_view, ActiveView::CatalogGrid);
            let sheet = app.action_sheet.as_ref().expect("scan sheet retained");
            assert!(sheet.running, "running sheet must remain tracked");
            assert!(
                !token.is_cancelled(),
                "blocked Help must not cancel the running action token"
            );
            assert!(sheet.cancel.is_some());
            assert!(
                app.action_worker_done.is_some(),
                "blocked Help must preserve quit-time worker tracking"
            );
            assert!(
                app.toasts
                    .iter()
                    .any(|toast| { toast.message.contains("Cancel the active job") }),
                "blocked Help should surface the existing warning: {:?}",
                app.toasts
            );

            app.close_action_sheet(cx);
        })
        .expect("invoke Help while action running");
    assert!(window
        .read_with(&vcx, |app, _| app.action_sheet.is_none())
        .expect("read app"));
}

#[test]
fn test_dry_run_command_skips_archive_reload() {
    let mut values = std::collections::BTreeMap::new();
    values.insert("dry_run".to_string(), "true".to_string());
    assert!(!avicull_gui::action_sheet::should_reload_after_command(
        CommandId::Organize,
        &values
    ));
    assert!(!avicull_gui::action_sheet::should_reload_after_command(
        CommandId::CompactPreviews,
        &values
    ));
    assert!(avicull_gui::action_sheet::should_reload_after_command(
        CommandId::Reclassify,
        &values
    ));
    values.insert("dry_run".to_string(), "false".to_string());
    assert!(avicull_gui::action_sheet::should_reload_after_command(
        CommandId::Organize,
        &values
    ));
}

#[test]
fn test_gui_generated_commands_force_no_prompt() {
    let mut values = std::collections::BTreeMap::new();
    values.insert("input".to_string(), "/tmp/trip".to_string());
    values.insert("no_prompt".to_string(), "false".to_string());

    match build_cli_command(CommandId::Organize, &values).expect("organize builds") {
        avicull::cli::Commands::Organize(args) => {
            assert!(
                args.shared.no_prompt,
                "GUI organize invocation must force no_prompt=true"
            );
        }
        other => panic!("unexpected command variant: {other:?}"),
    }
    match build_cli_command(CommandId::OrganizeAll, &values).expect("organize-all builds") {
        avicull::cli::Commands::OrganizeAll(args) => {
            assert!(
                args.shared.no_prompt,
                "GUI organize-all invocation must force no_prompt=true"
            );
        }
        other => panic!("unexpected command variant: {other:?}"),
    }
    match build_cli_command(CommandId::Reclassify, &values).expect("reclassify builds") {
        avicull::cli::Commands::Reclassify(args) => {
            assert!(
                args.shared.no_prompt,
                "GUI reclassify invocation must force no_prompt=true"
            );
        }
        other => panic!("unexpected command variant: {other:?}"),
    }

    let desc = all_command_descriptors()
        .into_iter()
        .find(|d| d.id == CommandId::Organize)
        .expect("organize descriptor");
    let state = ActionSheetState::new(&desc, None, None);
    assert_eq!(
        state.values.get("no_prompt").map(String::as_str),
        Some("true"),
        "action sheet values must default no_prompt to true"
    );
}

#[test]
fn test_gui_correct_command_forces_no_prompt() {
    let mut values = std::collections::BTreeMap::new();
    values.insert("input".to_string(), "/tmp/trip".to_string());
    values.insert("file".to_string(), "DSC_0001".to_string());
    values.insert("species".to_string(), "Painted Stork".to_string());
    values.insert("no_prompt".to_string(), "false".to_string());
    match build_cli_command(CommandId::Correct, &values).expect("correct builds") {
        avicull::cli::Commands::Correct(args) => {
            assert!(
                args.no_prompt,
                "GUI correct invocation must force no_prompt=true"
            );
        }
        other => panic!("unexpected command variant: {other:?}"),
    }
}

#[test]
fn test_non_cancellable_command_hides_cancel_and_reports_cannot_cancel() {
    let desc = all_command_descriptors()
        .into_iter()
        .find(|d| d.id == CommandId::CreateMockDataset)
        .expect("create-mock-dataset descriptor");
    let mut state = ActionSheetState::new(&desc, None, None);
    assert!(!state.cancellable);
    state.running = true;
    state.request_cancel();
    assert!(state.cancel.is_none());
    assert!(
        state
            .log_lines
            .iter()
            .any(|line| line.contains("Cannot cancel")),
        "non-cancellable command must honestly report Cannot cancel: {:?}",
        state.log_lines
    );
    assert!(
        !state
            .log_lines
            .iter()
            .any(|line| line.contains("Cancellation requested")),
        "non-cancellable command must not claim cancellation was requested"
    );
}

#[gpui::test]
fn test_cancel_during_scan_stops_and_resets_sheet_state(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let input = tmp.path().join("trip");
    std::fs::create_dir_all(&input).expect("mkdir input");
    // Many files keep the scan stage busy long enough for cancellation to be observed after it.
    for idx in 0..4000 {
        std::fs::write(input.join(format!("IMG_{idx:05}.JPG")), b"x").expect("write scan file");
    }
    let (window, mut vcx) = build_test_app(cx);

    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::Scan, cx);
            let desc = app
                .commands
                .iter()
                .find(|d| d.id == CommandId::Scan)
                .expect("scan descriptor")
                .clone();
            let sheet = app.action_sheet.as_mut().expect("scan sheet");
            sheet.set_field("input", input.to_string_lossy().as_ref(), &desc);
            app.run_active_action_sheet(cx);
            let sheet = app.action_sheet.as_mut().expect("scan sheet running");
            assert!(sheet.running);
            assert!(sheet.cancel.is_some());
            assert!(sheet.cancellable);
            sheet.request_cancel();
        })
        .expect("start and cancel scan");

    wait_until(&mut vcx, window, |app| {
        app.action_sheet
            .as_ref()
            .is_some_and(|s| !s.running && s.last_result.is_some())
    });
    window
        .read_with(&vcx, |app, _cx| {
            let sheet = app.action_sheet.as_ref().expect("scan sheet");
            assert!(
                sheet.cancel.is_none(),
                "cancel token must clear when cancelled job completes"
            );
            assert!(
                matches!(&sheet.last_result, Some(Err(msg)) if msg.to_lowercase().contains("cancel")),
                "cancelled scan must surface a cancellation error: {:?}",
                sheet.last_result
            );
            assert!(
                !sheet.running,
                "running flag must clear after cancellation"
            );
        })
        .expect("verify cancelled scan state");
}

#[gpui::test]
fn test_close_action_sheet_refuses_non_cancellable_running_job(cx: &mut TestAppContext) {
    let (window, mut vcx) = build_test_app(cx);
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::CreateMockDataset, cx);
            app.toasts.clear();
            let (_done_tx, done_rx) = std::sync::mpsc::channel();
            app.action_worker_done = Some(done_rx);
            let sheet = app.action_sheet.as_mut().expect("create mock sheet");
            sheet.running = true;
            sheet.cancel = None;
            app.close_action_sheet(cx);
        })
        .expect("try closing running non-cancellable sheet");
    window
        .read_with(&vcx, |app, _| {
            assert_eq!(
                app.active_action_sheet,
                Some(CommandId::CreateMockDataset),
                "must keep sheet open while a non-cancellable worker is live"
            );
            let sheet = app.action_sheet.as_ref().expect("sheet retained");
            assert!(sheet.running, "running flag must stay set");
            assert!(sheet.cancel.is_none());
            assert!(
                app.action_worker_done.is_some(),
                "live worker tracking must be preserved across refused close"
            );
            assert!(
                !sheet
                    .log_lines
                    .iter()
                    .any(|line| line.to_lowercase().contains("cancelled")),
                "refusal must not claim cancellation: {:?}",
                sheet.log_lines
            );
            assert!(
                app.toasts.iter().any(|toast| {
                    toast.level == avicull_gui::app::ToastLevel::Warning
                        && toast.message.to_lowercase().contains("non-cancellable")
                }),
                "refusal should explain the non-cancellable job: {:?}",
                app.toasts
            );
        })
        .expect("verify non-cancellable close refusal");
}

#[gpui::test]
fn test_close_action_sheet_cancels_running_job(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let input = tmp.path().join("trip");
    std::fs::create_dir_all(&input).expect("mkdir input");
    for idx in 0..2000 {
        std::fs::write(input.join(format!("IMG_{idx:05}.JPG")), b"x").expect("write scan file");
    }
    let (window, mut vcx) = build_test_app(cx);

    let token = window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::Scan, cx);
            let desc = app
                .commands
                .iter()
                .find(|d| d.id == CommandId::Scan)
                .expect("scan descriptor")
                .clone();
            let sheet = app.action_sheet.as_mut().expect("scan sheet");
            sheet.set_field("input", input.to_string_lossy().as_ref(), &desc);
            app.run_active_action_sheet(cx);
            let token = app
                .action_sheet
                .as_ref()
                .and_then(|s| s.cancel.clone())
                .expect("running scan token");
            app.close_action_sheet(cx);
            token
        })
        .expect("start and close scan");
    assert!(
        token.is_cancelled(),
        "closing a running action sheet must cancel the worker token"
    );
    window
        .read_with(&vcx, |app, _| {
            assert!(app.action_sheet.is_none());
            assert!(app.active_action_sheet.is_none());
            assert!(
                app.action_worker_done.is_some(),
                "cancelled worker must stay tracked until completion/quit"
            );
        })
        .expect("sheet closed");
    // Let the cancelled worker finish without resurrecting sheet state.
    vcx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    vcx.run_until_parked();
    window
        .read_with(&vcx, |app, _| {
            assert!(app.action_sheet.is_none());
        })
        .expect("stale completion ignored");
}

#[gpui::test]
fn test_open_external_url_reports_invalid_scheme_asynchronously(cx: &mut TestAppContext) {
    let (window, mut vcx) = build_test_app(cx);
    window
        .update(&mut vcx, |app, _window, cx| {
            app.open_action_sheet(CommandId::Update, cx);
            app.open_external_url("file:///etc/passwd".to_string(), cx);
        })
        .expect("open invalid url");
    wait_until(&mut vcx, window, |app| {
        app.action_sheet.as_ref().is_some_and(|s| {
            s.log_lines
                .iter()
                .any(|line| line.contains("Failed to open browser"))
        })
    });
}

#[test]
fn test_clean_toggle_bool_resets_confirm_pending() {
    let desc = all_command_descriptors()
        .into_iter()
        .find(|d| d.id == CommandId::Clean)
        .expect("clean descriptor");
    let mut state = ActionSheetState::new(&desc, None, None);
    state.clean_confirm_pending = true;
    state.toggle_bool("verbose", &desc);
    assert!(
        !state.clean_confirm_pending,
        "toggling a bool flag on Clean must disarm pending confirmation"
    );
}
