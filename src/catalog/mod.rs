//! # Offline HTML Photo Catalog Generator
//!
//! Generates a standalone, self-contained HTML5 photo catalog (`catalog.html`)
//! with embedded JSON metadata, responsive gallery cards with bounded pagination,
//! multi-taxa classification badges, and interactive species correction workflows.

mod model;
mod paths;
pub mod previews;
pub mod service;
pub mod template;

pub use crate::types::{CATALOG_FILES_DIR, DEFAULT_CATALOG_FILENAME, LEGACY_CATALOG_FILES_DIR};
pub use model::{
    count_catalog_stats, load_curated_multi_taxa, CatalogItem, CatalogPayload, CatalogPayloadItem,
    CatalogStats, ClassifiedBundleItem, CuratedTaxonEntry, PayloadPrediction,
    ThumbnailEmbeddingPolicy,
};
pub use paths::{resolve_manifest_db_path, resolve_operating_root};
pub use previews::{
    encode_base64, ensure_persistent_thumbnail, generate_base64_micro_thumbnail,
    migrate_legacy_jpg_previews, preview_path_and_name, resolve_preview_bytes,
    resolve_relative_preview_path, write_webp_preview_from_bytes, write_webp_preview_from_image,
    PreviewBytesResult, PreviewMigrationStats,
};

use crate::types::OrganizationMode;
use anyhow::{Context, Result};
use chrono::Utc;
use model::{build_catalog_payload_item, build_deduped_species_list};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

///
/// # Errors
/// Returns an error if the catalog output directory cannot be created or the HTML cannot be written.
pub fn generate_html_catalog(
    trip_name: &str,
    items: &[CatalogItem],
    mode: OrganizationMode,
    output_path: &Path,
) -> Result<()> {
    generate_html_catalog_with_policy(
        trip_name,
        items,
        mode,
        output_path,
        ThumbnailEmbeddingPolicy::Auto,
    )
}

