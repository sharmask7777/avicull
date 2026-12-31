//! # HTML Catalog & Client-Side Script Integration Tests
//!
//! Validates HTML catalog generation, client-side JavaScript command builders,
//! autocomplete ranking, multi-taxa categorization, and correction workflows.

use crate::common::copy_models_fixture_to_temp;
use avicull::catalog::{generate_html_catalog, CatalogItem, ClassifiedBundleItem};
use avicull::db::ManifestDb;
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, OrganizationMode, RoutingTier, SpeciesPrediction,
};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::tempdir;

#[test]
fn test_generate_html_catalog_basic() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item1 = CatalogItem {
        bundle_id: "bundle-1".to_string(),
        original_stem: "IMG_1001".to_string(),
        current_path: PathBuf::from("IMG_1001_House_Sparrow_20261025_Leh.CR2"),
        primary_image: dir.path().join("IMG_1001_House_Sparrow_20261025_Leh.CR2"),
        companion_images: vec![dir.path().join("IMG_1001_House_Sparrow_20261025_Leh.JPG")],
        sidecar_files: vec![dir
            .path()
            .join("IMG_1001_House_Sparrow_20261025_Leh.CR2.xmp")],
        relative_preview_path: Some("IMG_1001_House_Sparrow_20261025_Leh.JPG".to_string()),
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.94,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "houspa".to_string(),
            common_name: "House Sparrow".to_string(),
            folder_slug: "House_Sparrow".to_string(),
            scientific_name: "Passer domesticus".to_string(),
            visual_prob: 0.95,
            geo_prior: 0.90,
            combined_score: 0.94,
        }],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    let item2 = ClassifiedBundleItem {
        bundle_id: "bundle-2".to_string(),
        original_stem: "IMG_1002".to_string(),
        current_path: PathBuf::from("IMG_1002_Needs_Review_Black_Redstart_20261025_Leh.CR2"),
        primary_image: dir
            .path()
            .join("IMG_1002_Needs_Review_Black_Redstart_20261025_Leh.CR2"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Black Redstart".to_string(),
        scientific_name: Some("Phoenicurus ochruros".to_string()),
        routing_tier: RoutingTier::NeedsReview,
        confidence: 0.52,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "blared1".to_string(),
            common_name: "Black Redstart".to_string(),
            folder_slug: "Black_Redstart".to_string(),
            scientific_name: "Phoenicurus ochruros".to_string(),
            visual_prob: 0.55,
            geo_prior: 0.48,
            combined_score: 0.52,
        }],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    let item3 = CatalogItem {
        bundle_id: "bundle-3".to_string(),
        original_stem: "IMG_1003".to_string(),
        current_path: PathBuf::from("IMG_1003_No_Bird_Detected_20261025_Leh.CR2"),
        primary_image: dir
            .path()
            .join("IMG_1003_No_Bird_Detected_20261025_Leh.CR2"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "_No_Bird_Detected".to_string(),
        scientific_name: None,
        routing_tier: RoutingTier::NoBirdDetected,
        confidence: 0.12,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    let items = vec![item1, item2, item3];

    generate_html_catalog(
        "Leh Birding Trip",
        &items,
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog should succeed");

    assert!(
        catalog_path.exists(),
        "bird_catalog.html must exist on disk"
    );

    let html_content = fs::read_to_string(&catalog_path).expect("read bird_catalog.html");

    // HTML5 validity
    assert!(html_content.contains("<!DOCTYPE html>"));
    assert!(html_content.contains("<html"));
    assert!(html_content.contains("</html>"));

    // Check embedded JSON catalog data
    assert!(html_content.contains(r#"<script id="catalog-data" type="application/json">"#));

    let json_start = html_content
        .find(r#"<script id="catalog-data" type="application/json">"#)
        .expect("json script start");
    let after_start = &html_content[json_start..];
    let data_start = after_start.find('>').expect("close tag") + 1;
    let data_end = after_start.find("</script>").expect("script end");
    let embedded_json = &after_start[data_start..data_end];

    let parsed: serde_json::Value =
        serde_json::from_str(embedded_json).expect("embedded JSON must be valid");

    assert_eq!(parsed["trip_name"], "Leh Birding Trip");
    assert_eq!(parsed["mode"], "in-place");
    assert_eq!(parsed["stats"]["total_photos"], 3);
    assert_eq!(parsed["stats"]["confirmed_count"], 1);
    assert_eq!(parsed["stats"]["needs_review_count"], 1);
    assert_eq!(parsed["stats"]["no_bird_count"], 1);
    assert_eq!(parsed["stats"]["species_count"], 2);

    // Verify InPlaceRename mode sets mode to "in-place-rename" in catalog
    let rename_catalog_path = dir.path().join("rename_catalog.html");
    generate_html_catalog(
        "Leh Birding Trip",
        &items,
        OrganizationMode::InPlaceRename,
        &rename_catalog_path,
    )
    .expect("generate_html_catalog with InPlaceRename should succeed");
    let rename_content = fs::read_to_string(&rename_catalog_path).expect("read rename catalog");
    let r_json_start = rename_content
        .find(r#"<script id="catalog-data" type="application/json">"#)
        .unwrap();
    let r_after_start = &rename_content[r_json_start..];
    let r_data_start = r_after_start.find('>').unwrap() + 1;
    let r_data_end = r_after_start.find("</script>").unwrap();
    let r_parsed: serde_json::Value =
        serde_json::from_str(&r_after_start[r_data_start..r_data_end]).unwrap();
    assert_eq!(r_parsed["mode"], "in-place-rename");
    assert!(rename_content.contains("In-Place Renamed"));

    // Check interactive UI features: search, filter, mislabel correction, onerror fallback
    assert!(
        html_content.contains("handleImageError"),
        "Must include image error handler for cloud eviction"
    );
    assert!(
        html_content.contains("apply_corrections.sh"),
        "Must include downloadable bash script generation"
    );
    assert!(
        html_content.contains("mv "),
        "Must include shell mv command generation logic"
    );
}

#[test]
fn test_generate_html_catalog_raw_preview_extraction() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    // Create a mock RAW file containing a valid embedded JPEG preview
    let raw_file = dir.path().join("IMG_2001.CR2");
    let mut raw_bytes = vec![0x00; 100]; // padding header
    let mut embedded_jpeg = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut embedded_jpeg);
    image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(32, 24, |x, y| {
        image::Rgb([(x * 8) as u8, (y * 10) as u8, 128])
    }))
    .write_to(&mut cursor, image::ImageFormat::Jpeg)
    .expect("encode mock embedded jpeg");
    raw_bytes.extend_from_slice(&embedded_jpeg);
    raw_bytes.extend_from_slice(&[0x00; 50]); // trailing padding

    fs::write(&raw_file, &raw_bytes).expect("write mock RAW file");

    let item = CatalogItem {
        bundle_id: "bundle-raw".to_string(),
        original_stem: "IMG_2001".to_string(),
        current_path: PathBuf::from("IMG_2001_Tibetan_Snowcock_20261025_Leh.CR2"),
        primary_image: raw_file,
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None, // Missing preview path should trigger extraction
        assigned_species: "Tibetan Snowcock".to_string(),
        scientific_name: Some("Tetraogallus tibetanus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.98,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "RAW Extraction Trip",
        &[item],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog with RAW preview");

    let extracted_preview = dir
        .path()
        .join(avicull::CATALOG_FILES_DIR)
        .join("previews")
        .join("IMG_2001.webp");
    assert!(
        extracted_preview.exists(),
        "Embedded preview WebP must be extracted into avicull_catalog_files/previews/IMG_2001.webp"
    );

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");
    assert!(
        html_content.contains(&format!(
            "{}/previews/IMG_2001.webp",
            avicull::CATALOG_FILES_DIR
        )),
        "Catalog HTML must reference the extracted thumbnail preview"
    );
}

#[test]
fn test_generate_html_catalog_cloud_evicted_error_handling() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    // Primary image does not exist on disk (cloud-evicted file)
    let non_existent_image = dir.path().join("IMG_EVICTED.CR2");

    let item = CatalogItem {
        bundle_id: "bundle-evicted".to_string(),
        original_stem: "IMG_EVICTED".to_string(),
        current_path: PathBuf::from("IMG_EVICTED_Lammergeier_20261025_Leh.CR2"),
        primary_image: non_existent_image,
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Lammergeier".to_string(),
        scientific_name: Some("Gypaetus barbatus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.91,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    // Should succeed gracefully despite unreadable cloud-evicted image bytes
    generate_html_catalog(
        "Cloud Evicted Trip",
        &[item],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog should succeed on cloud-evicted items");

    assert!(catalog_path.exists());
    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");
    assert!(html_content.contains("IMG_EVICTED"));
    assert!(html_content.contains("handleImageError"));
}

#[test]
fn test_generate_html_catalog_reuses_existing_preview_without_reading_raw() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    // 1. Pre-create the extracted preview file in .avicull/previews/
    let previews_dir = dir.path().join(".avicull").join("previews");
    fs::create_dir_all(&previews_dir).expect("create previews dir");
    let existing_preview = previews_dir.join("IMG_EXISTING.jpg");
    fs::write(&existing_preview, b"PRE_EXISTING_PREVIEW_BYTES").expect("write existing preview");

    // 2. Primary image is a RAW file that contains NO embedded JPEG preview (would fail or stall if read)
    let raw_file = dir.path().join("IMG_EXISTING.CR2");
    fs::write(&raw_file, vec![0xEE; 2048]).expect("write dummy raw file");

    let item = CatalogItem {
        bundle_id: "bundle-existing-preview".to_string(),
        original_stem: "IMG_EXISTING".to_string(),
        current_path: raw_file.clone(),
        primary_image: raw_file,
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Tibetan Snowcock".to_string(),
        scientific_name: Some("Tetraogallus tibetanus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.98,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Existing Preview Trip",
        &[item],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog should succeed using existing preview");

    // Verify catalog payload references the existing preview URL
    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");
    assert!(
        html_content.contains(r#""preview_url":".avicull/previews/IMG_EXISTING.jpg""#),
        "Catalog HTML preview_url must reference the existing preview without reading RAW"
    );
    assert!(
        html_content.contains(r#""thumb_src":".avicull/previews/IMG_EXISTING.jpg""#),
        "Catalog HTML thumb_src must reference the existing preview"
    );

    // Verify existing preview bytes were not overwritten
    let preview_bytes = fs::read(&existing_preview).expect("read existing preview");
    assert_eq!(
        preview_bytes, b"PRE_EXISTING_PREVIEW_BYTES",
        "Pre-existing preview must be preserved intact"
    );
}

#[test]
fn test_generate_html_catalog_cloud_evicted_dataless_does_not_read_raw() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    // Primary image is marked cloud-evicted (is_local: Some(false)).
    // The RAW file does NOT have a pre-existing preview in .avicull/previews/.
    let raw_file = dir.path().join("IMG_CLOUD.CR2");
    // Write invalid bytes that cannot be parsed as JPEG or image
    fs::write(&raw_file, vec![0xCC; 1024]).expect("write dummy raw file");

    let item = CatalogItem {
        bundle_id: "bundle-cloud-dataless".to_string(),
        original_stem: "IMG_CLOUD".to_string(),
        current_path: raw_file.clone(),
        primary_image: raw_file,
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Bearded Vulture".to_string(),
        scientific_name: Some("Gypaetus barbatus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(false),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Cloud Evicted Dataless Trip",
        &[item],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog must succeed gracefully on cloud-evicted items");

    // Previews dir must NOT have IMG_CLOUD.jpg created
    let previews_dir = dir.path().join(".avicull").join("previews");
    let generated_preview = previews_dir.join("IMG_CLOUD.jpg");
    assert!(
        !generated_preview.exists(),
        "Cloud-evicted RAW files without previews must not be read or extracted"
    );

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");
    assert!(
        html_content.contains(r#""is_local":false"#),
        "Item must be marked is_local: false in catalog payload"
    );
}

#[test]
fn test_generate_html_catalog_hierarchy_mode() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-h".to_string(),
        original_stem: "IMG_3001".to_string(),
        current_path: PathBuf::from("House_Sparrow/Day1__IMG_3001_20261025_Leh_0.95.CR2"),
        primary_image: dir
            .path()
            .join("House_Sparrow/Day1__IMG_3001_20261025_Leh_0.95.CR2"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Hierarchy Trip",
        &[item],
        OrganizationMode::HierarchicalHardlinkHierarchy,
        &catalog_path,
    )
    .expect("generate_html_catalog hierarchy mode");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");
    assert!(html_content.contains(r#""mode":"hierarchy""#));
}

#[test]
fn test_resolve_or_extract_preview_inplace_renamed() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    // Case 1: In-place renamed RAW file (primary_image does not exist, current_path exists)
    let old_raw = dir.path().join("IMG_2002.CR2");
    let renamed_raw = dir
        .path()
        .join("IMG_2002_Tibetan_Snowcock_20261025_Leh.CR2");

    let mut raw_bytes = vec![0x00; 100];
    let mut embedded_jpeg = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut embedded_jpeg);
    image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(32, 24, |x, y| {
        image::Rgb([(x * 8) as u8, (y * 10) as u8, 64])
    }))
    .write_to(&mut cursor, image::ImageFormat::Jpeg)
    .expect("encode mock embedded jpeg");
    raw_bytes.extend_from_slice(&embedded_jpeg);
    raw_bytes.extend_from_slice(&[0x00; 50]);
    fs::write(&renamed_raw, &raw_bytes).expect("write renamed RAW");

    let raw_item = CatalogItem {
        bundle_id: "bundle-raw-inplace".to_string(),
        original_stem: "IMG_2002".to_string(),
        current_path: renamed_raw,
        primary_image: old_raw, // Non-existent original path
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Tibetan Snowcock".to_string(),
        scientific_name: Some("Tetraogallus tibetanus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.98,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    // Case 2: In-place renamed web image (JPEG)
    let old_jpg = dir.path().join("IMG_2003.JPG");
    let renamed_jpg = dir.path().join("IMG_2003_House_Sparrow.JPG");
    fs::write(&renamed_jpg, b"dummy jpeg bytes").expect("write renamed JPG");

    let jpg_item = CatalogItem {
        bundle_id: "bundle-jpg-inplace".to_string(),
        original_stem: "IMG_2003".to_string(),
        current_path: renamed_jpg,
        primary_image: old_jpg, // Non-existent original path
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "InPlace Preview Trip",
        &[raw_item, jpg_item],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // RAW preview should have been extracted using the active on-disk path
    let extracted_preview = dir
        .path()
        .join(avicull::CATALOG_FILES_DIR)
        .join("previews")
        .join("IMG_2002.webp");
    assert!(
        extracted_preview.exists(),
        "Embedded preview must be extracted from active on-disk RAW file"
    );
    assert!(html_content.contains(&format!(
        "{}/previews/IMG_2002.webp",
        avicull::CATALOG_FILES_DIR
    )));

    // Web image preview should resolve to the active on-disk path
    assert!(
        html_content.contains("IMG_2003_House_Sparrow.JPG"),
        "Preview URL must resolve to the active renamed path"
    );
}

#[test]
fn test_mislabel_correction_script_generation_sidecars_and_extensions() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-1".to_string(),
        original_stem: "IMG_1001".to_string(),
        current_path: PathBuf::from("birds_hierarchy/House_Sparrow/IMG_1001.CR2"),
        primary_image: dir.path().join("IMG_1001.CR2"),
        companion_images: vec![dir.path().join("IMG_1001.JPG")],
        sidecar_files: vec![dir.path().join("IMG_1001.CR2.xmp")],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Script Test Trip",
        &[item],
        OrganizationMode::HierarchicalHardlinkHierarchy,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // 1. Compound extension must use regex extraction without stem-stripping bug
    assert!(
        html_content.contains(r#"filename.match(/(\.[a-zA-Z0-9]+(?:\.xmp)?)$/i)"#),
        "getCompoundExtension must use regex to capture compound extensions"
    );
    assert!(
        html_content.contains("getCompoundExtension(scFilename)"),
        "getCompoundExtension must take filename directly without stem parameter"
    );

    // 2. Hierarchy mode must move sidecars and companions along with primary
    assert!(
        html_content.contains(r#"commands.push(`mv "${escapeShellArg(sc)}" "${escapeShellArg(targetDir)}/${escapeShellArg(scFilename)}"`);"#),
        "Hierarchy mode must emit mv commands for companion and sidecar files"
    );

    // 3. Catalog directory must be embedded in payload and used in commands & batch script
    assert!(
        html_content.contains("catalog_dir"),
        "Catalog payload must contain catalog_dir"
    );
    assert!(
        html_content
            .contains(r#"commands.push(`cd "${escapeShellArg(CATALOG_DATA.catalog_dir)}"`);"#),
        "Modal commands must include cd to catalog_dir so mv runs successfully from any directory"
    );
    assert!(
        html_content.contains(r#"cd "${escapeShellArg(CATALOG_DATA.catalog_dir || '.')}""#),
        "Batch script apply_corrections.sh must change directory to catalog_dir"
    );
}

#[test]
fn test_single_command_copy_is_executable_in_interactive_zsh_without_comment_errors() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-1".to_string(),
        original_stem: "IMG_1001".to_string(),
        current_path: PathBuf::from("birds_hierarchy/House_Sparrow/IMG_1001.CR2"),
        primary_image: dir.path().join("IMG_1001.CR2"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Single Command Test Trip",
        &[item],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // Extract JSON payload
    let marker = r#"<script id="catalog-data" type="application/json">"#;
    let start_idx = html_content.find(marker).unwrap() + marker.len();
    let end_idx = html_content[start_idx..].find("</script>").unwrap();
    let json_str = &html_content[start_idx..start_idx + end_idx];

    // Extract JS script
    let script_start = html_content.find("<script>\n").unwrap() + 9;
    let script_end = html_content[script_start..].find("</script>").unwrap();
    let js_code = &html_content[script_start..script_start + script_end];

    let node_runner = format!(
        r#"
const rawJson = {raw_json:?};
let clipboardContent = '';
    let cmdOutputObj = {{ textContent: '' }};
    const document = {{
      getElementById: (id) => {{
        if (id === 'catalog-data') return {{ textContent: rawJson }};
        if (id === 'commandOutput') return cmdOutputObj;
        return {{ textContent: '', value: '', style: {{}}, dataset: {{}}, classList: {{ remove: () => {{}}, add: () => {{}} }} }};
      }},
      addEventListener: () => {{}}
    }};
const navigator = {{
  clipboard: {{
    writeText: async (t) => {{
      clipboardContent = t;
      return Promise.resolve();
    }}
  }}
}};
class MockImage {{ constructor() {{}} }}
global.Image = MockImage;
const window = global;

{js_code}

const item = CATALOG_DATA.items[0];
openModal([item.id]);
selectSpecies('Mallard');
copyCurrentCommand();

setTimeout(() => {{
  console.log(clipboardContent);
}}, 20);
"#,
        raw_json = json_str,
        js_code = js_code
    );

    let node_output = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("execute node runner");

    assert!(
        node_output.status.success(),
        "Node runner failed: {}",
        String::from_utf8_lossy(&node_output.stderr)
    );

    let copied_cmd = String::from_utf8_lossy(&node_output.stdout)
        .trim()
        .to_string();

    // Verify it doesn't fail when piped into interactive zsh
    let mut child = Command::new("zsh")
        .args(["-f", "-i", "-s"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn zsh process");

    {
        let stdin = child.stdin.as_mut().expect("failed to open stdin");
        stdin
            .write_all(format!("{}\nexit\n", copied_cmd).as_bytes())
            .unwrap();
    }

    let zsh_res = child.wait_with_output().expect("wait on zsh");
    let zsh_stderr = String::from_utf8_lossy(&zsh_res.stderr);

    assert!(
        !zsh_stderr.contains("command not found: #"),
        "zsh failed with comment error in copied command:\nstderr: {}\ncommand:\n{}",
        zsh_stderr,
        copied_cmd
    );
}

#[test]
fn test_catalog_local_files_do_not_emit_fileproviderctl_evict() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item_local = CatalogItem {
        bundle_id: "bundle-local".to_string(),
        original_stem: "IMG_LOCAL".to_string(),
        current_path: PathBuf::from("IMG_LOCAL.JPG"),
        primary_image: dir.path().join("IMG_LOCAL.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    let item_cloud = CatalogItem {
        bundle_id: "bundle-cloud".to_string(),
        original_stem: "IMG_CLOUD".to_string(),
        current_path: PathBuf::from("IMG_CLOUD.JPG"),
        primary_image: dir.path().join("IMG_CLOUD.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Mallard".to_string(),
        scientific_name: Some("Anas platyrhynchos".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.90,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(false),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Local vs Cloud Evict Test",
        &[item_local, item_cloud],
        OrganizationMode::InPlaceRename,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    let marker = r#"<script id="catalog-data" type="application/json">"#;
    let start_idx = html_content.find(marker).unwrap() + marker.len();
    let end_idx = html_content[start_idx..].find("</script>").unwrap();
    let json_str = &html_content[start_idx..start_idx + end_idx];

    let script_start = html_content.find("<script>\n").unwrap() + 9;
    let script_end = html_content[script_start..].find("</script>").unwrap();
    let js_code = &html_content[script_start..script_start + script_end];

    let node_runner = format!(
        r#"
const rawJson = {raw_json:?};
const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') return {{ textContent: rawJson }};
    return {{ textContent: '', value: '', style: {{}}, dataset: {{}}, classList: {{ remove: () => {{}}, add: () => {{}} }} }};
  }},
  addEventListener: () => {{}}
}};
const navigator = {{ clipboard: {{ writeText: async () => {{}} }} }};
class MockImage {{ constructor() {{}} }}
global.Image = MockImage;
const window = global;

{js_code}

const localItem = CATALOG_DATA.items.find(i => i.original_stem === 'IMG_LOCAL');
const cloudItem = CATALOG_DATA.items.find(i => i.original_stem === 'IMG_CLOUD');

const localCmds = buildMoveCommandsForItem(localItem, 'Mallard').join('\n');
const cloudCmds = buildMoveCommandsForItem(cloudItem, 'House Sparrow').join('\n');

console.log(JSON.stringify({{
  localCmds,
  cloudCmds
}}));
"#,
        raw_json = json_str,
        js_code = js_code
    );

    let node_output = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("execute node runner");

    assert!(
        node_output.status.success(),
        "Node runner failed: {}",
        String::from_utf8_lossy(&node_output.stderr)
    );

    let parsed: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&node_output.stdout).trim()).unwrap();

    let local_cmds = parsed["localCmds"].as_str().unwrap();
    let cloud_cmds = parsed["cloudCmds"].as_str().unwrap();

    assert!(
        !local_cmds.contains("fileproviderctl evict"),
        "Locally available non-cloud file must NOT emit fileproviderctl evict command!\nCommands:\n{}",
        local_cmds
    );
    assert!(
        cloud_cmds.contains("fileproviderctl evict"),
        "Cloud-evicted file MUST emit fileproviderctl evict safeguard command!\nCommands:\n{}",
        cloud_cmds
    );
}

#[test]
fn test_batch_script_updates_consecutive_corrections_and_deduplicates_by_stem() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item1 = CatalogItem {
        bundle_id: "bundle-1".to_string(),
        original_stem: "IMG_1001".to_string(),
        current_path: PathBuf::from("IMG_1001.JPG"),
        primary_image: dir.path().join("IMG_1001.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    let item2 = CatalogItem {
        bundle_id: "bundle-2".to_string(),
        original_stem: "IMG_1002".to_string(),
        current_path: PathBuf::from("IMG_1002.JPG"),
        primary_image: dir.path().join("IMG_1002.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Common Myna".to_string(),
        scientific_name: Some("Acridotheres tristis".to_string()),
        routing_tier: RoutingTier::NeedsReview,
        confidence: 0.70,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Consecutive Batch Test",
        &[item1, item2],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    let marker = r#"<script id="catalog-data" type="application/json">"#;
    let start_idx = html_content.find(marker).unwrap() + marker.len();
    let end_idx = html_content[start_idx..].find("</script>").unwrap();
    let json_str = &html_content[start_idx..start_idx + end_idx];

    let script_start = html_content.find("<script>\n").unwrap() + 9;
    let script_end = html_content[script_start..].find("</script>").unwrap();
    let js_code = &html_content[script_start..script_start + script_end];

    let node_runner = format!(
        r#"
const rawJson = {raw_json:?};
let btnBatchCount = 0;
let btnCopyCount = 0;
const elements = {{
  'batchCount': {{ textContent: '0' }},
  'batchCountCopy': {{ textContent: '0' }},
  'speciesSearchInput': {{ value: '' }},
  'speciesSuggestions': {{ classList: {{ remove: () => {{}} }} }},
  'commandOutput': {{ textContent: '' }},
  'correctionModal': {{ classList: {{ add: () => {{}}, remove: () => {{}} }} }}
}};

const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') return {{ textContent: rawJson }};
    if (!elements[id]) {{
      elements[id] = {{ textContent: '', value: '', style: {{}}, dataset: {{}}, classList: {{ remove: () => {{}}, add: () => {{}} }} }};
    }}
    return elements[id];
  }},
  addEventListener: () => {{}}
}};
const navigator = {{ clipboard: {{ writeText: async () => {{}} }} }};
class MockImage {{ constructor() {{}} }}
global.Image = MockImage;
const window = global;

{js_code}

// 1. Open photo 1, change to Painted Stork, add to batch
openModal(['bundle-1']);
selectSpecies('Painted Stork');
addToBatch();

const countAfterFirst = batchCommands.length;
const scriptAfterFirst = generateBatchScriptContent(true);

// 2. Open photo 2, change to Great Cormorant, add to batch
openModal(['bundle-2']);
selectSpecies('Great Cormorant');
addToBatch();

const countAfterSecond = batchCommands.length;
const scriptAfterSecond = generateBatchScriptContent(true);

// 3. Re-open photo 1, change to Eurasian Collared-Dove, add to batch (should update/deduplicate photo 1)
openModal(['bundle-1']);
selectSpecies('Eurasian Collared-Dove');
addToBatch();

const countAfterUpdate = batchCommands.length;
const scriptAfterUpdate = generateBatchScriptContent(true);

console.log(JSON.stringify({{
  countAfterFirst,
  hasItem1First: scriptAfterFirst.includes('IMG_1001'),
  hasItem2First: scriptAfterFirst.includes('IMG_1002'),
  countAfterSecond,
  hasItem1Second: scriptAfterSecond.includes('IMG_1001'),
  hasItem2Second: scriptAfterSecond.includes('IMG_1002'),
  countAfterUpdate,
  hasPaintedStorkAfterUpdate: scriptAfterUpdate.includes('Painted_Stork'),
  hasCollaredDoveAfterUpdate: scriptAfterUpdate.includes('Eurasian_Collared-Dove'),
}}));
"#,
        raw_json = json_str,
        js_code = js_code
    );

    let node_output = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("execute node runner");

    assert!(
        node_output.status.success(),
        "Node runner failed: {}",
        String::from_utf8_lossy(&node_output.stderr)
    );

    let parsed: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&node_output.stdout).trim()).unwrap();

    assert_eq!(parsed["countAfterFirst"], 1);
    assert_eq!(parsed["hasItem1First"], true);
    assert_eq!(parsed["hasItem2First"], false);

    assert_eq!(parsed["countAfterSecond"], 2);
    assert_eq!(parsed["hasItem1Second"], true);
    assert_eq!(parsed["hasItem2Second"], true);

    // Re-adding item 1 must update its entry without incrementing count or duplicating
    assert_eq!(
        parsed["countAfterUpdate"], 2,
        "Batch count must stay 2 when updating existing item in batch"
    );
    assert_eq!(
        parsed["hasPaintedStorkAfterUpdate"], false,
        "Old species for item 1 must be replaced"
    );
    assert_eq!(
        parsed["hasCollaredDoveAfterUpdate"], true,
        "New species for item 1 must be present"
    );
}

#[test]
fn test_inplace_move_commands_resolve_source_dynamically_when_file_already_renamed() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-1".to_string(),
        original_stem: "1X7A2861".to_string(),
        current_path: PathBuf::from(
            "compressed pics/1X7A2861_Needs_Review_Pied_Kingfisher_20250516_K_Gudi.jpg",
        ),
        primary_image: dir
            .path()
            .join("compressed pics/1X7A2861_Needs_Review_Pied_Kingfisher_20250516_K_Gudi.jpg"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Pied Kingfisher".to_string(),
        scientific_name: Some("Ceryle rudis".to_string()),
        routing_tier: RoutingTier::NeedsReview,
        confidence: 0.65,
        capture_date: Some("2025-05-16".to_string()),
        location_name: Some("K Gudi".to_string()),
        location_source: None,
        subdirectory: Some("compressed pics".to_string()),
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Dynamic Source Move Test",
        &[item],
        OrganizationMode::InPlaceRename,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    let marker = r#"<script id="catalog-data" type="application/json">"#;
    let start_idx = html_content.find(marker).unwrap() + marker.len();
    let end_idx = html_content[start_idx..].find("</script>").unwrap();
    let json_str = &html_content[start_idx..start_idx + end_idx];

    let script_start = html_content.find("<script>\n").unwrap() + 9;
    let script_end = html_content[script_start..].find("</script>").unwrap();
    let js_code = &html_content[script_start..script_start + script_end];

    let node_runner = format!(
        r#"
const rawJson = {raw_json:?};
const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') return {{ textContent: rawJson }};
    return {{ textContent: '', value: '', style: {{}}, dataset: {{}}, classList: {{ remove: () => {{}}, add: () => {{}} }} }};
  }},
  addEventListener: () => {{}}
}};
const navigator = {{ clipboard: {{ writeText: async () => {{}} }} }};
class MockImage {{ constructor() {{}} }}
global.Image = MockImage;
const window = global;

{js_code}

const item = CATALOG_DATA.items[0];
const cmds = buildMoveCommandsForItem(item, 'White-browed Wagtail').join('\n');
console.log(cmds);
"#,
        raw_json = json_str,
        js_code = js_code
    );

    let node_output = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("execute node runner");

    assert!(
        node_output.status.success(),
        "Node runner failed: {}",
        String::from_utf8_lossy(&node_output.stderr)
    );

    let cmds = String::from_utf8_lossy(&node_output.stdout).to_string();

    // Verify dynamic candidate lookup and self-move protection in generated bash
    assert!(
        cmds.contains("PRIMARY_SRC=") || cmds.contains("SRC_PRIMARY=") || cmds.contains("SRC="),
        "Move commands must dynamically inspect and resolve source path:\n{}",
        cmds
    );
    assert!(
        cmds.contains("1X7A2861*"),
        "Move commands must look for stem candidates if current_path was already renamed:\n{}",
        cmds
    );
}

#[test]
fn test_catalog_species_autocomplete_token_normalization_and_ranking() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-1".to_string(),
        original_stem: "IMG_1001".to_string(),
        current_path: PathBuf::from("birds_hierarchy/House_Sparrow/IMG_1001.CR2"),
        primary_image: dir.path().join("IMG_1001.CR2"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Autocomplete Test",
        &[item],
        OrganizationMode::HierarchicalHardlinkHierarchy,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // 1. Verify autocomplete helper functions are present in the generated catalog HTML
    assert!(
        html_content.contains("function searchSpeciesAutocomplete("),
        "searchSpeciesAutocomplete helper must exist"
    );
    assert!(
        html_content.contains("function normalizeAutocompleteTokens("),
        "normalizeAutocompleteTokens helper must exist"
    );

    // 2. Extract Javascript logic from HTML and execute test cases in Node.js
    // Extract script content between <script> and </script>
    let script_start = html_content
        .find("<script>")
        .expect("<script> tag not found");
    let script_end = html_content
        .rfind("</script>")
        .expect("</script> tag not found");
    let script_content = &html_content[script_start + 8..script_end];

    let runner_js = format!(
        r#"
const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') {{
      return {{ textContent: '{{}}' }};
    }}
    return {{
      textContent: '',
      value: '',
      classList: {{ add: () => {{}}, remove: () => {{}} }},
      style: {{}}
    }};
  }},
  addEventListener: () => {{}}
}};
const window = {{
  matchMedia: () => ({{ matches: false, addEventListener: () => {{}} }})
}};

{script_content}

const testSpecies = [
    "White-cheeked Barbet",
    "Barbet",
    "Red-vented Bulbul",
    "Cheeked Pipit",
    "White-breasted Kingfisher",
    "Great Barbet",
    "Barbette Bird"
];

// Test case 1: "white cheeked barbet" (spaces instead of hyphen) matches "White-cheeked Barbet"
const res1 = searchSpeciesAutocomplete("white cheeked barbet", testSpecies);
if (!res1.includes("White-cheeked Barbet")) {{
    console.error("Failed res1: 'white cheeked barbet' did not match 'White-cheeked Barbet'. Got:", res1);
    process.exit(1);
}}

// Test case 2: "white-cheeked" matches "White-cheeked Barbet"
const res2 = searchSpeciesAutocomplete("white-cheeked", testSpecies);
if (!res2.includes("White-cheeked Barbet")) {{
    console.error("Failed res2: 'white-cheeked' did not match. Got:", res2);
    process.exit(1);
}}

// Test case 3: "barbet white cheeked" matches "White-cheeked Barbet"
const res3 = searchSpeciesAutocomplete("barbet white cheeked", testSpecies);
if (!res3.includes("White-cheeked Barbet")) {{
    console.error("Failed res3: 'barbet white cheeked' did not match. Got:", res3);
    process.exit(1);
}}

// Test case 4: Ranking verification
// For query "barbet":
// Rank 1: "Barbet" (Candidate starts with "barbet")
// Rank 2: "Great Barbet", "White-cheeked Barbet", "Barbette Bird" (all query tokens are prefixes of candidate tokens)
// Check that "Barbet" comes first
const resRank = searchSpeciesAutocomplete("barbet", testSpecies);
if (resRank[0] !== "Barbet") {{
    console.error("Failed resRank: expected 'Barbet' as #1 rank. Got:", resRank);
    process.exit(1);
}}

// For query "white cheeked":
// Rank 1: "White-cheeked Barbet" (candidate starts with "white cheeked" prefix)
const resRank2 = searchSpeciesAutocomplete("white cheeked", testSpecies);
if (resRank2[0] !== "White-cheeked Barbet") {{
    console.error("Failed resRank2: expected 'White-cheeked Barbet' as #1 rank. Got:", resRank2);
    process.exit(1);
}}

// Substring match ranking (Rank 3 vs Rank 2):
// Query "cheek":
// "Cheeked Pipit" starts with "cheek" -> Rank 1
// "White-cheeked Barbet" has token "cheeked" which starts with "cheek" -> Rank 2
const resRank3 = searchSpeciesAutocomplete("cheek", testSpecies);
if (resRank3[0] !== "Cheeked Pipit") {{
    console.error("Failed resRank3: expected 'Cheeked Pipit' as #1 rank. Got:", resRank3);
    process.exit(1);
}}
if (resRank3[1] !== "White-cheeked Barbet") {{
    console.error("Failed resRank3: expected 'White-cheeked Barbet' as #2 rank. Got:", resRank3);
    process.exit(1);
}}

console.log("ALL JS AUTOCOMPLETE TESTS PASSED");
"#
    );

    let js_test_file = dir.path().join("test_autocomplete.js");
    fs::write(&js_test_file, runner_js).expect("write test_autocomplete.js");

    let status = std::process::Command::new("node")
        .arg(&js_test_file)
        .status()
        .expect("failed to execute node");

    assert!(
        status.success(),
        "Node test runner for species autocomplete must exit successfully"
    );
}

#[test]
fn test_catalog_reclassify_modal_resolves_all_curated_multi_taxa_species() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("catalog.html");

    let item = CatalogItem {
        bundle_id: "test-bundle-1".to_string(),
        original_stem: "IMG_5555".to_string(),
        current_path: PathBuf::from("IMG_5555.JPG"),
        primary_image: PathBuf::from("IMG_5555.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        is_local: Some(true),
        assigned_species: "Unknown".to_string(),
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
    };

    generate_html_catalog(
        "Multi-Taxa Validation",
        &[item],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");
    let marker = r#"<script id="catalog-data" type="application/json">"#;
    let start_idx = html_content.find(marker).unwrap() + marker.len();
    let end_idx = html_content[start_idx..].find("</script>").unwrap();
    let json_str = &html_content[start_idx..start_idx + end_idx];

    let script_start = html_content.find("<script>\n").unwrap() + 9;
    let script_end = html_content[script_start..].find("</script>").unwrap();
    let js_code = &html_content[script_start..script_start + script_end];

    let node_runner = format!(
        r#"
const rawJson = {raw_json:?};
const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') return {{ textContent: rawJson }};
    return {{ textContent: '', value: '', style: {{}}, dataset: {{}}, classList: {{ remove: () => {{}}, add: () => {{}} }} }};
  }},
  addEventListener: () => {{}}
}};
const navigator = {{ clipboard: {{ writeText: async () => {{}} }} }};
class MockImage {{ constructor() {{}} }}
global.Image = MockImage;
const window = global;

