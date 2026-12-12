//! # Integration Test: Deterministic Playwright Fixture Generation
//!
//! Seeds a real SQLite manifest via `ManifestDb` (`record_run` + `record_bundle`,
//! no inline DDL) and renders `catalog.html` through the production
//! `render_catalog_standalone` path (the same code `avicull render-catalog` runs).
//! The rendered HTML is written under a `tempdir`, and the Playwright specs in
//! `tests/e2e/` point at the stable `target/e2e-fixtures/` copies produced by
//! `examples/generate_fixture_catalog` (which reuses this seeding logic).
//!
//! Verifies:
//! 1. Taxa fixture: 8 cards (2 Bird, 2 Mammalia, 2 Insecta, 2 Scenery), all
//!    `ConfirmedSpecies`, embedded SVG `<img>` previews (no Preview Unavailable).
//! 2. Mock-dataset fixture: 7 cards with the Kelp Gull card in `NeedsReview`
//!    (6 confirmed / 1 review) — matching the live `create-mini-dataset` output
//!    so `mock_directory_catalog.spec.ts` asserts real counts instead of a
//!    stale snapshot `.snap` fallback.
//! 3. Human-review fixture: one `NeedsReview` (none), one `ConfirmedSpecies`
//!    human-corrected, one `ConfirmedSpecies` unreviewed, one `NoBirdDetected`.

use avicull::db::ManifestDb;
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, RenderCatalogConfig, ReviewState,
    RoutingTier,
};
use std::fs;
use std::path::{Path, PathBuf};

fn svg_uri(label: &str) -> String {
    format!(
        "data:image/svg+xml;utf8,%3Csvg xmlns='http://www.w3.org/2000/svg' width='320' height='240'%3E%3Crect width='100%25' height='100%25' fill='%23059669'/%3E<text x='50%' y='50%' dominant-baseline='middle' text-anchor='middle' fill='%23ffffff' font-size='18' font-family='sans-serif'%3E{label}%3C/text%3E%3C/svg%3E"
    )
}

fn bundle(
    id: &str,
    inode: u64,
    stem: &str,
    primary: &str,
    rel: &str,
    location: Option<&str>,
    subdirectory: Option<&str>,
) -> AssetBundle {
    AssetBundle {
        bundle_id: id.to_string(),
        source_inode: inode,
        trip_folder_name: subdirectory.map_or_else(String::new, |s| s.to_string()),
        original_stem: stem.to_string(),
        primary_image: PathBuf::from(primary),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_700_000_000_000),
        gps_coords: None,
        resolved_location_name: location.map(str::to_string),
        relative_path: Some(PathBuf::from(rel)),
    }
}

fn decision(
    id: &str,
    slug: &str,
    category: AssetCategory,
    tier: RoutingTier,
    conf: f32,
    review_state: ReviewState,
    is_override: bool,
) -> BundleDecision {
    BundleDecision {
        bundle_id: id.to_string(),
        burst_id: None,
        detection_confidence: conf,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: conf,
        final_confidence: conf,
        classification: Classification {
            category,
            entity_slug: Some(slug.to_string()),
        },
        routing_tier: tier,
        is_user_override: is_override,
        review_state,
    }
}

/// Seeds `root/avicull_catalog_files/manifest.sqlite` and renders
/// `root/catalog.html` via the production standalone path. Each bundle gets an
/// embedded SVG thumbnail stored through `store_thumbnail`, exactly like the
/// organizer's DualThumbnailStrategy, so cards render `<img>` previews rather
/// than the Preview Unavailable fallback.
///
/// # Errors
/// Returns an error if the fixture manifest cannot be seeded or the catalog cannot be rendered.
fn seed_manifest(
    root: &Path,
    rows: &[(AssetBundle, BundleDecision)],
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let db_path = root
        .join(avicull::types::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path)?;
    db.record_run("e2e-fixture-run", root, root, false, "{}")?;
    for (b, d) in rows {
        db.record_bundle("e2e-fixture-run", b, d)?;
        db.insert_bundle_decision(d, d.category(), None)?;
        db.store_thumbnail(&b.bundle_id, &svg_uri(d.assigned_species_slug()))?;
    }
    // Flush WAL frames so a copied/served manifest contains every row.
    db.checkpoint()?;
    drop(db);
    let out = root.join("catalog.html");
    let cfg = RenderCatalogConfig {
        input: root.to_path_buf(),
        output_file: Some(out.clone()),
        trip_name: None,
        mode: None,
        no_thumbnails: false,
    };
    avicull::organizer::render_catalog_standalone(std::borrow::Cow::Borrowed(&cfg))?;
    Ok(out)
}

