//! # Catalog ↔ Manifest Parity Guardrails
//!
//! Static and end-to-end invariants tying the persisted manifest to the
//! rendered catalog payload:
//!
//! 1. `resolve_category_for_decision` is tier-aware: `NoBirdDetected` always
//!    maps to `No_Subject_Detected`, regardless of the stored model slug.
//! 2. Routing tiers survive the SQLite string round-trip.
//! 3. `render-catalog` emits the same category, tier, confidence, and species
//!    projection the manifest holds for every tier, including a demoted
//!    `NoBirdDetected` bundle that kept its model top-1 bird slug.
//!
//! These are the machine-checkable core of the archive validation playbook
//! documented in `AGENTS.md` (§5).

use avicull::db::ManifestDb;
use avicull::organizer::resolve_category_for_decision;
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, RenderCatalogConfig, ReviewState,
    RoutingTier, SpeciesPrediction,
};
use std::path::{Path, PathBuf};
use tempfile::tempdir;

const NAMED_CATEGORIES: [AssetCategory; 9] = [
    AssetCategory::Bird,
    AssetCategory::Mammalia,
    AssetCategory::Insecta,
    AssetCategory::Reptilia,
    AssetCategory::Amphibia,
    AssetCategory::Scenery,
    AssetCategory::Architecture,
    AssetCategory::Portrait,
    AssetCategory::Abstract,
];

fn decision(
    id: &str,
    slug: &str,
    category: AssetCategory,
    tier: RoutingTier,
    confidence: f32,
    review_state: ReviewState,
    is_override: bool,
) -> BundleDecision {
    BundleDecision {
        bundle_id: id.to_string(),
        burst_id: None,
        detection_confidence: confidence,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: confidence,
        final_confidence: confidence,
        classification: Classification {
            category,
            entity_slug: Some(slug.to_string()),
        },
        routing_tier: tier,
        is_user_override: is_override,
        review_state,
    }
}

fn bundle(id: &str, inode: u64, stem: &str) -> AssetBundle {
    AssetBundle {
        bundle_id: id.to_string(),
        source_inode: inode,
        trip_folder_name: "trip".to_string(),
        original_stem: stem.to_string(),
        primary_image: PathBuf::from(format!("{stem}.jpg")),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_700_000_000_000),
        gps_coords: None,
        resolved_location_name: Some("Ranthambore".to_string()),
        relative_path: Some(PathBuf::from(format!("trip/{stem}.jpg"))),
    }
}

#[test]
fn test_guardrail_no_bird_tier_dominates_stored_category() {
    for category in NAMED_CATEGORIES {
        for slug in ["House_Sparrow", "Snow_Leopard", "_No_Bird_Detected"] {
            let dec = decision(
                "b",
                slug,
                category.clone(),
                RoutingTier::NoBirdDetected,
                0.1,
                ReviewState::None,
                false,
            );
            assert_eq!(
                resolve_category_for_decision(&dec),
                AssetCategory::NoSubjectDetected,
                "NoBirdDetected must dominate stored category {category:?} and slug {slug}"
            );
        }
    }
}

#[test]
fn test_guardrail_confirmed_and_review_tiers_preserve_explicit_category() {
    for tier in [RoutingTier::ConfirmedSpecies, RoutingTier::NeedsReview] {
        for category in NAMED_CATEGORIES {
            let dec = decision(
                "b",
                "House_Sparrow",
                category.clone(),
                tier,
                0.9,
                ReviewState::None,
                false,
            );
            assert_eq!(resolve_category_for_decision(&dec), category);
        }
    }
}

