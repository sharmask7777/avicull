//! # Mock Dataset Generation & Anonymized Test Fixture Extraction
//!
//! Generates compact, anonymized mini-datasets (`tests/fixtures/local_user_samples/`) for local development:
//! - Preserves representative folder nesting, multi-extension sidecars (`.xmp`), and multi-taxa filenames.
//! - Uses generic numbered biogeographic trip names with zero personal trip names or paths.
//! - Emits `gazetteer.toml` files conforming to [`crate::geo::load_locations_toml`] (`[key]\nlat = ...\nlon = ...`).

use crate::types::write_file_atomically;
use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;

/// A single curated photo bundle to sample from a user photo archive.
#[derive(Debug, Clone)]
pub struct CuratedSample {
    /// Relative path of the primary image inside the source and target dataset roots.
    pub image_rel_path: PathBuf,
    /// Optional relative path of an associated metadata sidecar (e.g. `.xmp`).
    pub sidecar_rel_path: Option<PathBuf>,
}

/// A gazetteer fixture to create in the mini dataset.
#[derive(Debug, Clone)]
pub struct GazetteerFixture {
    /// Relative directory inside the target dataset root where `gazetteer.toml` is written.
    pub dir_rel_path: PathBuf,
    /// Valid TOML payload mapping trip keywords to `{lat, lon}` tables.
    pub content: String,
}

/// Configuration options for creating a local mini dataset.
#[derive(Debug, Clone)]
pub struct MiniDatasetOptions {
    /// Read-only source archive root directory.
    pub source_dir: PathBuf,
    /// Destination fixture directory to populate.
    pub target_dir: PathBuf,
    /// Overwrite `target_dir` if it already exists and is non-empty.
    pub force: bool,
    /// Curated relative image/sidecar pairs to copy.
    pub curated_samples: Vec<CuratedSample>,
    /// Gazetteer TOML fixtures to write into trip subdirectories.
    pub gazetteers: Vec<GazetteerFixture>,
}

/// Summary statistics of a completed dataset generation.
#[derive(Debug, Clone, Default)]
pub struct MiniDatasetResult {
    /// Total number of copied images, sidecars, and generated `gazetteer.toml` files.
    pub copied_files_count: usize,
    /// Total byte count written to the target dataset directory.
    pub total_bytes: u64,
}

/// Returns the default curated sample paths spanning multiple synthetic biogeographic trips,
/// sidecar `.xmp` retention, multi-level nesting, and multi-taxa categories.
///
/// # Returns
/// A list of 7 [`CuratedSample`] definitions covering avian, mammal, insect, and scenery assets.
#[must_use]
pub fn default_curated_samples() -> Vec<CuratedSample> {
    vec![
        CuratedSample {
            image_rel_path: PathBuf::from(
                "trip_01_savanna/safari_walk/IMG_0001_Needs_Review_Red-vented_Bulbul_20250101_Region_01.jpg",
            ),
            sidecar_rel_path: Some(PathBuf::from(
                "trip_01_savanna/safari_walk/IMG_0001_Needs_Review_Red-vented_Bulbul_20250101_Region_01.jpg.xmp",
            )),
        },
        CuratedSample {
            image_rel_path: PathBuf::from(
                "trip_02_montane_forest/trail_01/IMG_0002_Needs_Review_Purple_Finch_20250201_Region_02.jpg",
            ),
            sidecar_rel_path: Some(PathBuf::from(
                "trip_02_montane_forest/trail_01/IMG_0002_Needs_Review_Purple_Finch_20250201_Region_02.jpg.xmp",
            )),
        },
        CuratedSample {
            image_rel_path: PathBuf::from(
                "trip_03_tropical_woodland/morning_walk/IMG_0003_Rose-ringed_Parakeet_20250301_Region_03.jpg",
            ),
            sidecar_rel_path: Some(PathBuf::from(
                "trip_03_tropical_woodland/morning_walk/IMG_0003_Rose-ringed_Parakeet_20250301_Region_03.jpg.xmp",
            )),
        },
        CuratedSample {
            image_rel_path: PathBuf::from(
                "trip_04_coastal_estuary/waterfront_01/IMG_0004_Great_Black-backed_Gull_20250401_Region_04.jpg",
            ),
            sidecar_rel_path: None,
        },
        CuratedSample {
            image_rel_path: PathBuf::from(
                "trip_05_rainforest/canopy_01/IMG_0005_Mammalia_Malabar_Giant_Squirrel_20250501_Region_05.jpg",
            ),
            sidecar_rel_path: Some(PathBuf::from(
                "trip_05_rainforest/canopy_01/IMG_0005_Mammalia_Malabar_Giant_Squirrel_20250501_Region_05.jpg.xmp",
            )),
        },
        CuratedSample {
            image_rel_path: PathBuf::from(
                "trip_05_rainforest/canopy_01/IMG_0006_Insecta_Peacock_Butterfly_20250501_Region_05.jpg",
            ),
            sidecar_rel_path: Some(PathBuf::from(
                "trip_05_rainforest/canopy_01/IMG_0006_Insecta_Peacock_Butterfly_20250501_Region_05.jpg.xmp",
            )),
        },
        CuratedSample {
            image_rel_path: PathBuf::from(
                "trip_06_alpine_plateau/scenery/IMG_0007_Scenery_Alpine_Lake_20250601_Region_06.jpg",
            ),
            sidecar_rel_path: Some(PathBuf::from(
                "trip_06_alpine_plateau/scenery/IMG_0007_Scenery_Alpine_Lake_20250601_Region_06.jpg.xmp",
            )),
        },
    ]
}

