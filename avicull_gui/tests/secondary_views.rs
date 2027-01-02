#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::todo
)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use avicull::catalog::resolve_manifest_db_path;
use avicull::db::{ChildSyncRecord, ManifestDb};
use avicull::location::resolver::{apply_location_precedence_cached, ResolvedLocation};
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, GpsCoordinate, LocationSource,
    OrganizationMode, ReviewState, RoutingTier, SpeciesPrediction, CATALOG_FILES_DIR,
};
use avicull_gui::app::{ActiveView, AvicullApp, ToastLevel};
use avicull_gui::prefs::GuiPrefs;
use avicull_gui::secondary_views::{LocationTab, LocationTargetScope, SpeciesTallySort};
use gpui::{size, TestAppContext, VisualTestContext, WindowHandle};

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
fn make_bundle_pair(
    root: &Path,
    rel: &str,
    bundle_id: &str,
    inode: u64,
    stem: &str,
    trip: &str,
    ts_ms: i64,
    location: Option<&str>,
    category: AssetCategory,
    slug: &str,
    tier: RoutingTier,
    confidence: f32,
    top_predictions: Vec<SpeciesPrediction>,
    is_user_override: bool,
    review_state: ReviewState,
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
        burst_id: None,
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
        is_user_override,
        review_state,
    };
    (decision, bundle)
}

fn open_test_window(cx: &mut TestAppContext) -> (WindowHandle<AvicullApp>, VisualTestContext) {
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
    (window, vcx)
}