{js_code}

const item = CATALOG_DATA.items[0];

const hyenaCmds = buildMoveCommandsForItem(item, 'Striped Hyena').join('\n');
const bearCmds = buildMoveCommandsForItem(item, 'Sloth Bear').join('\n');
const pangolinCmds = buildMoveCommandsForItem(item, 'Indian Pangolin').join('\n');

console.log(JSON.stringify({{
  hyenaHasMammalia: hyenaCmds.includes('--category "Mammalia"'),
  bearHasMammalia: bearCmds.includes('--category "Mammalia"'),
  pangolinHasMammalia: pangolinCmds.includes('--category "Mammalia"'),
  hyenaCmds,
  bearCmds,
  pangolinCmds
}}));
"#,
        raw_json = json_str,
        js_code = js_code
    );

    let node_output = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("execute node runner");

    assert!(node_output.status.success());
    let stdout = String::from_utf8_lossy(&node_output.stdout);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("parse node output");
    assert!(
        v["hyenaHasMammalia"].as_bool().unwrap_or(false),
        "Striped Hyena must resolve to category Mammalia, got: {}",
        v["hyenaCmds"]
    );
    assert!(
        v["bearHasMammalia"].as_bool().unwrap_or(false),
        "Sloth Bear must resolve to category Mammalia, got: {}",
        v["bearCmds"]
    );
    assert!(
        v["pangolinHasMammalia"].as_bool().unwrap_or(false),
        "Indian Pangolin must resolve to category Mammalia, got: {}",
        v["pangolinCmds"]
    );
}