/// Returns default synthetic gazetteer fixtures matching the `locations.toml` schema
/// (`[keyword]\nlat = ...\nlon = ...`) for non-interactive local verification.
///
/// # Returns
/// A list of 6 [`GazetteerFixture`] entries aligned with [`default_curated_samples`].
#[must_use]
pub fn default_gazetteers() -> Vec<GazetteerFixture> {
    vec![
        GazetteerFixture {
            dir_rel_path: PathBuf::from("trip_01_savanna"),
            content: "[trip_01_savanna]\nlat = 26.0173\nlon = 76.5026\n".to_string(),
        },
        GazetteerFixture {
            dir_rel_path: PathBuf::from("trip_02_montane_forest"),
            content: "[trip_02_montane_forest]\nlat = 12.3375\nlon = 75.8069\n".to_string(),
        },
        GazetteerFixture {
            dir_rel_path: PathBuf::from("trip_03_tropical_woodland"),
            content: "[trip_03_tropical_woodland]\nlat = 11.9960\nlon = 77.1350\n".to_string(),
        },
        GazetteerFixture {
            dir_rel_path: PathBuf::from("trip_04_coastal_estuary"),
            content: "[trip_04_coastal_estuary]\nlat = -38.1368\nlon = 176.2497\n".to_string(),
        },
        GazetteerFixture {
            dir_rel_path: PathBuf::from("trip_05_rainforest"),
            content: "[trip_05_rainforest]\nlat = 10.5000\nlon = 76.8000\n".to_string(),
        },
        GazetteerFixture {
            dir_rel_path: PathBuf::from("trip_06_alpine_plateau"),
            content: "[trip_06_alpine_plateau]\nlat = 34.1500\nlon = 77.5800\n".to_string(),
        },
    ]
}

