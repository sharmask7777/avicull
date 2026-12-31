use std::collections::HashMap;
use std::path::{Path, PathBuf};

use avicull::catalog::resolve_manifest_db_path;
use avicull::db::{ChildSyncRecord, ManifestDb};
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, OrganizationMode, ReviewState,
    RoutingTier, SpeciesPrediction, CATALOG_FILES_DIR,
};
use avicull_gui::app::{ActiveView, AvicullApp};
use avicull_gui::prefs::GuiPrefs;
use avicull_gui::secondary_views::{LocationTab, SpeciesTallySort};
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