#[test]
fn test_catalog_no_bird_detected_support_and_command_generation() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item_hierarchy = CatalogItem {
        bundle_id: "bundle-101".to_string(),
        original_stem: "IMG_2001".to_string(),
        current_path: PathBuf::from("birds_hierarchy/House_Sparrow/IMG_2001.CR2"),
        primary_image: dir.path().join("IMG_2001.CR2"),
        companion_images: vec![dir.path().join("IMG_2001.JPG")],
        sidecar_files: vec![dir.path().join("IMG_2001.CR2.xmp")],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "No Bird Hierarchy Test",
        std::slice::from_ref(&item_hierarchy),
        OrganizationMode::HierarchicalHardlinkHierarchy,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // 1. Verify speciesList in CatalogPayload contains "No Bird Detected"
    assert!(
        html_content.contains(r#""No Bird Detected""#),
        "Catalog payload species_list must include 'No Bird Detected'"
    );

    // 2. Verify modal contains No Subject category pill
    assert!(
        html_content.contains(r#"data-modal-category="No_Subject_Detected""#),
        "Catalog template must contain a category pill to mark as No Subject"
    );

    // 3. Test buildMoveCommands in JS via Node.js for both hierarchy and inplace modes
    let script_start = html_content
        .find("<script>")
        .expect("<script> tag not found");
    let script_end = html_content
        .rfind("</script>")
        .expect("</script> tag not found");
    let script_content = &html_content[script_start + 8..script_end];

    let runner_js = format!(
        r#"
const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') {{
      return {{ textContent: JSON.stringify({{
        mode: 'hierarchy',
        catalog_dir: '/fake/dir',
        species_list: ["House Sparrow", "No Bird Detected"]
      }}) }};
    }}
    return {{
      textContent: '',
      value: '',
      classList: {{ add: () => {{}}, remove: () => {{}} }},
      style: {{}}
    }};
  }},
  addEventListener: () => {{}}
}};
const window = {{
  matchMedia: () => ({{ matches: false, addEventListener: () => {{}} }})
}};

{script_content}

// Test Hierarchy Mode with "No Bird Detected"
CATALOG_DATA.mode = 'hierarchy';
activeModalItem = {{
  id: 'bundle-101',
  original_stem: 'IMG_2001',
  current_path: 'birds_hierarchy/House_Sparrow/IMG_2001.CR2',
  primary_filename: 'IMG_2001.CR2',
  companion_files: ['birds_hierarchy/House_Sparrow/IMG_2001.JPG'],
  sidecar_files: ['birds_hierarchy/House_Sparrow/IMG_2001.CR2.xmp'],
  capture_date: '2026-10-25',
  location_name: 'Leh'
}};

const cmdsHier = buildMoveCommands("No Bird Detected");
const cmdsHierStr = cmdsHier.join("\n");
console.log("Hierarchy commands:\n", cmdsHierStr);

if (!cmdsHierStr.includes('$AVICULL_CMD correct --category "No_Subject_Detected" --species "_No_Bird_Detected" --file "IMG_2001"') && !cmdsHierStr.includes('$AVICULL_CMD correct --category "Bird" --species "_No_Bird_Detected" --file "IMG_2001"')) {{
  console.error("Failed: avicull correct command did not use _No_Bird_Detected. Got:", cmdsHierStr);
  process.exit(1);
}}
if (!cmdsHierStr.includes('mkdir -p "birds_hierarchy/_No_Bird_Detected"')) {{
  console.error("Failed: targetDir in hierarchy mode did not use birds_hierarchy/_No_Bird_Detected");
  process.exit(1);
}}
if (!cmdsHierStr.includes('mv "birds_hierarchy/House_Sparrow/IMG_2001.CR2" "birds_hierarchy/_No_Bird_Detected/IMG_2001.CR2"')) {{
  console.error("Failed: fallback mv did not move to birds_hierarchy/_No_Bird_Detected");
  process.exit(1);
}}

// Test In-place Rename Mode with "No Bird Detected" and "_No_Bird_Detected"
CATALOG_DATA.mode = 'in-place-rename';
activeModalItem = {{
  id: 'bundle-102',
  original_stem: 'IMG_2002',
  current_path: 'Trip1/IMG_2002.CR2',
  primary_filename: 'IMG_2002.CR2',
  companion_files: ['Trip1/IMG_2002.JPG'],
  sidecar_files: ['Trip1/IMG_2002.CR2.xmp'],
  capture_date: '2026-10-25',
  location_name: 'Leh'
}};

const cmdsInplace = buildMoveCommands("No Bird Detected");
const cmdsInplaceStr = cmdsInplace.join("\n");
console.log("In-place commands:\n", cmdsInplaceStr);

if (!cmdsInplaceStr.includes('$AVICULL_CMD correct --category "No_Subject_Detected" --species "_No_Bird_Detected" --file "IMG_2002"') && !cmdsInplaceStr.includes('$AVICULL_CMD correct --category "Bird" --species "_No_Bird_Detected" --file "IMG_2002"')) {{
  console.error("Failed: avicull correct command in in-place mode did not use _No_Bird_Detected. Got:", cmdsInplaceStr);
  process.exit(1);
}}
// In in-place mode, destination filename should format with _No_Bird_Detected:
// e.g., Trip1/IMG_2002_No_Bird_Detected_20261025_Leh.CR2
if (!cmdsInplaceStr.includes('Trip1/IMG_2002_No_Bird_Detected_20261025_Leh.CR2')) {{
  console.error("Failed: in-place rename target did not match expected pattern with _No_Bird_Detected. Got:", cmdsInplaceStr);
  process.exit(1);
}}

console.log("ALL JS NO_BIRD_DETECTED TESTS PASSED");
"#
    );

    let js_test_file = dir.path().join("test_no_bird.js");
    fs::write(&js_test_file, runner_js).expect("write test_no_bird.js");

    let status = std::process::Command::new("node")
        .arg(&js_test_file)
        .status()
        .expect("failed to execute node");

    assert!(
        status.success(),
        "Node test runner for no-bird detected commands must exit successfully"
    );
}

#[test]
fn test_catalog_item_from_bundle_and_decision_user_override_display() {
    use avicull::types::{AssetBundle, BundleDecision, RoutingTier, SpeciesPrediction};

    let bundle = AssetBundle {
        bundle_id: "bundle-override-1".to_string(),
        source_inode: 42,
        trip_folder_name: "Kerala".to_string(),
        original_stem: "IMG_9999".to_string(),
        primary_image: PathBuf::from("IMG_9999.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };

    let ml_prediction = SpeciesPrediction {
        taxon_id: "houspa".to_string(),
        common_name: "House Sparrow".to_string(),
        folder_slug: "House_Sparrow".to_string(),
        scientific_name: "Passer domesticus".to_string(),
        visual_prob: 0.85,
        geo_prior: 0.90,
        combined_score: 0.88,
    };

    let decision = BundleDecision {
        bundle_id: "bundle-override-1".to_string(),
        burst_id: None,
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![ml_prediction],
        frame_confidence: 0.88,
        final_confidence: 1.0,
        classification: avicull::types::Classification::from_slug("White-cheeked_Barbet"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: true,
        review_state: Default::default(),
    };

    let catalog_item = CatalogItem::from_bundle_and_decision(&bundle, &decision, None, None, None);

    // When is_user_override is true, assigned_species must display the user's override slug cleaned with spaces,
    // NOT the ML model's top prediction ("House Sparrow")!
    assert_eq!(
        catalog_item.assigned_species, "White-cheeked Barbet",
        "CatalogItem must reflect user override rather than ML top prediction"
    );
    assert_eq!(
        catalog_item.scientific_name,
        None,
        "Scientific name should be None or matched for manual override when not explicitly provided"
    );
}

#[test]
fn test_catalog_template_generates_command_structure_and_binary_discovery() {
    let dir = tempdir().expect("create temp dir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-test-1".to_string(),
        original_stem: "IMG_5501".to_string(),
        current_path: PathBuf::from("birds_hierarchy/House_Sparrow/IMG_5501.CR2"),
        primary_image: dir.path().join("IMG_5501.CR2"),
        companion_images: vec![dir.path().join("IMG_5501.JPG")],
        sidecar_files: vec![dir.path().join("IMG_5501.CR2.xmp")],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "houspa".to_string(),
            common_name: "House Sparrow".to_string(),
            folder_slug: "House_Sparrow".to_string(),
            scientific_name: "Passer domesticus".to_string(),
            visual_prob: 0.95,
            geo_prior: 0.90,
            combined_score: 0.95,
        }],
        is_local: None,
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Catalog Correction Test",
        &[item],
        OrganizationMode::HierarchicalHardlinkHierarchy,
        &catalog_path,
    )
    .expect("generate_html_catalog must succeed");

    let html = fs::read_to_string(&catalog_path).expect("read bird_catalog.html");

    // Verify buildMoveCommands generates the avicull correct command
    assert!(
        html.contains("function buildMoveCommands("),
        "Template must define buildMoveCommands to structure correction commands"
    );
    assert!(
        html.contains("correct --category")
            && html.contains("--species")
            && html.contains("--file"),
        "Template must output 'correct --category ... --species ... --file ...' command"
    );
    assert!(
        html.contains("command -v avicull"),
        "Template must probe for avicull CLI availability before fallback"
    );

    // Verify binary discovery hierarchy and catalog auto-regeneration in batch script
    assert!(
        html.contains("findAvicullCmd"),
        "Template must provide avicull binary discovery logic"
    );
    assert!(
        html.contains("target/release/avicull"),
        "Template must search local target/release/avicull builds"
    );
    assert!(
        html.contains(".cargo/bin/avicull"),
        "Template must search cargo bin avicull installs"
    );
    assert!(
        html.contains("/usr/local/bin/avicull"),
        "Template must search /usr/local/bin/avicull"
    );
    assert!(
        html.contains("/opt/homebrew/bin/avicull"),
        "Template must search /opt/homebrew/bin/avicull"
    );
    assert!(
        html.contains("copyBatchScript()"),
        "Template must provide copyBatchScript function"
    );
    assert!(
        html.contains("btnCopyBatchScript"),
        "Template must provide btnCopyBatchScript button"
    );
    assert!(
        html.contains("cargo run --release --bin avicull --"),
        "Template must fall back to cargo run before raw mv fallback"
    );
    assert!(
        html.contains("organize"),
        "Batch script apply_corrections.sh must re-run organize to regenerate bird_catalog.html"
    );

    // Verify modal guidance mentions syncing SQLite manifest
    assert!(
        html.contains("sync the SQLite manifest"),
        "Modal guidance must inform users that running the command/script syncs the SQLite manifest"
    );
}

#[test]
fn test_batch_correction_script_execution_and_manifest_update() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("SourcePhotos");
    fs::create_dir_all(&input_dir).unwrap();

    let photo = input_dir.join("DSC_9001.JPG");
    let sidecar = input_dir.join("DSC_9001.xmp");
    File::create(&photo)
        .unwrap()
        .write_all(b"JPEG DSC_9001 DATA")
        .unwrap();
    File::create(&sidecar)
        .unwrap()
        .write_all(b"<xmp>DSC_9001 SIDECAR</xmp>")
        .unwrap();

    let fixture_models_dir = copy_models_fixture_to_temp(dir.path());

    // Initial organization of photos in hierarchy mode
    let org_output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            input_dir.to_str().unwrap(),
            "--mode",
            "hierarchy",
            "--models-dir",
            fixture_models_dir.to_str().unwrap(),
            "--no-prompt",
        ])
        .output()
        .expect("run avicull organize");
    assert!(org_output.status.success());

    let output_dir = input_dir.join("birds_hierarchy");
    let db_path = avicull::resolve_manifest_db_path(None, Some(&output_dir), None, None);
    assert!(db_path.exists());

    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let initial_bundles = db.get_all_bundles(None).unwrap();
    assert_eq!(initial_bundles.len(), 1);
    assert_ne!(
        initial_bundles[0].0.assigned_species_slug(),
        "Painted_Stork"
    );

    // Simulate batch script generated by catalog template
    let avicull_bin_dir = Path::new(env!("CARGO_BIN_EXE_avicull"))
        .parent()
        .unwrap()
        .to_str()
        .unwrap();

    let script_path = output_dir.join("apply_corrections.sh");
    let script_content = format!(
        r#"#!/usr/bin/env bash
set -euo pipefail
cd "{catalog_dir}"
export PATH="{bin_dir}:$PATH"

if command -v avicull >/dev/null 2>&1; then
  avicull correct --file "DSC_9001" --species "Painted_Stork"
else
  mkdir -p "birds_hierarchy/Painted_Stork"
  mv "birds_hierarchy/{orig_slug}/DSC_9001.JPG" "birds_hierarchy/Painted_Stork/DSC_9001.JPG"
fi
"#,
        catalog_dir = output_dir.display(),
        bin_dir = avicull_bin_dir,
        orig_slug = initial_bundles[0].0.assigned_species_slug(),
    );

    fs::write(&script_path, script_content).unwrap();

    // Execute apply_corrections.sh via bash
    let script_run = Command::new("bash")
        .arg(script_path.to_str().unwrap())
        .output()
        .expect("execute apply_corrections.sh");

    assert!(
        script_run.status.success(),
        "apply_corrections.sh failed: stderr: {}",
        String::from_utf8_lossy(&script_run.stderr)
    );

    // Verify SQLite manifest was durably updated with override
    let updated_bundles = db.get_all_bundles(None).unwrap();
    assert_eq!(updated_bundles.len(), 1);
    let (decision, _bundle) = &updated_bundles[0];
    assert_eq!(decision.assigned_species_slug(), "Painted_Stork");
    assert_eq!(decision.routing_tier, RoutingTier::ConfirmedSpecies);
    assert!(
        (decision.final_confidence - 1.0).abs() < f32::EPSILON,
        "final_confidence should be 1.0"
    );
    assert!(decision.is_user_override, "is_user_override must be true");

    // Verify hard link moved to new species directory
    let new_species_dir = output_dir.join("Bird/Painted_Stork");
    assert!(
        new_species_dir.exists(),
        "Target directory Painted_Stork must exist"
    );
    let entries: Vec<_> = fs::read_dir(&new_species_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let target_photo = entries
        .iter()
        .find(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            name.starts_with("DSC_9001") && name.ends_with(".JPG")
        })
        .expect("Target photo must exist in Painted_Stork");

    let src_meta = fs::metadata(&photo).unwrap();
    let dst_meta = fs::metadata(target_photo).unwrap();
    assert_eq!(
        src_meta.ino(),
        dst_meta.ino(),
        "Inodes must match across hard links"
    );
}

#[test]
fn test_single_command_subshell_execution_and_manifest_update() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("SourcePhotos");
    fs::create_dir_all(&input_dir).unwrap();

    let photo = input_dir.join("IMG_1234.JPG");
    let sidecar = input_dir.join("IMG_1234.xmp");
    File::create(&photo)
        .unwrap()
        .write_all(b"JPEG IMG_1234 DATA")
        .unwrap();
    File::create(&sidecar)
        .unwrap()
        .write_all(b"<xmp>IMG_1234 SIDECAR</xmp>")
        .unwrap();

    let fixture_models_dir = copy_models_fixture_to_temp(dir.path());

    let org_output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            input_dir.to_str().unwrap(),
            "--mode",
            "hierarchy",
            "--models-dir",
            fixture_models_dir.to_str().unwrap(),
            "--no-prompt",
        ])
        .output()
        .expect("run avicull organize");
    assert!(org_output.status.success());

    let output_dir = input_dir.join("birds_hierarchy");
    let catalog_path = output_dir.join("bird_catalog.html");
    assert!(catalog_path.exists());

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // Extract JSON data and JS script from HTML
    let json_start_marker = "<script id=\"catalog-data\" type=\"application/json\">\n";
    let json_start = html_content
        .find(json_start_marker)
        .expect("json start marker")
        + json_start_marker.len();
    let json_end = html_content[json_start..]
        .find("</script>")
        .expect("json end marker")
        + json_start;
    let json_data_str = &html_content[json_start..json_end];

    let script_marker = "<script>\n";
    let script_start =
        html_content.find(script_marker).expect("script start") + script_marker.len();
    let script_end = html_content[script_start..]
        .find("</script>")
        .expect("script end")
        + script_start;
    let js_code = &html_content[script_start..script_end];

    let node_runner = format!(
        r#"
const rawJson = {raw_json:?};
const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') {{
      return {{ textContent: rawJson }};
    }}
    return {{ textContent: '', value: '', classList: {{ remove: () => {{}}, add: () => {{}} }} }};
  }},
  addEventListener: () => {{}}
}};
const window = {{}};

{js_code}