/// Copies curated samples and writes gazetteer TOML files from a source archive into `target_dir`.
///
/// Strictly read-only on `options.source_dir`.
///
/// # Arguments
/// * `options` - Source/target directory configuration, overwrite policy, sample list, and gazetteers.
///
/// # Returns
/// A [`MiniDatasetResult`] summarizing total copied/generated files and bytes written.
///
/// # Errors
/// Returns an error if `source_dir` does not exist, `target_dir` is non-empty without `force`,
/// or any filesystem copy/write fails.
pub fn create_mini_dataset(options: &MiniDatasetOptions) -> Result<MiniDatasetResult> {
    if !options.source_dir.exists() {
        anyhow::bail!(
            "Source directory '{}' does not exist.",
            options.source_dir.display()
        );
    }

    if options.target_dir.exists() {
        if options.force {
            fs::remove_dir_all(&options.target_dir).with_context(|| {
                format!(
                    "Failed to clean target directory '{}'",
                    options.target_dir.display()
                )
            })?;
        } else if fs::read_dir(&options.target_dir)?.next().is_some() {
            anyhow::bail!(
                "Target directory '{}' already exists and is not empty. Use --force to overwrite.",
                options.target_dir.display()
            );
        }
    }

    fs::create_dir_all(&options.target_dir).with_context(|| {
        format!(
            "Failed to create target directory '{}'",
            options.target_dir.display()
        )
    })?;

    let mut result = MiniDatasetResult::default();

    for sample in &options.curated_samples {
        let src_img = options.source_dir.join(&sample.image_rel_path);
        if !src_img.exists() {
            eprintln!(
                "Notice: Sample image '{}' not found in source, skipping.",
                src_img.display()
            );
            continue;
        }

        let dst_img = options.target_dir.join(&sample.image_rel_path);
        if let Some(parent) = dst_img.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes_copied = fs::copy(&src_img, &dst_img).with_context(|| {
            format!(
                "Failed to copy photo from '{}' to '{}'",
                src_img.display(),
                dst_img.display()
            )
        })?;

        result.copied_files_count += 1;
        result.total_bytes += bytes_copied;

        if let Some(ref sidecar_rel) = sample.sidecar_rel_path {
            let src_xmp = options.source_dir.join(sidecar_rel);
            if src_xmp.exists() {
                let dst_xmp = options.target_dir.join(sidecar_rel);
                if let Some(parent) = dst_xmp.parent() {
                    fs::create_dir_all(parent)?;
                }
                let xmp_bytes = fs::copy(&src_xmp, &dst_xmp).with_context(|| {
                    format!(
                        "Failed to copy sidecar from '{}' to '{}'",
                        src_xmp.display(),
                        dst_xmp.display()
                    )
                })?;
                result.copied_files_count += 1;
                result.total_bytes += xmp_bytes;
            }
        }
    }

    for gz in &options.gazetteers {
        let gz_path = options
            .target_dir
            .join(&gz.dir_rel_path)
            .join("gazetteer.toml");
        write_file_atomically(&gz_path, gz.content.as_bytes())
            .with_context(|| format!("Failed to write gazetteer to '{}'", gz_path.display()))?;
        result.copied_files_count += 1;
        result.total_bytes += gz.content.len() as u64;
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_default_curated_samples_and_gazetteers() {
        let samples = default_curated_samples();
        assert_eq!(samples.len(), 7);
        for expected_trip in [
            "trip_01_savanna",
            "trip_02_montane_forest",
            "trip_03_tropical_woodland",
            "trip_04_coastal_estuary",
            "trip_05_rainforest",
            "trip_06_alpine_plateau",
        ] {
            assert!(
                samples
                    .iter()
                    .any(|s| s.image_rel_path.to_string_lossy().contains(expected_trip)),
                "Missing expected synthetic trip '{expected_trip}'"
            );
        }

        let gazetteers = default_gazetteers();
        assert_eq!(gazetteers.len(), 6);
        for expected_key in [
            "trip_01_savanna",
            "trip_02_montane_forest",
            "trip_03_tropical_woodland",
            "trip_04_coastal_estuary",
            "trip_05_rainforest",
            "trip_06_alpine_plateau",
        ] {
            assert!(
                gazetteers
                    .iter()
                    .any(|g| g.content.contains(expected_key) && g.content.contains("lat =")),
                "Missing valid TomlLocation fixture for '{expected_key}'"
            );
        }
    }

    #[test]
    fn test_create_mini_dataset_missing_source_fails() {
        let temp = tempdir().unwrap();
        let non_existent = temp.path().join("does_not_exist");
        let target = temp.path().join("target");

        let opts = MiniDatasetOptions {
            source_dir: non_existent,
            target_dir: target,
            force: false,
            curated_samples: vec![],
            gazetteers: vec![],
        };

        assert!(create_mini_dataset(&opts).is_err());
    }

    #[test]
    fn test_create_mini_dataset_target_exists_without_force_fails() {
        let temp = tempdir().unwrap();
        let source = temp.path().join("source");
        let target = temp.path().join("target");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("existing_file.txt"), b"already exists").unwrap();

        let opts = MiniDatasetOptions {
            source_dir: source,
            target_dir: target,
            force: false,
            curated_samples: vec![],
            gazetteers: vec![],
        };

        assert!(create_mini_dataset(&opts).is_err());
    }

    #[test]
    fn test_create_mini_dataset_copies_samples_and_gazetteers() {
        let temp = tempdir().unwrap();
        let source = temp.path().join("source");
        let target = temp.path().join("target");
        fs::create_dir_all(&source).unwrap();

        let sample_img = PathBuf::from("trip/img1.jpg");
        let sample_xmp = PathBuf::from("trip/img1.jpg.xmp");
        let src_img = source.join(&sample_img);
        let src_xmp = source.join(&sample_xmp);
        fs::create_dir_all(src_img.parent().unwrap()).unwrap();
        fs::write(&src_img, b"fake image bytes").unwrap();
        fs::write(&src_xmp, b"fake xmp bytes").unwrap();

        let opts = MiniDatasetOptions {
            source_dir: source,
            target_dir: target.clone(),
            force: true,
            curated_samples: vec![CuratedSample {
                image_rel_path: sample_img.clone(),
                sidecar_rel_path: Some(sample_xmp.clone()),
            }],
            gazetteers: vec![GazetteerFixture {
                dir_rel_path: PathBuf::from("trip"),
                content: "[trip]\nlat = 12.0\nlon = 76.0\n".to_string(),
            }],
        };

        let res = create_mini_dataset(&opts).expect("dataset creation");
        assert_eq!(res.copied_files_count, 3); // image + xmp + gazetteer
        assert!(target.join(&sample_img).exists());
        assert!(target.join(&sample_xmp).exists());
        assert!(target.join("trip/gazetteer.toml").exists());
    }
}
