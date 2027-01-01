//! Integration tests for symlink and `SF_DATALESS` hardening of preview file access.

use avicull::catalog::previews::{resolve_preview_bytes, PreviewBytesResult};
use avicull::catalog::service::CatalogRow;
use avicull::types::{
    AssetCategory, ReviewState, RoutingTier, CATALOG_FILES_DIR, LEGACY_CATALOG_FILES_DIR,
};
use image::{ImageBuffer, Rgb};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn sample_webp_bytes() -> Vec<u8> {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
        ImageBuffer::from_fn(16, 12, |x, y| Rgb([(x * 10) as u8, 180, (y * 18) as u8]));
    let dyn_img = image::DynamicImage::ImageRgb8(img);
    webp::Encoder::from_image(&dyn_img)
        .unwrap()
        .encode(75.0)
        .to_vec()
}

fn sample_jpeg_bytes() -> Vec<u8> {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
        ImageBuffer::from_fn(16, 12, |x, y| Rgb([(x * 16) as u8, (y * 20) as u8, 128]));
    let dyn_img = image::DynamicImage::ImageRgb8(img);
    let mut cursor = std::io::Cursor::new(Vec::new());
    dyn_img
        .write_to(&mut cursor, image::ImageFormat::Jpeg)
        .unwrap();
    cursor.into_inner()
}

fn sample_raw_with_embedded_jpeg() -> Vec<u8> {
    let jpeg = sample_jpeg_bytes();
    let mut data = Vec::new();
    data.extend_from_slice(b"II\x2a\x00");
    data.extend_from_slice(&8u32.to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());

    let preview_offset = 40u32;
    data.extend_from_slice(&0x0111u16.to_le_bytes());
    data.extend_from_slice(&4u16.to_le_bytes());
    data.extend_from_slice(&1u32.to_le_bytes());
    data.extend_from_slice(&preview_offset.to_le_bytes());

    data.extend_from_slice(&0x0117u16.to_le_bytes());
    data.extend_from_slice(&4u16.to_le_bytes());
    data.extend_from_slice(&1u32.to_le_bytes());
    data.extend_from_slice(&(jpeg.len() as u32).to_le_bytes());

    data.extend_from_slice(&0u32.to_le_bytes());
    data.resize(preview_offset as usize, 0);
    data.extend_from_slice(&jpeg);
    data
}

fn base_row(root: &Path, stem: &str) -> CatalogRow {
    CatalogRow {
        bundle_id: format!("b-{stem}"),
        original_stem: stem.to_string(),
        primary_image: root.join(format!("{stem}.ARW")),
        current_path: root.join(format!("{stem}.ARW")),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_path: Some(PathBuf::from(format!("{stem}.ARW"))),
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
    }
}

#[test]
fn test_preview_rejects_symlink_escape_outside_archive_root() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("archive");
    let unhidden_dir = root.join(CATALOG_FILES_DIR).join("previews");
    let legacy_dir = root.join(LEGACY_CATALOG_FILES_DIR).join("previews");
    fs::create_dir_all(&unhidden_dir).unwrap();
    fs::create_dir_all(&legacy_dir).unwrap();

    let outside_dir = temp.path().join("outside");
    fs::create_dir_all(&outside_dir).unwrap();
    let outside_webp = outside_dir.join("outside.webp");
    fs::write(&outside_webp, sample_webp_bytes()).unwrap();
    let outside_jpg = outside_dir.join("outside.jpg");
    fs::write(&outside_jpg, sample_jpeg_bytes()).unwrap();

    std::os::unix::fs::symlink(&outside_webp, unhidden_dir.join("IMG_LINK.webp")).unwrap();
    std::os::unix::fs::symlink(&outside_jpg, legacy_dir.join("IMG_LEGACY.jpg")).unwrap();

    let row = base_row(&root, "IMG_LINK");
    assert_eq!(
        resolve_preview_bytes(&row, &root, false),
        PreviewBytesResult::Missing
    );
    assert_eq!(
        resolve_preview_bytes(&row, &root, true),
        PreviewBytesResult::Missing
    );

    let legacy_row = base_row(&root, "IMG_LEGACY");
    assert_eq!(
        resolve_preview_bytes(&legacy_row, &root, false),
        PreviewBytesResult::Missing
    );
}

