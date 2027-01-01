//! Integration tests for shared app-core services:
//! - `CatalogSnapshot` loading, filtering, sorting, tallies, bursts, and rollup ownership
//! - `SF_DATALESS`-safe `resolve_preview_bytes` with corrupt-file fallback
//! - `TaxonomyIndex` prefix, fuzzy, and typo-suggestion search
//! - `HtmlSyncCoordinator` debouncing and synchronous `flush_all`
//! - `clap`-derived `cli_descriptors` coverage and round-trip parsing

use avicull::catalog::previews::{resolve_preview_bytes, PreviewBytesResult};
use avicull::catalog::service::{
    CatalogFilter, CatalogRow, CatalogSnapshot, CatalogSort, HtmlSyncCoordinator,
};
use avicull::cli::Cli;
use avicull::cli_descriptors::{
    all_command_descriptors, format_cli_preview, CommandId, DEFERRED_SUBCOMMANDS,
};
use avicull::db::{ChildSyncRecord, ManifestDb};
use avicull::organizer::taxonomy_search::TaxonomyIndex;
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, OrganizationMode, ReviewState,
    RoutingTier, SpeciesPrediction, CATALOG_FILES_DIR, DEFAULT_CATALOG_FILENAME,
    LEGACY_CATALOG_FILES_DIR,
};
use clap::{CommandFactory, Parser};
use image::{ImageBuffer, Rgb};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

fn make_sample_image_bytes(format: image::ImageFormat) -> Vec<u8> {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
        ImageBuffer::from_fn(16, 12, |x, y| Rgb([(x * 16) as u8, (y * 20) as u8, 128]));
    let dyn_img = image::DynamicImage::ImageRgb8(img);
    let mut cursor = std::io::Cursor::new(Vec::new());
    dyn_img.write_to(&mut cursor, format).unwrap();
    cursor.into_inner()
}

fn make_sample_webp_bytes() -> Vec<u8> {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
        ImageBuffer::from_fn(16, 12, |x, y| Rgb([(x * 10) as u8, 180, (y * 18) as u8]));
    let dyn_img = image::DynamicImage::ImageRgb8(img);
    let encoder = webp::Encoder::from_image(&dyn_img).unwrap();
    encoder.encode(75.0).to_vec()
}

fn split_shell_words(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut chars = line.chars().peekable();
    let mut token_started = false;

    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                in_single = false;
            } else {
                current.push(c);
            }
        } else {
            match c {
                '\'' => {
                    in_single = true;
                    token_started = true;
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                        token_started = true;
                    }
                }
                ch if ch.is_whitespace() => {
                    if token_started {
                        args.push(std::mem::take(&mut current));
                        token_started = false;
                    }
                }
                ch => {
                    current.push(ch);
                    token_started = true;
                }
            }
        }
    }
    if token_started {
        args.push(current);
    }
    args
}

