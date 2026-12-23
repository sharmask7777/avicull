//! # Dual Thumbnail Embedding Strategy Tests
//!
//! Validates `ThumbnailEmbeddingPolicy` thresholds, relative preview path generation,
//! and embedded vs. suppressed micro-thumbnail serialization.

use crate::common::make_test_catalog_item;
use avicull::catalog::{
    generate_html_catalog_with_policy, CatalogItem, CatalogPayload, ThumbnailEmbeddingPolicy,
    CATALOG_FILES_DIR,
};
use avicull::types::{AssetCategory, OrganizationMode, RoutingTier};
use std::fs;
use std::path::PathBuf;
use tempfile::tempdir;

fn make_test_item(id: &str, stem: &str, subdir: Option<&str>) -> CatalogItem {
    let current_path = match subdir {
        Some(sub) => PathBuf::from(format!("{sub}/{stem}.CR2")),
        None => PathBuf::from(format!("{stem}.CR2")),
    };
    let mut item = make_test_catalog_item(id, "Common Kingfisher");
    item.original_stem = stem.to_string();
    item.current_path = current_path.clone();
    item.primary_image = current_path;
    item.scientific_name = Some("Alcedo atthis".to_string());
    item.confidence = 0.96;
    item.capture_date = Some("2024-05-15".to_string());
    item.location_name = Some("Kaziranga".to_string());
    item.location_source = Some("trip_gazetteer".to_string());
    item.subdirectory = subdir.map(String::from);
    item
}

fn extract_catalog_payload(html: &str) -> CatalogPayload {
    let val = crate::common::extract_catalog_payload(html);
    serde_json::from_value(val).expect("valid CatalogPayload json")
}

#[test]
fn test_thumbnail_embedding_policy_suppressed_produces_none() {
    let dir = tempdir().expect("tempdir");
    let out = dir.path().join("catalog.html");
    let items = vec![
        make_test_item("b1", "IMG_0001", None),
        make_test_item("b2", "IMG_0002", None),
    ];

    generate_html_catalog_with_policy(
        "Test Trip",
        &items,
        OrganizationMode::InPlace,
        &out,
        ThumbnailEmbeddingPolicy::Suppressed,
    )
    .expect("generate_html_catalog_with_policy suppressed");

    let html = fs::read_to_string(&out).expect("read catalog");
    let payload = extract_catalog_payload(&html);

    assert_eq!(payload.items.len(), 2);
    for item in &payload.items {
        assert!(
            item.embedded_thumb_data_uri.is_none(),
            "Suppressed policy must produce embedded_thumb_data_uri == None, found {:?}",
            item.embedded_thumb_data_uri
        );
    }
}

#[test]
fn test_parent_rollup_item_resolves_thumb_src_and_preview_url() {
    let dir = tempdir().expect("tempdir");
    let out = dir.path().join("catalog.html");
    let items = vec![make_test_item("b1", "IMG_9999", Some("2024_05_Kaziranga"))];

    generate_html_catalog_with_policy(
        "Parent Rollup",
        &items,
        OrganizationMode::InPlace,
        &out,
        ThumbnailEmbeddingPolicy::Suppressed,
    )
    .expect("generate_html_catalog_with_policy parent rollup");

    let html = fs::read_to_string(&out).expect("read catalog");
    let payload = extract_catalog_payload(&html);

    assert_eq!(payload.items.len(), 1);
    let item = &payload.items[0];

    let expected_rel_path = format!("2024_05_Kaziranga/{CATALOG_FILES_DIR}/previews/IMG_9999.webp");
    assert_eq!(
        item.thumb_src, expected_rel_path,
        "Parent rollup item thumb_src must resolve to child preview path"
    );
    assert_eq!(
        item.preview_url, expected_rel_path,
        "Parent rollup item preview_url must resolve to child preview path"
    );
    assert!(item.embedded_thumb_data_uri.is_none());
}