#[test]
fn test_preview_rejects_symlinked_evicted_row_cache_and_source_targets() {
    // This integration test covers symlink rejection on rows already marked evicted
    // (`SF_DATALESS` flag semantics are covered by the `types` metadata-probe unit test).
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("archive");
    let previews_dir = root.join(CATALOG_FILES_DIR).join("previews");
    fs::create_dir_all(&previews_dir).unwrap();

    // A symlinked preview cache entry must be rejected before its target is ever opened.
    let data_dir = temp.path().join("cloud");
    fs::create_dir_all(&data_dir).unwrap();
    let evicted_webp = data_dir.join("evicted.webp");
    fs::write(&evicted_webp, sample_webp_bytes()).unwrap();
    std::os::unix::fs::symlink(&evicted_webp, previews_dir.join("IMG_EVICTED.webp")).unwrap();

    let mut preview_row = base_row(&root, "IMG_EVICTED");
    preview_row.is_evicted = true;

    assert_eq!(
        resolve_preview_bytes(&preview_row, &root, false),
        PreviewBytesResult::CloudEvicted
    );
    assert_eq!(
        resolve_preview_bytes(&preview_row, &root, true),
        PreviewBytesResult::CloudEvicted
    );
    assert!(
        fs::symlink_metadata(data_dir.join("evicted.webp"))
            .unwrap()
            .file_type()
            .is_file(),
        "evicted target must not be replaced or modified"
    );

    // A symlinked source image pointing at an evicted target must also not be opened.
    let evicted_jpg = data_dir.join("evicted_source.jpg");
    fs::write(&evicted_jpg, sample_jpeg_bytes()).unwrap();
    let companion_link = root.join("IMG_SOURCE.JPG");
    std::os::unix::fs::symlink(&evicted_jpg, &companion_link).unwrap();

    let mut source_row = base_row(&root, "IMG_SOURCE");
    source_row.companion_images = vec![companion_link];
    source_row.is_evicted = true;

    assert_eq!(
        resolve_preview_bytes(&source_row, &root, false),
        PreviewBytesResult::CloudEvicted
    );
}

#[test]
fn test_preview_rejects_symlinked_subdirectory_escape() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("archive");
    fs::create_dir_all(&root).unwrap();

    let outside_trip = temp.path().join("outside_trip");
    let outside_previews = outside_trip.join(CATALOG_FILES_DIR).join("previews");
    fs::create_dir_all(&outside_previews).unwrap();
    fs::write(outside_previews.join("IMG_SUB.webp"), sample_webp_bytes()).unwrap();

    std::os::unix::fs::symlink(&outside_trip, root.join("escape_trip")).unwrap();

    let mut row = base_row(&root, "IMG_SUB");
    row.subdirectory = Some("escape_trip".to_string());

    assert_eq!(
        resolve_preview_bytes(&row, &root, false),
        PreviewBytesResult::Missing
    );
    assert_eq!(
        resolve_preview_bytes(&row, &root, true),
        PreviewBytesResult::Missing
    );
}

#[test]
fn test_preview_rejects_symlinked_parent_escape_for_source_images() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("archive");
    fs::create_dir_all(&root).unwrap();

    let outside = temp.path().join("outside_sources");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("escaped_companion.JPG"), sample_jpeg_bytes()).unwrap();
    fs::write(outside.join("escaped_primary.JPG"), sample_jpeg_bytes()).unwrap();
    fs::write(
        outside.join("escaped_raw.ARW"),
        sample_raw_with_embedded_jpeg(),
    )
    .unwrap();
    std::os::unix::fs::symlink(&outside, root.join("escaped_dir")).unwrap();

    let mut companion_row = base_row(&root, "IMG_COMPANION");
    companion_row.companion_images = vec![root.join("escaped_dir").join("escaped_companion.JPG")];
    assert_eq!(
        resolve_preview_bytes(&companion_row, &root, false),
        PreviewBytesResult::Missing
    );
    assert_eq!(
        resolve_preview_bytes(&companion_row, &root, true),
        PreviewBytesResult::Missing
    );

    let mut primary_row = base_row(&root, "IMG_PRIMARY");
    let escaped_primary = root.join("escaped_dir").join("escaped_primary.JPG");
    primary_row.primary_image = escaped_primary.clone();
    primary_row.current_path = escaped_primary;
    assert_eq!(
        resolve_preview_bytes(&primary_row, &root, false),
        PreviewBytesResult::Missing
    );
    assert_eq!(
        resolve_preview_bytes(&primary_row, &root, true),
        PreviewBytesResult::Missing
    );

    let mut raw_row = base_row(&root, "IMG_RAW");
    let escaped_raw = root.join("escaped_dir").join("escaped_raw.ARW");
    raw_row.primary_image = escaped_raw.clone();
    raw_row.current_path = escaped_raw;
    assert_eq!(
        resolve_preview_bytes(&raw_row, &root, false),
        PreviewBytesResult::Missing
    );
    assert_eq!(
        resolve_preview_bytes(&raw_row, &root, true),
        PreviewBytesResult::Missing
    );
}
