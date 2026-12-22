//! # In-Place Catalog Output & Alias Tests
//!
//! Validates `catalog.html` generation and `bird_catalog.html` compatibility alias in `--mode in-place`.

use crate::common::setup_fixture_models_dir;
use std::fs::{self, File};
use std::io::Write;
use std::process::Command;
use tempfile::tempdir;

#[test]
fn test_catalog_filename_is_catalog_html() {
    let temp = tempdir().unwrap();
    let fixture_models_dir = setup_fixture_models_dir(temp.path());

    let input_dir = temp.path().join("photos");
    let trip_dir = input_dir.join("Leh");
    fs::create_dir_all(&trip_dir).unwrap();

    let img_path = trip_dir.join("IMG_1001.JPG");
    let mut file = File::create(&img_path).unwrap();
    file.write_all(b"fake jpeg image data").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            input_dir.to_str().unwrap(),
            "--models-dir",
            fixture_models_dir.to_str().unwrap(),
            "--no-prompt",
        ])
        .output()
        .expect("run avicull organize");

    assert!(output.status.success(), "avicull organize should succeed");

    assert_eq!(
        avicull::catalog::DEFAULT_CATALOG_FILENAME,
        "catalog.html",
        "DEFAULT_CATALOG_FILENAME must be catalog.html"
    );

    let catalog_path = input_dir.join("catalog.html");
    assert!(
        catalog_path.exists(),
        "catalog.html must exist at input root"
    );
    let meta = fs::metadata(&catalog_path).expect("catalog.html metadata");
    assert!(meta.len() > 0, "catalog.html must exist and be non-empty");

    let legacy_alias = input_dir.join("bird_catalog.html");
    assert!(
        legacy_alias.exists(),
        "bird_catalog.html backwards-compatible alias must exist at input root"
    );
}

#[test]
fn test_catalog_hybrid_rendering_and_thumbnail_fallback() {
    let temp = tempdir().unwrap();
    let fixture_models_dir = setup_fixture_models_dir(temp.path());

    let input_dir = temp.path().join("photos");
    let trip_dir = input_dir.join("Leh");
    fs::create_dir_all(&trip_dir).unwrap();

    let img_path = trip_dir.join("IMG_2001.JPG");
    image::RgbImage::from_fn(32, 24, |x, y| {
        image::Rgb([(x * 8) as u8, (y * 10) as u8, 128])
    })
    .save(&img_path)
    .expect("save valid test jpeg");

    let output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            input_dir.to_str().unwrap(),
            "--models-dir",
            fixture_models_dir.to_str().unwrap(),
            "--no-prompt",
        ])
        .output()
        .expect("run avicull organize");

    assert!(output.status.success(), "avicull organize should succeed");

    let catalog_path = input_dir.join("bird_catalog.html");
    assert!(catalog_path.exists(), "bird_catalog.html must exist");

    // 1. Verify thumbnail generation in avicull_catalog_files/previews/<stem>.webp
    let preview_path = input_dir
        .join(avicull::CATALOG_FILES_DIR)
        .join("previews/IMG_2001.webp");
    assert!(
        preview_path.exists(),
        "Thumbnail must exist at avicull_catalog_files/previews/IMG_2001.webp"
    );

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // 2. Verify html contains hybrid attributes: data-local-src, data-thumb-src, data-is-local
    assert!(
        html_content.contains("data-local-src="),
        "Card must contain data-local-src attribute"
    );
    assert!(
        html_content.contains("data-thumb-src="),
        "Card must contain data-thumb-src attribute"
    );
    assert!(
        html_content.contains("data-is-local="),
        "Card must contain data-is-local attribute"
    );
    assert!(
        html_content.contains(&format!(
            "{}/previews/IMG_2001.webp",
            avicull::CATALOG_FILES_DIR
        )),
        "HTML must reference avicull_catalog_files/previews/IMG_2001.webp"
    );

    // 3. Verify onerror fallback handler swaps to dataset.thumbSrc and adds evicted class
    assert!(
        html_content.contains("dataset.thumbSrc") || html_content.contains("dataset['thumbSrc']"),
        "HTML onerror fallback must reference dataset.thumbSrc"
    );
    assert!(
        html_content.contains("evicted"),
        "HTML onerror fallback must apply evicted class"
    );

    // 4. Verify apply_corrections.sh includes fileproviderctl evict check
    assert!(
        html_content.contains("fileproviderctl evict"),
        "Correction script generator must include fileproviderctl evict safeguard"
    );
}