#[test]
fn test_generated_html_contains_lazy_loading_and_async_decoding() {
    let dir = tempdir().expect("tempdir");
    let out = dir.path().join("catalog.html");
    let items = vec![make_test_item("b1", "IMG_0001", None)];

    generate_html_catalog_with_policy(
        "Lazy Load Test",
        &items,
        OrganizationMode::InPlace,
        &out,
        ThumbnailEmbeddingPolicy::Suppressed,
    )
    .expect("generate catalog");

    let html = fs::read_to_string(&out).expect("read catalog");

    assert!(
        html.contains(r#"loading="lazy""#),
        "Catalog HTML must contain loading=\"lazy\" on image tags"
    );
    assert!(
        html.contains(r#"decoding="async""#),
        "Catalog HTML must contain decoding=\"async\" on image tags"
    );
}

#[test]
fn test_size_comparison_suppressed_vs_embedded_1000_items() {
    let dir = tempdir().expect("tempdir");
    let out_suppressed = dir.path().join("catalog_suppressed.html");
    let out_forced = dir.path().join("catalog_forced.html");

    // Build 1,000 items
    let mut items = Vec::with_capacity(1000);
    for i in 0..1000 {
        let stem = format!("{i:04}");
        let id = format!("b{i:04}");
        items.push(CatalogItem {
            bundle_id: id,
            original_stem: stem.clone(),
            current_path: PathBuf::from(format!("{stem}.jpg")),
            primary_image: PathBuf::from(format!("{stem}.jpg")),
            companion_images: vec![],
            sidecar_files: vec![],
            relative_preview_path: None,
            is_local: Some(false),
            assigned_species: "Bird".to_string(),
            scientific_name: None,
            routing_tier: RoutingTier::ConfirmedSpecies,
            confidence: 0.95,
            capture_date: None,
            location_name: None,
            location_source: None,
            subdirectory: None,
            top_predictions: vec![],
            category: AssetCategory::Bird,
            review_state: avicull::types::ReviewState::None,
        });
    }

    // 1. Generate with Suppressed policy
    generate_html_catalog_with_policy(
        "1000 Photos Suppressed",
        &items,
        OrganizationMode::InPlace,
        &out_suppressed,
        ThumbnailEmbeddingPolicy::Suppressed,
    )
    .expect("generate suppressed catalog");

    let html_suppressed = fs::read_to_string(&out_suppressed).expect("read suppressed");
    let payload_suppressed = extract_catalog_payload(&html_suppressed);
    let items_json_suppressed =
        serde_json::to_string(&payload_suppressed.items).expect("serialize items");
    let suppressed_size_bytes = items_json_suppressed.len();

    // 2. Generate with Forced policy and simulated base64 micro-thumbnails (~25 KB each)
    let dummy_base64_thumb = format!("data:image/jpeg;base64,{}", "A".repeat(25_000));
    let mut items_embedded = items.clone();
    for item in &mut items_embedded {
        item.relative_preview_path = Some(dummy_base64_thumb.clone());
    }

    generate_html_catalog_with_policy(
        "1000 Photos Forced",
        &items_embedded,
        OrganizationMode::InPlace,
        &out_forced,
        ThumbnailEmbeddingPolicy::Forced,
    )
    .expect("generate forced catalog");

    let html_forced = fs::read_to_string(&out_forced).expect("read forced");
    let payload_forced = extract_catalog_payload(&html_forced);
    let items_json_forced = serde_json::to_string(&payload_forced.items).expect("serialize items");
    let forced_size_bytes = items_json_forced.len();

    // Spec Invariant:
    // Suppressed JSON payload for 1,000 items is ~375 KB (< 380 KB) vs > 20 MB with base64 thumbnails
    assert!(
        suppressed_size_bytes < 380 * 1024,
        "Suppressed JSON payload for 1,000 items must be < 380 KB, got {} bytes ({:.2} KB)",
        suppressed_size_bytes,
        suppressed_size_bytes as f64 / 1024.0
    );
    assert!(
        forced_size_bytes > 20 * 1024 * 1024,
        "Forced embedded JSON payload for 1,000 items must be > 20 MB, got {} bytes ({:.2} MB)",
        forced_size_bytes,
        forced_size_bytes as f64 / (1024.0 * 1024.0)
    );
}

#[test]
fn test_zero_raw_reads_under_suppressed_policy() {
    let dir = tempdir().expect("tempdir");
    let out = dir.path().join("catalog.html");

    // Point active primary to a non-existent RAW path so any fs::read would fail if executed
    let mut item = make_test_item("b1", "IMG_NONEXISTENT", Some("child_trip"));
    item.current_path = dir.path().join("child_trip/IMG_NONEXISTENT.CR2");
    item.primary_image = item.current_path.clone();

    // Suppressed policy should never attempt to read active_primary
    generate_html_catalog_with_policy(
        "Zero Raw Read Trip",
        &[item],
        OrganizationMode::InPlace,
        &out,
        ThumbnailEmbeddingPolicy::Suppressed,
    )
    .expect("catalog generation must succeed with zero RAW reads");

    let html = fs::read_to_string(&out).expect("read catalog");
    let payload = extract_catalog_payload(&html);
    assert_eq!(payload.items.len(), 1);
    assert!(payload.items[0].embedded_thumb_data_uri.is_none());
}

#[test]
fn test_single_trip_nested_subdirectory_resolves_legacy_root_previews() {
    let dir = tempdir().expect("tempdir");
    let out = dir.path().join("catalog.html");

    // Single-trip catalog: preview exists at root's .avicull/previews
    let legacy_previews = dir
        .path()
        .join(avicull::catalog::LEGACY_CATALOG_FILES_DIR)
        .join("previews");
    fs::create_dir_all(&legacy_previews).expect("create legacy previews dir");
    fs::write(legacy_previews.join("2470-1.jpg"), b"fake jpeg bytes").expect("write fake preview");

    // The item is inside a nested subdirectory of the trip, e.g. "2470 trial"
    let items = vec![make_test_item("b1", "2470-1", Some("2470 trial"))];

    generate_html_catalog_with_policy(
        "Seattle Trip",
        &items,
        OrganizationMode::InPlace,
        &out,
        ThumbnailEmbeddingPolicy::Suppressed,
    )
    .expect("generate catalog");

    let html = fs::read_to_string(&out).expect("read catalog");
    let payload = extract_catalog_payload(&html);

    assert_eq!(payload.items.len(), 1);
    let item = &payload.items[0];

    let expected = format!(
        "{}/previews/2470-1.jpg",
        avicull::catalog::LEGACY_CATALOG_FILES_DIR
    );
    assert_eq!(
        item.thumb_src, expected,
        "Single trip nested item must resolve to existing root legacy preview path"
    );
    assert_eq!(
        item.preview_url, expected,
        "Single trip nested item preview_url must resolve to existing root legacy preview path"
    );
}

#[test]
fn test_single_trip_nested_subdirectory_resolves_unhidden_root_previews() {
    let dir = tempdir().expect("tempdir");
    let out = dir.path().join("catalog.html");

    // Single-trip catalog: preview exists at root's avicull_catalog_files/previews
    let unhidden_previews = dir
        .path()
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("previews");
    fs::create_dir_all(&unhidden_previews).expect("create unhidden previews dir");
    fs::write(unhidden_previews.join("2470-1.jpg"), b"fake jpeg bytes")
        .expect("write fake preview");

    let items = vec![make_test_item("b1", "2470-1", Some("2470 trial"))];

    generate_html_catalog_with_policy(
        "Seattle Trip",
        &items,
        OrganizationMode::InPlace,
        &out,
        ThumbnailEmbeddingPolicy::Suppressed,
    )
    .expect("generate catalog");

    let html = fs::read_to_string(&out).expect("read catalog");
    let payload = extract_catalog_payload(&html);

    assert_eq!(payload.items.len(), 1);
    let item = &payload.items[0];

    let expected = format!(
        "{}/previews/2470-1.jpg",
        avicull::catalog::CATALOG_FILES_DIR
    );
    assert_eq!(
        item.thumb_src, expected,
        "Single trip nested item must resolve to unhidden root preview path"
    );
    assert_eq!(
        item.preview_url, expected,
        "Single trip nested item preview_url must resolve to unhidden root preview path"
    );
}

#[test]
fn test_parent_rollup_nested_child_subdirectory_resolves_child_root_previews() {
    let dir = tempdir().expect("tempdir");
    let out = dir.path().join("catalog.html");

    // Parent rollup: child trip is "seattle", preview is at seattle/.avicull/previews/2470-1.jpg
    let child_legacy_previews = dir
        .path()
        .join("seattle")
        .join(avicull::catalog::LEGACY_CATALOG_FILES_DIR)
        .join("previews");
    fs::create_dir_all(&child_legacy_previews).expect("create child legacy previews dir");
    fs::write(child_legacy_previews.join("2470-1.jpg"), b"fake jpeg bytes")
        .expect("write fake preview");

    // The item's subdirectory is "seattle/2470 trial"
    let items = vec![make_test_item("b1", "2470-1", Some("seattle/2470 trial"))];

    generate_html_catalog_with_policy(
        "Parent Rollup",
        &items,
        OrganizationMode::InPlace,
        &out,
        ThumbnailEmbeddingPolicy::Suppressed,
    )
    .expect("generate catalog");

    let html = fs::read_to_string(&out).expect("read catalog");
    let payload = extract_catalog_payload(&html);

    assert_eq!(payload.items.len(), 1);
    let item = &payload.items[0];

    let expected = format!(
        "seattle/{}/previews/2470-1.jpg",
        avicull::catalog::LEGACY_CATALOG_FILES_DIR
    );
    assert_eq!(
        item.thumb_src, expected,
        "Parent rollup nested child item must resolve to child trip's preview path"
    );
    assert_eq!(
        item.preview_url, expected,
        "Parent rollup nested child item preview_url must resolve to child trip's preview path"
    );
}

#[test]
fn test_child_subdirectory_trims_leading_and_trailing_slashes() {
    let dir = tempdir().expect("create temp dir");
    let out = dir.path().join("catalog.html");

    let child_previews = dir
        .path()
        .join("seattle")
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("previews");
    fs::create_dir_all(&child_previews).expect("create child previews dir");
    fs::write(child_previews.join("2470-1.jpg"), b"fake jpeg bytes").expect("write fake preview");

    // Leading and trailing slashes in subdirectory must be trimmed consistently
    let items = vec![make_test_item("b1", "2470-1", Some("/seattle/2470 trial/"))];

    generate_html_catalog_with_policy(
        "Slash Trim Test",
        &items,
        OrganizationMode::InPlace,
        &out,
        ThumbnailEmbeddingPolicy::Suppressed,
    )
    .expect("generate catalog");

    let html = fs::read_to_string(&out).expect("read catalog");
    let payload = extract_catalog_payload(&html);
    assert_eq!(payload.items.len(), 1);
    let expected = format!(
        "seattle/{}/previews/2470-1.jpg",
        avicull::catalog::CATALOG_FILES_DIR
    );
    assert_eq!(
        payload.items[0].thumb_src, expected,
        "Leading/trailing slashes in subdirectory must be trimmed"
    );
}

#[test]
fn test_resolve_relative_preview_path_prefers_webp_over_jpg() {
    let dir = tempdir().expect("create temp dir");
    let previews = dir
        .path()
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("previews");
    fs::create_dir_all(&previews).expect("create previews dir");

    // Only legacy .jpg exists -> fallback to .jpg
    fs::write(previews.join("ONLY_JPG.jpg"), b"fake jpg").expect("write jpg");
    let resolved_jpg =
        avicull::catalog::resolve_relative_preview_path(dir.path(), "ONLY_JPG", None, None);
    assert_eq!(
        resolved_jpg,
        format!(
            "{}/previews/ONLY_JPG.jpg",
            avicull::catalog::CATALOG_FILES_DIR
        )
    );

    // Both .webp and .jpg exist -> prefer .webp
    fs::write(previews.join("BOTH.jpg"), b"fake jpg").expect("write jpg");
    fs::write(previews.join("BOTH.webp"), b"fake webp").expect("write webp");
    let resolved_both =
        avicull::catalog::resolve_relative_preview_path(dir.path(), "BOTH", None, None);
    assert_eq!(
        resolved_both,
        format!("{}/previews/BOTH.webp", avicull::catalog::CATALOG_FILES_DIR)
    );
}

#[test]
fn test_write_webp_preview_resizes_and_encodes_lossy_webp() {
    let dir = tempdir().expect("create temp dir");
    let target = dir.path().join("sample.webp");

    // Build a 1600x1200 gradient image (simulates large embedded camera JPEG)
    let img = image::RgbImage::from_fn(1600, 1200, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
    });
    let mut jpeg_buf = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut jpeg_buf);
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut cursor, image::ImageFormat::Jpeg)
        .expect("encode source jpeg");

    avicull::catalog::write_webp_preview_from_bytes(&jpeg_buf, &target)
        .expect("write webp preview");

    let webp_bytes = fs::read(&target).expect("read webp preview");
    assert!(
        webp_bytes.len() >= 12 && &webp_bytes[0..4] == b"RIFF" && &webp_bytes[8..12] == b"WEBP",
        "output must be a valid WebP file"
    );
    let decoded = image::load_from_memory(&webp_bytes).expect("decode webp");
    assert!(decoded.width() <= 800 && decoded.height() <= 800);
    assert_eq!(decoded.width().max(decoded.height()), 800);
    assert!(
        webp_bytes.len() < jpeg_buf.len(),
        "800px WebP must be smaller than 1600px JPEG"
    );
}

