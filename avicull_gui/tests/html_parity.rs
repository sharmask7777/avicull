#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::todo
)]

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use avicull::db::ManifestDb;
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, ReviewState, RoutingTier,
    SpeciesPrediction, CATALOG_FILES_DIR,
};
use avicull_gui::app::AvicullApp;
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

#[allow(clippy::too_many_arguments)]
fn bundle_decision(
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
    top_predictions: Vec<SpeciesPrediction>,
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
        top_predictions,
        frame_confidence: confidence,
        final_confidence: confidence,
        classification: Classification::granular(category, slug),
        routing_tier: tier,
        is_user_override: false,
        review_state: ReviewState::None,
    };
    (decision, bundle)
}

fn seed_parity_archive(root: &Path) {
    write_image(&root.join("TripA/IMG_0001.JPG"), 200, 80, 40);
    write_image(&root.join("TripA/IMG_0002.JPG"), 40, 140, 200);

    let (d1, b1) = bundle_decision(
        root,
        "TripA/IMG_0001.JPG",
        "b-1",
        101,
        "IMG_0001",
        1_730_000_050_000,
        AssetCategory::Bird,
        "Black_Redstart",
        RoutingTier::ConfirmedSpecies,
        0.92,
        vec![pred(
            "blured1",
            "Black Redstart",
            "Black_Redstart",
            "Phoenicurus ochruros",
            0.92,
        )],
    );
    let (d2, b2) = bundle_decision(
        root,
        "TripA/IMG_0002.JPG",
        "b-2",
        102,
        "IMG_0002",
        1_730_000_040_000,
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

    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("create manifest.sqlite");
    db.record_run(
        "gui-parity-run",
        root,
        root,
        false,
        r#"{"mode":"in-place"}"#,
    )
    .expect("record run");
    db.record_bundles("gui-parity-run", &[d1, d2], &[b1, b2])
        .expect("record bundles");
    db.complete_run("gui-parity-run").expect("complete run");
}

fn normalize_lexically(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn canonicalize_with_missing_tail(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut cursor = path.to_path_buf();
    loop {
        if let Ok(canonical) = std::fs::canonicalize(&cursor) {
            let mut resolved = canonical;
            for part in missing.iter().rev() {
                resolved.push(part);
            }
            return resolved;
        }
        match cursor.file_name() {
            Some(name) => {
                missing.push(name.to_os_string());
                cursor.pop();
            }
            None => return path.to_path_buf(),
        }
    }
}

fn resolve_parity_output(
    requested: &Path,
    repo_root: &Path,
    temp_root: &Path,
) -> Result<PathBuf, String> {
    let absolute = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        repo_root.join(requested)
    };
    let resolved = canonicalize_with_missing_tail(&normalize_lexically(&absolute));
    let allowed_target = canonicalize_with_missing_tail(&repo_root.join("target"));
    let allowed_temp = canonicalize_with_missing_tail(temp_root);
    let in_target = resolved != allowed_target && resolved.starts_with(&allowed_target);
    let in_temp = resolved != allowed_temp && resolved.starts_with(&allowed_temp);
    if in_target || in_temp {
        Ok(resolved)
    } else {
        Err(format!(
            "refusing AVICULL_GUI_PARITY_OUTPUT={} because resolved path {} is not inside {} or {}",
            requested.display(),
            resolved.display(),
            allowed_target.display(),
            allowed_temp.display()
        ))
    }
}

fn parity_output_root() -> (PathBuf, Option<tempfile::TempDir>) {
    if let Some(raw) = std::env::var_os("AVICULL_GUI_PARITY_OUTPUT") {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root");
        let requested = PathBuf::from(raw);
        let root = resolve_parity_output(&requested, repo_root, &std::env::temp_dir())
            .expect("AVICULL_GUI_PARITY_OUTPUT must stay inside target/ or a temp directory");
        if root.exists() {
            std::fs::remove_dir_all(&root).expect("clean parity output");
        }
        std::fs::create_dir_all(&root).expect("create parity output");
        return (root, None);
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    (root, Some(tmp))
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

#[test]
fn test_parity_output_guard_allows_only_target_or_temp_descendants() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repo root");
    let temp = tempfile::tempdir().expect("tempdir");

    let repo_output = resolve_parity_output(
        Path::new("target/e2e-fixtures/gui_parity_archive"),
        repo_root,
        temp.path(),
    )
    .expect("repo target descendant should be allowed");
    assert!(repo_output.ends_with("target/e2e-fixtures/gui_parity_archive"));

    let temp_output = resolve_parity_output(&temp.path().join("probe"), repo_root, temp.path())
        .expect("temp descendant should be allowed");
    assert!(temp_output.ends_with("probe"));

    assert!(
        resolve_parity_output(Path::new("/etc/avicull-guard"), repo_root, temp.path()).is_err()
    );
    assert!(resolve_parity_output(Path::new("target"), repo_root, temp.path()).is_err());
    assert!(resolve_parity_output(temp.path(), repo_root, temp.path()).is_err());
    assert!(
        resolve_parity_output(Path::new("target/../outside-repo"), repo_root, temp.path()).is_err()
    );
}

#[gpui::test]
fn test_gui_curation_edits_render_parity_catalog(cx: &mut TestAppContext) {
    let (root, _temp_guard) = parity_output_root();
    seed_parity_archive(&root);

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
            app.open_archive(root.clone(), cx);
        })
        .expect("open archive");
    vcx.run_until_parked();
    window
        .update(&mut vcx, |app, window, cx| {
            let focus = app.focus_handle.clone();
            window.focus(&focus, cx);
        })
        .expect("focus root");
    wait_until(&mut vcx, window, |app| app.snapshot.is_some());

    // Validate b-1 (advances to b-2), then apply the top AI candidate to b-2.
    vcx.simulate_keystrokes("v");
    wait_until(&mut vcx, window, |app| {
        !app.undo_stack.is_empty() && app.html_sync.is_dirty(&root)
    });
    vcx.simulate_keystrokes("1");
    wait_until(&mut vcx, window, |app| app.undo_stack.len() >= 2);

    window
        .update(&mut vcx, |app, _window, _cx| {
            let flushed = app.flush_html_now().expect("flush html");
            assert!(
                flushed.contains(&root),
                "flush should include the active archive root: {flushed:?}"
            );
            assert!(!app.html_sync.is_dirty(&root));
        })
        .expect("flush html");

    let manifest_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open(&manifest_path).expect("open manifest");
    let (d1, _) = db
        .get_bundle_by_id("b-1")
        .expect("query b-1")
        .expect("b-1 present");
    assert_eq!(d1.review_state, ReviewState::HumanValidated);
    let (d2, _) = db
        .get_bundle_by_id("b-2")
        .expect("query b-2")
        .expect("b-2 present");
    assert_eq!(d2.assigned_species_slug(), "Painted_Stork");

    let html_path = root.join("catalog.html");
    assert!(html_path.is_file(), "catalog.html must be rendered");
    let html = std::fs::read_to_string(&html_path).expect("read catalog.html");
    assert!(
        html.contains("Painted Stork"),
        "rendered catalog.html should include the GUI-applied Painted Stork correction"
    );
}
