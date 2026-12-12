//! # Integration Test: Test Dataset Generator
//!
//! Mini-dataset generation used by E2E fixture seeding.

use avicull::dataset::*;
use std::fs;
use std::path::PathBuf;
use tempfile::tempdir;

#[test]
fn test_create_mini_dataset_from_synthetic_source() {
    let temp_root = tempdir().expect("create temp dir");
    let src_dir = temp_root.path().join("Source_Photos");
    let dst_dir = temp_root.path().join("Target_Fixtures");

    // Setup representative folder hierarchy in src_dir
    let sub1 = src_dir.join("trip_a/safari_1");
    let sub2 = src_dir.join("trip_b/walk");
    fs::create_dir_all(&sub1).unwrap();
    fs::create_dir_all(&sub2).unwrap();

    let photo1 = sub1.join("IMG_0001.jpg");
    let sidecar1 = sub1.join("IMG_0001.jpg.xmp");
    let photo2 = sub2.join("IMG_0002.jpg");

    fs::write(&photo1, b"JPEG_DATA_1").unwrap();
    fs::write(&sidecar1, b"XMP_DATA_1").unwrap();
    fs::write(&photo2, b"JPEG_DATA_2").unwrap();

    let options = MiniDatasetOptions {
        source_dir: src_dir.clone(),
        target_dir: dst_dir.clone(),
        force: true,
        curated_samples: vec![
            CuratedSample {
                image_rel_path: PathBuf::from("trip_a/safari_1/IMG_0001.jpg"),
                sidecar_rel_path: Some(PathBuf::from("trip_a/safari_1/IMG_0001.jpg.xmp")),
            },
            CuratedSample {
                image_rel_path: PathBuf::from("trip_b/walk/IMG_0002.jpg"),
                sidecar_rel_path: None,
            },
        ],
        gazetteers: vec![GazetteerFixture {
            dir_rel_path: PathBuf::from("trip_a"),
            content: "trip_name = \"Trip A\"\nlatitude = 12.0\nlongitude = 76.0\n".to_string(),
        }],
    };

    let result = create_mini_dataset(&options).expect("create mini dataset failed");
    assert_eq!(result.copied_files_count, 4); // 2 images + 1 xmp + 1 gazetteer
    assert!(dst_dir.join("trip_a/safari_1/IMG_0001.jpg").exists());
    assert!(dst_dir.join("trip_a/safari_1/IMG_0001.jpg.xmp").exists());
    assert!(dst_dir.join("trip_b/walk/IMG_0002.jpg").exists());
    assert!(dst_dir.join("trip_a/gazetteer.toml").exists());

    // Verify content matches exactly
    assert_eq!(
        fs::read(dst_dir.join("trip_a/safari_1/IMG_0001.jpg")).unwrap(),
        b"JPEG_DATA_1"
    );
    assert_eq!(
        fs::read_to_string(dst_dir.join("trip_a/gazetteer.toml")).unwrap(),
        "trip_name = \"Trip A\"\nlatitude = 12.0\nlongitude = 76.0\n"
    );
}

#[test]
fn test_default_curated_samples_includes_multi_taxa_categories() {
    let samples = default_curated_samples();
    assert_eq!(
        samples.len(),
        7,
        "Must contain 7 curated samples across all categories"
    );

    let has_bird = samples
        .iter()
        .any(|s| s.image_rel_path.to_string_lossy().contains("Parakeet"));
    let has_mammal = samples
        .iter()
        .any(|s| s.image_rel_path.to_string_lossy().contains("Mammalia"));
    let has_insect = samples
        .iter()
        .any(|s| s.image_rel_path.to_string_lossy().contains("Insecta"));
    let has_scenery = samples
        .iter()
        .any(|s| s.image_rel_path.to_string_lossy().contains("Scenery"));

    assert!(has_bird, "Must include bird sample");
    assert!(has_mammal, "Must include mammal sample");
    assert!(has_insect, "Must include insect sample");
    assert!(has_scenery, "Must include scenery sample");

    let gazetteers = default_gazetteers();
    assert_eq!(gazetteers.len(), 6, "Must contain 6 default gazetteers");
    assert!(gazetteers.iter().any(|g| g
        .dir_rel_path
        .to_string_lossy()
        .contains("trip_05_rainforest")));
    assert!(gazetteers.iter().any(|g| g
        .dir_rel_path
        .to_string_lossy()
        .contains("trip_06_alpine_plateau")));
}

#[test]
fn test_create_mini_dataset_source_immutability() {
    let temp_root = tempdir().expect("create temp dir");
    let src_dir = temp_root.path().join("Source_Photos");
    let dst_dir = temp_root.path().join("Target_Fixtures");

    fs::create_dir_all(&src_dir).unwrap();
    let sample = src_dir.join("sample.jpg");
    fs::write(&sample, b"ORIGINAL_BYTES").unwrap();

    let options = MiniDatasetOptions {
        source_dir: src_dir.clone(),
        target_dir: dst_dir.clone(),
        force: true,
        curated_samples: vec![CuratedSample {
            image_rel_path: PathBuf::from("sample.jpg"),
            sidecar_rel_path: None,
        }],
        gazetteers: vec![],
    };

    create_mini_dataset(&options).expect("dataset creation failed");

    // Source file must remain completely untouched
    assert!(sample.exists());
    assert_eq!(fs::read(&sample).unwrap(), b"ORIGINAL_BYTES");
}

#[test]
fn test_dataset_rs_contains_no_hardcoded_personal_trip_names() {
    let dataset_rs =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/dataset.rs"))
            .expect("read src/dataset.rs");
    let lower = dataset_rs.to_lowercase();
    for forbidden in ["ranthambore", "coorg", "k gudi"] {
        assert!(
            !lower.contains(forbidden),
            "src/dataset.rs must not contain hardcoded personal trip name '{forbidden}'"
        );
    }
}

#[test]
fn test_default_gazetteers_parse_cleanly_via_load_locations_toml() {
    let dir = tempdir().expect("create temp dir");
    let src_dir = dir.path().join("src");
    let dst_dir = dir.path().join("dst");
    fs::create_dir_all(&src_dir).unwrap();

    let gazetteers = default_gazetteers();
    let opts = MiniDatasetOptions {
        source_dir: src_dir,
        target_dir: dst_dir.clone(),
        force: true,
        curated_samples: vec![],
        gazetteers: gazetteers.clone(),
    };
    create_mini_dataset(&opts).expect("create mini dataset with default gazetteers");

    for gz in &gazetteers {
        let toml_path = dst_dir.join(&gz.dir_rel_path).join("gazetteer.toml");
        let parsed = avicull::geo::load_locations_toml(&toml_path).unwrap_or_else(|e| {
            panic!(
                "Generated gazetteer '{}' failed load_locations_toml: {e}",
                toml_path.display()
            )
        });
        assert!(
            !parsed.is_empty(),
            "Generated gazetteer '{}' must define at least one location entry",
            toml_path.display()
        );
    }
}