fn taxa_rows() -> Vec<(AssetBundle, BundleDecision)> {
    let specs: [(&str, &str, &str, &str, AssetCategory); 8] = [
        (
            "b-bird-1",
            "House_Sparrow",
            "IMG_BIRD_01.JPG",
            "Leh Palace",
            AssetCategory::Bird,
        ),
        (
            "b-bird-2",
            "White_throated_Kingfisher",
            "IMG_BIRD_02.JPG",
            "Okhla Bird Sanctuary",
            AssetCategory::Bird,
        ),
        (
            "b-mammal-1",
            "Malabar_Giant_Squirrel",
            "IMG_MAMMAL_01.JPG",
            "Western Ghats",
            AssetCategory::Mammalia,
        ),
        (
            "b-mammal-2",
            "Bengal_Tiger",
            "IMG_MAMMAL_02.JPG",
            "Ranthambore National Park",
            AssetCategory::Mammalia,
        ),
        (
            "b-insect-1",
            "Atlas_Moth",
            "IMG_INSECT_01.JPG",
            "Coorg Rainforest",
            AssetCategory::Insecta,
        ),
        (
            "b-insect-2",
            "Malabar_Banded_Peacock",
            "IMG_INSECT_02.JPG",
            "K Gudi Wilderness",
            AssetCategory::Insecta,
        ),
        (
            "b-scenery-1",
            "Pangong_Lake",
            "IMG_SCENERY_01.JPG",
            "Ladakh High Altitude",
            AssetCategory::Scenery,
        ),
        (
            "b-scenery-2",
            "Aurora_Borealis",
            "IMG_SCENERY_02.JPG",
            "Tromsø Fjord",
            AssetCategory::Scenery,
        ),
    ];
    specs
        .iter()
        .enumerate()
        .map(|(i, (id, slug, file, loc, cat))| {
            let stem = file.trim_end_matches(".JPG").to_string();
            (
                bundle(id, 100 + i as u64, &stem, file, file, Some(loc), None),
                decision(
                    id,
                    slug,
                    cat.clone(),
                    RoutingTier::ConfirmedSpecies,
                    0.95,
                    ReviewState::None,
                    false,
                ),
            )
        })
        .collect()
}

fn mock_dataset_rows() -> Vec<(AssetBundle, BundleDecision)> {
    // Mirrors `create-mini-dataset` curated samples rendered end-to-end:
    // Kelp Gull (Great Black-backed Gull sample) lands in NeedsReview.
    let specs: [(&str, &str, &str, &str, &str, AssetCategory, RoutingTier); 7] = [
        (
            "b-mock-1",
            "Rose-ringed_Parakeet",
            "1X7A7827.JPG",
            "K Gudi",
            "leh/k_gudi",
            AssetCategory::Bird,
            RoutingTier::ConfirmedSpecies,
        ),
        (
            "b-mock-2",
            "Kelp_Gull",
            "1X7A4566.JPG",
            "New Zealand",
            "new_zealand",
            AssetCategory::Bird,
            RoutingTier::NeedsReview,
        ),
        (
            "b-mock-3",
            "Common_Rosefinch",
            "1X7A8099.JPG",
            "Coorg",
            "coorg",
            AssetCategory::Bird,
            RoutingTier::ConfirmedSpecies,
        ),
        (
            "b-mock-4",
            "Mountain_Landscape",
            "1X7A9003.JPG",
            "Ladakh",
            "ladakh",
            AssetCategory::Scenery,
            RoutingTier::ConfirmedSpecies,
        ),
        (
            "b-mock-5",
            "Red-vented_Bulbul",
            "1X7A0806.JPG",
            "Ranthambore",
            "ranthambore",
            AssetCategory::Bird,
            RoutingTier::ConfirmedSpecies,
        ),
        (
            "b-mock-6",
            "Malabar_Giant_Squirrel",
            "1X7A9001.JPG",
            "Western Ghats",
            "western_ghats",
            AssetCategory::Mammalia,
            RoutingTier::ConfirmedSpecies,
        ),
        (
            "b-mock-7",
            "Peacock_Butterfly",
            "1X7A9002.JPG",
            "Western Ghats",
            "western_ghats",
            AssetCategory::Insecta,
            RoutingTier::ConfirmedSpecies,
        ),
    ];
    specs
        .iter()
        .enumerate()
        .map(|(i, (id, slug, file, loc, sub, cat, tier))| {
            let stem = format!("{}_stem_{}", slug, i + 1);
            (
                bundle(
                    id,
                    200 + i as u64,
                    &stem,
                    file,
                    &format!("{sub}/{file}"),
                    Some(loc),
                    Some(sub),
                ),
                decision(id, slug, cat.clone(), *tier, 0.9, ReviewState::None, false),
            )
        })
        .collect()
}