fn wait_until<F>(vcx: &mut VisualTestContext, window: WindowHandle<AvicullApp>, mut predicate: F)
where
    F: FnMut(&AvicullApp) -> bool,
{
    for _ in 0..100 {
        vcx.run_until_parked();
        let done = window
            .read_with(vcx, |app, _cx| predicate(app))
            .expect("read app");
        if done {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    vcx.run_until_parked();
    let done = window
        .read_with(vcx, |app, _cx| predicate(app))
        .expect("read app");
    assert!(done, "timed out waiting for async condition");
}

fn seed_tally_archive(root: &Path) {
    let files = [
        "TripA/IMG_0001.JPG",
        "TripA/IMG_0002.JPG",
        "TripA/IMG_0003.JPG",
        "TripB/IMG_0004.JPG",
        "TripB/IMG_0005.JPG",
    ];
    for (idx, rel) in files.iter().enumerate() {
        write_image(&root.join(rel), (40 * idx) as u8, 120, 180);
    }

    let records = vec![
        make_bundle_pair(
            root,
            "TripA/IMG_0001.JPG",
            "t-1",
            1,
            "IMG_0001",
            "TripA",
            1_730_000_010_000,
            Some("Everglades NP"),
            AssetCategory::Bird,
            "Bald_Eagle",
            RoutingTier::ConfirmedSpecies,
            0.94,
            vec![pred(
                "1",
                "Bald Eagle",
                "Bald_Eagle",
                "Haliaeetus leucocephalus",
                0.94,
            )],
            false,
            ReviewState::None,
        ),
        make_bundle_pair(
            root,
            "TripA/IMG_0002.JPG",
            "t-2",
            2,
            "IMG_0002",
            "TripA",
            1_730_000_020_000,
            Some("Everglades NP"),
            AssetCategory::Bird,
            "Bald_Eagle",
            RoutingTier::ConfirmedSpecies,
            0.91,
            vec![pred(
                "1",
                "Bald Eagle",
                "Bald_Eagle",
                "Haliaeetus leucocephalus",
                0.91,
            )],
            false,
            ReviewState::None,
        ),
        make_bundle_pair(
            root,
            "TripA/IMG_0003.JPG",
            "t-3",
            3,
            "IMG_0003",
            "TripA",
            1_730_000_030_000,
            Some("Yellowstone NP"),
            AssetCategory::Bird,
            "Snowy_Owl",
            RoutingTier::NeedsReview,
            0.58,
            vec![pred("2", "Snowy Owl", "Snowy_Owl", "Bubo scandiacus", 0.58)],
            false,
            ReviewState::None,
        ),
        make_bundle_pair(
            root,
            "TripB/IMG_0004.JPG",
            "t-4",
            4,
            "IMG_0004",
            "TripB",
            1_730_000_040_000,
            Some("Yellowstone NP"),
            AssetCategory::Mammalia,
            "Red_Fox",
            RoutingTier::ConfirmedSpecies,
            0.88,
            vec![pred("3", "Red Fox", "Red_Fox", "Vulpes vulpes", 0.88)],
            false,
            ReviewState::None,
        ),
        make_bundle_pair(
            root,
            "TripB/IMG_0005.JPG",
            "t-5",
            5,
            "IMG_0005",
            "TripB",
            1_730_000_050_000,
            Some("Everglades NP"),
            AssetCategory::Bird,
            "Bald_Eagle",
            RoutingTier::NeedsReview,
            0.60,
            vec![pred(
                "1",
                "Bald Eagle",
                "Bald_Eagle",
                "Haliaeetus leucocephalus",
                0.60,
            )],
            false,
            ReviewState::None,
        ),
    ];

    let decisions: Vec<BundleDecision> = records.iter().map(|(d, _)| d.clone()).collect();
    let bundles: Vec<AssetBundle> = records.into_iter().map(|(_, b)| b).collect();

    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("create db");
    db.record_run("run-1", root, root, false, r#"{"mode":"in-place"}"#)
        .expect("record run");
    db.record_bundles("run-1", &decisions, &bundles)
        .expect("record bundles");
    db.complete_run("run-1").expect("complete run");
}

fn corrupt_manifest_files(manifest_path: &Path) {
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

struct SeedLocationRow<'a> {
    rel: &'a str,
    bundle_id: &'a str,
    trip: &'a str,
    initial_location: Option<&'a str>,
    gps: Option<GpsCoordinate>,
}

fn seed_location_archive(root: &Path, rows: &[SeedLocationRow<'_>]) {
    let mut decisions = Vec::with_capacity(rows.len());
    let mut bundles = Vec::with_capacity(rows.len());
    for (idx, row) in rows.iter().enumerate() {
        write_image(&root.join(row.rel), (30 + idx * 20) as u8, 120, 180);
        let stem = Path::new(row.rel)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("IMG");
        let (decision, mut bundle) = make_bundle_pair(
            root,
            row.rel,
            row.bundle_id,
            300 + idx as u64,
            stem,
            row.trip,
            1_730_000_000_000 + idx as i64 * 1_000,
            row.initial_location,
            AssetCategory::Bird,
            "Mallard",
            RoutingTier::ConfirmedSpecies,
            0.92,
            vec![pred("1", "Mallard", "Mallard", "Anas platyrhynchos", 0.92)],
            false,
            ReviewState::None,
        );
        bundle.gps_coords = row.gps;
        decisions.push(decision);
        bundles.push(bundle);
    }
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("create location db");
    db.record_run("run-1", root, root, false, r#"{"mode":"in-place"}"#)
        .expect("record run");
    db.record_bundles("run-1", &decisions, &bundles)
        .expect("record bundles");
    db.complete_run("run-1").expect("complete run");
}

fn seed_rollup_location_archive(
    parent_root: &Path,
    trip_name: &str,
    bundle_id: &str,
) -> (PathBuf, PathBuf, PathBuf) {
    let child_root = parent_root.join(trip_name);
    let child_rel = "Morning/IMG_0001.JPG";
    write_image(&child_root.join(child_rel), 90, 140, 200);
    let (decision, child_bundle) = make_bundle_pair(
        &child_root,
        child_rel,
        bundle_id,
        401,
        "IMG_0001",
        trip_name,
        1_730_000_010_000,
        None,
        AssetCategory::Bird,
        "Bald_Eagle",
        RoutingTier::ConfirmedSpecies,
        0.92,
        vec![pred(
            "1",
            "Bald Eagle",
            "Bald_Eagle",
            "Haliaeetus leucocephalus",
            0.92,
        )],
        false,
        ReviewState::None,
    );
    let mut parent_bundle = child_bundle.clone();
    parent_bundle.relative_path = Some(PathBuf::from(format!("{trip_name}/{child_rel}")));

    let child_db_path = child_root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let child_db = ManifestDb::open_or_create(&child_db_path).expect("create child db");
    child_db
        .record_run(
            "child-run-1",
            &child_root,
            &child_root,
            false,
            r#"{"mode":"in-place"}"#,
        )
        .expect("record child run");
    child_db
        .record_bundles(
            "child-run-1",
            std::slice::from_ref(&decision),
            std::slice::from_ref(&child_bundle),
        )
        .expect("record child bundles");
    child_db
        .complete_run("child-run-1")
        .expect("complete child run");
    drop(child_db);
    drop(child_bundle);

    let parent_db_path = resolve_manifest_db_path(
        None,
        None,
        Some(parent_root),
        Some(OrganizationMode::InPlace),
    );
    let parent_db = ManifestDb::open_or_create(&parent_db_path).expect("create parent db");
    parent_db
        .record_run(
            "parent-run-1",
            parent_root,
            parent_root,
            false,
            r#"{"mode":"in-place"}"#,
        )
        .expect("record parent run");
    parent_db
        .record_bundles(
            "parent-run-1",
            std::slice::from_ref(&decision),
            std::slice::from_ref(&parent_bundle),
        )
        .expect("record parent bundles");
    parent_db
        .record_child_sync(&ChildSyncRecord {
            child_rel_path: trip_name.to_string(),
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
    (child_db_path, parent_db_path, child_root)
}

fn seed_multi_rollup_location_archive(
    parent_root: &Path,
    trips: &[(&str, &str)],
) -> (Vec<PathBuf>, PathBuf) {
    let mut child_db_paths = Vec::with_capacity(trips.len());
    let mut decisions = Vec::with_capacity(trips.len());
    let mut parent_bundles = Vec::with_capacity(trips.len());
    let mut child_syncs = Vec::with_capacity(trips.len());
    for (idx, (trip_name, bundle_id)) in trips.iter().enumerate() {
        let child_root = parent_root.join(trip_name);
        let child_rel = "Morning/IMG_0001.JPG";
        write_image(&child_root.join(child_rel), (90 + idx * 20) as u8, 140, 200);
        let (decision, child_bundle) = make_bundle_pair(
            &child_root,
            child_rel,
            bundle_id,
            401 + idx as u64,
            &format!("IMG_{:04}", idx + 1),
            trip_name,
            1_730_000_010_000 + idx as i64 * 1_000,
            None,
            AssetCategory::Bird,
            "Bald_Eagle",
            RoutingTier::ConfirmedSpecies,
            0.92,
            vec![pred(
                "1",
                "Bald Eagle",
                "Bald_Eagle",
                "Haliaeetus leucocephalus",
                0.92,
            )],
            false,
            ReviewState::None,
        );
        let mut parent_bundle = child_bundle.clone();
        parent_bundle.relative_path = Some(PathBuf::from(format!("{trip_name}/{child_rel}")));

        let child_db_path = child_root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
        let child_db = ManifestDb::open_or_create(&child_db_path).expect("create child db");
        child_db
            .record_run(
                "child-run-1",
                &child_root,
                &child_root,
                false,
                r#"{"mode":"in-place"}"#,
            )
            .expect("record child run");
        child_db
            .record_bundles(
                "child-run-1",
                std::slice::from_ref(&decision),
                std::slice::from_ref(&child_bundle),
            )
            .expect("record child bundles");
        child_db
            .complete_run("child-run-1")
            .expect("complete child run");
        drop(child_db);

        child_db_paths.push(child_db_path.clone());
        decisions.push(decision);
        parent_bundles.push(parent_bundle);
        child_syncs.push(ChildSyncRecord {
            child_rel_path: (*trip_name).to_string(),
            manifest_path: child_db_path.to_string_lossy().to_string(),
            child_last_run_id: "child-run-1".to_string(),
            imported_at: "2026-12-31T12:00:00Z".to_string(),
            bundle_count: 1,
            deep_mtime_secs: 100 + idx as i64,
        });
    }

    let parent_db_path = resolve_manifest_db_path(
        None,
        None,
        Some(parent_root),
        Some(OrganizationMode::InPlace),
    );
    let parent_db = ManifestDb::open_or_create(&parent_db_path).expect("create parent db");
    parent_db
        .record_run(
            "parent-run-1",
            parent_root,
            parent_root,
            false,
            r#"{"mode":"in-place"}"#,
        )
        .expect("record parent run");
    parent_db
        .record_bundles("parent-run-1", &decisions, &parent_bundles)
        .expect("record parent bundles");
    for sync in &child_syncs {
        parent_db
            .record_child_sync(sync)
            .expect("record child sync");
    }
    parent_db
        .complete_run("parent-run-1")
        .expect("complete parent run");
    (child_db_paths, parent_db_path)
}

#[gpui::test]
fn test_species_tally_filters_and_jumps_to_grid(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_tally_archive(tmp.path());

    let (window, mut vcx) = open_test_window(cx);
    let root = tmp.path().to_path_buf();
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root, cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            this.set_active_view(ActiveView::SpeciesTally, cx);
        })
        .expect("switch view");

    let (count_order, name_order, bird_only, owl_only) = window
        .read_with(&vcx, |this, _cx| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let mut st = this.species_tally.clone();

            st.sort = SpeciesTallySort::Count;
            let by_count: Vec<(String, usize)> = st
                .filtered_entries(snap)
                .into_iter()
                .map(|e| (e.species, e.count))
                .collect();

            st.sort = SpeciesTallySort::Name;
            let by_name: Vec<String> = st
                .filtered_entries(snap)
                .into_iter()
                .map(|e| e.species)
                .collect();

            st.category_filter = Some(AssetCategory::Bird);
            let birds: Vec<String> = st
                .filtered_entries(snap)
                .into_iter()
                .map(|e| e.species)
                .collect();

            st.query = "owl".to_string();
            let owls: Vec<String> = st
                .filtered_entries(snap)
                .into_iter()
                .map(|e| e.species)
                .collect();

            (by_count, by_name, birds, owls)
        })
        .expect("read tally");

    assert_eq!(count_order[0], ("Bald Eagle".to_string(), 3));
    assert_eq!(
        name_order,
        vec![
            "Bald Eagle".to_string(),
            "Red Fox".to_string(),
            "Snowy Owl".to_string(),
        ]
    );
    assert_eq!(
        bird_only,
        vec!["Bald Eagle".to_string(), "Snowy Owl".to_string()]
    );
    assert_eq!(owl_only, vec!["Snowy Owl".to_string()]);

    window
        .update(&mut vcx, |this, _w, cx| {
            this.jump_to_species_in_grid("Snowy Owl", cx);
        })
        .expect("jump to grid");

    window
        .read_with(&vcx, |this, _cx| {
            assert_eq!(this.active_view, ActiveView::CatalogGrid);
            assert_eq!(this.grid.search_query, "Snowy Owl");
            let snap = this.snapshot.as_ref().expect("snapshot");
            assert_eq!(this.grid.filtered_indices.len(), 1);
            let row = &snap.rows[this.grid.filtered_indices[0]];
            assert_eq!(row.bundle_id, "t-3");
        })
        .expect("verify jump");
}

fn seed_review_diff_archive(root: &Path) {
    let files = [
        "TripA/IMG_0001.JPG",
        "TripA/IMG_0002.JPG",
        "TripA/IMG_0003.JPG",
        "TripA/IMG_0004.JPG",
    ];
    for (idx, rel) in files.iter().enumerate() {
        write_image(&root.join(rel), (50 * idx) as u8, 100, 150);
    }

    let valid_emb: Vec<f32> = (0..512).map(|i| if i == 0 { 1.0 } else { 0.0 }).collect();

    let (d_human, b_human) = make_bundle_pair(
        root,
        "TripA/IMG_0001.JPG",
        "b-human",
        11,
        "IMG_0001",
        "TripA",
        1_730_000_010_000,
        Some("Everglades NP"),
        AssetCategory::Bird,
        "Bald_Eagle",
        RoutingTier::ConfirmedSpecies,
        0.95,
        vec![pred(
            "10",
            "Golden Eagle",
            "Golden_Eagle",
            "Aquila chrysaetos",
            0.92,
        )],
        true,
        ReviewState::HumanCorrected,
    );

    let (d_no_emb, b_no_emb) = make_bundle_pair(
        root,
        "TripA/IMG_0002.JPG",
        "b-no-emb",
        12,
        "IMG_0002",
        "TripA",
        1_730_000_020_000,
        Some("Everglades NP"),
        AssetCategory::Bird,
        "Mallard",
        RoutingTier::NeedsReview,
        0.55,
        vec![pred("11", "Wood Duck", "Wood_Duck", "Aix sponsa", 0.89)],
        false,
        ReviewState::None,
    );

    let (d_c1, b_c1) = make_bundle_pair(
        root,
        "TripA/IMG_0003.JPG",
        "b-change-1",
        13,
        "IMG_0003",
        "TripA",
        1_730_000_030_000,
        Some("Everglades NP"),
        AssetCategory::Bird,
        "Mallard",
        RoutingTier::NeedsReview,
        0.52,
        vec![pred(
            "12",
            "Northern Pintail",
            "Northern_Pintail",
            "Anas acuta",
            0.91,
        )],
        false,
        ReviewState::None,
    );

    let (d_c2, b_c2) = make_bundle_pair(
        root,
        "TripA/IMG_0004.JPG",
        "b-change-2",
        14,
        "IMG_0004",
        "TripA",
        1_730_000_040_000,
        Some("Everglades NP"),
        AssetCategory::Bird,
        "Mallard",
        RoutingTier::NeedsReview,
        0.50,
        vec![pred(
            "13",
            "Snow Goose",
            "Snow_Goose",
            "Anser caerulescens",
            0.90,
        )],
        false,
        ReviewState::None,
    );

    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("create db");
    db.record_run("run-1", root, root, false, r#"{"mode":"in-place"}"#)
        .expect("record run");
    db.record_bundles(
        "run-1",
        &[
            d_human.clone(),
            d_no_emb.clone(),
            d_c1.clone(),
            d_c2.clone(),
        ],
        &[b_human, b_no_emb, b_c1, b_c2],
    )
    .expect("record bundles");
    db.insert_bundle_decision(&d_human, &AssetCategory::Bird, Some(&valid_emb))
        .expect("emb human");
    db.insert_bundle_decision(&d_no_emb, &AssetCategory::Bird, None)
        .expect("no emb");
    db.insert_bundle_decision(&d_c1, &AssetCategory::Bird, Some(&valid_emb))
        .expect("emb c1");
    db.insert_bundle_decision(&d_c2, &AssetCategory::Bird, Some(&valid_emb))
        .expect("emb c2");
    db.complete_run("run-1").expect("complete run");
}

#[gpui::test]
fn test_review_diff_is_non_mutating_until_apply_and_preserves_human_overrides(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_review_diff_archive(tmp.path());

    let (window, mut vcx) = open_test_window(cx);
    let root = tmp.path().to_path_buf();
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");

    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            this.set_active_view(ActiveView::ReviewDiff, cx);
            this.load_review_diff_preview(cx);
        })
        .expect("load preview");
    wait_until(&mut vcx, window, |this| {
        !this.review_diff.is_loading && !this.review_diff.rows.is_empty()
    });

    // 1. Viewing the diff MUST NOT mutate SQLite.
    let db_after_preview = ManifestDb::open(&db_path).expect("open db");
    let before_map: HashMap<String, String> = db_after_preview
        .get_all_bundles(None)
        .expect("bundles")
        .into_iter()
        .map(|(d, _)| (d.bundle_id.clone(), d.assigned_species_slug().to_string()))
        .collect();
    assert_eq!(before_map["b-human"], "Bald_Eagle");
    assert_eq!(before_map["b-no-emb"], "Mallard");
    assert_eq!(before_map["b-change-1"], "Mallard");
    assert_eq!(before_map["b-change-2"], "Mallard");

    // 2. Check diff flags & badges.
    window
        .read_with(&vcx, |this, _cx| {
            let human = this
                .review_diff
                .rows
                .iter()
                .find(|r| r.bundle_id == "b-human")
                .expect("human row");
            assert!(human.is_human_reviewed);
            assert!(!human.changed);

            let no_emb = this
                .review_diff
                .rows
                .iter()
                .find(|r| r.bundle_id == "b-no-emb")
                .expect("no-emb row");
            assert!(no_emb.missing_embedding);
            assert!(!no_emb.changed);

            let c1 = this
                .review_diff
                .rows
                .iter()
                .find(|r| r.bundle_id == "b-change-1")
                .expect("c1");
            assert!(c1.changed);
            assert_eq!(c1.proposed_species_slug, "Northern_Pintail");

            let c2 = this
                .review_diff
                .rows
                .iter()
                .find(|r| r.bundle_id == "b-change-2")
                .expect("c2");
            assert!(c2.changed);
            assert_eq!(c2.proposed_species_slug, "Snow_Goose");

            assert!(this.review_diff.selected_to_apply.is_empty());
        })
        .expect("verify flags");

    // 3. Attempting to toggle human/no-emb rows must be ignored; toggle ONLY b-change-1.
    window
        .update(&mut vcx, |this, _w, cx| {
            this.review_diff.toggle_row("b-human");
            this.review_diff.toggle_row("b-no-emb");
            this.review_diff.toggle_row("b-change-1");
            assert_eq!(this.review_diff.selected_to_apply.len(), 1);
            assert!(this.review_diff.selected_to_apply.contains("b-change-1"));
            this.apply_review_diff_selected(cx);
        })
        .expect("apply selected");
    wait_until(&mut vcx, window, |this| {
        !this.review_diff.is_applying && this.review_diff.selected_to_apply.is_empty()
    });

    // 4. Verify ONLY b-change-1 changed in SQLite; others stayed untouched.
    let db_after_apply = ManifestDb::open(&db_path).expect("reopen db");
    let after_map: HashMap<String, String> = db_after_apply
        .get_all_bundles(None)
        .expect("bundles after")
        .into_iter()
        .map(|(d, _)| (d.bundle_id.clone(), d.assigned_species_slug().to_string()))
        .collect();
    assert_eq!(after_map["b-human"], "Bald_Eagle");
    assert_eq!(after_map["b-no-emb"], "Mallard");
    assert_eq!(after_map["b-change-1"], "Northern_Pintail");
    assert_eq!(after_map["b-change-2"], "Mallard");

    // 5. Dirty HTML root must be marked for debounced sync.
    window
        .read_with(&vcx, |this, _cx| {
            assert!(this.html_sync.is_dirty(&root));
        })
        .expect("verify dirty html");
}

#[gpui::test]
fn test_stale_review_diff_skips_conflicting_row_and_preserves_newer_override(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_review_diff_archive(tmp.path());
    let root = tmp.path().to_path_buf();
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");

    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            this.set_active_view(ActiveView::ReviewDiff, cx);
            this.load_review_diff_preview(cx);
        })
        .expect("load preview");
    wait_until(&mut vcx, window, |this| {
        !this.review_diff.is_loading && !this.review_diff.rows.is_empty()
    });

    // Select the stale proposal, then apply a newer human correction to the same bundle.
    window
        .update(&mut vcx, |this, _w, cx| {
            this.review_diff.toggle_row("b-change-1");
            assert!(this.review_diff.selected_to_apply.contains("b-change-1"));
            let snap = this.snapshot.clone().expect("snapshot");
            let pos = this
                .grid
                .filtered_indices
                .iter()
                .position(|&idx| snap.rows[idx].bundle_id == "b-change-1")
                .expect("b-change-1 visible");
            this.grid.select_single(pos, &snap);
            this.apply_species_correction("Bird", "Wood Duck", false, cx);
        })
        .expect("apply human correction");
    wait_until(&mut vcx, window, |this| this.undo_stack.len() == 1);
    window
        .read_with(&vcx, |this, _| {
            assert!(
                this.review_diff.selected_to_apply.is_empty(),
                "human edit must clear stale review diff selection"
            );
            assert!(this.review_diff.stale, "human edit must mark preview stale");
        })
        .expect("verify preview invalidation");

    // Simulate a stale UI that still submits the old selection (race with invalidation).
    window
        .update(&mut vcx, |this, _w, cx| {
            this.review_diff
                .selected_to_apply
                .insert("b-change-1".to_string());
            this.apply_review_diff_selected(cx);
        })
        .expect("apply stale selection");
    wait_until(&mut vcx, window, |this| {
        !this.review_diff.is_applying
            && this
                .review_diff
                .error
                .as_deref()
                .is_some_and(|e| e.to_lowercase().contains("changed since preview"))
    });

    window
        .read_with(&vcx, |this, _| {
            assert_eq!(
                this.undo_stack.len(),
                1,
                "skipped stale row must not push an undo entry"
            );
            assert!(
                !this.review_diff.selected_to_apply.contains("b-change-1"),
                "skipped row must be deselected"
            );
            let error = this
                .review_diff
                .error
                .as_deref()
                .expect("skip error")
                .to_lowercase();
            assert!(
                error.contains("skipped") && error.contains("changed since preview"),
                "UI must report skipped conflict: {error}"
            );
            let toast = this
                .toasts
                .iter()
                .find(|t| {
                    t.detail
                        .as_deref()
                        .is_some_and(|d| d.to_lowercase().contains("changed since preview"))
                        || t.message.to_lowercase().contains("skipped")
                })
                .expect("stale skip toast");
            assert!(
                toast.level == ToastLevel::Warning || toast.level == ToastLevel::Error,
                "skip toast should warn/error"
            );
            let row = this
                .review_diff
                .rows
                .iter()
                .find(|r| r.bundle_id == "b-change-1")
                .expect("row");
            assert_ne!(
                row.current_species_slug, "Northern_Pintail",
                "skipped row must not be marked applied"
            );
        })
        .expect("verify stale skip state");

    let db = ManifestDb::open(&db_path).expect("reopen db");
    let (live, _) = db
        .get_bundle_by_id("b-change-1")
        .expect("read bundle")
        .expect("bundle present");
    assert_eq!(
        live.assigned_species_slug(),
        "Wood_Duck",
        "newer human override must survive stale preview apply"
    );
    assert_eq!(live.review_state, ReviewState::HumanCorrected);
}

#[gpui::test]
fn test_review_diff_preview_completing_after_in_flight_edit_is_marked_stale(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_review_diff_archive(tmp.path());
    let root = tmp.path().to_path_buf();

    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    let version_before = window
        .read_with(&vcx, |this, _| this.review_diff_version())
        .expect("read version");

    window
        .update(&mut vcx, |this, _w, cx| {
            this.set_active_view(ActiveView::ReviewDiff, cx);
            this.load_review_diff_preview(cx);
            let version_after_start = this.review_diff_version();
            let snap = this.snapshot.clone().expect("snapshot");
            let pos = this
                .grid
                .filtered_indices
                .iter()
                .position(|&idx| snap.rows[idx].bundle_id == "b-change-1")
                .expect("b-change-1 visible");
            this.grid.select_single(pos, &snap);
            this.apply_species_correction("Bird", "Wood Duck", false, cx);
            assert!(
                this.review_diff_version() > version_after_start,
                "starting a human edit must bump the preview version"
            );
            assert!(this.review_diff_version() > version_before);
        })
        .expect("start preview then edit in flight");

    wait_until(&mut vcx, window, |this| {
        !this.review_diff.is_loading && !this.undo_stack.is_empty()
    });
    window
        .read_with(&vcx, |this, _| {
            assert!(
                this.review_diff.stale,
                "preview computed before an in-flight human edit must be flagged stale"
            );
            assert!(
                this.review_diff.selected_to_apply.is_empty(),
                "stale in-flight preview must not leave selections active"
            );
        })
        .expect("verify race preview stale");
}

#[gpui::test]
fn test_review_diff_apply_failure_leaves_html_sync_clean(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_review_diff_archive(tmp.path());
    let root = tmp.path().to_path_buf();
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");

    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            this.set_active_view(ActiveView::ReviewDiff, cx);
            this.load_review_diff_preview(cx);
        })
        .expect("load preview");
    wait_until(&mut vcx, window, |this| {
        !this.review_diff.is_loading && !this.review_diff.rows.is_empty()
    });
    window
        .update(&mut vcx, |this, _w, _cx| {
            this.review_diff.toggle_row("b-change-1");
            assert!(this.review_diff.selected_to_apply.contains("b-change-1"));
        })
        .expect("select diff row");

    corrupt_manifest_files(&db_path);
    window
        .update(&mut vcx, |this, _w, cx| {
            this.toasts.clear();
            this.apply_review_diff_selected(cx);
        })
        .expect("apply failing review diff");
    wait_until(&mut vcx, window, |this| {
        !this.review_diff.is_applying && this.review_diff.error.is_some()
    });
    window
        .read_with(&vcx, |this, _| {
            assert!(
                !this.html_sync.is_dirty(&root),
                "failed review diff apply must not leave root dirty"
            );
            assert!(this.undo_stack.is_empty());
            assert!(
                !this.toasts.iter().any(|t| t.level == ToastLevel::Success),
                "failed apply must not emit success toast"
            );
        })
        .expect("verify failed review diff dirty state");
}