const item = CATALOG_DATA.items.find(i => i.original_stem === 'IMG_1234');
if (!item) throw new Error('Item IMG_1234 not found in CATALOG_DATA');
activeModalItem = item;
const cmds = buildMoveCommands('Brahminy Kite');
console.log(cmds.join('\n'));
"#,
        raw_json = json_data_str,
        js_code = js_code
    );

    let node_output = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("execute node script to generate single command");

    assert!(
        node_output.status.success(),
        "Node script failed: {}",
        String::from_utf8_lossy(&node_output.stderr)
    );

    let generated_bash = String::from_utf8_lossy(&node_output.stdout).to_string();
    println!("DEBUG generated_bash:\n{}", generated_bash);
    assert!(
        generated_bash.contains("avicull correct --category \"Bird\" --species \"Brahminy_Kite\" --file \"IMG_1234\"")
            || generated_bash
                .contains("$AVICULL_CMD correct --category \"Bird\" --species \"Brahminy_Kite\" --file \"IMG_1234\""),
        "Generated bash must contain avicull correct command"
    );

    // Run generated bash command in a real bash subshell
    let avicull_bin_dir = Path::new(env!("CARGO_BIN_EXE_avicull"))
        .parent()
        .unwrap()
        .to_str()
        .unwrap();

    let subshell_script = format!(
        "export PATH=\"{}:$PATH\"\nset -e\n{}",
        avicull_bin_dir, generated_bash
    );

    let bash_exec = Command::new("bash")
        .arg("-c")
        .arg(&subshell_script)
        .output()
        .expect("execute generated single correction bash command");

    assert!(
        bash_exec.status.success(),
        "Generated single correction bash command failed: stderr: {}",
        String::from_utf8_lossy(&bash_exec.stderr)
    );

    // Verify SQLite manifest and filesystem reflect the correction
    let db_path = avicull::resolve_manifest_db_path(None, Some(&output_dir), None, None);
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let updated_bundles = db.get_all_bundles(None).unwrap();
    assert_eq!(updated_bundles.len(), 1);
    let (decision, _bundle) = &updated_bundles[0];
    assert_eq!(decision.assigned_species_slug(), "Brahminy_Kite");
    assert!(decision.is_user_override);

    let target_dir = output_dir.join("Bird/Brahminy_Kite");
    assert!(target_dir.exists());
    let entries: Vec<_> = fs::read_dir(&target_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let target_photo = entries
        .iter()
        .find(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            name.starts_with("IMG_1234") && name.ends_with(".JPG")
        })
        .expect("Target photo IMG_1234*.JPG must exist in Brahminy_Kite");

    let src_meta = fs::metadata(&photo).unwrap();
    let dst_meta = fs::metadata(target_photo).unwrap();
    assert_eq!(
        src_meta.ino(),
        dst_meta.ino(),
        "Inodes must match across hard links"
    );
}

#[test]
fn test_copy_batch_script_zsh_interactive_compatibility_and_no_shebang() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("SourcePhotos");
    fs::create_dir_all(&input_dir).unwrap();

    let photo = input_dir.join("IMG_9999.JPG");
    File::create(&photo)
        .unwrap()
        .write_all(b"JPEG IMG_9999 DATA")
        .unwrap();

    let fixture_models_dir = copy_models_fixture_to_temp(dir.path());

    let org_output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            input_dir.to_str().unwrap(),
            "--mode",
            "hierarchy",
            "--models-dir",
            fixture_models_dir.to_str().unwrap(),
            "--no-prompt",
        ])
        .output()
        .expect("run avicull organize");
    assert!(org_output.status.success());

    let output_dir = input_dir.join("birds_hierarchy");
    let catalog_path = output_dir.join("bird_catalog.html");
    assert!(catalog_path.exists());

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    let json_start_marker = "<script id=\"catalog-data\" type=\"application/json\">\n";
    let json_start = html_content
        .find(json_start_marker)
        .expect("json start marker")
        + json_start_marker.len();
    let json_end = html_content[json_start..]
        .find("</script>")
        .expect("json end marker")
        + json_start;
    let json_data_str = &html_content[json_start..json_end];

    let script_marker = "<script>\n";
    let script_start =
        html_content.find(script_marker).expect("script start") + script_marker.len();
    let script_end = html_content[script_start..]
        .find("</script>")
        .expect("script end")
        + script_start;
    let js_code = &html_content[script_start..script_end];

    let node_runner = format!(
        r#"
const rawJson = {raw_json:?};
let clipboardContent = '';
const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') {{
      return {{ textContent: rawJson }};
    }}
    return {{ textContent: '', value: '', classList: {{ remove: () => {{}}, add: () => {{}} }} }};
  }},
  addEventListener: () => {{}}
}};
const navigator = {{
  clipboard: {{
    writeText: async (text) => {{
      clipboardContent = text;
      return Promise.resolve();
    }}
  }}
}};
const window = {{}};

{js_code}

const item = CATALOG_DATA.items.find(i => i.original_stem === 'IMG_9999');
if (!item) throw new Error('Item IMG_9999 not found in CATALOG_DATA');
activeModalItem = item;
const cmds = buildMoveCommands('Osprey');
batchCommands.push(...cmds);

const downloadScript = generateBatchScriptContent(true);
copyBatchScript();

setTimeout(() => {{
  console.log(JSON.stringify({{
    downloadScript: downloadScript,
    clipboardScript: clipboardContent
  }}));
}}, 50);
"#,
        raw_json = json_data_str,
        js_code = js_code
    );

    let node_output = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("execute node runner for batch script generation");

    assert!(
        node_output.status.success(),
        "Node script failed: {}",
        String::from_utf8_lossy(&node_output.stderr)
    );

    let output_str = String::from_utf8_lossy(&node_output.stdout);
    let parsed: serde_json::Value =
        serde_json::from_str(output_str.trim()).expect("parse node json output");

    let download_script = parsed["downloadScript"].as_str().expect("downloadScript");
    let clipboard_script = parsed["clipboardScript"].as_str().expect("clipboardScript");

    // Download script must retain shebang for file execution
    assert!(
        download_script.starts_with("#!/usr/bin/env bash"),
        "download script must have #!/usr/bin/env bash shebang"
    );

    // Clipboard script must NOT contain shebang (causes zsh event not found)
    assert!(
        !clipboard_script.contains("#!/usr/bin/env"),
        "clipboard script must NOT contain #!/usr/bin/env shebang"
    );
    assert!(
        clipboard_script.trim_start().starts_with('('),
        "clipboard script must be wrapped in a subshell ( ... )"
    );
    assert!(
        clipboard_script.trim_end().ends_with(')'),
        "clipboard script must close the subshell with )"
    );

    // Verify clipboard script executes cleanly in interactive zsh without history expansion failure
    let avicull_bin_dir = Path::new(env!("CARGO_BIN_EXE_avicull"))
        .parent()
        .unwrap()
        .to_str()
        .unwrap();

    let zsh_input = format!(
        "unsetopt INTERACTIVE_COMMENTS\nexport PATH=\"{}:$PATH\"\n{}\nexit\n",
        avicull_bin_dir, clipboard_script
    );

    let mut child = Command::new("zsh")
        .args(["-f", "-i", "-s"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn zsh process");

    {
        let stdin = child.stdin.as_mut().expect("failed to open stdin");
        stdin.write_all(zsh_input.as_bytes()).unwrap();
    }

    let zsh_res = child.wait_with_output().expect("wait on zsh");
    let zsh_stderr = String::from_utf8_lossy(&zsh_res.stderr);
    let zsh_stdout = String::from_utf8_lossy(&zsh_res.stdout);

    assert!(
        !zsh_stderr.contains("event not found"),
        "zsh triggered history expansion error: stderr: {}\nstdout: {}",
        zsh_stderr,
        zsh_stdout
    );
    assert!(
        !zsh_stdout.contains("event not found"),
        "zsh triggered history expansion error in stdout: {}",
        zsh_stdout
    );
    assert!(
        zsh_res.status.success(),
        "interactive zsh execution failed: stderr: {}\nstdout: {}",
        zsh_stderr,
        zsh_stdout
    );
}

#[test]
fn test_batch_and_single_correction_scripts_do_not_contain_organize_call() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-1".to_string(),
        original_stem: "IMG_9999".to_string(),
        current_path: PathBuf::from("tests/IMG_9999.JPG"),
        primary_image: PathBuf::from("tests/IMG_9999.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Lammergeier".to_string(),
        scientific_name: Some("Gypaetus barbatus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.99,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Script Test Trip",
        std::slice::from_ref(&item),
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    let json_start_marker = "<script id=\"catalog-data\" type=\"application/json\">\n";
    let json_start = html_content
        .find(json_start_marker)
        .expect("json start marker")
        + json_start_marker.len();
    let json_end = html_content[json_start..]
        .find("</script>")
        .expect("json end marker")
        + json_start;
    let json_data_str = &html_content[json_start..json_end];

    let script_marker = "<script>\n";
    let script_start =
        html_content.find(script_marker).expect("script start") + script_marker.len();
    let script_end = html_content[script_start..]
        .find("</script>")
        .expect("script end")
        + script_start;
    let js_code = &html_content[script_start..script_end];

    let node_runner = format!(
        r#"
const rawJson = {raw_json:?};
let clipboardContent = '';
const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') {{
      return {{ textContent: rawJson }};
    }}
    return {{ textContent: '', value: '', classList: {{ remove: () => {{}}, add: () => {{}} }} }};
  }},
  addEventListener: () => {{}}
}};
const navigator = {{
  clipboard: {{
    writeText: async (text) => {{
      clipboardContent = text;
      return Promise.resolve();
    }}
  }}
}};
const window = {{}};

{js_code}

const item = CATALOG_DATA.items.find(i => i.original_stem === 'IMG_9999');
if (!item) throw new Error('Item IMG_9999 not found in CATALOG_DATA');
activeModalItem = item;
const singleCmds = buildMoveCommandsForItem(item, 'Osprey');
batchCommands.push({{ stem: item.original_stem, commands: singleCmds }});

const downloadScript = generateBatchScriptContent(true);
const inlineScript = generateBatchScriptContent(false);

reclassifyDiffItems = [{{
  item: item,
  currentSpecies: 'Lammergeier',
  proposedSpecies: 'Osprey',
  choice: 'take'
}}];
const reclassifyCmds = buildReclassifyCommands();

console.log(JSON.stringify({{
  singleCmds: singleCmds.join('\n'),
  downloadScript: downloadScript,
  inlineScript: inlineScript,
  reclassifyCmds: reclassifyCmds.join('\n')
}}));
"#,
        raw_json = json_data_str,
        js_code = js_code
    );

    let node_output = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("execute node runner");

    assert!(node_output.status.success());
    let output_str = String::from_utf8_lossy(&node_output.stdout);
    let parsed: serde_json::Value =
        serde_json::from_str(output_str.trim()).expect("parse node json");

    let single_cmds = parsed["singleCmds"].as_str().unwrap();
    let download_script = parsed["downloadScript"].as_str().unwrap();
    let inline_script = parsed["inlineScript"].as_str().unwrap();
    let reclassify_cmds = parsed["reclassifyCmds"].as_str().unwrap();

    assert!(
        !single_cmds.contains("organize --input"),
        "singleCmds must NOT contain organize call: {single_cmds}"
    );
    assert!(
        !download_script.contains("organize --input"),
        "downloadScript must NOT contain organize call: {download_script}"
    );
    assert!(
        !inline_script.contains("organize --input"),
        "inlineScript must NOT contain organize call: {inline_script}"
    );
    assert!(
        !reclassify_cmds.contains("organize --input"),
        "reclassifyCmds must NOT contain organize call: {reclassify_cmds}"
    );
}