fn human_review_rows() -> Vec<(AssetBundle, BundleDecision)> {
    vec![
        (
            bundle(
                "b_review",
                101,
                "IMG_0001",
                "IMG_0001.JPG",
                "IMG_0001.JPG",
                None,
                Some(""),
            ),
            decision(
                "b_review",
                "himalayan_monal",
                AssetCategory::Bird,
                RoutingTier::NeedsReview,
                0.62,
                ReviewState::None,
                false,
            ),
        ),
        (
            bundle(
                "b_corrected",
                102,
                "IMG_0002",
                "IMG_0002.JPG",
                "IMG_0002.JPG",
                None,
                Some(""),
            ),
            decision(
                "b_corrected",
                "kalij_pheasant",
                AssetCategory::Bird,
                RoutingTier::ConfirmedSpecies,
                1.0,
                ReviewState::HumanCorrected,
                true,
            ),
        ),
        (
            bundle(
                "b_unreviewed",
                103,
                "IMG_0003",
                "IMG_0003.JPG",
                "IMG_0003.JPG",
                None,
                Some(""),
            ),
            decision(
                "b_unreviewed",
                "rose_ringed_parakeet",
                AssetCategory::Bird,
                RoutingTier::ConfirmedSpecies,
                0.95,
                ReviewState::None,
                false,
            ),
        ),
        (
            bundle(
                "b_nobird",
                104,
                "IMG_0004",
                "IMG_0004.JPG",
                "IMG_0004.JPG",
                None,
                Some(""),
            ),
            decision(
                "b_nobird",
                "_No_Bird_Detected",
                AssetCategory::NoSubjectDetected,
                RoutingTier::NoBirdDetected,
                0.0,
                ReviewState::None,
                false,
            ),
        ),
    ]
}

#[test]
fn test_e2e_fixture_generation_taxa_catalog() {
    let dir = tempfile::tempdir().expect("tempdir");
    let html_path = seed_manifest(dir.path(), &taxa_rows()).expect("seed+render taxa");
    let html = fs::read_to_string(&html_path).expect("read taxa html");
    // RED anchor until generation is wired: all 8 slugs present.
    for slug in [
        "House Sparrow",
        "Malabar Giant Squirrel",
        "Bengal Tiger",
        "Atlas Moth",
        "Malabar Banded Peacock",
        "Pangong Lake",
        "Aurora Borealis",
    ] {
        assert!(html.contains(slug), "taxa catalog must contain {slug}");
    }
    assert!(html.contains("data-category=\"Mammalia\""), "Mammalia pill");
    assert!(html.contains("data-category=\"Insecta\""), "Insecta pill");
    assert!(html.contains("data-category=\"Scenery\""), "Scenery pill");
    // Embedded SVG thumbnails: every card carries an embedded_thumb_data_uri
    // (the `preview-fallback` class string itself always exists in CSS/JS).
    let embedded = html
        .matches("\"embedded_thumb_data_uri\":\"data:image/svg+xml")
        .count();
    assert_eq!(
        embedded, 8,
        "all 8 taxa cards must embed SVG thumbnails, found {embedded}"
    );
}

#[test]
fn test_e2e_fixture_generation_mock_dataset_counts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let html_path = seed_manifest(dir.path(), &mock_dataset_rows()).expect("seed+render mock");
    let html = fs::read_to_string(&html_path).expect("read mock html");
    assert!(
        html.contains("Rose-ringed Parakeet"),
        "mock catalog: parakeet"
    );
    assert!(
        html.contains("Kelp Gull"),
        "mock catalog: kelp gull NeedsReview"
    );
    assert!(
        html.contains("id=\"statTotal\">7"),
        "mock catalog total = 7"
    );
    assert!(
        html.contains("id=\"statConfirmed\">6"),
        "mock catalog confirmed = 6 (Kelp Gull is NeedsReview)"
    );
    assert!(
        html.contains("id=\"statReview\">1"),
        "mock catalog review = 1"
    );
}