#[gpui::test]
fn test_location_single_and_bulk_write_through(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let parent_root = tmp.path().join("Parent");
    let child_root = parent_root.join("TripA");
    let img_path = child_root.join("Morning/IMG_0001.JPG");
    write_image(&img_path, 90, 140, 200);

    let (d_child, b_child) = make_bundle_pair(
        &child_root,
        "Morning/IMG_0001.JPG",
        "loc-1",
        101,
        "IMG_0001",
        "TripA",
        1_730_000_010_000,
        None,
        AssetCategory::Bird,
        "Bald_Eagle",
        RoutingTier::ConfirmedSpecies,
        0.92,
        vec![pred(
            "1",
            "Bald Eagle",
            "Bald_Eagle",
            "Haliaeetus leucocephalus",
            0.92,
        )],
        false,
        ReviewState::None,
    );
    let mut b_parent = b_child.clone();
    b_parent.relative_path = Some(PathBuf::from("TripA/Morning/IMG_0001.JPG"));

    let child_db_path = child_root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let child_db = ManifestDb::open_or_create(&child_db_path).expect("child db");
    child_db
        .record_run(
            "child-run-1",
            &child_root,
            &child_root,
            false,
            r#"{"mode":"in-place"}"#,
        )
        .expect("child run");
    child_db
        .record_bundles("child-run-1", std::slice::from_ref(&d_child), &[b_child])
        .expect("save child");
    child_db.complete_run("child-run-1").expect("finish child");

    let parent_db_path = resolve_manifest_db_path(
        None,
        None,
        Some(&parent_root),
        Some(OrganizationMode::InPlace),
    );
    let parent_db = ManifestDb::open_or_create(&parent_db_path).expect("parent db");
    parent_db
        .record_run(
            "parent-run-1",
            &parent_root,
            &parent_root,
            false,
            r#"{"mode":"in-place"}"#,
        )
        .expect("parent run");
    parent_db
        .record_bundles("parent-run-1", &[d_child], &[b_parent])
        .expect("save parent");
    parent_db
        .record_child_sync(&ChildSyncRecord {
            child_rel_path: "TripA".to_string(),
            manifest_path: child_db_path.to_string_lossy().to_string(),
            child_last_run_id: "child-run-1".to_string(),
            imported_at: "2026-12-31T00:00:00Z".to_string(),
            bundle_count: 1,
            deep_mtime_secs: 100,
        })
        .expect("record child sync");
    parent_db
        .complete_run("parent-run-1")
        .expect("finish parent");

    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| {
            this.open_archive(parent_root.clone(), cx);
        })
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            this.set_active_view(ActiveView::Locations, cx);
            this.locations.tab = LocationTab::BulkSubdirectories;
            this.apply_location_override(
                "TripA/Morning".to_string(),
                None,
                "28.5383, -81.3792".to_string(),
                cx,
            );
        })
        .expect("apply subdir location");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    window
        .read_with(&vcx, |this, _cx| {
            assert_eq!(this.locations.error, None, "subdir location error");
            assert!(
                this.snapshot
                    .as_ref()
                    .is_some_and(|s| s.directory_locations.contains_key("TripA/Morning")),
                "snapshot should contain TripA/Morning location"
            );
        })
        .expect("check subdir location");

    // Verify subdirectory override synced to both child and parent SQLite manifests.
    let p_db = ManifestDb::open(&parent_db_path).expect("reopen parent");
    let c_db = ManifestDb::open(&child_db_path).expect("reopen child");
    assert!(
        p_db.get_directory_location("TripA/Morning")
            .expect("parent dir loc")
            .is_some(),
        "parent manifest should record TripA/Morning location"
    );
    assert!(
        c_db.get_directory_location("Morning")
            .expect("child dir loc")
            .is_some(),
        "child manifest should record Morning location"
    );

    // Apply single-bundle location override.
    window
        .update(&mut vcx, |this, _w, cx| {
            this.locations.tab = LocationTab::Target;
            this.apply_location_override(
                "TripA".to_string(),
                Some("loc-1".to_string()),
                "https://www.google.com/maps/@44.4280,-110.5885,12z".to_string(),
                cx,
            );
        })
        .expect("apply bundle location");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    window
        .read_with(&vcx, |this, _cx| {
            assert_eq!(this.locations.error, None, "bundle location error");
            assert!(
                this.snapshot
                    .as_ref()
                    .is_some_and(|s| s.bundle_locations.contains_key("loc-1")),
                "snapshot should contain loc-1 bundle location"
            );
        })
        .expect("check bundle location");

    let p_bundle_loc = p_db
        .get_bundle_location("loc-1")
        .expect("parent bundle loc")
        .expect("present in parent");
    let c_bundle_loc = c_db
        .get_bundle_location("loc-1")
        .expect("child bundle loc")
        .expect("present in child");
    assert_eq!(p_bundle_loc.name, c_bundle_loc.name);

    window
        .read_with(&vcx, |this, _cx| {
            assert!(this.html_sync.is_dirty(&parent_root));
            assert!(this.html_sync.is_dirty(&child_root));
        })
        .expect("verify dirty roots");
}