#[test]
fn test_migrate_legacy_jpg_previews_to_webp_atomically_deletes_old_jpg() {
    let dir = tempdir().expect("create temp dir");
    let previews = dir.path().join("previews");
    fs::create_dir_all(&previews).expect("create previews dir");

    // Valid large .jpg
    let valid_jpg = previews.join("IMG_VALID.jpg");
    let img = image::RgbImage::from_fn(1200, 900, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
    });
    image::DynamicImage::ImageRgb8(img)
        .save(&valid_jpg)
        .expect("save valid jpg");

    // Corrupt .jpg must not be deleted
    let corrupt_jpg = previews.join("IMG_CORRUPT.jpg");
    fs::write(&corrupt_jpg, b"not a real jpeg").expect("write corrupt jpg");

    let stats = avicull::catalog::migrate_legacy_jpg_previews(&previews);
    assert_eq!(stats.converted, 1);
    assert_eq!(stats.failed, 1);

    let converted_webp = previews.join("IMG_VALID.webp");
    assert!(converted_webp.exists(), "converted .webp must exist");
    assert!(
        !valid_jpg.exists(),
        "old valid .jpg must be removed after conversion"
    );
    assert!(
        corrupt_jpg.exists(),
        "corrupt .jpg must be retained when conversion fails"
    );
    assert!(
        !previews.join("IMG_CORRUPT.webp").exists(),
        "failed conversion must not leave a .webp file"
    );
}