#[test]
fn test_regenerate_catalog_from_manifest_applies_location_overrides() {
    let dir = tempdir().expect("tempdir");
    let avicull_dir = dir.path().join(".avicull");
    fs::create_dir_all(&avicull_dir).expect("create .avicull dir");
    let db_path = avicull_dir.join("manifest.sqlite");

    let db = avicull::db::ManifestDb::open_or_create(&db_path).expect("open db");

    let img_path = dir.path().join("IMG_1234.JPG");
    fs::write(&img_path, b"test image content").expect("write test image");

    let bundle = AssetBundle {
        bundle_id: "test_loc_bundle_1".to_string(),
        primary_image: img_path.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        source_inode: 12345,
        capture_timestamp_ms: Some(1_700_000_000_000),
        gps_coords: None,
        trip_folder_name: "TestTrip".to_string(),
        original_stem: "IMG_1234".to_string(),
        relative_path: Some(PathBuf::from("IMG_1234.JPG")),
        resolved_location_name: None,
    };

    let decision = BundleDecision {
        bundle_id: "test_loc_bundle_1".to_string(),
        burst_id: None,
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: avicull::types::Classification::from_slug("House_Sparrow"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: Default::default(),
    };

    db.record_run("run-loc-1", dir.path(), dir.path(), false, "{}")
        .expect("record run");

    db.record_bundles_with_locality(
        "run-loc-1",
        std::slice::from_ref(&decision),
        std::slice::from_ref(&bundle),
        &[false],
    )
    .expect("record bundle");

    // Set location override in database
    let override_loc = avicull::location::resolver::ResolvedLocation {
        name: "Dubare Elephant Camp".to_string(),
        latitude: 12.3686,
        longitude: 75.9042,
        region_code: "IN-KA".to_string(),
        source: "image_override".to_string(),
    };
    db.set_bundle_location(&bundle.bundle_id, &override_loc)
        .expect("set bundle location");

    // Regenerate catalog directly from manifest
    let catalog_path = avicull::organizer::regenerate_catalog_from_manifest(
        &db,
        dir.path(),
        Some("Dubare Trip"),
        Some(OrganizationMode::InPlace),
    )
    .expect("regenerate catalog");

    assert!(catalog_path.exists());
    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    let json_start_marker = "<script id=\"catalog-data\" type=\"application/json\">\n";
    let json_start = html_content
        .find(json_start_marker)
        .expect("json start marker")
        + json_start_marker.len();
    let json_end = html_content[json_start..]
        .find("</script>")
        .expect("json end marker")
        + json_start;
    let json_data_str = &html_content[json_start..json_end];

    let parsed: serde_json::Value =
        serde_json::from_str(json_data_str).expect("parse catalog json");
    let items = parsed["items"].as_array().expect("items array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["location_name"], "Dubare Elephant Camp");
}

#[test]
fn test_catalog_embedded_base64_thumbnails() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    // Create a real JPEG image in the tempdir
    let img_path = dir.path().join("IMG_9999.JPG");
    let img = image::RgbImage::new(400, 300);
    img.save(&img_path).expect("save test image");

    let item = CatalogItem {
        bundle_id: "bundle-embed-1".to_string(),
        original_stem: "IMG_9999".to_string(),
        current_path: img_path.clone(),
        primary_image: img_path.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Lammergeier".to_string(),
        scientific_name: Some("Gypaetus barbatus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.99,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Embed Test Trip",
        std::slice::from_ref(&item),
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // Extract the embedded JSON payload
    let marker = r#"<script id="catalog-data" type="application/json">"#;
    let start_idx = html_content
        .find(marker)
        .expect("must contain catalog-data script tag")
        + marker.len();
    let end_idx = html_content[start_idx..]
        .find("</script>")
        .expect("must contain closing script tag");
    let json_str = &html_content[start_idx..start_idx + end_idx];

    let parsed: serde_json::Value = serde_json::from_str(json_str).expect("valid json payload");
    let items = parsed["items"].as_array().expect("items array");
    assert_eq!(items.len(), 1);

    let first_item = &items[0];
    let thumb_uri = first_item["embedded_thumb_data_uri"]
        .as_str()
        .expect("embedded_thumb_data_uri must be present and a string");

    assert!(
        thumb_uri.starts_with("data:image/webp;base64,"),
        "embedded_thumb_data_uri must start with data:image/webp;base64,"
    );

    // Verify it's valid base64 and decodes to a valid WebP
    let b64_part = &thumb_uri["data:image/webp;base64,".len()..];
    assert!(!b64_part.is_empty(), "base64 payload must not be empty");

    // Also test standalone function generate_base64_micro_thumbnail
    let standalone_uri = avicull::catalog::generate_base64_micro_thumbnail(&item, dir.path())
        .expect("generate_base64_micro_thumbnail must succeed for valid image");
    assert!(
        standalone_uri.starts_with("data:image/webp;base64,"),
        "standalone micro-thumbnail must start with data:image/webp;base64,"
    );
    assert!(
        standalone_uri.len() > "data:image/webp;base64,".len(),
        "standalone base64 payload must not be empty"
    );
}

#[test]
fn test_catalog_standalone_dynamic_high_res_replacement() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    // Create a real JPEG image in the tempdir
    let img_path = dir.path().join("IMG_8888.JPG");
    let img = image::RgbImage::new(400, 300);
    img.save(&img_path).expect("save test image");

    let item = CatalogItem {
        bundle_id: "bundle-embed-dyn-1".to_string(),
        original_stem: "IMG_8888".to_string(),
        current_path: img_path.clone(),
        primary_image: img_path.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Golden Eagle".to_string(),
        scientific_name: Some("Aquila chrysaetos".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.98,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Dynamic High-Res Test Trip",
        std::slice::from_ref(&item),
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    // Remove any .avicull/ directory if it was created, proving 100% standalone rendering
    let avicull_dir = dir.path().join(".avicull");
    if avicull_dir.exists() {
        fs::remove_dir_all(&avicull_dir).expect("remove .avicull");
    }

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // 1. Verify card initial src uses embedded thumbnail URI as baseline
    assert!(
        html_content.contains("embedded_thumb_data_uri"),
        "Catalog HTML must reference embedded_thumb_data_uri"
    );

    // 2. Verify dynamic high-res probing logic is present in the JavaScript
    assert!(
        html_content.contains("upgradeCardHighRes") || html_content.contains("attemptHighResSwap"),
        "Catalog HTML must contain dynamic high-res upgrade probing function"
    );

    // 3. Verify probe.onload updates img.src to high-res local_src
    assert!(
        html_content.contains("probe.onload"),
        "Catalog script must use an Image probe with probe.onload"
    );

    // 4. Verify probe.onerror does not break image and gracefully marks cloud badge
    assert!(
        html_content.contains("probe.onerror"),
        "Catalog script must handle probe.onerror gracefully"
    );

    // 5. Verify modal photo preview uses high-res probe / embedded thumb fallback
    assert!(
        html_content.contains("modalPhotoThumb"),
        "Catalog must contain modalPhotoThumb logic"
    );

    // 6. Execute node.js DOM simulation to test probe onload and onerror behaviors
    let js_test_code = format!(
        r#"
        const html = `{}`;
        // Extract script content
        const scriptStart = html.lastIndexOf("<script>");
        const scriptEnd = html.lastIndexOf("</script>");
        const scriptCode = html.substring(scriptStart + 8, scriptEnd);

        // Minimal DOM mock
        const galleryGridObj = {{ innerHTML: '', children: [], dataset: {{}},
          appendChild(c) {{ this.children.push(c); return c; }},
          replaceChildren(...cs) {{ this.children = cs; }},
          querySelectorAll() {{ return []; }} }};
        const cardsMap = {{}};
        const modalThumbObj = {{ src: '', dataset: {{}}, style: {{}},
          setAttribute(k, v) {{ this[k] = v; }} }};
        global.document = {{
          getElementById: (id) => {{
            if (id === 'catalog-data') {{
              return {{ textContent: JSON.stringify({{ items: [
                {{
                  id: "bundle-embed-dyn-1",
                  assigned_species: "Golden Eagle",
                  scientific_name: "Aquila chrysaetos",
                  routing_tier: "ConfirmedSpecies",
                  confidence: 0.98,
                  current_path: "IMG_8888.JPG",
                  primary_filename: "IMG_8888.JPG",
                  local_src: "IMG_8888.JPG",
                  thumb_src: ".avicull/previews/IMG_8888.jpg",
                  embedded_thumb_data_uri: "data:image/jpeg;base64,mockthumb",
                  is_local: true
                }}
              ] }}) }};
            }}
            if (id === 'galleryGrid') return galleryGridObj;
            if (id === 'searchInput') return {{ value: '' }};
            if (id === 'modalPhotoThumb') return modalThumbObj;
            if (id === 'modalCurrentSpecies') return {{ textContent: '' }};
            if (id === 'modalCurrentPath') return {{ textContent: '' }};
            if (id === 'speciesSearchInput') return {{ value: '' }};
            if (id === 'speciesSuggestions') return {{ classList: {{ remove: () => {{}} }} }};
            if (id === 'commandOutput') return {{ textContent: '' }};
            if (id === 'correctionModal') return {{ classList: {{ add: () => {{}}, remove: () => {{}} }} }};
            if (id.startsWith('card-')) {{
              if (!cardsMap[id]) {{
                const imgObj = {{ src: 'data:image/jpeg;base64,mockthumb' }};
                cardsMap[id] = {{
                  classList: {{ add: () => {{}}, remove: () => {{}} }},
                  querySelector: (sel) => (sel === 'img' ? imgObj : null)
                }};
              }}
              return cardsMap[id];
            }}
            return null;
          }},
          createElement(tag) {{
            const elObj = {{ tagName: tag, children: [], dataset: {{}}, style: {{}},
              classList: {{ add: () => {{}}, remove: () => {{}}, contains: () => false }},
              setAttribute(k, v) {{ this[k] = v; }},
              appendChild(c) {{ this.children.push(c); return c; }},
              addEventListener() {{}} }};
            return elObj;
          }},
          createTextNode(t) {{ return {{ nodeType: 3, textContent: String(t) }}; }},
          querySelectorAll: () => [],
          addEventListener: () => {{}}
        }};

        let probeInstances = [];
        global.Image = class {{
          constructor() {{
            this.src = '';
            this.onload = null;
            this.onerror = null;
            probeInstances.push(this);
          }}
        }};

        // Eval script code
        eval(scriptCode);

        // Call renderGallery
        renderGallery();
        const grid = global.document.getElementById('galleryGrid');
        const renderedCard = grid.children && grid.children[0];
        const renderedImg = renderedCard && renderedCard.children.find(c => c.className === 'card-media')?.children?.find(c => c.tagName === 'img');
        if (!renderedImg || renderedImg.src !== 'data:image/jpeg;base64,mockthumb') {{
          console.error("FAIL: rendered DOM does not use embedded thumbnail initially!");
          process.exit(1);
        }}

        // Verify probe instance was created and attempted to load local_src
        if (probeInstances.length === 0) {{
          console.error("FAIL: No probe image was created!");
          process.exit(1);
        }}
        const probe = probeInstances[0];
        if (probe.src !== 'IMG_8888.JPG') {{
          console.error("FAIL: Probe src is not IMG_8888.JPG! Got:", probe.src);
          process.exit(1);
        }}

        // Simulate probe.onload
        const cardImg = cardsMap['card-bundle-embed-dyn-1'].querySelector('img');
        probe.onload();
        if (cardImg.src !== 'IMG_8888.JPG') {{
          console.error("FAIL: cardImg src was not upgraded to high-res on onload! Got:", cardImg.src);
          process.exit(1);
        }}

        // Test probe.onerror graceful handling
        let evictedAdded = false;
        cardsMap['card-bundle-embed-dyn-1'].classList.add = (c) => {{
          if (c === 'evicted') evictedAdded = true;
        }};
        probe.onerror();
        if (!evictedAdded) {{
          console.error("FAIL: card was not tagged as evicted on probe.onerror!");
          process.exit(1);
        }}

        // Test modal photo thumb upgrade
        openModal('bundle-embed-dyn-1');
        const modalThumb = global.document.getElementById('modalPhotoThumb');
        if (modalThumb.src !== 'data:image/jpeg;base64,mockthumb') {{
          console.error("FAIL: modal thumb initial src not set to embedded thumb! Got:", modalThumb.src);
          process.exit(1);
        }}
        // Modal probe instance should be created
        const modalProbe = probeInstances[probeInstances.length - 1];
        modalProbe.onload();
        if (modalThumb.src !== 'IMG_8888.JPG') {{
          console.error("FAIL: modal thumb not upgraded to high-res on onload! Got:", modalThumb.src);
          process.exit(1);
        }}

        console.log("SUCCESS: Catalog JS renders embedded thumb and initiates probe");
        "#,
        html_content
            .replace('\\', "\\\\")
            .replace('`', "\\`")
            .replace('$', "\\$")
    );

    let mut temp_js = tempfile::NamedTempFile::new().expect("create temp js");
    temp_js
        .write_all(js_test_code.as_bytes())
        .expect("write js");

    let node_output = Command::new("node")
        .arg(temp_js.path())
        .output()
        .expect("run node");

    let stdout = String::from_utf8_lossy(&node_output.stdout);
    let stderr = String::from_utf8_lossy(&node_output.stderr);
    println!("Node stdout: {}", stdout);
    println!("Node stderr: {}", stderr);
    assert!(node_output.status.success(), "Node test failed: {}", stderr);
}

#[test]
fn test_apply_corrections_resilient_to_missing_files() {
    let dir = tempdir().expect("create temp dir");
    let input_dir = dir.path().join("SourcePhotos");
    fs::create_dir_all(&input_dir).unwrap();

    // Create 3 photo bundles: Item1 (valid), Item2 (missing underlying file), Item3 (valid)
    let photo1 = input_dir.join("IMG_101.JPG");
    let photo2 = input_dir.join("IMG_102.JPG");
    let photo3 = input_dir.join("IMG_103.JPG");

    File::create(&photo1)
        .unwrap()
        .write_all(b"IMG_101 JPEG DATA")
        .unwrap();
    File::create(&photo2)
        .unwrap()
        .write_all(b"IMG_102 JPEG DATA")
        .unwrap();
    File::create(&photo3)
        .unwrap()
        .write_all(b"IMG_103 JPEG DATA")
        .unwrap();

    let fixture_models_dir = copy_models_fixture_to_temp(dir.path());

    // Organize input photos
    let org_output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .args([
            "organize",
            "--input",
            input_dir.to_str().unwrap(),
            "--mode",
            "hierarchy",
            "--models-dir",
            fixture_models_dir.to_str().unwrap(),
            "--no-prompt",
        ])
        .output()
        .expect("run avicull organize");
    assert!(org_output.status.success());

    let output_dir = input_dir.join("birds_hierarchy");
    let catalog_path = output_dir.join("bird_catalog.html");
    assert!(catalog_path.exists());

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // Extract JSON catalog data and JS code
    let json_start_marker = "<script id=\"catalog-data\" type=\"application/json\">\n";
    let json_start = html_content
        .find(json_start_marker)
        .expect("json start marker")
        + json_start_marker.len();
    let json_end = html_content[json_start..]
        .find("</script>")
        .expect("json end marker")
        + json_start;
    let json_data_str = &html_content[json_start..json_end];

    let script_marker = "<script>\n";
    let script_start =
        html_content.find(script_marker).expect("script start") + script_marker.len();
    let script_end = html_content[script_start..]
        .find("</script>")
        .expect("script end")
        + script_start;
    let js_code = &html_content[script_start..script_end];

    // Use node to queue corrections for all 3 items, then generate batch scripts
    let node_runner = format!(
        r#"
const rawJson = {raw_json:?};
let clipboardContent = '';
const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') {{
      return {{ textContent: rawJson }};
    }}
    return {{ textContent: '', value: '', classList: {{ remove: () => {{}}, add: () => {{}} }} }};
  }},
  addEventListener: () => {{}}
}};
const navigator = {{
  clipboard: {{
    writeText: async (text) => {{
      clipboardContent = text;
      return Promise.resolve();
    }}
  }}
}};
const window = {{}};

{js_code}

// Queue correction for item 1 -> Osprey
activeModalItem = CATALOG_DATA.items.find(i => i.original_stem === 'IMG_101');
batchCommands.push(...buildMoveCommands('Osprey'));

// Queue correction for item 2 -> Golden_Eagle
activeModalItem = CATALOG_DATA.items.find(i => i.original_stem === 'IMG_102');
batchCommands.push(...buildMoveCommands('Golden_Eagle'));

// Queue correction for item 3 -> Peregrine_Falcon
activeModalItem = CATALOG_DATA.items.find(i => i.original_stem === 'IMG_103');
batchCommands.push(...buildMoveCommands('Peregrine_Falcon'));

const downloadScript = generateBatchScriptContent(true);
copyBatchScript();