#[gpui::test]
fn test_location_single_edit_undo_restores_db_and_snapshot(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    seed_location_archive(
        &root,
        &[SeedLocationRow {
            rel: "TripA/IMG_0001.JPG",
            bundle_id: "undo-single",
            trip: "TripA",
            initial_location: Some("Everglades NP"),
            gps: None,
        }],
    );
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    let (initial_name, initial_source) = window
        .read_with(&vcx, |this, _| {
            let row = this
                .snapshot
                .as_ref()
                .expect("snapshot")
                .rows
                .iter()
                .find(|r| r.bundle_id == "undo-single")
                .expect("row");
            (row.location_name.clone(), row.location_source.clone())
        })
        .expect("read initial row");
    assert_eq!(initial_name.as_deref(), Some("Everglades NP"));
    assert_eq!(initial_source, None);

    window
        .update(&mut vcx, |this, _w, cx| {
            this.locations.tab = LocationTab::Target;
            this.apply_location_override(
                "TripA".to_string(),
                Some("undo-single".to_string()),
                "28.5383, -81.3792".to_string(),
                cx,
            );
        })
        .expect("apply location");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    let edited_name = window
        .read_with(&vcx, |this, _| {
            assert_eq!(this.locations.error, None);
            assert_eq!(this.undo_stack.len(), 1);
            assert_eq!(this.undo_stack[0].locations.len(), 1);
            let snap = this.snapshot.as_ref().expect("snapshot");
            let loc = snap
                .bundle_locations
                .get("undo-single")
                .expect("snapshot override");
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "undo-single")
                .expect("row");
            assert_eq!(row.location_name.as_deref(), Some(loc.name.as_str()));
            assert!(
                this.locations.status_message.is_some(),
                "location apply must populate status message"
            );
            assert!(
                this.locations.resolved_preview.is_some(),
                "location apply must populate resolved preview"
            );
            loc.name.clone()
        })
        .expect("read edited state");
    {
        let db = ManifestDb::open(&db_path).expect("reopen db");
        assert_eq!(
            db.get_bundle_location("undo-single")
                .expect("db loc")
                .expect("present")
                .name,
            edited_name
        );
    }

    window
        .update(&mut vcx, |this, _w, cx| this.undo_last_edit(cx))
        .expect("undo location");
    wait_until(&mut vcx, window, |this| {
        this.undo_stack.is_empty()
            && this
                .snapshot
                .as_ref()
                .is_some_and(|s| !s.bundle_locations.contains_key("undo-single"))
    });
    window
        .read_with(&vcx, |this, _| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "undo-single")
                .expect("row");
            assert_eq!(row.location_name, initial_name);
            assert_eq!(row.location_source, initial_source);
            assert!(snap.bundle_locations.is_empty());
            assert!(snap.directory_locations.is_empty());
            assert!(
                this.locations.status_message.is_none(),
                "location undo must clear stale status message"
            );
            assert!(
                this.locations.resolved_preview.is_none(),
                "location undo must clear stale resolved preview"
            );
        })
        .expect("read restored state");
    let db = ManifestDb::open(&db_path).expect("reopen db");
    assert_eq!(db.get_bundle_location("undo-single").expect("db loc"), None);
}