fn seed_archive(root: &Path) {
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run("run-1", root, root, false, r#"{"mode":"in-place"}"#)
        .unwrap();

    let b1 = AssetBundle {
        bundle_id: "b-1".to_string(),
        source_inode: 101,
        trip_folder_name: "Bharatpur".to_string(),
        original_stem: "IMG_0001".to_string(),
        primary_image: root.join("Bharatpur/IMG_0001.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_730_000_000_000),
        gps_coords: None,
        resolved_location_name: Some("Bharatpur".to_string()),
        relative_path: Some("Bharatpur/IMG_0001.JPG".into()),
    };
    let d1 = BundleDecision {
        bundle_id: "b-1".to_string(),
        burst_id: Some("burst-A".to_string()),
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "paisto1".to_string(),
            common_name: "Painted Stork".to_string(),
            folder_slug: "Painted_Stork".to_string(),
            scientific_name: "Mycteria leucocephala".to_string(),
            visual_prob: 0.94,
            geo_prior: 0.90,
            combined_score: 0.92,
        }],
        frame_confidence: 0.92,
        final_confidence: 0.92,
        classification: Classification::granular(AssetCategory::Bird, "Painted_Stork"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: ReviewState::None,
    };

    let b2 = AssetBundle {
        bundle_id: "b-2".to_string(),
        source_inode: 102,
        trip_folder_name: "Bharatpur".to_string(),
        original_stem: "IMG_0002".to_string(),
        primary_image: root.join("Bharatpur/IMG_0002.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_730_000_001_000),
        gps_coords: None,
        resolved_location_name: Some("Bharatpur".to_string()),
        relative_path: Some("Bharatpur/IMG_0002.JPG".into()),
    };
    let d2 = BundleDecision {
        bundle_id: "b-2".to_string(),
        burst_id: Some("burst-A".to_string()),
        detection_confidence: 0.80,
        bbox_xyxy_norm: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "paisto1".to_string(),
            common_name: "Painted Stork".to_string(),
            folder_slug: "Painted_Stork".to_string(),
            scientific_name: "Mycteria leucocephala".to_string(),
            visual_prob: 0.55,
            geo_prior: 0.80,
            combined_score: 0.58,
        }],
        frame_confidence: 0.58,
        final_confidence: 0.58,
        classification: Classification::granular(AssetCategory::Bird, "Painted_Stork"),
        routing_tier: RoutingTier::NeedsReview,
        is_user_override: false,
        review_state: ReviewState::None,
    };

    let b3 = AssetBundle {
        bundle_id: "b-3".to_string(),
        source_inode: 103,
        trip_folder_name: "Leh".to_string(),
        original_stem: "IMG_0003".to_string(),
        primary_image: root.join("Leh/IMG_0003.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_731_000_000_000),
        gps_coords: None,
        resolved_location_name: Some("Leh".to_string()),
        relative_path: Some("Leh/IMG_0003.JPG".into()),
    };
    let d3 = BundleDecision {
        bundle_id: "b-3".to_string(),
        burst_id: None,
        detection_confidence: 0.90,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.99,
        final_confidence: 0.99,
        classification: Classification::granular(AssetCategory::Mammalia, "Snow_Leopard"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: true,
        review_state: ReviewState::HumanCorrected,
    };

    let b4 = AssetBundle {
        bundle_id: "b-4".to_string(),
        source_inode: 104,
        trip_folder_name: "Leh".to_string(),
        original_stem: "IMG_0004".to_string(),
        primary_image: root.join("Leh/IMG_0004.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_729_000_000_000),
        gps_coords: None,
        resolved_location_name: Some("Leh".to_string()),
        relative_path: Some("Leh/IMG_0004.JPG".into()),
    };
    let d4 = BundleDecision {
        bundle_id: "b-4".to_string(),
        burst_id: None,
        detection_confidence: 0.05,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.05,
        final_confidence: 0.05,
        classification: Classification::from_slug(RoutingTier::SENTINEL_NO_BIRD_DETECTED),
        routing_tier: RoutingTier::NoBirdDetected,
        is_user_override: false,
        review_state: ReviewState::None,
    };

    db.record_bundles("run-1", &[d1, d2, d3, d4], &[b1, b2, b3, b4])
        .unwrap();
    db.record_child_sync(&ChildSyncRecord {
        child_rel_path: "Bharatpur".to_string(),
        manifest_path: root
            .join("Bharatpur")
            .join(CATALOG_FILES_DIR)
            .join("manifest.sqlite")
            .to_string_lossy()
            .to_string(),
        child_last_run_id: "child-run-1".to_string(),
        imported_at: "2026-12-31T00:00:00Z".to_string(),
        bundle_count: 2,
        deep_mtime_secs: 100,
    })
    .unwrap();
    db.complete_run("run-1").unwrap();
}

#[test]
fn test_command_descriptors_cover_every_active_cli_variant_and_roundtrip_clap() {
    let cmd = Cli::command();
    let deferred: BTreeSet<&str> = DEFERRED_SUBCOMMANDS.iter().map(|(name, _)| *name).collect();
    assert!(deferred.contains("mount"));
    assert!(deferred.contains("unmount"));

    let descriptors = all_command_descriptors();
    let descriptor_names: BTreeSet<&str> = descriptors.iter().map(|d| d.cli_name).collect();

    let clap_active: BTreeSet<String> = cmd
        .get_subcommands()
        .map(|s| s.get_name().to_string())
        .filter(|name| !deferred.contains(name.as_str()))
        .collect();

    assert_eq!(descriptors.len(), 15);
    for name in &clap_active {
        assert!(
            descriptor_names.contains(name.as_str()),
            "missing CommandDescriptor for active clap subcommand '{name}'"
        );
    }

    for desc in &descriptors {
        assert!(
            !desc.title.trim().is_empty(),
            "empty title for {}",
            desc.cli_name
        );
        assert!(
            !desc.description.trim().is_empty(),
            "empty description for {}",
            desc.cli_name
        );
        for field in &desc.fields {
            assert!(
                !field.help.trim().is_empty(),
                "empty help for {}.{}",
                desc.cli_name,
                field.key
            );
        }

        let mut values = BTreeMap::new();
        match desc.id {
            CommandId::Scan | CommandId::Organize => {
                values.insert("input".to_string(), "/tmp/my trip".to_string());
            }
            CommandId::Correct => {
                values.insert("file".to_string(), "IMG_0001.JPG".to_string());
                values.insert("species".to_string(), "Painted Stork".to_string());
            }
            CommandId::Location => {
                values.insert("location".to_string(), "Leh, Ladakh".to_string());
            }
            CommandId::CreateMockDataset => {
                values.insert("source".to_string(), "/tmp/src photos".to_string());
            }
            _ => {}
        }

        let preview = format_cli_preview(desc.id, &values);
        let tokens = split_shell_words(&preview);
        assert_eq!(tokens.first().map(String::as_str), Some("avicull"));
        let parsed = Cli::try_parse_from(&tokens);
        assert!(
            parsed.is_ok(),
            "preview '{preview}' for '{}' failed clap parsing: {:?}",
            desc.cli_name,
            parsed.err()
        );

        if desc.id == CommandId::Update {
            assert!(desc.check_only, "update descriptor must be check-only");
            assert!(
                preview.contains("--check"),
                "update preview must default to --check, got: {preview}"
            );
            let mut forced_false = BTreeMap::new();
            forced_false.insert("check".to_string(), "false".to_string());
            let forced_preview = format_cli_preview(CommandId::Update, &forced_false);
            assert!(
                forced_preview.contains("--check"),
                "check_only update preview must force --check even when check=false, got: {forced_preview}"
            );
        }
    }

    // Negative numeric values must use --flag=value so clap does not treat them as flags.
    let mut neg_values = BTreeMap::new();
    neg_values.insert("input".to_string(), "/tmp/my trip".to_string());
    neg_values.insert("default_lat".to_string(), "-33.8688".to_string());
    neg_values.insert("default_lon".to_string(), "-122.4194".to_string());
    let neg_preview = format_cli_preview(CommandId::Organize, &neg_values);
    assert!(
        neg_preview.contains("--default-lat=-33.8688"),
        "expected inline negative lat flag, got: {neg_preview}"
    );
    assert!(
        neg_preview.contains("--default-lon=-122.4194"),
        "expected inline negative lon flag, got: {neg_preview}"
    );
    let neg_tokens = split_shell_words(&neg_preview);
    let neg_parsed = Cli::try_parse_from(&neg_tokens);
    assert!(
        neg_parsed.is_ok(),
        "negative coord preview '{neg_preview}' failed clap parsing: {:?}",
        neg_parsed.err()
    );
}

#[test]
fn test_catalog_snapshot_filters_sorts_tallies_and_bursts() {
    let temp = TempDir::new().unwrap();
    seed_archive(temp.path());

    let snapshot = CatalogSnapshot::load(temp.path(), Some(OrganizationMode::InPlace)).unwrap();
    assert_eq!(snapshot.rows.len(), 4);
    assert_eq!(snapshot.child_sync_records.len(), 1);
    assert_eq!(snapshot.runs.len(), 1);
    assert_eq!(snapshot.directories, vec!["Bharatpur", "Leh"]);
    assert_eq!(
        snapshot
            .owning_child_for("b-1")
            .map(|c| c.child_rel_path.as_str()),
        Some("Bharatpur")
    );
    assert!(snapshot.owning_child_for("b-3").is_none());

    let needs_review = snapshot.filter_and_sort(
        &CatalogFilter {
            routing_tier: Some(RoutingTier::NeedsReview),
            ..Default::default()
        },
        CatalogSort::FilenameAsc,
    );
    assert_eq!(needs_review.len(), 1);
    assert_eq!(snapshot.rows[needs_review[0]].bundle_id, "b-2");

    let mammals = snapshot.filter_and_sort(
        &CatalogFilter {
            category: Some(AssetCategory::Mammalia),
            ..Default::default()
        },
        CatalogSort::ConfidenceDesc,
    );
    assert_eq!(mammals.len(), 1);
    assert_eq!(snapshot.rows[mammals[0]].bundle_id, "b-3");

    let leh_rows = snapshot.filter_and_sort(
        &CatalogFilter {
            subdirectory: Some("Leh".to_string()),
            ..Default::default()
        },
        CatalogSort::CaptureDateAsc,
    );
    assert_eq!(leh_rows.len(), 2);
    assert_eq!(snapshot.rows[leh_rows[0]].bundle_id, "b-4");
    assert_eq!(snapshot.rows[leh_rows[1]].bundle_id, "b-3");

    let query_rows = snapshot.filter_and_sort(
        &CatalogFilter {
            search_query: Some("leucocephala".to_string()),
            ..Default::default()
        },
        CatalogSort::ConfidenceDesc,
    );
    assert_eq!(query_rows.len(), 2);
    assert_eq!(snapshot.rows[query_rows[0]].bundle_id, "b-1");
    assert_eq!(snapshot.rows[query_rows[1]].bundle_id, "b-2");

    let tallies = snapshot.species_tally();
    assert_eq!(tallies[0].species, "Painted Stork");
    assert_eq!(tallies[0].count, 2);
    assert_eq!(tallies[0].confirmed_count, 1);
    assert_eq!(tallies[0].needs_review_count, 1);
    assert!(tallies
        .iter()
        .any(|t| t.species == "Snow Leopard" && t.count == 1));
    assert!(!tallies.iter().any(|t| t.species.contains("No_Bird")));

    let burst = snapshot.burst_group("burst-A");
    assert_eq!(burst.len(), 2);
    assert_eq!(snapshot.rows[burst[0]].bundle_id, "b-1");
    assert_eq!(snapshot.rows[burst[1]].bundle_id, "b-2");
    assert!(snapshot.burst_group("nonexistent").is_empty());
    assert!(snapshot.evicted_indices().is_empty());
}

#[test]
fn test_catalog_snapshot_missing_manifest_does_not_create_files() {
    let temp = TempDir::new().unwrap();
    let res = CatalogSnapshot::load(temp.path(), None);
    assert!(res.is_err());
    assert!(!temp.path().join(CATALOG_FILES_DIR).exists());
}

#[test]
fn test_resolve_preview_bytes_prefers_webp_and_never_opens_dataless_or_panics_on_corrupt() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();

    let webp_dir = root.join(CATALOG_FILES_DIR).join("previews");
    let legacy_dir = root.join(LEGACY_CATALOG_FILES_DIR).join("previews");
    fs::create_dir_all(&webp_dir).unwrap();
    fs::create_dir_all(&legacy_dir).unwrap();

    let webp_bytes = make_sample_webp_bytes();
    let jpg_bytes = make_sample_image_bytes(image::ImageFormat::Jpeg);
    let companion_path = root.join("IMG_1001.JPG");
    fs::write(&companion_path, &jpg_bytes).unwrap();

    // 1. Both WebP and legacy JPG exist -> prefer WebP.
    fs::write(webp_dir.join("IMG_1001.webp"), &webp_bytes).unwrap();
    fs::write(legacy_dir.join("IMG_1001.jpg"), &jpg_bytes).unwrap();

    let row = CatalogRow {
        bundle_id: "b-1001".to_string(),
        original_stem: "IMG_1001".to_string(),
        primary_image: root.join("IMG_1001.ARW"),
        current_path: root.join("IMG_1001.ARW"),
        companion_images: vec![companion_path.clone()],
        sidecar_files: vec![],
        relative_path: Some("IMG_1001.ARW".into()),
        trip_folder_name: "Trip".to_string(),
        subdirectory: None,
        capture_timestamp_ms: None,
        capture_date: None,
        location_name: None,
        location_source: None,
        burst_id: None,
        assigned_species: "Painted Stork".to_string(),
        assigned_species_slug: "Painted_Stork".to_string(),
        scientific_name: None,
        category: AssetCategory::Bird,
        routing_tier: RoutingTier::ConfirmedSpecies,
        frame_confidence: 0.9,
        confidence: 0.9,
        detection_confidence: 0.9,
        is_user_override: false,
        review_state: ReviewState::None,
        top_predictions: vec![],
        is_local: true,
        is_evicted: false,
    };

    match resolve_preview_bytes(&row, root, false) {
        PreviewBytesResult::Bytes {
            data,
            mime,
            source_label,
        } => {
            assert_eq!(mime, "image/webp");
            assert_eq!(source_label, "preview_webp");
            assert_eq!(data, webp_bytes);
        }
        other => panic!("expected WebP bytes, got {other:?}"),
    }

    // 2. Corrupt zero-byte WebP and garbage legacy JPG -> fall back gracefully to companion JPEG.
    fs::write(webp_dir.join("IMG_1001.webp"), b"").unwrap();
    fs::write(legacy_dir.join("IMG_1001.jpg"), b"not-a-jpeg").unwrap();

    match resolve_preview_bytes(&row, root, false) {
        PreviewBytesResult::Bytes {
            data,
            mime,
            source_label,
        } => {
            assert_eq!(mime, "image/jpeg");
            assert_eq!(source_label, "companion_image");
            assert_eq!(data, jpg_bytes);
        }
        other => panic!("expected companion JPEG fallback, got {other:?}"),
    }

    // 3. No valid previews and no companion -> Missing.
    let mut missing_row = row.clone();
    missing_row.companion_images.clear();
    assert_eq!(
        resolve_preview_bytes(&missing_row, root, false),
        PreviewBytesResult::Missing
    );

    // 3b. Corrupt web-renderable primary image returns Missing cleanly without RAW scanning.
    let corrupt_jpg = root.join("IMG_CORRUPT.JPG");
    fs::write(&corrupt_jpg, b"corrupt-jpeg-payload").unwrap();
    let corrupt_row = CatalogRow {
        bundle_id: "b-corrupt".to_string(),
        original_stem: "IMG_CORRUPT".to_string(),
        primary_image: corrupt_jpg.clone(),
        current_path: corrupt_jpg,
        companion_images: vec![],
        ..row.clone()
    };
    assert_eq!(
        resolve_preview_bytes(&corrupt_row, root, false),
        PreviewBytesResult::Missing
    );

    // 4. Evicted source with no cached preview -> CloudEvicted without opening primary.
    let primary_jpg = root.join("IMG_EVICTED.JPG");
    fs::write(&primary_jpg, &jpg_bytes).unwrap();
    let evicted_row = CatalogRow {
        bundle_id: "b-evicted".to_string(),
        original_stem: "IMG_EVICTED".to_string(),
        primary_image: primary_jpg.clone(),
        current_path: primary_jpg,
        companion_images: vec![],
        is_local: false,
        is_evicted: true,
        ..row.clone()
    };
    assert_eq!(
        resolve_preview_bytes(&evicted_row, root, false),
        PreviewBytesResult::CloudEvicted
    );

    // 5. High-res prefers companion JPEG over cached WebP when local.
    fs::write(webp_dir.join("IMG_1001.webp"), &webp_bytes).unwrap();
    match resolve_preview_bytes(&row, root, true) {
        PreviewBytesResult::Bytes {
            mime, source_label, ..
        } => {
            assert_eq!(mime, "image/jpeg");
            assert_eq!(source_label, "companion_image");
        }
        other => panic!("expected high-res companion JPEG, got {other:?}"),
    }
}

#[test]
fn test_taxonomy_index_prefix_fuzzy_and_typo_suggestion() {
    let index = TaxonomyIndex::load_embedded();
    assert!(
        index.len() > 10_000,
        "expected full embedded eBird taxonomy + curated multi-taxa, got {}",
        index.len()
    );

    let prefix_hits = index.search("painted st", Some("Bird"), 5);
    assert!(
        !prefix_hits.is_empty(),
        "expected prefix match for 'painted st'"
    );
    assert_eq!(prefix_hits[0].common_name, "Painted Stork");
    assert!(!prefix_hits[0].is_typo_suggestion);

    let typo_hits = index.search("paynted stork", Some("Bird"), 5);
    assert!(
        !typo_hits.is_empty(),
        "expected typo suggestion for 'paynted stork'"
    );
    assert_eq!(typo_hits[0].common_name, "Painted Stork");
    assert!(typo_hits[0].is_typo_suggestion);
}

#[test]
fn test_taxonomy_search_apostrophe_and_punctuation_variants_match_directly() {
    let index = TaxonomyIndex::load_embedded();

    for query in [
        "stellers eider",
        "Steller's Eider",
        "steller\u{2019}s eider",
        "Stellers_Eider",
        "STELLERS  EIDER",
    ] {
        let hits = index.search(query, Some("Bird"), 5);
        assert!(
            !hits.is_empty(),
            "expected direct match for query {query:?}"
        );
        assert_eq!(
            hits[0].common_name, "Steller's Eider",
            "top hit for query {query:?}"
        );
        assert!(
            !hits[0].is_typo_suggestion,
            "query {query:?} must match directly, not as a typo suggestion"
        );
    }

    for query in ["painted stork", "Painted_Stork", "painted-stork"] {
        let hits = index.search(query, Some("Bird"), 5);
        assert!(!hits.is_empty(), "expected match for query {query:?}");
        assert_eq!(hits[0].common_name, "Painted Stork", "{query:?}");
        assert!(!hits[0].is_typo_suggestion, "{query:?}");
    }

    // Genuine typos still fall back to fuzzy/typo suggestions.
    let typo = index.search("panted stork", Some("Bird"), 5);
    assert!(!typo.is_empty());
    assert_eq!(typo[0].common_name, "Painted Stork");
    assert!(typo[0].is_typo_suggestion);
}

#[test]
fn test_taxonomy_search_fuzzy_fallback_returns_candidates_without_typo_suggestion() {
    let index = TaxonomyIndex::load_embedded();
    // Best trigram similarity for "mallrd duck" is ~0.57, below the 0.60 typo-suggestion
    // threshold and with no direct matches, so only the score_fuzzy pass can surface results.
    let hits = index.search("mallrd duck", Some("Bird"), 5);
    assert_eq!(
        hits.len(),
        5,
        "trigram fuzzy fallback must return bounded candidates"
    );
    assert!(
        hits.iter().all(|hit| hit.is_typo_suggestion),
        "all fuzzy-only fallback hits must be flagged as typo suggestions"
    );
    assert_eq!(hits[0].common_name, "Maned Duck");
    assert!(hits[0].score > 0.0 && hits[0].score < 0.70);
}

#[test]
fn test_html_sync_coordinator_debounce_and_flush_all() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().to_path_buf();
    seed_archive(&root);

    let mut coord = HtmlSyncCoordinator::new();
    coord.mark_dirty(root.clone());
    assert!(coord.is_dirty(&root));
    assert_eq!(coord.dirty_count(), 1);

    // Within debounce window, nothing is due.
    assert!(coord.take_due(Duration::from_secs(5)).is_empty());
    assert_eq!(coord.dirty_count(), 1);

    // Re-marking refreshes timestamp; wait briefly for small debounce.
    coord.mark_dirty(root.clone());
    assert!(coord.take_due(Duration::from_millis(80)).is_empty());
    thread::sleep(Duration::from_millis(30));

    let flushed = coord.flush_all().unwrap();
    assert_eq!(flushed, vec![root.clone()]);
    assert_eq!(coord.dirty_count(), 0);
    assert!(root.join(DEFAULT_CATALOG_FILENAME).exists());

    // After flush, nothing remains due.
    assert!(coord.take_due(Duration::ZERO).is_empty());
}

#[test]
fn test_resolve_preview_bytes_rejects_truncated_webp_body() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();

    let webp_dir = root.join(CATALOG_FILES_DIR).join("previews");
    fs::create_dir_all(&webp_dir).unwrap();

    // Keep the valid WebP header bytes intact but truncate the encoded body.
    let valid_webp = make_sample_webp_bytes();
    assert!(valid_webp.len() > 24, "expected non-trivial WebP payload");
    let truncated_len = (valid_webp.len() / 2).max(20);
    fs::write(
        webp_dir.join("IMG_TRUNC.webp"),
        &valid_webp[..truncated_len],
    )
    .unwrap();

    let jpg_bytes = make_sample_image_bytes(image::ImageFormat::Jpeg);
    let companion_path = root.join("IMG_TRUNC.JPG");
    fs::write(&companion_path, &jpg_bytes).unwrap();

    let row = CatalogRow {
        bundle_id: "b-trunc".to_string(),
        original_stem: "IMG_TRUNC".to_string(),
        primary_image: root.join("IMG_TRUNC.ARW"),
        current_path: root.join("IMG_TRUNC.ARW"),
        companion_images: vec![companion_path],
        sidecar_files: vec![],
        relative_path: Some("IMG_TRUNC.ARW".into()),
        trip_folder_name: "Trip".to_string(),
        subdirectory: None,
        capture_timestamp_ms: None,
        capture_date: None,
        location_name: None,
        location_source: None,
        burst_id: None,
        assigned_species: "Painted Stork".to_string(),
        assigned_species_slug: "Painted_Stork".to_string(),
        scientific_name: None,
        category: AssetCategory::Bird,
        routing_tier: RoutingTier::ConfirmedSpecies,
        frame_confidence: 0.9,
        confidence: 0.9,
        detection_confidence: 0.9,
        is_user_override: false,
        review_state: ReviewState::None,
        top_predictions: vec![],
        is_local: true,
        is_evicted: false,
    };

    match resolve_preview_bytes(&row, root, false) {
        PreviewBytesResult::Bytes {
            mime, source_label, ..
        } => {
            assert_eq!(mime, "image/jpeg");
            assert_eq!(source_label, "companion_image");
        }
        other => panic!("expected truncated WebP to fall back to companion JPEG, got {other:?}"),
    }
}