#[test]
fn test_guardrail_no_subject_category_infers_from_slug_then_falls_back() {
    for tier in [RoutingTier::ConfirmedSpecies, RoutingTier::NeedsReview] {
        let known_bird = decision(
            "b",
            "House_Sparrow",
            AssetCategory::NoSubjectDetected,
            tier,
            0.9,
            ReviewState::None,
            false,
        );
        assert_eq!(
            resolve_category_for_decision(&known_bird),
            AssetCategory::Bird
        );
        let unknown = decision(
            "b",
            "Unclassified_Thing",
            AssetCategory::NoSubjectDetected,
            tier,
            0.9,
            ReviewState::None,
            false,
        );
        assert_eq!(
            resolve_category_for_decision(&unknown),
            AssetCategory::NoSubjectDetected
        );
    }
}

#[test]
fn test_guardrail_routing_tier_strings_round_trip_through_sqlite() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open manifest");
    db.record_run("parity-run", dir.path(), dir.path(), false, "{}")
        .expect("record run");
    let tiers = [
        (RoutingTier::ConfirmedSpecies, "ConfirmedSpecies"),
        (RoutingTier::NeedsReview, "NeedsReview"),
        (RoutingTier::NoBirdDetected, "NoBirdDetected"),
    ];
    for (idx, (tier, _)) in tiers.iter().enumerate() {
        let id = format!("tier-{idx}");
        let dec = decision(
            &id,
            "House_Sparrow",
            AssetCategory::Bird,
            *tier,
            0.9,
            ReviewState::None,
            false,
        );
        let b = bundle(&id, u64::try_from(idx).expect("inode") + 1, &id);
        db.record_bundle("parity-run", &b, &dec)
            .expect("record bundle");
        db.insert_bundle_decision(&dec, &resolve_category_for_decision(&dec), None)
            .expect("insert decision");
    }
    db.checkpoint().expect("checkpoint");
    drop(db);

    let conn = rusqlite::Connection::open(&db_path).expect("reopen sqlite");
    for (idx, (_, expected)) in tiers.iter().enumerate() {
        let stored: String = conn
            .query_row(
                "SELECT routing_tier FROM bundles WHERE bundle_id = ?1",
                rusqlite::params![format!("tier-{idx}")],
                |row| row.get(0),
            )
            .expect("read routing tier");
        assert_eq!(stored, *expected);
    }
}

fn seed_and_render(root: &Path) -> PathBuf {
    let db_path = root
        .join(avicull::types::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).expect("open manifest");
    db.record_run("render-parity", root, root, false, "{}")
        .expect("record run");
    let rows = [
        (
            "confirmed-bird",
            "House_Sparrow",
            AssetCategory::Bird,
            RoutingTier::ConfirmedSpecies,
            0.97,
            ReviewState::None,
            false,
        ),
        (
            "review-bird",
            "Painted_Stork",
            AssetCategory::Bird,
            RoutingTier::NeedsReview,
            0.55,
            ReviewState::None,
            false,
        ),
        (
            "nobird-with-bird-slug",
            "Spotted_Owlet",
            AssetCategory::Bird,
            RoutingTier::NoBirdDetected,
            0.99,
            ReviewState::None,
            false,
        ),
        (
            "human-corrected-mammal",
            "Bengal_Tiger",
            AssetCategory::Mammalia,
            RoutingTier::ConfirmedSpecies,
            0.99,
            ReviewState::HumanCorrected,
            true,
        ),
        (
            "apostrophe-bird",
            "Stellers_Eider",
            AssetCategory::Bird,
            RoutingTier::ConfirmedSpecies,
            0.98,
            ReviewState::None,
            false,
        ),
    ];
    for (idx, (id, slug, category, tier, conf, review, override_flag)) in rows.iter().enumerate() {
        let mut dec = decision(
            id,
            slug,
            category.clone(),
            *tier,
            *conf,
            *review,
            *override_flag,
        );
        if *id == "apostrophe-bird" {
            // Renderer prefers top_prediction.common_name for machine rows; the
            // apostrophe form must normalize to the folder slug.
            dec.top_predictions = vec![prediction("Steller's Eider", slug)];
        }
        let b = bundle(id, u64::try_from(idx).expect("inode") + 10, id);
        db.record_bundle("render-parity", &b, &dec)
            .expect("record bundle");
        db.insert_bundle_decision(&dec, &resolve_category_for_decision(&dec), None)
            .expect("insert decision");
    }
    db.checkpoint().expect("checkpoint");
    drop(db);

    let output = root.join(avicull::types::DEFAULT_CATALOG_FILENAME);
    let cfg = RenderCatalogConfig {
        input: root.to_path_buf(),
        output_file: Some(output.clone()),
        trip_name: None,
        mode: None,
        no_thumbnails: false,
    };
    avicull::organizer::render_catalog_standalone(std::borrow::Cow::Owned(cfg))
        .expect("render catalog");
    output
}