#[gpui::test]
fn test_location_batch_edit_undo_restores_db_and_snapshot(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    seed_location_archive(
        &root,
        &[
            SeedLocationRow {
                rel: "TripA/IMG_0001.JPG",
                bundle_id: "batch-1",
                trip: "TripA",
                initial_location: Some("Everglades NP"),
                gps: None,
            },
            SeedLocationRow {
                rel: "TripA/IMG_0002.JPG",
                bundle_id: "batch-2",
                trip: "TripA",
                initial_location: Some("Seed Fallback"),
                gps: None,
            },
        ],
    );
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let prior = ResolvedLocation {
        name: "Prior Spot".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.9,
        longitude: 77.5,
        source: "override".to_string(),
    };
    {
        let db = ManifestDb::open(&db_path).expect("open db");
        db.set_bundle_location("batch-2", &prior)
            .expect("seed prior override");
    }

    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    let initial_rows = window
        .read_with(&vcx, |this, _| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let read = |id: &str| {
                let row = snap.rows.iter().find(|r| r.bundle_id == id).expect("row");
                (row.location_name.clone(), row.location_source.clone())
            };
            (read("batch-1"), read("batch-2"))
        })
        .expect("read initial rows");
    assert_eq!(initial_rows.0 .0.as_deref(), Some("Everglades NP"));
    assert_eq!(initial_rows.1 .0.as_deref(), Some("Prior Spot"));

    window
        .update(&mut vcx, |this, _w, cx| {
            this.apply_location_override_batch(
                vec![
                    ("TripA".to_string(), "batch-1".to_string()),
                    ("TripA".to_string(), "batch-2".to_string()),
                ],
                "28.5383, -81.3792".to_string(),
                cx,
            );
        })
        .expect("apply batch");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    window
        .read_with(&vcx, |this, _| {
            assert_eq!(this.locations.error, None);
            assert_eq!(this.undo_stack.len(), 1);
            assert_eq!(this.undo_stack[0].len(), 2);
            assert_eq!(this.undo_stack[0].locations.len(), 2);
            let snap = this.snapshot.as_ref().expect("snapshot");
            assert!(snap.bundle_locations.contains_key("batch-1"));
            assert!(snap.bundle_locations.contains_key("batch-2"));
        })
        .expect("read batch edited state");

    window
        .update(&mut vcx, |this, _w, cx| this.undo_last_edit(cx))
        .expect("undo batch");
    wait_until(&mut vcx, window, |this| {
        this.undo_stack.is_empty()
            && this.snapshot.as_ref().is_some_and(|s| {
                !s.bundle_locations.contains_key("batch-1")
                    && s.bundle_locations
                        .get("batch-2")
                        .is_some_and(|l| l.name == "Prior Spot")
            })
    });
    window
        .read_with(&vcx, |this, _| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let read = |id: &str| {
                let row = snap.rows.iter().find(|r| r.bundle_id == id).expect("row");
                (row.location_name.clone(), row.location_source.clone())
            };
            assert_eq!(read("batch-1"), initial_rows.0);
            assert_eq!(read("batch-2"), initial_rows.1);
        })
        .expect("read restored batch rows");
    let db = ManifestDb::open(&db_path).expect("reopen db");
    assert_eq!(db.get_bundle_location("batch-1").expect("db loc"), None);
    assert_eq!(
        db.get_bundle_location("batch-2").expect("db loc"),
        Some(prior)
    );
}

#[gpui::test]
fn test_rollup_location_edit_and_undo_restores_child_and_parent(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let parent_root = tmp.path().join("Parent");
    let (child_db_path, parent_db_path, _child_root) =
        seed_rollup_location_archive(&parent_root, "TripA", "roll-undo");

    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| {
            this.open_archive(parent_root.clone(), cx);
        })
        .expect("open parent archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            this.apply_location_override(
                "TripA".to_string(),
                Some("roll-undo".to_string()),
                "28.5383, -81.3792".to_string(),
                cx,
            );
        })
        .expect("apply rollup bundle location");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    {
        let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
        let child_db = ManifestDb::open(&child_db_path).expect("open child db");
        assert!(parent_db
            .get_bundle_location("roll-undo")
            .expect("parent loc")
            .is_some());
        assert!(child_db
            .get_bundle_location("roll-undo")
            .expect("child loc")
            .is_some());
    }
    window
        .update(&mut vcx, |this, _w, cx| this.undo_last_edit(cx))
        .expect("undo rollup bundle location");
    wait_until(&mut vcx, window, |this| {
        this.undo_stack.is_empty()
            && this
                .snapshot
                .as_ref()
                .is_some_and(|s| !s.bundle_locations.contains_key("roll-undo"))
    });
    {
        let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
        let child_db = ManifestDb::open(&child_db_path).expect("open child db");
        assert_eq!(
            parent_db
                .get_bundle_location("roll-undo")
                .expect("parent loc"),
            None
        );
        assert_eq!(
            child_db
                .get_bundle_location("roll-undo")
                .expect("child loc"),
            None
        );
    }

    window
        .update(&mut vcx, |this, _w, cx| {
            this.apply_location_override(
                "TripA".to_string(),
                None,
                "44.4280, -110.5885".to_string(),
                cx,
            );
        })
        .expect("apply rollup directory location");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    window
        .read_with(&vcx, |this, _| {
            assert_eq!(this.locations.error, None);
            let snap = this.snapshot.as_ref().expect("snapshot");
            let dir_loc = snap
                .directory_locations
                .get("TripA")
                .expect("rollup directory override");
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "roll-undo")
                .expect("row");
            assert_eq!(row.location_name.as_deref(), Some(dir_loc.name.as_str()));
        })
        .expect("read rollup directory state");
    {
        let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
        let child_db = ManifestDb::open(&child_db_path).expect("open child db");
        assert!(parent_db
            .get_directory_location("TripA")
            .expect("parent dir")
            .is_some());
        assert!(child_db
            .get_directory_location(".")
            .expect("child dir")
            .is_some());
    }
    window
        .update(&mut vcx, |this, _w, cx| this.undo_last_edit(cx))
        .expect("undo rollup directory location");
    wait_until(&mut vcx, window, |this| {
        this.undo_stack.is_empty()
            && this
                .snapshot
                .as_ref()
                .is_some_and(|s| !s.directory_locations.contains_key("TripA"))
    });
    {
        let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
        let child_db = ManifestDb::open(&child_db_path).expect("open child db");
        assert_eq!(
            parent_db
                .get_directory_location("TripA")
                .expect("parent dir"),
            None
        );
        assert_eq!(
            child_db.get_directory_location(".").expect("child dir"),
            None
        );
    }
    window
        .read_with(&vcx, |this, _| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "roll-undo")
                .expect("row");
            assert_eq!(row.location_name, None);
            assert_eq!(row.location_source, None);
        })
        .expect("read final rollup row");
}