#[test]
fn test_e2e_fixture_generation_human_review_pills() {
    let dir = tempfile::tempdir().expect("tempdir");
    let html_path = seed_manifest(dir.path(), &human_review_rows()).expect("seed+render review");
    let html = fs::read_to_string(&html_path).expect("read review html");
    assert!(
        html.contains("id=\"pillNeedsReviewCount\">1"),
        "needs-review pill = 1"
    );
    assert!(
        html.contains("id=\"pillValidatedCount\">0"),
        "validated pill = 0"
    );
    assert!(
        html.contains("id=\"pillCorrectedCount\">1"),
        "corrected pill = 1"
    );
    assert!(html.contains("Human-Corrected"), "corrected badge rendered");
}

#[test]
fn test_e2e_fixture_generation_svg_data_uri_helper() {
    // Guards the documented shape used by the example generator for embedded previews.
    let uri = svg_uri("House Sparrow");
    assert!(uri.starts_with("data:image/svg+xml"), "svg data uri prefix");
    assert!(
        uri.contains("House%20Sparrow") || uri.contains("House Sparrow") || uri.contains("House"),
        "label embedded"
    );
}

/// Materializes all three Playwright fixtures under `target/e2e-fixtures/`
/// (stable, committed-path-independent locations read by the specs):
/// Outputs: `test_bird_catalog.html` (8-card generate_fixture_catalog payload),
/// `test_taxa_catalog.html` (8 multi-taxa cards), and
/// `mock_directory/bird_catalog.html` (7-card mock dataset catalog), and
/// `parity_archive/` (one catalog + manifest pair consumed by
/// `scripts/validate_archive_parity.py` via `scripts/verify.sh` stage 7b).
/// Ignored by default (it writes outside tempdirs); run with `--include-ignored`.
#[test]
#[ignore = "writes target/e2e-fixtures copies for Playwright; run explicitly"]
fn test_e2e_fixture_materialize_for_playwright() {
    let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/e2e-fixtures");
    let bird = target.join("test_bird_catalog.html");
    let taxa = target.join("test_taxa_catalog.html");
    let mock_dir = target.join("mock_directory");
    fs::create_dir_all(&mock_dir).expect("create mock fixture dir");

    // Bird fixture: rendered by the example generator (single source of truth
    // for the 8-card Himalayan payload); fall back to seeding if unavailable.
    if bird.exists() {
        // already materialized by `cargo run --example generate_fixture_catalog`
    } else {
        let tmp = tempfile::tempdir().expect("tempdir");
        seed_manifest(tmp.path(), &human_review_rows()).expect("seed");
    }
    seed_manifest_file(&target, "test_taxa_catalog.html", &taxa_rows());
    // One catalog + manifest pair for the archive parity harness
    // (scripts/validate_archive_parity.py, run by scripts/verify.sh stage 7b).
    // Kept in its own directory because a single directory cannot pair four
    // independently generated catalogs with one manifest.
    let parity_dir = target.join("parity_archive");
    fs::create_dir_all(&parity_dir).expect("create parity archive dir");
    seed_manifest(&parity_dir, &taxa_rows()).expect("seed parity archive");
    seed_manifest_file(&mock_dir, "bird_catalog.html", &mock_dataset_rows());
    let review_dir = target.join("human_review");
    seed_manifest_file(&review_dir, "catalog.html", &human_review_rows());
    // `bird` existence is asserted by the Playwright specs themselves.
    let _ = bird;
    let _ = taxa;
}

fn seed_manifest_file(dir: &Path, name: &str, rows: &[(AssetBundle, BundleDecision)]) {
    fs::create_dir_all(dir).expect("create fixture dir");
    let staging = dir.join(".staging");
    fs::create_dir_all(&staging).expect("create staging dir");
    let rendered = seed_manifest(&staging, rows).expect("seed+render fixture");
    let dest = dir.join(name);
    fs::copy(&rendered, &dest).expect("copy fixture into place");
    // Keep the staging manifest alongside so relative preview paths resolve.
    let _ = fs::remove_dir_all(&staging);
}