///
/// # Errors
/// Returns an error if the catalog output directory cannot be created or the HTML cannot be written.
pub fn generate_html_catalog_with_policy(
    trip_name: &str,
    items: &[CatalogItem],
    mode: OrganizationMode,
    output_path: &Path,
    policy: ThumbnailEmbeddingPolicy,
) -> Result<()> {
    let raw_parent = output_path.parent().unwrap_or(Path::new("."));
    let output_root = if raw_parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        raw_parent
    };
    if !output_root.exists() {
        fs::create_dir_all(output_root).with_context(|| {
            format!(
                "Failed to create catalog directory: {}",
                output_root.display()
            )
        })?;
    }
    let canonical_output_root = output_root
        .canonicalize()
        .unwrap_or_else(|_| output_root.to_path_buf());

    let effective_policy = policy.resolve(items.len());

    // Check if a manifest database exists in output_root/avicull_catalog_files/manifest.sqlite or .avicull/manifest.sqlite
    let unhidden_db = output_root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let legacy_db = output_root
        .join(LEGACY_CATALOG_FILES_DIR)
        .join("manifest.sqlite");
    let db_path = if unhidden_db.exists() {
        unhidden_db
    } else if legacy_db.exists() {
        legacy_db
    } else {
        unhidden_db
    };
    let manifest_db = if db_path.exists() {
        crate::db::ManifestDb::open_or_create(&db_path).ok()
    } else {
        None
    };

    let cached_thumbnails = if matches!(effective_policy, ThumbnailEmbeddingPolicy::Suppressed) {
        std::collections::HashMap::new()
    } else {
        manifest_db
            .as_ref()
            .and_then(|db| db.get_all_thumbnails().ok())
            .unwrap_or_default()
    };

    // Pre-scan existing previews directory once upfront to collapse 1000s of NFS stat RPCs into 1 readdir call
    let previews_dir = output_root.join(CATALOG_FILES_DIR).join("previews");
    let legacy_previews_dir = output_root.join(LEGACY_CATALOG_FILES_DIR).join("previews");
    if !matches!(effective_policy, ThumbnailEmbeddingPolicy::Suppressed)
        && !legacy_previews_dir.is_dir()
    {
        let _ = fs::create_dir_all(&previews_dir);
    }
    let mut existing_previews: HashSet<String> = HashSet::new();
    for p_dir in [&previews_dir, &legacy_previews_dir] {
        if p_dir.is_dir() {
            if let Ok(entries) = fs::read_dir(p_dir) {
                for entry in entries.flatten() {
                    if let Ok(name) = entry.file_name().into_string() {
                        existing_previews.insert(name);
                    }
                }
            }
        }
    }

    let payload_results: Vec<(CatalogPayloadItem, Option<(String, String)>)> = items
        .par_iter()
        .map(|item| {
            build_catalog_payload_item(
                item,
                &canonical_output_root,
                &existing_previews,
                &cached_thumbnails,
                effective_policy,
            )
        })
        .collect();

    let mut payload_items = Vec::with_capacity(payload_results.len());
    let mut new_thumbnails_to_persist = Vec::new();

    for (payload_item, new_thumb) in payload_results {
        payload_items.push(payload_item);
        if let Some(thumb) = new_thumb {
            new_thumbnails_to_persist.push(thumb);
        }
    }

    if !new_thumbnails_to_persist.is_empty() {
        if let Some(ref db) = manifest_db {
            let slice: Vec<(&str, &str)> = new_thumbnails_to_persist
                .iter()
                .map(|(b, u)| (b.as_str(), u.as_str()))
                .collect();
            let _ = db.store_thumbnails_bulk(&slice);
        }
    }

    let stats = count_catalog_stats(items);
    let species_list = build_deduped_species_list(items);

    let mode_str = match mode {
        OrganizationMode::HierarchicalHardlinkHierarchy => "hierarchy",
        OrganizationMode::InPlaceRename => "in-place-rename",
        OrganizationMode::InPlace => "in-place",
    };

    let catalog_dir_str = canonical_output_root.to_string_lossy().to_string();

    let trip_location_name = items.iter().find_map(|i| i.location_name.clone());

    // Collect all unique directories and ancestor subdirectories
    let mut dir_set = HashSet::new();
    for item in items {
        if let Some(ref subdir) = item.subdirectory {
            let path = Path::new(subdir);
            let mut current = Some(path);
            while let Some(p) = current {
                let s = p.to_string_lossy().to_string();
                if !s.is_empty() && s != "." {
                    dir_set.insert(s);
                }
                current = p.parent();
            }
        }
    }
    let mut directories: Vec<String> = dir_set.into_iter().collect();
    directories.sort();

    let payload = CatalogPayload {
        trip_name: trip_name.to_string(),
        mode: mode_str.to_string(),
        catalog_dir: catalog_dir_str,
        trip_location_name,
        directories,
        generated_at: Utc::now().to_rfc3339(),
        stats,
        items: payload_items,
        species_list,
        multi_taxa: load_curated_multi_taxa(),
    };

    let html_content = template::render_catalog_html(&payload);

    // Write via a temporary file in standard temporary storage first, then copy to destination.
    // Cloud storage fileprovider mounts (e.g. Proton Drive / iCloud Drive) can deadlock
    // in kernel open() if direct O_TRUNC/O_CREAT is held by file coordination daemons.
    let temp_file = tempfile::Builder::new()
        .prefix("bird_catalog_")
        .suffix(".tmp")
        .tempfile_in(std::env::temp_dir())
        .with_context(|| "Failed to create temporary file for catalog HTML")?;
    fs::write(temp_file.path(), html_content)
        .with_context(|| "Failed to write catalog HTML to temporary file")?;

    persist_html_file(temp_file, output_root, output_path)?;

    let catalog_files_dir = output_root.join(crate::types::CATALOG_FILES_DIR);
    if fs::create_dir_all(&catalog_files_dir).is_ok() {
        let inat_js_path = catalog_files_dir.join("inat_vertebrates.js");
        let inat_js = format!(
            "window.INAT_VERTEBRATES={};",
            crate::types::inat_vertebrates_json()
        );
        let _ = fs::write(&inat_js_path, inat_js);
    }

    // Maintain backwards-compatible 'catalog.html' symlink/alias alongside 'bird_catalog.html' (and vice versa)
    let filename = output_path
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or("");
    if filename == "bird_catalog.html" {
        create_catalog_alias(
            output_root,
            output_path,
            "bird_catalog.html",
            "catalog.html",
        );
    } else if filename == "catalog.html" {
        create_catalog_alias(
            output_root,
            output_path,
            "catalog.html",
            "bird_catalog.html",
        );
    }

    Ok(())
}