fn normalize_species(value: &str) -> String {
    // Mirrors the taxonomy folder-slug canonicalization (and the Python
    // harness): lowercase, drop apostrophes, collapse non-alphanumeric runs to
    // a single space. `Stellers_Eider` must equal `Steller's Eider`.
    let lowered = value.to_lowercase().replace(['\'', '\u{2019}'], "");
    let mut out = String::with_capacity(lowered.len());
    for ch in lowered.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

fn prediction(common_name: &str, folder_slug: &str) -> SpeciesPrediction {
    SpeciesPrediction {
        taxon_id: "test1".to_string(),
        common_name: common_name.to_string(),
        folder_slug: folder_slug.to_string(),
        scientific_name: "Testus species".to_string(),
        visual_prob: 0.9,
        geo_prior: 0.9,
        combined_score: 0.99,
    }
}

#[test]
fn test_guardrail_render_payload_matches_manifest_for_all_tiers() {
    let dir = tempdir().expect("tempdir");
    let html_path = seed_and_render(dir.path());
    let html = std::fs::read_to_string(&html_path).expect("read catalog");
    let payload = crate::common::extract_catalog_payload(&html);
    let items = payload["items"].as_array().expect("items array");
    assert_eq!(items.len(), 5, "all bundles rendered");

    // Re-read the manifest after rendering: opening it runs the legacy
    // category reconciliation, which is what the payload must agree with.
    let db_path = dir
        .path()
        .join(avicull::types::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let conn = rusqlite::Connection::open(&db_path).expect("reopen sqlite");
    for item in items {
        let id = item["id"].as_str().expect("id");
        let (category, tier, conf, slug): (String, String, f64, String) = conn
            .query_row(
                "SELECT category, routing_tier, final_conf, assigned_species_slug \
                 FROM bundles WHERE bundle_id = ?1",
                rusqlite::params![id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("read bundle row");

        assert_eq!(
            item["category"].as_str().expect("category"),
            category,
            "{id}: rendered category must match manifest"
        );
        assert_eq!(
            item["routing_tier"].as_str().expect("tier"),
            tier,
            "{id}: rendered tier must match manifest"
        );
        let rendered_conf = item["confidence"].as_f64().expect("confidence");
        assert!(
            (rendered_conf - conf).abs() < 1e-6,
            "{id}: rendered confidence {rendered_conf} != manifest {conf}"
        );

        let rendered_species = item["assigned_species"].as_str().expect("species");
        if tier == "NoBirdDetected" {
            assert!(
                matches!(
                    rendered_species,
                    "_No_Bird_Detected" | "_No_Subject_Detected"
                ),
                "{id}: NoBirdDetected must project a documented sentinel, got {rendered_species}"
            );
        } else {
            assert_eq!(
                normalize_species(rendered_species),
                normalize_species(&slug),
                "{id}: rendered species must match manifest slug"
            );
        }
    }

    // The demoted bundle keeps a bird slug for provenance, but the manifest
    // category must be normalized to No_Subject_Detected (tier authoritative).
    let demoted_category: String = conn
        .query_row(
            "SELECT category FROM bundles WHERE bundle_id = 'nobird-with-bird-slug'",
            [],
            |row| row.get(0),
        )
        .expect("read demoted category");
    assert_eq!(demoted_category, "No_Subject_Detected");
}