#[gpui::test]
fn test_partial_location_undo_does_not_revert_failed_trip_rows(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let parent_root = tmp.path().join("Parent");
    let (child_dbs, _parent_db_path) = seed_multi_rollup_location_archive(
        &parent_root,
        &[("TripA", "roll-a"), ("TripB", "roll-b")],
    );

    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| {
            this.open_archive(parent_root.clone(), cx);
        })
        .expect("open parent archive");
    wait_until(&mut vcx, window, |this| {
        this.snapshot
            .as_ref()
            .is_some_and(|snap| snap.rows.len() == 2)
    });

    window
        .update(&mut vcx, |this, _w, cx| {
            this.apply_location_override_directories(
                vec!["TripA".to_string(), "TripB".to_string()],
                "28.5383, -81.3792".to_string(),
                cx,
            );
        })
        .expect("apply directory locations");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    let applied_name = window
        .read_with(&vcx, |this, _| {
            assert_eq!(this.locations.error, None);
            assert_eq!(this.undo_stack.len(), 1);
            let snap = this.snapshot.as_ref().expect("snapshot");
            assert!(snap.directory_locations.contains_key("TripA"));
            assert!(snap.directory_locations.contains_key("TripB"));
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "roll-a")
                .expect("roll-a row");
            let name = row.location_name.clone().expect("applied location name");
            assert!(snap
                .rows
                .iter()
                .all(|r| r.location_name.as_deref() == Some(name.as_str())));
            name
        })
        .expect("read applied location state");

    corrupt_manifest_files(&child_dbs[1]);

    window
        .update(&mut vcx, |this, _w, cx| this.undo_last_edit(cx))
        .expect("undo partial location batch");
    wait_until(&mut vcx, window, |this| {
        this.undo_stack.is_empty()
            && this.toasts.iter().any(|toast| {
                toast.level == ToastLevel::Error && toast.message.contains("Undo failed")
            })
    });

    window
        .read_with(&vcx, |this, _| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let row_a = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "roll-a")
                .expect("roll-a row");
            let row_b = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "roll-b")
                .expect("roll-b row");
            assert_eq!(
                row_a.location_name, None,
                "successfully reverted TripA row must restore its prior location"
            );
            assert_eq!(
                row_b.location_name.as_deref(),
                Some(applied_name.as_str()),
                "failed TripB row must keep the applied location instead of being mis-reverted"
            );
            assert!(snap.directory_locations.contains_key("TripB"));
        })
        .expect("verify partial undo display");
}

#[gpui::test]
fn test_location_undo_failure_surfaces_error(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    seed_location_archive(
        &root,
        &[SeedLocationRow {
            rel: "TripA/IMG_0001.JPG",
            bundle_id: "undo-fail",
            trip: "TripA",
            initial_location: Some("Everglades NP"),
            gps: None,
        }],
    );
    let manifest_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            this.apply_location_override(
                "TripA".to_string(),
                Some("undo-fail".to_string()),
                "28.5383, -81.3792".to_string(),
                cx,
            );
        })
        .expect("apply location");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    corrupt_manifest_files(&manifest_path);

    window
        .update(&mut vcx, |this, _w, cx| this.undo_last_edit(cx))
        .expect("trigger failing undo");
    wait_until(&mut vcx, window, |this| {
        this.toasts
            .iter()
            .any(|t| t.level == ToastLevel::Error && t.message.contains("Undo failed"))
    });
    window
        .read_with(&vcx, |this, _| {
            assert!(
                this.locations
                    .error
                    .as_deref()
                    .is_some_and(|e| e.to_lowercase().contains("undo")),
                "locations error should surface undo failure: {:?}",
                this.locations.error
            );
            assert!(
                !this
                    .toasts
                    .iter()
                    .any(|t| t.level == ToastLevel::Success && t.message.contains("Undid")),
                "failed undo must not emit a success toast"
            );
            assert!(this.undo_stack.is_empty());
        })
        .expect("verify undo failure UI");
}

#[gpui::test]
fn test_location_override_optimistic_display_respects_exif_gps(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    seed_location_archive(
        &root,
        &[
            SeedLocationRow {
                rel: "TripA/IMG_EXIF.JPG",
                bundle_id: "exif-1",
                trip: "TripA",
                initial_location: Some("Exif Spot"),
                gps: Some(GpsCoordinate {
                    latitude: 12.9716,
                    longitude: 77.5946,
                    source: LocationSource::ExifGps,
                }),
            },
            SeedLocationRow {
                rel: "TripA/IMG_NORMAL.JPG",
                bundle_id: "normal-1",
                trip: "TripA",
                initial_location: Some("Everglades NP"),
                gps: None,
            },
        ],
    );
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    let initial_normal = window
        .read_with(&vcx, |this, _| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let exif = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "exif-1")
                .expect("row");
            assert_eq!(exif.location_name.as_deref(), Some("Exif Spot"));
            assert_eq!(exif.location_source.as_deref(), Some("ExifGps"));
            let normal = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "normal-1")
                .expect("row");
            (normal.location_name.clone(), normal.location_source.clone())
        })
        .expect("read initial exif/normal rows");
    assert_eq!(initial_normal.0.as_deref(), Some("Everglades NP"));
    assert_eq!(initial_normal.1, None);

    window
        .update(&mut vcx, |this, _w, cx| {
            this.apply_location_override(
                "TripA".to_string(),
                Some("exif-1".to_string()),
                "28.5383, -81.3792".to_string(),
                cx,
            );
        })
        .expect("apply exif row override");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    window
        .read_with(&vcx, |this, _| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let exif = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "exif-1")
                .expect("row");
            assert_eq!(exif.location_name.as_deref(), Some("Exif Spot"));
            assert_eq!(exif.location_source.as_deref(), Some("ExifGps"));
            assert!(snap.bundle_locations.contains_key("exif-1"));
        })
        .expect("verify exif optimistic display");
    {
        let db = ManifestDb::open(&db_path).expect("open db");
        assert!(db.get_bundle_location("exif-1").expect("db loc").is_some());
    }
    window
        .update(&mut vcx, |this, _w, cx| this.undo_last_edit(cx))
        .expect("undo exif single override");
    wait_until(&mut vcx, window, |this| {
        this.undo_stack.is_empty()
            && this
                .snapshot
                .as_ref()
                .is_some_and(|s| !s.bundle_locations.contains_key("exif-1"))
    });
    window
        .read_with(&vcx, |this, _| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let exif = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "exif-1")
                .expect("row");
            assert_eq!(exif.location_name.as_deref(), Some("Exif Spot"));
            assert_eq!(exif.location_source.as_deref(), Some("ExifGps"));
        })
        .expect("verify exif after undo");

    window
        .update(&mut vcx, |this, _w, cx| {
            this.apply_location_override_batch(
                vec![
                    ("TripA".to_string(), "exif-1".to_string()),
                    ("TripA".to_string(), "normal-1".to_string()),
                ],
                "28.5383, -81.3792".to_string(),
                cx,
            );
        })
        .expect("apply exif/normal batch");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    let edited_normal = window
        .read_with(&vcx, |this, _| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let exif = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "exif-1")
                .expect("row");
            assert_eq!(exif.location_name.as_deref(), Some("Exif Spot"));
            assert_eq!(exif.location_source.as_deref(), Some("ExifGps"));
            let normal_loc = snap
                .bundle_locations
                .get("normal-1")
                .expect("normal override");
            let normal = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "normal-1")
                .expect("row");
            assert_eq!(
                normal.location_name.as_deref(),
                Some(normal_loc.name.as_str())
            );
            normal_loc.name.clone()
        })
        .expect("verify exif/normal batch display");
    assert!(
        !edited_normal.is_empty(),
        "normal row should display the resolved override"
    );
    {
        let db = ManifestDb::open(&db_path).expect("open db");
        assert!(db
            .get_bundle_location("exif-1")
            .expect("db exif loc")
            .is_some());
        assert!(db
            .get_bundle_location("normal-1")
            .expect("db normal loc")
            .is_some());
    }
    window
        .update(&mut vcx, |this, _w, cx| this.undo_last_edit(cx))
        .expect("undo exif/normal batch");
    wait_until(&mut vcx, window, |this| {
        this.undo_stack.is_empty()
            && this.snapshot.as_ref().is_some_and(|s| {
                !s.bundle_locations.contains_key("exif-1")
                    && !s.bundle_locations.contains_key("normal-1")
            })
    });
    window
        .read_with(&vcx, |this, _| {
            let snap = this.snapshot.as_ref().expect("snapshot");
            let exif = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "exif-1")
                .expect("row");
            assert_eq!(exif.location_name.as_deref(), Some("Exif Spot"));
            assert_eq!(exif.location_source.as_deref(), Some("ExifGps"));
            let normal = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "normal-1")
                .expect("row");
            assert_eq!(normal.location_name, initial_normal.0);
            assert_eq!(normal.location_source, initial_normal.1);
        })
        .expect("verify exif/normal after undo");
    let db = ManifestDb::open(&db_path).expect("open db");
    assert_eq!(db.get_bundle_location("exif-1").expect("db exif loc"), None);
    assert_eq!(
        db.get_bundle_location("normal-1").expect("db normal loc"),
        None
    );
}