fn persist_html_file(
    temp_file: tempfile::NamedTempFile,
    output_root: &Path,
    output_path: &Path,
) -> Result<()> {
    match temp_file.persist(output_path) {
        Ok(_) => Ok(()),
        Err(persist_err) => {
            // Cross-device rename (EXDEV) occurs when temp_dir() and output_path are on
            // different volumes (e.g. local /var/folders -> NFS /Volumes/pictures).
            let src_path = persist_err.file.path();
            if let Ok(local_tmp) = tempfile::Builder::new()
                .prefix(".catalog_")
                .suffix(".tmp")
                .tempfile_in(output_root)
            {
                if fs::copy(src_path, local_tmp.path()).is_ok()
                    && local_tmp.as_file().sync_data().is_ok()
                    && local_tmp.persist(output_path).is_ok()
                {
                    return Ok(());
                }
            }
            fs::copy(src_path, output_path)
                .map(|_| ())
                .with_context(|| {
                    format!(
                        "Failed to persist catalog HTML to {}",
                        output_path.display()
                    )
                })
        }
    }
}

fn create_catalog_alias(
    output_root: &Path,
    output_path: &Path,
    target_name: &str,
    alias_name: &str,
) {
    let alias_path = output_root.join(alias_name);
    let _ = fs::remove_file(&alias_path);
    #[cfg(unix)]
    {
        if std::os::unix::fs::symlink(target_name, &alias_path).is_err() {
            let _ = fs::copy(output_path, &alias_path);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = target_name;
        let _ = fs::copy(output_path, &alias_path);
    }
}

#[cfg(test)]
mod tests {
    use super::model::fallback_curated_species;
    use super::*;
    use crate::types::{AssetBundle, AssetCategory, BundleDecision};
    use crate::types::{
        Classification, GpsCoordinate, LocationSource, RoutingTier, SpeciesPrediction,
    };
    use std::path::PathBuf;

    #[test]
    fn test_catalog_item_default() {
        let item = CatalogItem::default();
        assert_eq!(item.bundle_id, "");
        assert_eq!(item.assigned_species, "");
        assert_eq!(item.routing_tier, RoutingTier::ConfirmedSpecies);
        assert_eq!(item.confidence, 0.0);
        assert_eq!(item.companion_images, &[] as &[PathBuf]);
        assert_eq!(item.sidecar_files, &[] as &[PathBuf]);
    }

    #[test]
    fn test_catalog_item_from_bundle_and_decision_confirmed() {
        let bundle = AssetBundle {
            bundle_id: "test-bundle-1".to_string(),
            source_inode: 12345,
            trip_folder_name: "Leh".to_string(),
            original_stem: "IMG_1001".to_string(),
            primary_image: PathBuf::from("IMG_1001.CR2"),
            companion_images: vec![PathBuf::from("IMG_1001.JPG")],
            sidecar_files: vec![PathBuf::from("IMG_1001.CR2.xmp")],
            capture_timestamp_ms: Some(1_730_000_000_000), // ~2024-10-27
            gps_coords: Some(GpsCoordinate {
                latitude: 34.1526,
                longitude: 77.5771,
                source: LocationSource::ExifGps,
            }),
            resolved_location_name: Some("Leh, Ladakh".to_string()),
            relative_path: Some(PathBuf::from("trips/subfolder/IMG_1001.CR2")),
        };

        let decision = BundleDecision {
            bundle_id: "test-bundle-1".to_string(),
            burst_id: None,
            detection_confidence: 0.98,
            bbox_xyxy_norm: None,
            top_predictions: vec![SpeciesPrediction {
                taxon_id: "houspa".to_string(),
                common_name: "House Sparrow".to_string(),
                folder_slug: "House_Sparrow".to_string(),
                scientific_name: "Passer domesticus".to_string(),
                visual_prob: 0.95,
                geo_prior: 0.90,
                combined_score: 0.93,
            }],
            frame_confidence: 0.93,
            final_confidence: 0.93,
            classification: Classification::granular(AssetCategory::Bird, "House_Sparrow"),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: false,
            review_state: crate::types::ReviewState::None,
        };

        let item = CatalogItem::from_bundle_and_decision(&bundle, &decision, None, None, None);
        assert_eq!(item.assigned_species, "House Sparrow");
        assert_eq!(item.scientific_name.as_deref(), Some("Passer domesticus"));
        assert_eq!(item.routing_tier, RoutingTier::ConfirmedSpecies);
        assert_eq!(item.location_name.as_deref(), Some("Leh, Ladakh"));
        assert_eq!(item.location_source.as_deref(), Some("ExifGps"));
        assert_eq!(item.subdirectory.as_deref(), Some("trips/subfolder"));
        assert!(item.capture_date.is_some());
    }

    #[test]
    fn test_catalog_item_from_bundle_and_decision_no_bird() {
        let bundle = AssetBundle {
            bundle_id: "test-bundle-2".to_string(),
            source_inode: 12346,
            trip_folder_name: "Leh".to_string(),
            original_stem: "IMG_1002".to_string(),
            primary_image: PathBuf::from("IMG_1002.CR2"),
            companion_images: vec![],
            sidecar_files: vec![],
            capture_timestamp_ms: None,
            gps_coords: None,
            resolved_location_name: None,
            relative_path: None,
        };

        let decision = BundleDecision {
            bundle_id: "test-bundle-2".to_string(),
            burst_id: None,
            detection_confidence: 0.1,
            bbox_xyxy_norm: None,
            top_predictions: vec![],
            frame_confidence: 0.1,
            final_confidence: 0.1,
            classification: Classification::from_slug(RoutingTier::SENTINEL_NO_BIRD_DETECTED),
            routing_tier: RoutingTier::NoBirdDetected,
            is_user_override: false,
            review_state: crate::types::ReviewState::None,
        };

        let item = CatalogItem::from_bundle_and_decision(&bundle, &decision, None, None, None);
        assert_eq!(item.assigned_species, "_No_Bird_Detected");
        assert_eq!(item.scientific_name, None);
        assert_eq!(item.routing_tier, RoutingTier::NoBirdDetected);
        assert_eq!(item.subdirectory, None);
    }

    #[test]
    fn test_catalog_item_from_bundle_and_decision_user_override() {
        let bundle = AssetBundle {
            bundle_id: "test-bundle-3".to_string(),
            source_inode: 12347,
            trip_folder_name: "Leh".to_string(),
            original_stem: "IMG_1003".to_string(),
            primary_image: PathBuf::from("IMG_1003.CR2"),
            companion_images: vec![],
            sidecar_files: vec![],
            capture_timestamp_ms: None,
            gps_coords: None,
            resolved_location_name: None,
            relative_path: None,
        };

        let decision = BundleDecision {
            bundle_id: "test-bundle-3".to_string(),
            burst_id: None,
            detection_confidence: 0.8,
            bbox_xyxy_norm: None,
            top_predictions: vec![],
            frame_confidence: 0.8,
            final_confidence: 0.8,
            classification: Classification::granular(AssetCategory::Bird, "Eurasian_Tree_Sparrow"),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: true,
            review_state: crate::types::ReviewState::HumanCorrected,
        };

        let item = CatalogItem::from_bundle_and_decision(&bundle, &decision, None, None, None);
        assert_eq!(item.assigned_species, "Eurasian Tree Sparrow");
        assert_eq!(item.scientific_name, None);
    }

    #[test]
    fn test_fallback_curated_species_contains_common_birds() {
        let species = fallback_curated_species();
        assert!(species.contains(&"House Sparrow".to_string()));
        assert!(species.contains(&"Black Redstart".to_string()));
        assert!(species.contains(&"Common Kingfisher".to_string()));
    }
}