#[test]
fn test_resolve_preview_bytes_rejects_path_traversal_stem_and_subdirectory() {
    let temp = TempDir::new().unwrap();
    let outer = temp.path();
    let root = outer.join("archive");
    let secret_dir = outer.join(CATALOG_FILES_DIR).join("previews");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&secret_dir).unwrap();

    let webp_bytes = make_sample_webp_bytes();
    fs::write(secret_dir.join("secret.webp"), &webp_bytes).unwrap();
    fs::write(outer.join("secret.webp"), &webp_bytes).unwrap();

    let base_row = CatalogRow {
        bundle_id: "b-trav".to_string(),
        original_stem: "../secret".to_string(),
        primary_image: root.join("IMG_TRAV.ARW"),
        current_path: root.join("IMG_TRAV.ARW"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_path: Some("IMG_TRAV.ARW".into()),
        trip_folder_name: "Trip".to_string(),
        subdirectory: None,
        capture_timestamp_ms: None,
        capture_date: None,
        location_name: None,
        location_source: None,
        burst_id: None,
        assigned_species: "Painted Stork".to_string(),
        assigned_species_slug: "Painted_Stork".to_string(),
        scientific_name: None,
        category: AssetCategory::Bird,
        routing_tier: RoutingTier::ConfirmedSpecies,
        frame_confidence: 0.9,
        confidence: 0.9,
        detection_confidence: 0.9,
        is_user_override: false,
        review_state: ReviewState::None,
        top_predictions: vec![],
        is_local: false,
        is_evicted: false,
    };

    assert_eq!(
        resolve_preview_bytes(&base_row, &root, false),
        PreviewBytesResult::Missing
    );

    let mut abs_stem = base_row.clone();
    abs_stem.original_stem = "/etc/passwd".to_string();
    assert_eq!(
        resolve_preview_bytes(&abs_stem, &root, false),
        PreviewBytesResult::Missing
    );

    let mut trav_subdir = base_row;
    trav_subdir.original_stem = "secret".to_string();
    trav_subdir.subdirectory = Some("..".to_string());
    assert_eq!(
        resolve_preview_bytes(&trav_subdir, &root, false),
        PreviewBytesResult::Missing
    );
}