#[gpui::test]
fn test_whole_trip_location_nested_archive_resolves(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    seed_location_archive(
        &root,
        &[SeedLocationRow {
            rel: "MyTrip/Day1/IMG_0001.JPG",
            bundle_id: "nested-1",
            trip: "MyTrip",
            initial_location: None,
            gps: None,
        }],
    );
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            this.locations.target_scope = LocationTargetScope::WholeTrip;
            this.apply_location_from_current_scope("28.5383, -81.3792".to_string(), cx);
        })
        .expect("apply whole trip");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    let resolved_name = window
        .read_with(&vcx, |this, _| {
            assert_eq!(this.locations.error, None);
            let snap = this.snapshot.as_ref().expect("snapshot");
            let loc = snap
                .directory_locations
                .get("MyTrip")
                .expect("MyTrip directory override in snapshot");
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "nested-1")
                .expect("row");
            assert_eq!(row.location_name.as_deref(), Some(loc.name.as_str()));
            loc.name.clone()
        })
        .expect("read nested whole trip state");
    let db = ManifestDb::open(&db_path).expect("open db");
    assert_eq!(
        db.get_directory_location("MyTrip")
            .expect("db dir")
            .expect("present")
            .name,
        resolved_name
    );
    let (_, bundle) = db
        .get_bundle_by_id("nested-1")
        .expect("query bundle")
        .expect("bundle exists");
    let bundle_locs = db.get_all_bundle_locations().expect("bundle locs");
    let dir_locs = db.get_all_directory_locations().expect("dir locs");
    let mut resolved_bundle = bundle;
    apply_location_precedence_cached(&mut resolved_bundle, &bundle_locs, &dir_locs);
    assert_eq!(
        resolved_bundle.resolved_location_name.as_deref(),
        Some(resolved_name.as_str())
    );
    assert_eq!(
        resolved_bundle.gps_coords.map(|g| g.source),
        Some(LocationSource::TripFolderGazetteer)
    );
}

#[gpui::test]
fn test_whole_trip_location_parent_rollup_writes_through_and_resolves(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let parent_root = tmp.path().join("Parent");
    let (child_db_path, parent_db_path, _child_root) =
        seed_rollup_location_archive(&parent_root, "TripA", "roll-whole");
    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| {
            this.open_archive(parent_root.clone(), cx);
        })
        .expect("open parent archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            this.locations.target_scope = LocationTargetScope::WholeTrip;
            this.apply_location_from_current_scope("28.5383, -81.3792".to_string(), cx);
        })
        .expect("apply whole trip rollup");
    wait_until(&mut vcx, window, |this| !this.locations.is_applying);
    let resolved_name = window
        .read_with(&vcx, |this, _| {
            assert_eq!(this.locations.error, None);
            let snap = this.snapshot.as_ref().expect("snapshot");
            let loc = snap
                .directory_locations
                .get("TripA")
                .expect("TripA directory override in snapshot");
            let row = snap
                .rows
                .iter()
                .find(|r| r.bundle_id == "roll-whole")
                .expect("row");
            assert_eq!(row.location_name.as_deref(), Some(loc.name.as_str()));
            loc.name.clone()
        })
        .expect("read rollup whole trip state");

    let parent_db = ManifestDb::open(&parent_db_path).expect("open parent db");
    let child_db = ManifestDb::open(&child_db_path).expect("open child db");
    let parent_loc = parent_db
        .get_directory_location("TripA")
        .expect("parent dir")
        .expect("parent dir present");
    let child_loc = child_db
        .get_directory_location(".")
        .expect("child dir")
        .expect("child dir present");
    assert_eq!(parent_loc.name, resolved_name);
    assert_eq!(child_loc.name, resolved_name);

    let (_, parent_bundle) = parent_db
        .get_bundle_by_id("roll-whole")
        .expect("parent bundle")
        .expect("present");
    let mut resolved_parent = parent_bundle;
    apply_location_precedence_cached(
        &mut resolved_parent,
        &parent_db
            .get_all_bundle_locations()
            .expect("parent bundle locs"),
        &parent_db
            .get_all_directory_locations()
            .expect("parent dir locs"),
    );
    assert_eq!(
        resolved_parent.resolved_location_name.as_deref(),
        Some(resolved_name.as_str())
    );

    let (_, child_bundle) = child_db
        .get_bundle_by_id("roll-whole")
        .expect("child bundle")
        .expect("present");
    let mut resolved_child = child_bundle;
    apply_location_precedence_cached(
        &mut resolved_child,
        &child_db
            .get_all_bundle_locations()
            .expect("child bundle locs"),
        &child_db
            .get_all_directory_locations()
            .expect("child dir locs"),
    );
    assert_eq!(
        resolved_child.resolved_location_name.as_deref(),
        Some(resolved_name.as_str())
    );

    window
        .update(&mut vcx, |this, _w, cx| this.undo_last_edit(cx))
        .expect("undo whole trip rollup");
    wait_until(&mut vcx, window, |this| {
        this.undo_stack.is_empty()
            && this
                .snapshot
                .as_ref()
                .is_some_and(|s| !s.directory_locations.contains_key("TripA"))
    });
    assert_eq!(
        parent_db
            .get_directory_location("TripA")
            .expect("parent dir after undo"),
        None
    );
    assert_eq!(
        child_db
            .get_directory_location(".")
            .expect("child dir after undo"),
        None
    );
}

#[gpui::test]
fn test_whole_trip_location_empty_target_surfaces_error(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("create db");
    db.record_run("run-empty", &root, &root, false, r#"{"mode":"in-place"}"#)
        .expect("record run");
    db.complete_run("run-empty").expect("complete run");
    drop(db);

    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root, cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());
    window
        .update(&mut vcx, |this, _w, cx| {
            this.toasts.clear();
            this.locations.target_scope = LocationTargetScope::WholeTrip;
            this.apply_location_from_current_scope("28.5383, -81.3792".to_string(), cx);
        })
        .expect("apply empty whole trip");
    wait_until(&mut vcx, window, |this| this.locations.error.is_some());
    window
        .read_with(&vcx, |this, _| {
            assert!(
                this.locations
                    .error
                    .as_deref()
                    .is_some_and(|e| !e.is_empty()),
                "empty whole-trip target must surface an error"
            );
            assert!(
                !this.toasts.iter().any(|t| t.level == ToastLevel::Success),
                "empty whole-trip target must never emit a success toast"
            );
            assert!(this.undo_stack.is_empty());
        })
        .expect("verify empty whole trip error");
}