#[test]
fn test_generate_html_catalog_invalidates_cached_jpeg_micro_thumbnail() {
    let dir = tempdir().expect("create temp dir");
    let db_path = dir
        .path()
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().expect("parent")).expect("create db dir");
    let db = avicull::db::ManifestDb::open_or_create(&db_path).expect("open db");
    db.store_thumbnail("b_stale", "data:image/jpeg;base64,STALE_JPEG_DATA")
        .expect("store stale jpeg thumb");

    let img_path = dir.path().join("IMG_STALE.jpg");
    image::RgbImage::new(400, 300)
        .save(&img_path)
        .expect("save test img");

    let mut item = make_test_item("b_stale", "IMG_STALE", None);
    item.current_path = img_path.clone();
    item.primary_image = img_path;
    item.is_local = Some(true);

    let out = dir.path().join("catalog.html");
    generate_html_catalog_with_policy(
        "Cache Invalidation Trip",
        &[item],
        OrganizationMode::InPlace,
        &out,
        ThumbnailEmbeddingPolicy::Forced,
    )
    .expect("generate catalog");

    let html = fs::read_to_string(&out).expect("read catalog");
    assert!(
        !html.contains("STALE_JPEG_DATA"),
        "Stale cached JPEG micro-thumbnail must be invalidated"
    );
    assert!(
        html.contains("data:image/webp;base64,"),
        "Regenerated micro-thumbnail must be WebP"
    );
}