#[test]
fn test_catalog_snapshot_reflects_in_place_rename_current_path() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    seed_archive(root);

    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open(&db_path).unwrap();

    let (dec, bundle) = db.get_bundle_by_id("b-1").unwrap().unwrap();
    let orig_path = bundle.primary_image.clone();
    let renamed_path = root.join("Bharatpur").join("IMG_0001_Painted_Stork.ARW");
    fs::create_dir_all(renamed_path.parent().unwrap()).unwrap();
    fs::write(&renamed_path, b"renamed").unwrap();

    db.record_run(
        "run-rename",
        root,
        root,
        false,
        r#"{"mode":"in_place_rename"}"#,
    )
    .unwrap();
    db.record_hardlink_operations(&[avicull::db::HardlinkOperation {
        op_id: None,
        run_id: "run-rename".to_string(),
        bundle_id: bundle.bundle_id.clone(),
        source_path: orig_path.clone(),
        dest_path: renamed_path.clone(),
        source_inode: 42,
        status: "renamed".to_string(),
        operation_type: "in_place_rename".to_string(),
        executed_at: Some("2026-01-02T00:00:00Z".to_string()),
    }])
    .unwrap();
    let _ = dec;

    let snap = CatalogSnapshot::load(root, Some(OrganizationMode::InPlaceRename)).unwrap();
    let row = snap.rows.iter().find(|r| r.bundle_id == "b-1").unwrap();
    assert_eq!(row.current_path, renamed_path);
}