#[gpui::test]
fn test_location_write_failure_leaves_html_sync_clean(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    seed_location_archive(
        &root,
        &[SeedLocationRow {
            rel: "TripA/IMG_0001.JPG",
            bundle_id: "fail-dirty",
            trip: "TripA",
            initial_location: Some("Everglades NP"),
            gps: None,
        }],
    );
    let manifest_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());
    assert!(!window
        .read_with(&vcx, |this, _| this.html_sync.is_dirty(&root))
        .expect("initial dirty state"));

    corrupt_manifest_files(&manifest_path);
    window
        .update(&mut vcx, |this, _w, cx| {
            this.toasts.clear();
            this.apply_location_override(
                "TripA".to_string(),
                Some("fail-dirty".to_string()),
                "28.5383, -81.3792".to_string(),
                cx,
            );
        })
        .expect("apply failing location");
    wait_until(&mut vcx, window, |this| {
        !this.locations.is_applying && this.locations.error.is_some()
    });
    window
        .read_with(&vcx, |this, _| {
            assert!(
                !this.html_sync.is_dirty(&root),
                "failed single location write must not mark archive dirty"
            );
            assert!(
                this.toasts.iter().any(|t| t.level == ToastLevel::Error
                    && t.message.contains("Failed to save location")),
                "failed location write must surface an error toast"
            );
            assert!(
                !this.toasts.iter().any(|t| t.level == ToastLevel::Success),
                "failed location write must not emit a success toast"
            );
            assert!(this.undo_stack.is_empty());
        })
        .expect("verify failed single location state");

    window
        .update(&mut vcx, |this, _w, cx| {
            this.toasts.clear();
            this.locations.error = None;
            this.apply_location_override_batch(
                vec![("TripA".to_string(), "fail-dirty".to_string())],
                "28.5383, -81.3792".to_string(),
                cx,
            );
        })
        .expect("apply failing location batch");
    wait_until(&mut vcx, window, |this| {
        !this.locations.is_applying && this.locations.error.is_some()
    });
    window
        .read_with(&vcx, |this, _| {
            assert!(
                !this.html_sync.is_dirty(&root),
                "failed batch location write must not mark archive dirty"
            );
            assert!(
                !this.toasts.iter().any(|t| t.level == ToastLevel::Success),
                "failed batch location write must not emit a success toast"
            );
            assert!(this.undo_stack.is_empty());
        })
        .expect("verify failed batch location state");
}

#[gpui::test]
fn test_evicted_files_hydrate_updates_progress_and_supports_cancel(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().to_path_buf();
    let mut paths = Vec::new();
    for i in 0..4 {
        let p = root.join(format!("TripA/IMG_000{i}.JPG"));
        write_image(&p, 100, 120, 140);
        paths.push(p);
    }

    let (window, mut vcx) = open_test_window(cx);

    // Run hydration across local files and verify progress/stats completion.
    window
        .update(&mut vcx, |this, _w, cx| {
            this.start_hydrate_paths(paths.clone(), false, cx);
            assert!(
                this.active_job.is_some(),
                "active_job should be set while hydrating"
            );
        })
        .expect("start hydrate");
    wait_until(&mut vcx, window, |this| {
        !this.evicted.is_hydrating && this.evicted.last_stats.is_some()
    });
    window
        .read_with(&vcx, |this, _cx| {
            let stats = this.evicted.last_stats.as_ref().expect("hydration stats");
            assert_eq!(stats.hydrated, 4);
            assert_eq!(stats.failed, 0);
            assert!(!stats.cancelled);
            assert!(this.active_job.is_none());
        })
        .expect("verify hydrated stats");

    // Verify cooperative cancellation via CancelToken immediately stops hydration.
    window
        .update(&mut vcx, |this, _w, cx| {
            this.start_hydrate_paths(paths, true, cx);
            assert!(this.active_job.is_some());
            this.cancel_active_job(cx);
        })
        .expect("start cancelled hydrate");
    wait_until(&mut vcx, window, |this| !this.evicted.is_hydrating);
    window
        .read_with(&vcx, |this, _cx| {
            let stats = this.evicted.last_stats.as_ref().expect("cancelled stats");
            assert!(stats.cancelled, "expected cancelled == true");
            assert_eq!(stats.hydrated, 0);
            assert!(this.active_job.is_none());
        })
        .expect("verify cancelled stats");
}

#[gpui::test]
fn test_toggle_lazy_load_evicted_flips_mode_and_clears_negative_cache(cx: &mut TestAppContext) {
    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| {
            assert!(!this.grid.lazy_load_evicted);
            this.toggle_lazy_load_evicted(cx);
            assert!(this.grid.lazy_load_evicted);
            this.toggle_lazy_load_evicted(cx);
            assert!(!this.grid.lazy_load_evicted);
        })
        .expect("toggle lazy_load_evicted");
}

#[gpui::test]
fn test_handle_grid_card_double_click_ignores_local_and_triggers_for_evicted(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let img_local = root.join("local.jpg");
    let img_evicted = root.join("evicted.jpg");
    write_image(&img_local, 10, 20, 30);
    write_image(&img_evicted, 40, 50, 60);

    let db_path = resolve_manifest_db_path(None, None, Some(root), Some(OrganizationMode::InPlace));
    let db = ManifestDb::open_or_create(&db_path).expect("open db");
    db.record_run("run-1", root, root, false, r#"{"mode":"in-place"}"#)
        .expect("record run");
    let (d1, b1) = make_bundle_pair(
        root,
        "local.jpg",
        "b-local",
        1,
        "local",
        "trip",
        1_700_000_000_000,
        None,
        AssetCategory::Bird,
        "Bald_Eagle",
        RoutingTier::ConfirmedSpecies,
        0.95,
        vec![pred(
            "t1",
            "Bald Eagle",
            "Bald_Eagle",
            "Haliaeetus leucocephalus",
            0.95,
        )],
        false,
        ReviewState::None,
    );
    let (d2, b2) = make_bundle_pair(
        root,
        "evicted.jpg",
        "b-evicted",
        2,
        "evicted",
        "trip",
        1_700_000_001_000,
        None,
        AssetCategory::Bird,
        "Bald_Eagle",
        RoutingTier::ConfirmedSpecies,
        0.95,
        vec![pred(
            "t1",
            "Bald Eagle",
            "Bald_Eagle",
            "Haliaeetus leucocephalus",
            0.95,
        )],
        false,
        ReviewState::None,
    );
    db.record_bundles("run-1", &[d1, d2], &[b1, b2])
        .expect("record bundles");
    db.complete_run("run-1").expect("complete run");
    drop(db);

    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| {
            this.open_archive(root.to_path_buf(), cx);
        })
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            // Mark the evicted row as cloud-evicted in the loaded snapshot.
            let snap = std::sync::Arc::make_mut(this.snapshot.as_mut().expect("snapshot"));
            let evicted_pos = this
                .grid
                .filtered_indices
                .iter()
                .position(|&ri| snap.rows[ri].bundle_id == "b-evicted")
                .expect("evicted pos");
            let local_pos = this
                .grid
                .filtered_indices
                .iter()
                .position(|&ri| snap.rows[ri].bundle_id == "b-local")
                .expect("local pos");
            let evicted_row_idx = this.grid.filtered_indices[evicted_pos];
            snap.rows[evicted_row_idx].is_evicted = true;

            this.toasts.clear();
            this.handle_grid_card_double_click(local_pos, cx);
            assert!(
                !this
                    .toasts
                    .iter()
                    .any(|t| t.message.contains("Hydrating file from cloud")),
                "double-clicking a local card must not trigger cloud hydration"
            );

            this.handle_grid_card_double_click(evicted_pos, cx);
            assert!(
                this.toasts
                    .iter()
                    .any(|t| t.message.contains("Hydrating file from cloud")),
                "double-clicking an evicted card must trigger cloud hydration"
            );
        })
        .expect("double-click checks");
}

#[gpui::test]
fn test_locations_back_button_returns_to_catalog_grid(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().expect("tempdir");
    seed_review_diff_archive(tmp.path());
    let root = tmp.path().to_path_buf();

    let (window, mut vcx) = open_test_window(cx);
    window
        .update(&mut vcx, |this, _w, cx| this.open_archive(root.clone(), cx))
        .expect("open archive");
    wait_until(&mut vcx, window, |this| this.snapshot.is_some());

    window
        .update(&mut vcx, |this, _w, cx| {
            this.set_active_view(ActiveView::Locations, cx);
            assert_eq!(this.active_view, ActiveView::Locations);
        })
        .expect("open Locations view");
    vcx.run_until_parked();

    let bounds = vcx
        .debug_bounds("loc-back-btn")
        .expect("Locations view must render the '← Back' button (loc-back-btn)");
    assert!(
        bounds.size.width > gpui::px(0.0) && bounds.size.height > gpui::px(0.0),
        "loc-back-btn must have non-zero layout bounds"
    );

    vcx.simulate_click(bounds.center(), gpui::Modifiers::default());
    vcx.run_until_parked();

    window
        .read_with(&vcx, |this, _cx| {
            assert_eq!(
                this.active_view,
                ActiveView::CatalogGrid,
                "clicking loc-back-btn must return to CatalogGrid"
            );
        })
        .expect("verify navigation back to CatalogGrid");
}