#[test]
fn test_compact_previews_cli_dry_run_and_convert() {
    use clap::Parser;

    let dir = tempdir().expect("create temp dir");
    let trip_previews = dir
        .path()
        .join("trip_a")
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("previews");
    fs::create_dir_all(&trip_previews).expect("create trip previews dir");
    let legacy_jpg = trip_previews.join("IMG_1001.jpg");
    image::RgbImage::from_fn(900, 600, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 100])
    })
    .save(&legacy_jpg)
    .expect("save legacy jpg");

    let cli_dry = avicull::cli::Cli::try_parse_from([
        "avicull",
        "compact-previews",
        "--input",
        dir.path().to_str().expect("utf8 path"),
        "--dry-run",
    ])
    .expect("parse compact-previews --dry-run");
    avicull::cli_runtime::run_command(cli_dry.command).expect("run compact-previews dry-run");
    assert!(legacy_jpg.exists(), "dry-run must leave .jpg intact");
    assert!(
        !trip_previews.join("IMG_1001.webp").exists(),
        "dry-run must not write .webp"
    );

    let cli_run = avicull::cli::Cli::try_parse_from([
        "avicull",
        "compact-previews",
        "--input",
        dir.path().to_str().expect("utf8 path"),
    ])
    .expect("parse compact-previews");
    avicull::cli_runtime::run_command(cli_run.command).expect("run compact-previews");
    assert!(!legacy_jpg.exists(), "compaction must remove legacy .jpg");
    assert!(
        trip_previews.join("IMG_1001.webp").exists(),
        "compaction must create .webp"
    );
}