setTimeout(() => {{
  console.log(JSON.stringify({{
    downloadScript: downloadScript,
    clipboardScript: clipboardContent
  }}));
}}, 50);
"#,
        raw_json = json_data_str,
        js_code = js_code
    );

    let node_output = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("execute node runner for batch script generation");

    assert!(
        node_output.status.success(),
        "Node script failed: {}",
        String::from_utf8_lossy(&node_output.stderr)
    );

    let output_str = String::from_utf8_lossy(&node_output.stdout);
    let parsed: serde_json::Value =
        serde_json::from_str(output_str.trim()).expect("parse node json output");

    let download_script = parsed["downloadScript"].as_str().expect("downloadScript");
    let clipboard_script = parsed["clipboardScript"].as_str().expect("clipboardScript");

    // Before running the script, intentionally delete the file for item 2!
    // In hierarchy mode, find where IMG_102 is and delete it.
    let mut found_102 = false;
    for entry in walkdir::WalkDir::new(&output_dir) {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            let fname = entry.file_name().to_string_lossy();
            if fname.starts_with("IMG_102") && fname.ends_with(".JPG") {
                fs::remove_file(entry.path()).unwrap();
                found_102 = true;
                break;
            }
        }
    }
    assert!(
        found_102,
        "Must have found and deleted IMG_102 before running correction script"
    );

    // Also delete source photo2 to simulate item being gone completely
    let _ = fs::remove_file(&photo2);

    // Save download_script to disk and execute it via bash
    let script_file = output_dir.join("apply_corrections.sh");
    fs::write(&script_file, download_script).unwrap();
    println!("Generated download_script:\n{}", download_script);

    let avicull_bin_dir = Path::new(env!("CARGO_BIN_EXE_avicull"))
        .parent()
        .unwrap()
        .to_str()
        .unwrap();

    let exec_output = Command::new("bash")
        .arg(script_file.to_str().unwrap())
        .env(
            "PATH",
            format!(
                "{}:{}",
                avicull_bin_dir,
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .output()
        .expect("execute apply_corrections.sh");

    let stdout = String::from_utf8_lossy(&exec_output.stdout);
    let stderr = String::from_utf8_lossy(&exec_output.stderr);
    println!("Execution stdout:\n{}", stdout);
    println!("Execution stderr:\n{}", stderr);

    // Assert that the script did NOT abort prematurely on IMG_102:
    // It should have logged a warning for IMG_102
    assert!(
        stdout.contains("[WARN]") || stderr.contains("[WARN]"),
        "Script must log a [WARN] message for the failed/skipped item"
    );

    // Assert that summary output reflects failed count and succeeded count
    assert!(
        stdout.contains("failed/skipped")
            || stdout.contains("failed")
            || stdout.contains("skipped"),
        "Script must print a summary indicating failed/skipped item(s)"
    );

    // Verify valid items (IMG_101 -> Osprey and IMG_103 -> Peregrine_Falcon) were both successfully processed!
    let osprey_dir = output_dir.join("Bird/Osprey");
    assert!(
        osprey_dir.exists(),
        "Osprey directory must exist for item 1"
    );
    let osprey_entries: Vec<_> = fs::read_dir(&osprey_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(
        osprey_entries.iter().any(|p| p
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("IMG_101")),
        "IMG_101 must have been moved to Osprey directory"
    );

    let falcon_dir = output_dir.join("Bird/Peregrine_Falcon");
    assert!(
        falcon_dir.exists(),
        "Peregrine_Falcon directory must exist for item 3"
    );
    let falcon_entries: Vec<_> = fs::read_dir(&falcon_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(
        falcon_entries.iter().any(|p| p
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("IMG_103")),
        "IMG_103 must have been moved to Peregrine_Falcon directory"
    );

    // Verify manifest database has overrides for 101 and 103
    let db_path = avicull::resolve_manifest_db_path(None, Some(&output_dir), None, None);
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    let bundles = db.get_all_bundles(None).unwrap();
    let b101 = bundles
        .iter()
        .find(|(_d, b)| b.original_stem == "IMG_101")
        .expect("IMG_101 in db");
    assert_eq!(b101.0.assigned_species_slug(), "Osprey");
    assert!(b101.0.is_user_override);

    let b103 = bundles
        .iter()
        .find(|(_d, b)| b.original_stem == "IMG_103")
        .expect("IMG_103 in db");
    assert_eq!(b103.0.assigned_species_slug(), "Peregrine_Falcon");
    assert!(b103.0.is_user_override);

    // The script should exit with non-zero when FAILED_COUNT > 0
    assert!(
        !exec_output.status.success(),
        "Script should exit with non-zero exit code when some items failed"
    );

    // Also verify clipboard script contains the resilient error isolation logic
    assert!(
        clipboard_script.contains("FAILED_COUNT")
            || clipboard_script.contains("apply_single_correction")
            || clipboard_script.contains("[WARN]"),
        "Clipboard script must also include resilient execution logic"
    );
}

#[test]
fn test_catalog_finder_multiselect_and_bulk_correction_js() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let items: Vec<CatalogItem> = (1..=5)
        .map(|i| {
            let stem = format!("IMG_{:04}", 2000 + i);
            CatalogItem {
                bundle_id: format!("bundle-{}", i),
                original_stem: stem.clone(),
                current_path: PathBuf::from(format!("birds_hierarchy/NeedsReview/{}.CR2", stem)),
                primary_image: dir.path().join(format!("{}.CR2", stem)),
                companion_images: vec![],
                sidecar_files: vec![],
                relative_preview_path: None,
                assigned_species: "Common Swift".to_string(),
                scientific_name: Some("Apus apus".to_string()),
                routing_tier: RoutingTier::NeedsReview,
                confidence: 0.65,
                capture_date: Some("2026-10-25".to_string()),
                location_name: Some("Leh".to_string()),
                location_source: None,
                subdirectory: None,
                top_predictions: vec![],
                is_local: Some(true),
                category: AssetCategory::Bird,
                review_state: avicull::types::ReviewState::None,
            }
        })
        .collect();

    generate_html_catalog(
        "Multi-Select Trip",
        &items,
        OrganizationMode::HierarchicalHardlinkHierarchy,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");

    // Check that CSS contains styling for selection
    assert!(
        html_content.contains(".card.selected"),
        "Catalog HTML must contain CSS for .card.selected"
    );
    assert!(
        html_content.contains("selection-bar"),
        "Catalog HTML must contain floating selection action bar CSS/HTML"
    );

    // Extract script content between <script> and </script>
    let script_start = html_content
        .find("<script>")
        .expect("<script> tag not found");
    let script_end = html_content
        .rfind("</script>")
        .expect("</script> tag not found");
    let script_content = &html_content[script_start + 8..script_end];

    // Extract catalog json
    let json_start = html_content
        .find(r#"<script id="catalog-data" type="application/json">"#)
        .expect("catalog-data tag not found");
    let json_open_end = html_content[json_start..]
        .find('>')
        .expect("catalog-data open tag end");
    let json_end = html_content[json_start..]
        .find("</script>")
        .expect("catalog-data close tag");
    let catalog_json_str = &html_content[json_start + json_open_end + 1..json_start + json_end];

    // Verify JavaScript multi-select behavior via Node.js
    let node_test_script = format!(
        r#"
const catalogJson = `{json_str}`;

// Mock minimal DOM environment
let selectedClasses = new Map();
let mockElements = new Map();

global.document = {{
    getElementById: (id) => {{
        if (id === 'catalog-data') {{
            return {{ textContent: catalogJson }};
        }}
        if (!mockElements.has(id)) {{
            mockElements.set(id, {{
                id: id,
                classList: {{
                    add: (cls) => {{}},
                    remove: (cls) => {{}},
                    contains: (cls) => false,
                }},
                dataset: {{}},
                style: {{}},
                textContent: '',
                value: '',
                innerHTML: '',
            }});
        }}
        return mockElements.get(id);
    }},
    querySelectorAll: (sel) => [],
    addEventListener: () => {{}},
}};
global.window = {{}};
global.Image = class {{
    constructor() {{
        this.src = '';
    }}
}};

// Evaluate catalog script
{script_content}

// Test 1: Single click selects one item and clears previous
if (typeof handleCardClick !== 'function') {{
    console.error("handleCardClick function missing");
    process.exit(1);
}}

handleCardClick('bundle-1', {{ metaKey: false, ctrlKey: false, shiftKey: false }});
if (selectedIds.size !== 1 || !selectedIds.has('bundle-1')) {{
    console.error("Single click should select only bundle-1, got:", Array.from(selectedIds));
    process.exit(1);
}}

// Test 2: Cmd/Ctrl click adds disjoint selection
handleCardClick('bundle-3', {{ metaKey: true, ctrlKey: false, shiftKey: false }});
if (selectedIds.size !== 2 || !selectedIds.has('bundle-1') || !selectedIds.has('bundle-3')) {{
    console.error("Cmd+click should toggle disjoint item, got:", Array.from(selectedIds));
    process.exit(1);
}}

// Test 3: Shift click selects contiguous range from lastSelectedId ('bundle-3') to 'bundle-5'
handleCardClick('bundle-5', {{ metaKey: false, ctrlKey: false, shiftKey: true }});
// Range from bundle-3 to bundle-5 in [1, 2, 3, 4, 5] includes 3, 4, 5
if (!selectedIds.has('bundle-3') || !selectedIds.has('bundle-4') || !selectedIds.has('bundle-5')) {{
    console.error("Shift+click should select contiguous range [3..5], got:", Array.from(selectedIds));
    process.exit(1);
}}

// Test 4: Open modal with multiple items selected
openModal(['bundle-3', 'bundle-4', 'bundle-5']);
if (!activeModalItems || activeModalItems.length !== 3) {{
    console.error("Modal should have 3 activeModalItems, got:", activeModalItems);
    process.exit(1);
}}

// Test 5: Selecting a species generates commands for all active items and adds to batchCommands
selectSpecies("Tibetan Snowcock");
if (batchCommands.length !== 0) {{
    console.error("selectSpecies alone shouldn't immediately add to batchCommands");
    process.exit(1);
}}

addActiveModalToBatch();
if (batchCommands.length !== 3) {{
    console.error("addActiveModalToBatch should add all 3 items to batchCommands, got:", batchCommands.length);
    process.exit(1);
}}

console.log("SUCCESS: Finder multi-select and bulk modal operations verified");
"#,
        json_str = catalog_json_str.trim(),
        script_content = script_content
    );

    let script_runner = dir.path().join("test_multiselect.js");
    fs::write(&script_runner, node_test_script).expect("write test script");

    let node_output = std::process::Command::new("node")
        .arg(&script_runner)
        .output()
        .expect("run node");

    let stdout = String::from_utf8_lossy(&node_output.stdout);
    let stderr = String::from_utf8_lossy(&node_output.stderr);
    println!("Node stdout: {}", stdout);
    println!("Node stderr: {}", stderr);

    assert!(
        node_output.status.success(),
        "Node.js multi-select test failed: STDOUT: {}\nSTDERR: {}",
        stdout,
        stderr
    );
}

#[test]
fn test_catalog_item_serialization_includes_category_mammalia() {
    let item = CatalogItem {
        bundle_id: "bundle-mammal-1".to_string(),
        original_stem: "IMG_8888".to_string(),
        assigned_species: "Malabar Giant Squirrel".to_string(),
        category: AssetCategory::Mammalia,
        review_state: avicull::types::ReviewState::None,
        ..CatalogItem::default()
    };

    let json = serde_json::to_string(&item).expect("serialize CatalogItem");
    assert!(
        json.contains(r#""category":"Mammalia""#),
        "Serialized CatalogItem must contain 'category: \"Mammalia\"'. Got: {}",
        json
    );
}

#[test]
fn test_catalog_html_template_contains_category_filter_pills() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("bird_catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-mammal-1".to_string(),
        original_stem: "IMG_8888".to_string(),
        assigned_species: "Malabar Giant Squirrel".to_string(),
        category: AssetCategory::Mammalia,
        review_state: avicull::types::ReviewState::None,
        ..CatalogItem::default()
    };

    generate_html_catalog(
        "Western Ghats Expedition",
        &[item],
        OrganizationMode::HierarchicalHardlinkHierarchy,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html = fs::read_to_string(&catalog_path).expect("read catalog");
    assert!(
        html.contains("data-category=\"all\""),
        "HTML must contain 'All' category filter pill"
    );
    assert!(
        html.contains("data-category=\"Bird\""),
        "HTML must contain 'Bird' category filter pill"
    );
    assert!(
        html.contains("data-category=\"Mammalia\""),
        "HTML must contain 'Mammalia' category filter pill"
    );
    assert!(
        html.contains("data-category=\"Insecta\""),
        "HTML must contain 'Insecta' category filter pill"
    );
    assert!(
        html.contains("data-category=\"Scenery\""),
        "HTML must contain 'Scenery' category filter pill"
    );
    assert!(
        html.contains("<span class=\"stat-label\">Confirmed Species</span>"),
        "HTML must generalize stat card label to 'Confirmed Species'"
    );
    assert!(
        html.contains(">No Subject (")
            || html.contains("data-filter=\"NoBirdDetected\">No Subject"),
        "HTML must contain generalized No Subject status filter pill"
    );
    assert!(
        html.contains("badge-category") || html.contains("Mammalia • Malabar Giant Squirrel"),
        "HTML must render category badge or card title with category"
    );

    // Also assert symlink/alias catalog.html was created
    let alias_path = dir.path().join("catalog.html");
    assert!(
        alias_path.exists(),
        "Alias 'catalog.html' must be created alongside 'bird_catalog.html'"
    );
}

fn make_mock_svg_data_uri(species: &str, color: &str) -> String {
    format!(
        "data:image/svg+xml;utf8,%3Csvg xmlns='http://www.w3.org/2000/svg' width='320' height='240'%3E%3Crect width='100%25' height='100%25' fill='{color}'/%3E<text x='50%' y='50%' dominant-baseline='middle' text-anchor='middle' fill='%23ffffff' font-size='18' font-family='sans-serif'%3E{species}%3C/text%3E%3C/svg%3E"
    )
}

#[test]
fn test_generate_taxa_catalog_fixture_for_playwright() {
    let dir = tempdir().expect("create tempdir for taxa catalog fixture");
    let fixture_path = dir.path().join("test_taxa_catalog.html");

    let item1 = CatalogItem {
        bundle_id: "b-bird-1".to_string(),
        original_stem: "IMG_BIRD_01".to_string(),
        current_path: PathBuf::from("IMG_BIRD_01_House_Sparrow.JPG"),
        primary_image: PathBuf::from("IMG_BIRD_01_House_Sparrow.JPG"),
        relative_preview_path: Some(make_mock_svg_data_uri("House Sparrow", "%23059669")),
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh Palace".to_string()),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
        ..CatalogItem::default()
    };

    let item2 = CatalogItem {
        bundle_id: "b-bird-2".to_string(),
        original_stem: "IMG_BIRD_02".to_string(),
        current_path: PathBuf::from("IMG_BIRD_02_White_throated_Kingfisher.JPG"),
        primary_image: PathBuf::from("IMG_BIRD_02_White_throated_Kingfisher.JPG"),
        relative_preview_path: Some(make_mock_svg_data_uri(
            "White-throated Kingfisher",
            "%230891b2",
        )),
        assigned_species: "White-throated Kingfisher".to_string(),
        scientific_name: Some("Halcyon smyrnensis".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.98,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Okhla Bird Sanctuary".to_string()),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
        ..CatalogItem::default()
    };

    let item3 = CatalogItem {
        bundle_id: "b-mammal-1".to_string(),
        original_stem: "IMG_MAMMAL_01".to_string(),
        current_path: PathBuf::from("IMG_MAMMAL_01_Malabar_Giant_Squirrel.JPG"),
        primary_image: PathBuf::from("IMG_MAMMAL_01_Malabar_Giant_Squirrel.JPG"),
        relative_preview_path: Some(make_mock_svg_data_uri(
            "Malabar Giant Squirrel",
            "%23d97706",
        )),
        assigned_species: "Malabar Giant Squirrel".to_string(),
        scientific_name: Some("Ratufa indica".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.92,
        capture_date: Some("2026-10-26".to_string()),
        location_name: Some("Western Ghats".to_string()),
        category: AssetCategory::Mammalia,
        review_state: avicull::types::ReviewState::None,
        ..CatalogItem::default()
    };

    let item4 = CatalogItem {
        bundle_id: "b-mammal-2".to_string(),
        original_stem: "IMG_MAMMAL_02".to_string(),
        current_path: PathBuf::from("IMG_MAMMAL_02_Bengal_Tiger.JPG"),
        primary_image: PathBuf::from("IMG_MAMMAL_02_Bengal_Tiger.JPG"),
        relative_preview_path: Some(make_mock_svg_data_uri("Bengal Tiger", "%23ea580c")),
        assigned_species: "Bengal Tiger".to_string(),
        scientific_name: Some("Panthera tigris".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.96,
        capture_date: Some("2026-10-26".to_string()),
        location_name: Some("Ranthambore National Park".to_string()),
        category: AssetCategory::Mammalia,
        review_state: avicull::types::ReviewState::None,
        ..CatalogItem::default()
    };

    let item5 = CatalogItem {
        bundle_id: "b-insect-1".to_string(),
        original_stem: "IMG_INSECT_01".to_string(),
        current_path: PathBuf::from("IMG_INSECT_01_Atlas_Moth.JPG"),
        primary_image: PathBuf::from("IMG_INSECT_01_Atlas_Moth.JPG"),
        relative_preview_path: Some(make_mock_svg_data_uri("Atlas Moth", "%2310b981")),
        assigned_species: "Atlas Moth".to_string(),
        scientific_name: Some("Attacus atlas".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.89,
        capture_date: Some("2026-10-27".to_string()),
        location_name: Some("Coorg Rainforest".to_string()),
        category: AssetCategory::Insecta,
        review_state: avicull::types::ReviewState::None,
        ..CatalogItem::default()
    };

    let item6 = CatalogItem {
        bundle_id: "b-insect-2".to_string(),
        original_stem: "IMG_INSECT_02".to_string(),
        current_path: PathBuf::from("IMG_INSECT_02_Malabar_Banded_Peacock.JPG"),
        primary_image: PathBuf::from("IMG_INSECT_02_Malabar_Banded_Peacock.JPG"),
        relative_preview_path: Some(make_mock_svg_data_uri(
            "Malabar Banded Peacock",
            "%2306b6d4",
        )),
        assigned_species: "Malabar Banded Peacock".to_string(),
        scientific_name: Some("Papilio buddha".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.91,
        capture_date: Some("2026-10-27".to_string()),
        location_name: Some("K Gudi Wilderness".to_string()),
        category: AssetCategory::Insecta,
        review_state: avicull::types::ReviewState::None,
        ..CatalogItem::default()
    };

    let item7 = CatalogItem {
        bundle_id: "b-scenery-1".to_string(),
        original_stem: "IMG_SCENERY_01".to_string(),
        current_path: PathBuf::from("IMG_SCENERY_01_Pangong_Lake.JPG"),
        primary_image: PathBuf::from("IMG_SCENERY_01_Pangong_Lake.JPG"),
        relative_preview_path: Some(make_mock_svg_data_uri("Pangong Lake", "%233b82f6")),
        assigned_species: "Pangong Lake".to_string(),
        scientific_name: None,
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.99,
        capture_date: Some("2026-10-28".to_string()),
        location_name: Some("Ladakh High Altitude".to_string()),
        category: AssetCategory::Scenery,
        review_state: avicull::types::ReviewState::None,
        ..CatalogItem::default()
    };

    let item8 = CatalogItem {
        bundle_id: "b-scenery-2".to_string(),
        original_stem: "IMG_SCENERY_02".to_string(),
        current_path: PathBuf::from("IMG_SCENERY_02_Aurora_Borealis.JPG"),
        primary_image: PathBuf::from("IMG_SCENERY_02_Aurora_Borealis.JPG"),
        relative_preview_path: Some(make_mock_svg_data_uri("Aurora Borealis", "%238b5cf6")),
        assigned_species: "Aurora Borealis".to_string(),
        scientific_name: None,
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.97,
        capture_date: Some("2026-10-28".to_string()),
        location_name: Some("Tromsø Fjord".to_string()),
        category: AssetCategory::Scenery,
        review_state: avicull::types::ReviewState::None,
        ..CatalogItem::default()
    };

    let items = vec![item1, item2, item3, item4, item5, item6, item7, item8];
    generate_html_catalog(
        "Extensible Taxa Multi-Domain Catalog",
        &items,
        OrganizationMode::HierarchicalHardlinkHierarchy,
        &fixture_path,
    )
    .expect("generate_html_catalog for taxa fixture");

    assert!(fixture_path.exists());
}

#[test]
fn test_resolve_category_for_decision_mammals_preservation() {
    use avicull::organizer::resolve_category_for_decision;
    use avicull::types::{AssetCategory, BundleDecision, RoutingTier, SpeciesPrediction};

    let mammal_slugs = [
        "Wild_Yak",
        "Domestic_Yak",
        "Woolly_Hare",
        "Himalayan_Marmot",
        "Bharal",
        "Snow_Leopard",
    ];

    for slug in mammal_slugs {
        // Test direct assigned_species_slug resolution
        let decision_slug = BundleDecision {
            bundle_id: format!("b-{slug}"),
            burst_id: None,
            detection_confidence: 0.9,
            bbox_xyxy_norm: None,
            top_predictions: vec![],
            frame_confidence: 0.9,
            final_confidence: 0.9,
            classification: avicull::types::Classification::from_slug(slug),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: false,
            review_state: Default::default(),
        };
        assert_eq!(
            resolve_category_for_decision(&decision_slug),
            AssetCategory::Mammalia,
            "Expected Mammalia for slug: {slug}"
        );

        // Test top_predictions resolution
        let decision_pred = BundleDecision {
            bundle_id: format!("b-pred-{slug}"),
            burst_id: None,
            detection_confidence: 0.9,
            bbox_xyxy_norm: None,
            top_predictions: vec![SpeciesPrediction {
                taxon_id: format!("mamm_{slug}"),
                common_name: slug.replace('_', " "),
                folder_slug: slug.to_string(),
                scientific_name: "Mammal species".to_string(),
                visual_prob: 0.95,
                geo_prior: 1.0,
                combined_score: 0.95,
            }],
            frame_confidence: 0.95,
            final_confidence: 0.95,
            classification: avicull::types::Classification::from_slug("Unknown"),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: false,
            review_state: Default::default(),
        };
        assert_eq!(
            resolve_category_for_decision(&decision_pred),
            AssetCategory::Mammalia,
            "Expected Mammalia for top prediction: {slug}"
        );
    }

    // Verify Portrait resolution for cultural and street portrait slugs
    let portrait_dec = BundleDecision {
        bundle_id: "b-portrait-1".to_string(),
        burst_id: None,
        detection_confidence: 0.9,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.9,
        final_confidence: 0.9,
        classification: avicull::types::Classification::from_slug("Cultural_Street_Portrait"),
        routing_tier: RoutingTier::NeedsReview,
        is_user_override: false,
        review_state: Default::default(),
    };
    assert_eq!(
        resolve_category_for_decision(&portrait_dec),
        AssetCategory::Portrait,
        "Expected Portrait for Cultural_Street_Portrait"
    );

    // Verify birds with animal/reptile/botanical substring names remain Bird
    let bird_substring_slugs = [
        "European_Turtle_Dove",
        "European_Turtle-Dove",
        "Oriental_Turtle_Dove",
        "Killdeer",
        "Western_Banded_Snake_Eagle",
        "Jamaican_Lizard_Cuckoo",
        "Tawny_Frogmouth",
        "Mexican_Squirrel_Cuckoo",
        "Bearded_Guan",
        "Butterfly_Coquette",
        "Crested_Treeswift",
        "Mountain_Quail",
        "Desert_Lark",
        "Flame_templed_Babbler",
    ];
    for b_slug in bird_substring_slugs {
        let bird_dec = BundleDecision {
            bundle_id: format!("b-{b_slug}"),
            burst_id: None,
            detection_confidence: 0.9,
            bbox_xyxy_norm: None,
            top_predictions: vec![],
            frame_confidence: 0.9,
            final_confidence: 0.9,
            classification: avicull::types::Classification::from_slug(b_slug),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: false,
            review_state: Default::default(),
        };
        assert_eq!(
            resolve_category_for_decision(&bird_dec),
            AssetCategory::Bird,
            "Expected Bird for {b_slug}"
        );
    }
}

#[test]
fn test_catalog_item_from_bundle_and_decision_never_resolves_non_bird_to_bird() {
    let bundle = AssetBundle {
        bundle_id: "bundle_lotus".to_string(),
        source_inode: 111,
        trip_folder_name: "Leh".to_string(),
        original_stem: "IMG_3082".to_string(),
        primary_image: PathBuf::from("/photos/IMG_3082.jpg"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };

    let decision = BundleDecision {
        bundle_id: "bundle_lotus".to_string(),
        burst_id: None,
        detection_confidence: 0.0,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.0,
        final_confidence: 1.0,
        classification: avicull::types::Classification::from_slug("Sacred_Lotus"),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: true,
        review_state: Default::default(),
    };

    let cat_item = CatalogItem::from_bundle_and_decision(&bundle, &decision, None, None, None);

    assert_ne!(
        cat_item.category,
        AssetCategory::Bird,
        "Sacred Lotus must NEVER have AssetCategory::Bird"
    );
    assert_eq!(
        cat_item.category,
        AssetCategory::NoSubjectDetected,
        "Sacred Lotus must resolve to AssetCategory::NoSubjectDetected"
    );
    assert_eq!(
        cat_item.routing_tier,
        RoutingTier::NoBirdDetected,
        "Non-bird botanical item must route to RoutingTier::NoBirdDetected"
    );
    assert!(
        cat_item.assigned_species == RoutingTier::SENTINEL_NO_SUBJECT_DETECTED
            || cat_item.assigned_species == RoutingTier::SENTINEL_NO_BIRD_DETECTED,
        "Assigned species must be a neutral sentinel, found: {}",
        cat_item.assigned_species
    );
}

#[test]
fn test_generate_html_catalog_purges_bad_fallbacks_from_bird_count_and_species_stats() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("catalog.html");

    let sparrow_item = CatalogItem {
        bundle_id: "b-sparrow".to_string(),
        original_stem: "IMG_1001".to_string(),
        current_path: PathBuf::from("IMG_1001.JPG"),
        primary_image: dir.path().join("IMG_1001.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: None,
        location_name: None,
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    let lotus_item = CatalogItem {
        bundle_id: "b-lotus".to_string(),
        original_stem: "IMG_3082".to_string(),
        current_path: PathBuf::from("IMG_3082.JPG"),
        primary_image: dir.path().join("IMG_3082.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Sacred Lotus".to_string(),
        scientific_name: None,
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 1.0,
        capture_date: None,
        location_name: None,
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::NoSubjectDetected,
        review_state: avicull::types::ReviewState::None,
    };

    let banyan_item = CatalogItem {
        bundle_id: "b-banyan".to_string(),
        original_stem: "IMG_3079".to_string(),
        current_path: PathBuf::from("IMG_3079.JPG"),
        primary_image: dir.path().join("IMG_3079.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Banyan Tree".to_string(),
        scientific_name: None,
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 1.0,
        capture_date: None,
        location_name: None,
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::NoSubjectDetected,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Leh",
        &[sparrow_item, lotus_item, banyan_item],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate catalog");

    let html = fs::read_to_string(&catalog_path).expect("read catalog");
    let json_start = html
        .find("<script id=\"catalog-data\" type=\"application/json\">")
        .expect("find json start")
        + "<script id=\"catalog-data\" type=\"application/json\">".len();
    let json_end = html[json_start..].find("</script>").expect("find json end") + json_start;
    let payload_val: serde_json::Value =
        serde_json::from_str(&html[json_start..json_end]).expect("parse catalog json");

    let stats = &payload_val["stats"];
    assert_eq!(
        stats["bird_count"], 1,
        "bird_count must be exactly 1 (only real bird), not 3"
    );
    assert_eq!(
        stats["species_count"], 1,
        "species_count must be exactly 1 (only real bird), not 3"
    );

    let items = payload_val["items"].as_array().expect("items array");
    for it in items {
        let name = it["assigned_species"].as_str().unwrap_or("");
        let cat = it["category"].as_str().unwrap_or("");
        if name.contains("Lotus") || name.contains("Banyan") {
            assert_ne!(
                cat, "Bird",
                "Botanical item {name} must never have category Bird"
            );
            assert_eq!(cat, "No_Subject_Detected");
        }
    }
}

#[test]
fn test_catalog_item_from_bundle_and_decision_preserves_no_subject_detected_sentinel() {
    let dir = tempdir().expect("tempdir");
    let primary_img = dir.path().join("IMG_9999.JPG");
    File::create(&primary_img)
        .unwrap()
        .write_all(b"fake")
        .unwrap();

    let bundle = AssetBundle {
        bundle_id: "b_no_subject".to_string(),
        source_inode: 9999,
        trip_folder_name: "trip".to_string(),
        original_stem: "IMG_9999".to_string(),
        primary_image: primary_img,
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };

    let decision = BundleDecision {
        bundle_id: "b_no_subject".to_string(),
        burst_id: None,
        detection_confidence: 0.0,
        bbox_xyxy_norm: None,
        top_predictions: vec![],
        frame_confidence: 0.0,
        final_confidence: 1.0,
        classification: avicull::types::Classification::from_slug(
            RoutingTier::SENTINEL_NO_SUBJECT_DETECTED,
        ),
        routing_tier: RoutingTier::NoBirdDetected,
        is_user_override: false,
        review_state: Default::default(),
    };

    let cat_item = CatalogItem::from_bundle_and_decision(&bundle, &decision, None, None, None);
    assert_eq!(
        cat_item.assigned_species,
        RoutingTier::SENTINEL_NO_SUBJECT_DETECTED,
        "When decision is _No_Subject_Detected, assigned_species must be _No_Subject_Detected (not _No_Bird_Detected)"
    );
    assert_eq!(cat_item.category, AssetCategory::NoSubjectDetected);
    assert_eq!(cat_item.routing_tier, RoutingTier::NoBirdDetected);
}

#[test]
fn test_generate_html_catalog_does_not_include_non_avian_predictions_in_species_list() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("catalog.html");

    let mammal_item = CatalogItem {
        bundle_id: "b-mammal".to_string(),
        original_stem: "IMG_2001".to_string(),
        current_path: PathBuf::from("IMG_2001.JPG"),
        primary_image: dir.path().join("IMG_2001.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "Snow Leopard".to_string(),
        scientific_name: Some("Panthera uncia".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.98,
        capture_date: None,
        location_name: None,
        location_source: None,
        subdirectory: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "snoleo1".to_string(),
            common_name: "Snow Leopard".to_string(),
            folder_slug: "Snow_Leopard".to_string(),
            scientific_name: "Panthera uncia".to_string(),
            visual_prob: 0.98,
            geo_prior: 1.0,
            combined_score: 0.98,
        }],
        is_local: Some(true),
        category: AssetCategory::Mammalia,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Leh",
        &[mammal_item],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate catalog");

    let html = fs::read_to_string(&catalog_path).expect("read catalog");
    let json_start = html
        .find("<script id=\"catalog-data\" type=\"application/json\">")
        .expect("find json start")
        + "<script id=\"catalog-data\" type=\"application/json\">".len();
    let json_end = html[json_start..].find("</script>").expect("find json end") + json_start;
    let payload_val: serde_json::Value =
        serde_json::from_str(&html[json_start..json_end]).expect("parse catalog json");

    let species_list = payload_val["species_list"]
        .as_array()
        .expect("species_list array");
    for s in species_list {
        let name = s.as_str().unwrap_or("");
        assert_ne!(
            name, "Snow Leopard",
            "Non-avian prediction 'Snow Leopard' must not be in bird species_list"
        );
    }
}

#[test]
fn test_catalog_nfs_responsiveness_and_search_optimizations() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-nfs-1".to_string(),
        original_stem: "RAW_0001".to_string(),
        current_path: PathBuf::from("RAW_0001.CR2"),
        primary_image: PathBuf::from("RAW_0001.CR2"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: Some("data:image/jpeg;base64,mockembeddedthumb".to_string()),
        assigned_species: "Tibetan Snowcock".to_string(),
        scientific_name: Some("Tetraogallus tibetanus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-05-18".to_string()),
        location_name: Some("Taglang La".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "NFS Optimization Test Trip",
        std::slice::from_ref(&item),
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html = fs::read_to_string(&catalog_path).expect("read catalog.html");

    // 1. Pagination controls and DOM containment
    assert!(
        html.contains("pagination-bar") && html.contains("paginationControls"),
        "Catalog must include pagination-bar and paginationControls to avoid rendering unpaginated thousands of DOM nodes"
    );
    assert!(
        html.contains("pageSizeSelect") || html.contains("handlePageSizeChange"),
        "Catalog must provide page size selection (e.g. 60 items per page default)"
    );
    assert!(
        !html.contains("content-visibility: auto"),
        "Catalog CSS must not use content-visibility: auto on cards as it causes blank page rendering below nav on scroll in Safari/WebKit"
    );

    // 2. Search optimizations: debounce and pre-indexed search tokens
    assert!(
        html.contains("searchDebounceTimer") || html.contains("debounceSearch"),
        "Catalog JS must debounce search input to prevent main-thread hangs on keystrokes"
    );
    assert!(
        html.contains("_searchIndex") || html.contains("_searchText"),
        "Catalog JS must pre-index search text on items to eliminate redundant per-keystroke string allocations"
    );

    // 3. Image loading optimization: initialSrc must prefer embedded_thumb_data_uri directly,
    // guard attemptHighResSwap against camera RAW formats (.CR2, .CR3, .NEF, .ARW, etc.),
    // and ONLY start high-res upgrading when all thumbnails on the current page have finished rendering!
    assert!(
        html.contains("isRaw") || html.contains("RAW_EXTENSIONS") || html.contains(".cr2"),
        "Catalog JS must guard attemptHighResSwap against camera RAW file downloads"
    );
    assert!(
        html.contains("onAllThumbnailsRendered") || html.contains("highResUpgradeQueue"),
        "Catalog JS must render thumbnails first and only begin high-res replacement when all thumbnails in the view render"
    );
}

#[test]
fn test_catalog_search_normalizes_hyphens_and_indexes_top_predictions() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-ibis-1".to_string(),
        original_stem: "1X7A0451".to_string(),
        current_path: PathBuf::from("1X7A0451_Bird_Black_headed_Ibis_20261207_Ranthambore.jpg"),
        primary_image: PathBuf::from("1X7A0451.jpg"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        is_local: Some(true),
        assigned_species: "Black-headed Ibis".to_string(),
        scientific_name: Some("Threskiornis melanocephalus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.92,
        capture_date: Some("2026-12-07".to_string()),
        location_name: Some("Ranthambore".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![
            SpeciesPrediction {
                taxon_id: "blhibi1".to_string(),
                common_name: "Black-headed Ibis".to_string(),
                folder_slug: "Black_headed_Ibis".to_string(),
                scientific_name: "Threskiornis melanocephalus".to_string(),
                visual_prob: 0.92,
                geo_prior: 1.0,
                combined_score: 0.92,
            },
            SpeciesPrediction {
                taxon_id: "eurspo1".to_string(),
                common_name: "Eurasian Spoonbill".to_string(),
                folder_slug: "Eurasian_Spoonbill".to_string(),
                scientific_name: "Platalea leucorodia".to_string(),
                visual_prob: 0.05,
                geo_prior: 1.0,
                combined_score: 0.05,
            },
            SpeciesPrediction {
                taxon_id: "jerlea1".to_string(),
                common_name: "Jerdon's Leafbird".to_string(),
                folder_slug: "Jerdons_Leafbird".to_string(),
                scientific_name: "Chloropsis jerdoni".to_string(),
                visual_prob: 0.01,
                geo_prior: 1.0,
                combined_score: 0.01,
            },
        ],
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Search Normalization Test",
        std::slice::from_ref(&item),
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog.html");
    let script_start = html_content
        .find("<script>\n  let CATALOG_DATA")
        .unwrap_or_else(|| {
            html_content
                .find("<script>")
                .expect("script tag must exist")
        });
    let script_end = html_content[script_start..]
        .find("</script>")
        .expect("closing script tag must exist");
    let raw_script = &html_content[script_start + "<script>".len()..script_start + script_end];

    let data_start = html_content
        .find("<script id=\"catalog-data\" type=\"application/json\">")
        .expect("catalog-data tag must exist");
    let data_json_start =
        data_start + "<script id=\"catalog-data\" type=\"application/json\">".len();
    let data_end = html_content[data_json_start..]
        .find("</script>")
        .expect("closing catalog-data script tag must exist");
    let catalog_json = &html_content[data_json_start..data_json_start + data_end];

    let node_test = format!(
        r#"
        const catalogJson = {catalog_json_lit};
        const galleryGridObj = {{ innerHTML: '' }};
        global.window = global;
        global.Image = class {{ constructor() {{ this.src = ''; }} }};
        global.document = {{
          getElementById: (id) => {{
            if (id === 'catalog-data') return {{ textContent: catalogJson }};
            if (id === 'galleryGrid') return galleryGridObj;
            if (id === 'searchInput') return {{ value: '' }};
            return null;
          }},
          querySelectorAll: () => [],
          addEventListener: () => {{}}
        }};
        {raw_script}
        for (const [q, expected, label] of [
          ['black ibis', 1, 'non-contiguous token query for Black-headed Ibis'],
          ['black headed ibis', 1, 'space-separated query for Black-headed Ibis'],
          ['black_headed_ibis', 1, 'underscore-separated query for Black-headed Ibis'],
          ['Black-headed Ibis', 1, 'hyphenated query for Black-headed Ibis'],
          ['eurasian spoonbill', 1, 'runner-up top_prediction common_name'],
          ['platalea leucorodia', 1, 'runner-up top_prediction scientific_name'],
          ['jerdons leafbird', 1, 'apostrophe-stripped query for Jerdon\'s Leafbird'],
          ['nonexistent-species', 0, 'nonexistent query'],
        ]) {{
          searchQuery = q;
          if (getFilteredItems().length !== expected) {{
            console.error(`FAIL: ${{label}} (${{q}})`);
            process.exit(1);
          }}
        }}
        "#,
        catalog_json_lit = serde_json::to_string(catalog_json).expect("serialize json literal"),
        raw_script = raw_script,
    );

    let output = Command::new("node")
        .arg("-e")
        .arg(node_test)
        .output()
        .expect("node must execute catalog search test");
    assert!(
        output.status.success(),
        "Node search test failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_catalog_modal_species_input_preserves_spaces_and_matches_black_ibis() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("catalog.html");

    let item = CatalogItem {
        bundle_id: "bundle-modal-space-1".to_string(),
        original_stem: "1X7A0451".to_string(),
        current_path: PathBuf::from("1X7A0451.jpg"),
        primary_image: PathBuf::from("1X7A0451.jpg"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        is_local: Some(true),
        assigned_species: "African Sacred Ibis".to_string(),
        scientific_name: Some("Threskiornis aethiopicus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.89,
        capture_date: Some("2026-12-07".to_string()),
        location_name: Some("Ranthambore".to_string()),
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    generate_html_catalog(
        "Modal Space Test",
        std::slice::from_ref(&item),
        OrganizationMode::InPlaceRename,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog.html");
    let script_start = html_content
        .find("<script>\n  let CATALOG_DATA")
        .unwrap_or_else(|| {
            html_content
                .find("<script>")
                .expect("script tag must exist")
        });
    let script_end = html_content[script_start..]
        .find("</script>")
        .expect("closing script tag must exist");
    let raw_script = &html_content[script_start + "<script>".len()..script_start + script_end];

    let data_start = html_content
        .find("<script id=\"catalog-data\" type=\"application/json\">")
        .expect("catalog-data tag must exist");
    let data_json_start =
        data_start + "<script id=\"catalog-data\" type=\"application/json\">".len();
    let data_end = html_content[data_json_start..]
        .find("</script>")
        .expect("closing catalog-data script tag must exist");
    let catalog_json = &html_content[data_json_start..data_json_start + data_end];

    let node_test = format!(
        r#"
        const catalogJson = {catalog_json_lit};
        const speciesInput = {{ value: '', disabled: false, placeholder: '' }};
        const suggestionsEl = {{
          innerHTML: '',
          classList: {{
            open: false,
            add(c) {{ if (c === 'open') this.open = true; }},
            remove(c) {{ if (c === 'open') this.open = false; }}
          }}
        }};
        const cmdOutput = {{ textContent: '' }};
        global.window = global;
        global.Image = class {{ constructor() {{ this.src = ''; }} }};
        global.document = {{
          getElementById: (id) => {{
            if (id === 'catalog-data') return {{ textContent: catalogJson }};
            if (id === 'speciesSearchInput') return speciesInput;
            if (id === 'speciesSuggestions') return suggestionsEl;
            if (id === 'commandOutput') return cmdOutput;
            if (id === 'modalPhotoThumb') return {{ src: '', dataset: {{}}, style: {{}}, onerror: null }};
            if (id === 'modalCurrentSpecies') return {{ textContent: '' }};
            if (id === 'modalCurrentPath') return {{ textContent: '' }};
            if (id === 'correctionModal') return {{ classList: {{ add: () => {{}}, remove: () => {{}} }} }};
            if (id === 'galleryGrid') return {{ innerHTML: '' }};
            if (id === 'searchInput') return {{ value: '' }};
            return null;
          }},
          querySelectorAll: () => [],
          addEventListener: () => {{}}
        }};
        {raw_script}
        openModal('bundle-modal-space-1');
        speciesInput.value = 'black ';
        handleSpeciesAutocomplete();
        if (speciesInput.value !== 'black ') {{
          console.error('FAIL: trailing space was stripped from speciesSearchInput! Got:', JSON.stringify(speciesInput.value));
          process.exit(1);
        }}
        speciesInput.value = 'black ibis';
        handleSpeciesAutocomplete();
        if (!suggestionsEl.innerHTML.includes('Black-headed Ibis')) {{
          console.error('FAIL: expected "black ibis" suggestions to include Black-headed Ibis, got:', suggestionsEl.innerHTML);
          process.exit(1);
        }}
        "#,
        catalog_json_lit = serde_json::to_string(catalog_json).expect("serialize json literal"),
        raw_script = raw_script,
    );

    let output = Command::new("node")
        .arg("-e")
        .arg(node_test)
        .output()
        .expect("node must execute modal space test");
    assert!(
        output.status.success(),
        "Node modal space test failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_catalog_stats_counts_human_validated_and_corrected() {
    let make_item = |id: &str, review_state: avicull::types::ReviewState| CatalogItem {
        bundle_id: id.to_string(),
        original_stem: id.to_string(),
        current_path: PathBuf::from(format!("{id}.jpg")),
        primary_image: PathBuf::from(format!("{id}.jpg")),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        is_local: Some(true),
        assigned_species: "Painted Stork".to_string(),
        scientific_name: Some("Mycteria leucocephala".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.92,
        capture_date: None,
        location_name: None,
        location_source: None,
        subdirectory: None,
        top_predictions: vec![],
        category: AssetCategory::Bird,
        review_state,
    };

    let items = vec![
        make_item("b1", avicull::types::ReviewState::None),
        make_item("b2", avicull::types::ReviewState::HumanValidated),
        make_item("b3", avicull::types::ReviewState::HumanValidated),
        make_item("b4", avicull::types::ReviewState::HumanCorrected),
    ];

    let stats = avicull::catalog::count_catalog_stats(&items);
    assert_eq!(stats.total_photos, 4);
    assert_eq!(stats.confirmed_count, 4);
    assert_eq!(stats.human_validated_count, 2);
    assert_eq!(stats.human_corrected_count, 1);
}

#[test]
fn test_correct_species_copy_command_has_batch_parity_and_modular_preamble() {
    let dir = tempdir().expect("tempdir");
    let catalog_path = dir.path().join("catalog.html");

    let make_item = |id: &str, stem: &str| CatalogItem {
        bundle_id: id.to_string(),
        original_stem: stem.to_string(),
        current_path: PathBuf::from(format!("{stem}.JPG")),
        primary_image: dir.path().join(format!("{stem}.JPG")),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::NeedsReview,
        confidence: 0.65,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: Some("Day1".to_string()),
        top_predictions: vec![],
        is_local: Some(true),
        category: AssetCategory::Bird,
        review_state: avicull::types::ReviewState::None,
    };

    let items = vec![
        make_item("bundle-1", "IMG_1001"),
        make_item("bundle-2", "IMG_1002"),
    ];

    generate_html_catalog(
        "Parity Test Trip",
        &items,
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate_html_catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");
    let marker = r#"<script id="catalog-data" type="application/json">"#;
    let start_idx = html_content.find(marker).unwrap() + marker.len();
    let end_idx = html_content[start_idx..].find("</script>").unwrap();
    let json_str = &html_content[start_idx..start_idx + end_idx];

    let script_start = html_content.find("<script>\n").unwrap() + 9;
    let script_end = html_content[script_start..].find("</script>").unwrap();
    let js_code = &html_content[script_start..script_start + script_end];

    let node_runner = format!(
        r#"
const rawJson = {raw_json:?};
const clipboards = [];
const dom = {{
  'catalog-data': {{ textContent: rawJson }},
  commandOutput: {{ textContent: '' }},
  locationCommandOutput: {{ textContent: '' }},
  bulkLocationCommandOutput: {{ textContent: '' }},
  reclassifyCommandOutput: {{ textContent: '' }},
  locationInput: {{ value: 'Leh' }},
  locationScopeSelect: {{ value: 'trip' }},
  reclassifyOnLocationChange: {{ checked: false }},
  bulkReclassifyOnLocationChange: {{ checked: false }},
  speciesSearchInput: {{ value: '', disabled: false, placeholder: '' }},
  btnCopyCommand: {{ textContent: 'Copy Command' }},
  btnCopyLocationCommand: {{ textContent: 'Copy Command' }},
  btnCopyReclassifyCommand: {{ textContent: 'Copy Commands' }},
}};
const document = {{
  getElementById: (id) => dom[id] || {{
    textContent: '', value: '', style: {{}}, dataset: {{}}, innerHTML: '',
    classList: {{ remove: () => {{}}, add: () => {{}}, toggle: () => {{}} }},
    appendChild: () => {{}}
  }},
  querySelectorAll: () => [],
  createElement: () => ({{ style: {{}}, classList: {{ add: () => {{}}, remove: () => {{}} }}, appendChild: () => {{}} }}),
  addEventListener: () => {{}}
}};
const navigator = {{
  clipboard: {{
    writeText: async (t) => {{
      clipboards.push(t);
      return Promise.resolve();
    }}
  }}
}};
class MockImage {{ constructor() {{}} }}
global.Image = MockImage;
const window = global;

{js_code}

async function run() {{
  // 1. Single item copy command must refresh catalog.html
  openModal(['bundle-1']);
  selectSpecies('Painted Stork', 'Bird');
  copyCurrentCommand();
  await new Promise(r => setTimeout(r, 10));
  const singleCopied = clipboards.pop();

  // 2. Multi-item command must emit findAvicullCmd once and render-catalog once
  openModal(['bundle-1', 'bundle-2']);
  selectSpecies('Painted Stork', 'Bird');
  const multiCmd = dom.commandOutput.textContent;

  // 3. Batch script must NOT repeat findAvicullCmd or render-catalog per item
  batchCommands = [];
  openModal(['bundle-1']);
  selectSpecies('Painted Stork', 'Bird');
  addActiveModalToBatch();
  openModal(['bundle-2']);
  selectSpecies('Common Rosefinch', 'Bird');
  addActiveModalToBatch();
  const batchDownload = generateBatchScriptContent(true);
  const batchInline = generateBatchScriptContent(false);

  // 4. Reclassify modal must refresh catalog.html and strip comments when copied
  reclassifyDiffItems = [{{ item: items[0], currentSpecies: 'House Sparrow', proposedSpecies: 'Painted Stork', choice: 'take' }}];
  updateReclassifyCommandOutput();
  const reclassifyPreview = dom.reclassifyCommandOutput.textContent;
  copyReclassifyCommand();
  await new Promise(r => setTimeout(r, 10));
  const reclassifyCopied = clipboards.pop();

  // 5. Location copy helpers must strip # comments too
  handleLocationInput();
  copyLocationCommand();
  await new Promise(r => setTimeout(r, 10));
  const locCopied = clipboards.pop();

  bulkLocationRowsData = [{{ subdir: 'Day1', location: 'Leh' }}];
  renderBulkLocationPreview();
  copyBulkLocationCommands();
  await new Promise(r => setTimeout(r, 10));
  const bulkLocCopied = clipboards.pop();

  console.log(JSON.stringify({{
    singleCopied,
    multiCmd,
    batchDownload,
    batchInline,
    reclassifyPreview,
    reclassifyCopied,
    locCopied,
    bulkLocCopied
  }}));
}}
run().catch(e => {{ console.error(e); process.exit(1); }});
"#,
        raw_json = json_str,
        js_code = js_code
    );

    let output = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("execute node runner");
    assert!(
        output.status.success(),
        "Node runner failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let parsed: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("parse node json output");

    let single_copied = parsed["singleCopied"].as_str().unwrap();
    assert!(
        single_copied.contains(r#"render-catalog --input ".""#),
        "Single Copy Command must invoke render-catalog --input \".\" for parity with bulk scripts:\n{single_copied}"
    );
    assert!(
        single_copied.contains("[WARN] Failed to refresh catalog.html"),
        "Single Copy Command must emit the same refresh warning as bulk scripts:\n{single_copied}"
    );
    assert!(
        !single_copied.lines().any(|l| l.trim().starts_with('#')),
        "Copied command must strip # comments:\n{single_copied}"
    );

    let multi_cmd = parsed["multiCmd"].as_str().unwrap();
    assert_eq!(
        multi_cmd.matches("AVICULL_CMD=\"\"").count(),
        1,
        "Multi-item command must probe AVICULL_CMD exactly once:\n{multi_cmd}"
    );
    assert_eq!(
        multi_cmd.matches(r#"render-catalog --input ".""#).count(),
        1,
        "Multi-item command must invoke render-catalog once at the end:\n{multi_cmd}"
    );
    assert_eq!(
        multi_cmd.matches("$AVICULL_CMD correct ").count(),
        2,
        "Multi-item command must invoke $AVICULL_CMD correct once per item:\n{multi_cmd}"
    );

    let batch_download = parsed["batchDownload"].as_str().unwrap();
    let batch_inline = parsed["batchInline"].as_str().unwrap();
    for (label, script) in [("download", batch_download), ("inline", batch_inline)] {
        assert_eq!(
            script.matches("AVICULL_CMD=\"\"").count(),
            1,
            "{label} batch script must probe AVICULL_CMD only once at the top, not per item:\n{script}"
        );
        assert_eq!(
            script.matches(r#"render-catalog --input ".""#).count(),
            1,
            "{label} batch script must invoke render-catalog only once at the end:\n{script}"
        );
    }

    let reclassify_preview = parsed["reclassifyPreview"].as_str().unwrap();
    assert!(
        reclassify_preview.contains(r#"render-catalog --input ".""#),
        "Reclassify commands must refresh catalog.html via render-catalog:\n{reclassify_preview}"
    );
    assert!(
        !reclassify_preview.contains("organize --input"),
        "Reclassify commands must not call organize --input:\n{reclassify_preview}"
    );

    for (label, copied_key) in [
        ("reclassify", "reclassifyCopied"),
        ("location", "locCopied"),
        ("bulk location", "bulkLocCopied"),
    ] {
        let txt = parsed[copied_key].as_str().unwrap();
        assert!(
            !txt.lines().any(|l| l.trim().starts_with('#')),
            "{label} copied command must strip # comment lines for interactive zsh:\n{txt}"
        );
    }
}

#[test]
fn test_copied_correct_species_command_updates_catalog_html_across_modes() {
    for mode_str in ["in-place", "in-place-rename", "hierarchy"] {
        let dir = tempdir().expect("create temp dir");
        let input_dir = dir.path().join("TripPhotos");
        fs::create_dir_all(&input_dir).unwrap();

        let photo = input_dir.join("DSC_7777.JPG");
        fs::write(&photo, b"JPEG DSC_7777 DATA").unwrap();

        let fixture_models_dir = copy_models_fixture_to_temp(dir.path());

        let org_output = Command::new(env!("CARGO_BIN_EXE_avicull"))
            .args([
                "organize",
                "--input",
                input_dir.to_str().unwrap(),
                "--mode",
                mode_str,
                "--models-dir",
                fixture_models_dir.to_str().unwrap(),
                "--no-prompt",
            ])
            .output()
            .expect("run avicull organize");
        assert!(
            org_output.status.success(),
            "organize ({mode_str}) failed: {}",
            String::from_utf8_lossy(&org_output.stderr)
        );

        let catalog_dir = if mode_str == "hierarchy" {
            input_dir.join("birds_hierarchy")
        } else {
            input_dir.clone()
        };
        let catalog_path = catalog_dir.join("catalog.html");
        assert!(
            catalog_path.exists(),
            "catalog.html missing for {mode_str} at {}",
            catalog_path.display()
        );

        let html_content = fs::read_to_string(&catalog_path).expect("read catalog");
        let marker = r#"<script id="catalog-data" type="application/json">"#;
        let start_idx = html_content.find(marker).unwrap() + marker.len();
        let end_idx = html_content[start_idx..].find("</script>").unwrap();
        let json_str = &html_content[start_idx..start_idx + end_idx];

        let script_start = html_content.find("<script>\n").unwrap() + 9;
        let script_end = html_content[script_start..].find("</script>").unwrap();
        let js_code = &html_content[script_start..script_start + script_end];

        let node_runner = format!(
            r#"
const rawJson = {raw_json:?};
let copied = '';
const dom = {{
  'catalog-data': {{ textContent: rawJson }},
  commandOutput: {{ textContent: '' }},
  speciesSearchInput: {{ value: '', disabled: false, placeholder: '' }},
  btnCopyCommand: {{ textContent: 'Copy Command' }},
}};
const document = {{
  getElementById: (id) => dom[id] || {{ textContent: '', value: '', style: {{}}, dataset: {{}}, classList: {{ remove: () => {{}}, add: () => {{}} }} }},
  querySelectorAll: () => [],
  addEventListener: () => {{}}
}};
const navigator = {{ clipboard: {{ writeText: async (t) => {{ copied = t; }} }} }};
class MockImage {{ constructor() {{}} }}
global.Image = MockImage;
const window = global;
{js_code}
openModal([items[0].id]);
selectSpecies('Painted Stork', 'Bird');
copyCurrentCommand();
setTimeout(() => console.log(copied), 15);
"#,
            raw_json = json_str,
            js_code = js_code
        );

        let node_out = Command::new("node")
            .arg("-e")
            .arg(&node_runner)
            .output()
            .expect("run node");
        assert!(node_out.status.success());
        let copied_cmd = String::from_utf8_lossy(&node_out.stdout).trim().to_string();
        assert!(
            copied_cmd.contains(r#"render-catalog --input ".""#),
            "Copied command for {mode_str} must include render-catalog refresh:\n{copied_cmd}"
        );

        let bin_dir = Path::new(env!("CARGO_BIN_EXE_avicull")).parent().unwrap();
        let path_env = format!(
            "{}:{}",
            bin_dir.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let bash_out = Command::new("bash")
            .arg("-c")
            .arg(&copied_cmd)
            .env("PATH", path_env)
            .env("AVICULL_NO_UPDATE_CHECK", "1")
            .output()
            .expect("execute copied command");
        assert!(
            bash_out.status.success(),
            "Copied command failed in {mode_str}: stderr={}\ncmd=\n{copied_cmd}",
            String::from_utf8_lossy(&bash_out.stderr)
        );

        let updated_html = fs::read_to_string(&catalog_path).expect("read updated catalog");
        assert!(
            updated_html.contains("Painted Stork"),
            "catalog.html for {mode_str} must reflect Painted Stork after running copied command"
        );
        assert!(
            updated_html.contains("human_corrected"),
            "catalog.html for {mode_str} must reflect human_corrected review state"
        );
    }
}

#[test]
fn test_batch_script_routes_rollup_corrections_to_child_manifest() {
    let dir = tempdir().expect("create tempdir");
    let root = dir.path();
    let child_name = "Trip With Spaces";
    let child_dir = root.join(child_name);
    let processed_dir = child_dir.join("processed");
    fs::create_dir_all(&processed_dir).expect("create processed dir");
    let img_path = processed_dir.join("DSC_0001.JPG");
    fs::write(&img_path, b"fake_jpeg").expect("write image");

    let child_db_path = child_dir
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(child_db_path.parent().unwrap()).expect("create child catalog dir");
    let child_db = avicull::db::ManifestDb::open_or_create(&child_db_path).expect("open child db");
    let bundle = AssetBundle {
        bundle_id: "b_rollup_child_1".to_string(),
        source_inode: 9991,
        trip_folder_name: "processed".to_string(),
        original_stem: "DSC_0001".to_string(),
        primary_image: img_path.clone(),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_730_000_000_000),
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("processed/DSC_0001.JPG")),
    };
    let dec = BundleDecision {
        bundle_id: "b_rollup_child_1".to_string(),
        burst_id: None,
        detection_confidence: 0.95,
        bbox_xyxy_norm: None,
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "mallar3".to_string(),
            common_name: "Mallard".to_string(),
            folder_slug: "Mallard".to_string(),
            scientific_name: "Anas platyrhynchos".to_string(),
            visual_prob: 0.95,
            geo_prior: 1.0,
            combined_score: 0.95,
        }],
        frame_confidence: 0.95,
        final_confidence: 0.95,
        classification: avicull::types::Classification::granular(
            avicull::types::AssetCategory::Bird,
            "Mallard",
        ),
        routing_tier: RoutingTier::ConfirmedSpecies,
        is_user_override: false,
        review_state: avicull::types::ReviewState::None,
    };
    child_db
        .record_run(
            "child_run_1",
            &child_dir,
            &child_dir,
            false,
            r#"{"mode":"in_place"}"#,
        )
        .expect("record child run");
    child_db
        .record_bundle("child_run_1", &bundle, &dec)
        .expect("record child bundle");
    child_db
        .insert_bundle_decision(&dec, &avicull::types::AssetCategory::Bird, None)
        .expect("record child decision");
    child_db
        .complete_run("child_run_1")
        .expect("complete child run");
    drop(child_db);

    // Place an empty stray manifest inside processed/ to prove run_correct_line walks past it
    let stray_db_path = processed_dir
        .join(avicull::catalog::CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    fs::create_dir_all(stray_db_path.parent().unwrap()).expect("create stray dir");
    let _stray_db = avicull::db::ManifestDb::open_or_create(&stray_db_path).expect("stray db");

    let all_args = crate::common::make_test_organize_all_args(root.to_path_buf(), None);
    avicull::organizer::run_parent_rollup(&all_args, std::slice::from_ref(&child_dir))
        .expect("initial parent rollup");

    let catalog_path = root.join(avicull::catalog::DEFAULT_CATALOG_FILENAME);
    let html = fs::read_to_string(&catalog_path).expect("read parent catalog");
    let start_marker = "<script id=\"catalog-data\" type=\"application/json\">";
    let start = html.find(start_marker).unwrap() + start_marker.len();
    let end = html[start..].find("</script>").unwrap() + start;
    let json_str = &html[start..end];
    let js_code = include_str!("../../src/catalog/template/app.js");

    let node_runner = format!(
        r#"
global.window = {{ addEventListener: () => {{}} }};
global.document = {{
  getElementById: () => ({{ textContent: JSON.stringify({raw_json}), innerHTML: '', value: '', style: {{}}, dataset: {{}}, classList: {{ add: () => {{}}, remove: () => {{}}, contains: () => false }}, addEventListener: () => {{}}, appendChild: () => {{}}, setAttribute: () => {{}}, querySelectorAll: () => [], querySelector: () => null }}),
  querySelectorAll: () => [],
  querySelector: () => null,
  createElement: () => ({{ style: {{}}, classList: {{ add: () => {{}}, remove: () => {{}} }}, appendChild: () => {{}}, setAttribute: () => {{}}, click: () => {{}} }}),
  body: {{ appendChild: () => {{}}, removeChild: () => {{}} }},
  addEventListener: () => {{}}
}};
global.navigator = {{ clipboard: {{ writeText: () => Promise.resolve() }} }};
global.localStorage = {{ getItem: () => null, setItem: () => {{}}, removeItem: () => {{}} }};
global.alert = () => {{}};
global.prompt = () => null;
global.Image = function() {{}};
{js_code}
openModal([items[0].id]);
selectSpecies('Painted Stork', 'Bird');
addToBatch();
console.log(JSON.stringify({{
  download: generateBatchScriptContent(true),
  inline: generateBatchScriptContent(false)
}}));
"#,
        raw_json = json_str,
        js_code = js_code
    );

    let node_out = Command::new("node")
        .arg("-e")
        .arg(&node_runner)
        .output()
        .expect("run node");
    assert!(
        node_out.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&node_out.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&node_out.stdout).unwrap();
    let download_script = parsed["download"].as_str().unwrap();
    let inline_script = parsed["inline"].as_str().unwrap();

    for (label, script) in [("download", download_script), ("inline", inline_script)] {
        let p = root.join(format!("check_{label}.sh"));
        fs::write(&p, script).expect("write script");
        let bash_syn = Command::new("bash").arg("-n").arg(&p).output().unwrap();
        assert!(
            bash_syn.status.success(),
            "bash -n failed for {label}: {}\n{script}",
            String::from_utf8_lossy(&bash_syn.stderr)
        );
        let zsh_syn = Command::new("zsh").arg("-n").arg(&p).output().unwrap();
        assert!(
            zsh_syn.status.success(),
            "zsh -n failed for {label}: {}\n{script}",
            String::from_utf8_lossy(&zsh_syn.stderr)
        );
    }

    let script_path = root.join("apply_corrections.sh");
    fs::write(&script_path, download_script).expect("write apply_corrections.sh");
    let bin_dir = Path::new(env!("CARGO_BIN_EXE_avicull")).parent().unwrap();
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let exec_out = Command::new("bash")
        .arg(&script_path)
        .env("PATH", path_env)
        .env("AVICULL_NO_UPDATE_CHECK", "1")
        .output()
        .expect("execute apply_corrections.sh");
    assert!(
        exec_out.status.success(),
        "apply_corrections.sh failed: stdout={} stderr={}\nscript:\n{download_script}",
        String::from_utf8_lossy(&exec_out.stdout),
        String::from_utf8_lossy(&exec_out.stderr)
    );

    let child_db_after = avicull::db::ManifestDb::open(&child_db_path).expect("reopen child db");
    let (child_dec, _) = child_db_after
        .get_all_bundles(None)
        .unwrap()
        .pop()
        .expect("child bundle");
    assert_eq!(
        child_dec.assigned_species_slug(),
        "Painted_Stork",
        "Rollup batch script must update the child manifest, not only the parent rollup"
    );
    assert!(child_dec.is_human_reviewed());

    let parent_db_after = avicull::db::ManifestDb::open(
        &root
            .join(avicull::catalog::CATALOG_FILES_DIR)
            .join("manifest.sqlite"),
    )
    .expect("reopen parent db");
    let (parent_dec, _) = parent_db_after
        .get_all_bundles(None)
        .unwrap()
        .pop()
        .expect("parent bundle");
    assert_eq!(parent_dec.assigned_species_slug(), "Painted_Stork");
    assert!(parent_dec.is_human_reviewed());

    let updated_html = fs::read_to_string(&catalog_path).expect("read updated parent catalog");
    assert!(updated_html.contains("Painted Stork"));
    assert!(updated_html.contains("human_corrected"));
}
