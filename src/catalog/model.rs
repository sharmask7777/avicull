//! Catalog data models, statistics aggregation, and payload construction.

use super::paths::to_relative_string;
use super::previews::{
    ensure_persistent_thumbnail_with_previews, generate_base64_micro_thumbnail_with_previews,
    resolve_or_extract_preview, resolve_relative_preview_path,
};
use crate::types::{AssetBundle, AssetCategory, BundleDecision, RoutingTier, SpeciesPrediction};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CuratedTaxonEntry {
    /// Unique identifier for this taxon or motif entry.
    pub taxon_id: String,
    /// Taxonomic or photographic genre category (e.g. `Mammalia`, `Insecta`, `Scenery`).
    pub category: String,
    /// Human-readable common name.
    pub common_name: String,
    /// Optional binomial scientific name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scientific_name: Option<String>,
    /// Search aliases and colloquial variants for client-side fuzzy autocomplete.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

static CURATED_MULTI_TAXA: LazyLock<Vec<CuratedTaxonEntry>> = LazyLock::new(|| {
    serde_json::from_str(crate::types::CURATED_MULTI_TAXA_JSON).unwrap_or_default()
});

/// Returns a clone of the curated non-avian multi-taxa entries for catalog autocomplete.
///
/// # Returns
/// A vector of [`CuratedTaxonEntry`] structs loaded from embedded static data.
#[must_use]
pub fn load_curated_multi_taxa() -> Vec<CuratedTaxonEntry> {
    CURATED_MULTI_TAXA.clone()
}

/// Individual photo bundle item represented in the HTML catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogItem {
    pub bundle_id: String,
    pub original_stem: String,
    pub current_path: PathBuf,
    pub primary_image: PathBuf,
    pub companion_images: Vec<PathBuf>,
    pub sidecar_files: Vec<PathBuf>,
    pub relative_preview_path: Option<String>,
    pub is_local: Option<bool>,
    pub assigned_species: String,
    pub scientific_name: Option<String>,
    pub routing_tier: RoutingTier,
    pub confidence: f32,
    pub capture_date: Option<String>,
    pub location_name: Option<String>,
    #[serde(default)]
    pub location_source: Option<String>,
    #[serde(default)]
    pub subdirectory: Option<String>,
    pub top_predictions: Vec<SpeciesPrediction>,
    #[serde(default)]
    pub category: AssetCategory,
    #[serde(default)]
    pub review_state: crate::types::ReviewState,
}

impl CatalogItem {
    /// Returns a reference to the active on-disk image path, favoring `current_path`
    /// if it exists on disk (e.g. inside hierarchy output directory or post-rename),
    /// and falling back to `primary_image`.
    #[must_use]
    pub fn active_primary_path(&self) -> &Path {
        if self.current_path.exists() {
            &self.current_path
        } else {
            &self.primary_image
        }
    }
}

/// Backward and forward compatible alias so calling code can reference ClassifiedBundleItem.
pub type ClassifiedBundleItem = CatalogItem;

impl Default for CatalogItem {
    fn default() -> Self {
        Self {
            bundle_id: String::new(),
            original_stem: String::new(),
            current_path: PathBuf::new(),
            primary_image: PathBuf::new(),
            companion_images: Vec::new(),
            sidecar_files: Vec::new(),
            relative_preview_path: None,
            is_local: None,
            assigned_species: String::new(),
            scientific_name: None,
            routing_tier: RoutingTier::ConfirmedSpecies,
            confidence: 0.0,
            capture_date: None,
            location_name: None,
            location_source: None,
            subdirectory: None,
            top_predictions: Vec::new(),
            category: AssetCategory::NoSubjectDetected,
            review_state: crate::types::ReviewState::None,
        }
    }
}

impl CatalogItem {
    /// Creates a CatalogItem by combining an AssetBundle and its final BundleDecision.
    pub fn from_bundle_and_decision(
        bundle: &AssetBundle,
        decision: &BundleDecision,
        current_primary_path: Option<PathBuf>,
        companion_paths: Option<Vec<PathBuf>>,
        sidecar_paths: Option<Vec<PathBuf>>,
    ) -> Self {
        let category = crate::organizer::resolve_category_for_decision(decision);

        let (assigned_species, scientific_name, routing_tier) = match decision.routing_tier {
            RoutingTier::NoBirdDetected => {
                let sentinel = if decision.assigned_species_slug().contains("Subject")
                    || decision.assigned_species_slug().contains("subject")
                {
                    RoutingTier::SENTINEL_NO_SUBJECT_DETECTED.to_string()
                } else {
                    RoutingTier::SENTINEL_NO_BIRD_DETECTED.to_string()
                };
                (sentinel, None, RoutingTier::NoBirdDetected)
            }
            _ => {
                if category == AssetCategory::NoSubjectDetected
                    && !crate::types::is_known_bird_slug(decision.assigned_species_slug())
                {
                    (
                        RoutingTier::SENTINEL_NO_SUBJECT_DETECTED.to_string(),
                        None,
                        RoutingTier::NoBirdDetected,
                    )
                } else if decision.review_state == crate::types::ReviewState::HumanValidated {
                    if let Some(top) = decision
                        .top_predictions
                        .first()
                        .filter(|t| t.folder_slug == decision.assigned_species_slug())
                    {
                        (
                            top.common_name.clone(),
                            Some(top.scientific_name.clone()),
                            decision.routing_tier,
                        )
                    } else {
                        let cleaned = decision.assigned_species_slug().replace('_', " ");
                        (cleaned, None, decision.routing_tier)
                    }
                } else if decision.is_human_reviewed() {
                    let cleaned = decision.assigned_species_slug().replace('_', " ");
                    (cleaned, None, decision.routing_tier)
                } else if let Some(top) = decision.top_predictions.first() {
                    (
                        top.common_name.clone(),
                        Some(top.scientific_name.clone()),
                        decision.routing_tier,
                    )
                } else {
                    let cleaned = decision.assigned_species_slug().replace('_', " ");
                    (cleaned, None, decision.routing_tier)
                }
            }
        };

        let capture_date = bundle.capture_timestamp_ms.and_then(|ts| {
            chrono::DateTime::from_timestamp_millis(ts).map(|dt| dt.format("%Y-%m-%d").to_string())
        });

        let location_source = bundle.gps_coords.map(|g| format!("{:?}", g.source));
        let subdirectory = bundle.relative_path.as_ref().and_then(|p| {
            p.parent().and_then(|parent| {
                let s = parent.to_string_lossy().to_string();
                if s.is_empty() || s == "." {
                    None
                } else {
                    Some(s)
                }
            })
        });

        Self {
            bundle_id: bundle.bundle_id.clone(),
            original_stem: bundle.original_stem.clone(),
            current_path: current_primary_path.unwrap_or_else(|| bundle.primary_image.clone()),
            primary_image: bundle.primary_image.clone(),
            companion_images: companion_paths.unwrap_or_else(|| bundle.companion_images.clone()),
            sidecar_files: sidecar_paths.unwrap_or_else(|| bundle.sidecar_files.clone()),
            relative_preview_path: None,
            is_local: None,
            assigned_species,
            scientific_name,
            routing_tier,
            confidence: decision.final_confidence,
            capture_date,
            location_name: bundle.resolved_location_name.clone(),
            location_source,
            subdirectory,
            top_predictions: decision.top_predictions.clone(),
            category,
            review_state: decision.review_state,
        }
    }
}

/// Statistics payload embedded into the client-side catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CatalogStats {
    pub total_photos: usize,
    pub species_count: usize,
    pub confirmed_count: usize,
    pub needs_review_count: usize,
    pub no_bird_count: usize,
    #[serde(default)]
    pub bird_count: usize,
    #[serde(default)]
    pub mammalia_count: usize,
    #[serde(default)]
    pub insecta_count: usize,
    #[serde(default)]
    pub reptilia_count: usize,
    #[serde(default)]
    pub amphibia_count: usize,
    #[serde(default)]
    pub scenery_count: usize,
    #[serde(default)]
    pub architecture_count: usize,
    #[serde(default)]
    pub portrait_count: usize,
    #[serde(default)]
    pub abstract_count: usize,
    #[serde(default)]
    pub no_subject_count: usize,
    #[serde(default)]
    pub human_validated_count: usize,
    #[serde(default)]
    pub human_corrected_count: usize,
}

/// Full JSON data structure embedded inside `<script id="catalog-data">`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogPayload {
    pub trip_name: String,
    pub mode: String,
    pub catalog_dir: String,
    pub trip_location_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub directories: Vec<String>,
    pub generated_at: String,
    pub stats: CatalogStats,
    pub items: Vec<CatalogPayloadItem>,
    pub species_list: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub multi_taxa: Vec<CuratedTaxonEntry>,
}

/// JSON representation of an individual item in the catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogPayloadItem {
    pub id: String,
    pub original_stem: String,
    pub current_path: String,
    pub primary_filename: String,
    pub preview_url: String,
    pub local_src: String,
    pub thumb_src: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded_thumb_data_uri: Option<String>,
    pub is_local: bool,
    pub assigned_species: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scientific_name: Option<String>,
    pub routing_tier: String,
    pub confidence: f32,
    #[serde(default)]
    pub capture_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subdirectory: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub companion_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sidecar_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_predictions: Vec<PayloadPrediction>,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub review_state: String,
    /// Archive-relative path of the primary asset for unambiguous CLI command generation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
}

/// Serializable species prediction candidate for the catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PayloadPrediction {
    pub common_name: String,
    pub scientific_name: String,
    pub score: f32,
}

/// Policy governing whether base64 micro-thumbnails are embedded directly into catalog HTML.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThumbnailEmbeddingPolicy {
    /// Embed base64 micro-thumbnails only for single-trip catalogs (<= 2,500 photos).
    #[default]
    Auto,
    /// Strictly suppress base64 micro-thumbnails (`embedded_thumb_data_uri = None`);
    /// link `thumb_src` and `preview_url` to `{subdirectory}/avicull_catalog_files/previews/{stem}.jpg`.
    Suppressed,
    /// Force base64 micro-thumbnail embedding regardless of archive size.
    Forced,
}

impl ThumbnailEmbeddingPolicy {
    /// Resolves the effective thumbnail policy given total item count.
    ///
    /// # Arguments
    /// * `item_count` - Total number of items in the catalog.
    ///
    /// # Returns
    /// The resolved [`ThumbnailEmbeddingPolicy`] (either `Forced` or `Suppressed`).
    #[must_use]
    pub fn resolve(self, item_count: usize) -> Self {
        match self {
            Self::Forced => Self::Forced,
            Self::Suppressed => Self::Suppressed,
            Self::Auto => {
                if item_count > 2500 {
                    Self::Suppressed
                } else {
                    Self::Forced
                }
            }
        }
    }

    /// Whether base64 micro-thumbnails should be embedded.
    ///
    /// # Arguments
    /// * `item_count` - Total number of items in the catalog.
    ///
    /// # Returns
    /// `true` if base64 micro-thumbnails should be embedded, `false` if suppressed.
    #[must_use]
    pub fn should_embed(self, item_count: usize) -> bool {
        matches!(self.resolve(item_count), Self::Forced)
    }
}

pub fn count_catalog_stats(items: &[CatalogItem]) -> CatalogStats {
    let mut confirmed_count = 0;
    let mut needs_review_count = 0;
    let mut no_bird_count = 0;
    let mut unique_species = HashSet::new();
    let mut human_validated_count = 0;
    let mut human_corrected_count = 0;

    let mut bird_count = 0;
    let mut mammalia_count = 0;
    let mut insecta_count = 0;
    let mut reptilia_count = 0;
    let mut amphibia_count = 0;
    let mut scenery_count = 0;
    let mut architecture_count = 0;
    let mut portrait_count = 0;
    let mut abstract_count = 0;
    let mut no_subject_count = 0;

    for item in items {
        let is_bird = item.category == AssetCategory::Bird;
        match item.routing_tier {
            RoutingTier::ConfirmedSpecies => {
                confirmed_count += 1;
                if is_bird
                    && !item.assigned_species.starts_with('_')
                    && !item.assigned_species.is_empty()
                {
                    unique_species.insert(item.assigned_species.clone());
                }
            }
            RoutingTier::NeedsReview => {
                needs_review_count += 1;
                if is_bird
                    && !item.assigned_species.starts_with('_')
                    && !item.assigned_species.is_empty()
                {
                    unique_species.insert(item.assigned_species.clone());
                }
            }
            RoutingTier::NoBirdDetected => {
                no_bird_count += 1;
            }
        }

        match item.category {
            AssetCategory::Bird => bird_count += 1,
            AssetCategory::Mammalia => mammalia_count += 1,
            AssetCategory::Insecta => insecta_count += 1,
            AssetCategory::Reptilia => reptilia_count += 1,
            AssetCategory::Amphibia => amphibia_count += 1,
            AssetCategory::Scenery => scenery_count += 1,
            AssetCategory::Architecture => architecture_count += 1,
            AssetCategory::Portrait => portrait_count += 1,
            AssetCategory::Abstract => abstract_count += 1,
            AssetCategory::NoSubjectDetected => no_subject_count += 1,
            AssetCategory::Other(_) => {}
        }

        match item.review_state {
            crate::types::ReviewState::HumanValidated => human_validated_count += 1,
            crate::types::ReviewState::HumanCorrected => human_corrected_count += 1,
            crate::types::ReviewState::None => {}
        }
    }

    CatalogStats {
        total_photos: items.len(),
        species_count: unique_species.len(),
        confirmed_count,
        needs_review_count,
        no_bird_count,
        bird_count,
        mammalia_count,
        insecta_count,
        reptilia_count,
        amphibia_count,
        scenery_count,
        architecture_count,
        portrait_count,
        abstract_count,
        no_subject_count,
        human_validated_count,
        human_corrected_count,
    }
}

pub(super) fn build_deduped_species_list(items: &[CatalogItem]) -> Vec<String> {
    let mut species_list = load_species_taxonomy_list();
    species_list.push("No Bird Detected".to_string());
    for item in items {
        if item.category == AssetCategory::Bird
            && !item.assigned_species.starts_with('_')
            && !item.assigned_species.is_empty()
        {
            species_list.push(item.assigned_species.clone());
            for pred in &item.top_predictions {
                if !pred.common_name.is_empty() {
                    species_list.push(pred.common_name.clone());
                }
            }
        }
    }
    species_list.sort();
    species_list.dedup();
    species_list
}

pub(super) fn build_catalog_payload_item(
    item: &CatalogItem,
    output_root: &Path,
    existing_previews: &HashSet<String>,
    cached_thumbnails: &std::collections::HashMap<String, String>,
    policy: ThumbnailEmbeddingPolicy,
) -> (CatalogPayloadItem, Option<(String, String)>) {
    let active_primary = item.active_primary_path();

    let is_local = item.is_local.unwrap_or_else(|| {
        if crate::geo::is_dataless_file(active_primary) {
            false
        } else {
            active_primary.exists()
        }
    });

    let (preview_url, thumb_src, embedded_thumb_data_uri, new_thumb_entry) = match policy {
        ThumbnailEmbeddingPolicy::Suppressed => {
            let rel_preview = resolve_relative_preview_path(
                output_root,
                &item.original_stem,
                item.subdirectory.as_deref(),
                Some(existing_previews),
            );
            (rel_preview.clone(), rel_preview, None, None)
        }
        ThumbnailEmbeddingPolicy::Forced | ThumbnailEmbeddingPolicy::Auto => {
            let preview_url =
                resolve_or_extract_preview(item, output_root, Some(existing_previews), is_local);
            let persistent_thumb = ensure_persistent_thumbnail_with_previews(
                item,
                output_root,
                Some(existing_previews),
                is_local,
            );
            let thumb_src = persistent_thumb.unwrap_or_else(|| {
                resolve_relative_preview_path(
                    output_root,
                    &item.original_stem,
                    item.subdirectory.as_deref(),
                    Some(existing_previews),
                )
            });

            let (embedded_thumb_data_uri, new_thumb_entry) = if let Some(cached_uri) =
                cached_thumbnails
                    .get(&item.bundle_id)
                    .filter(|uri| !uri.starts_with("data:image/jpeg;base64,"))
            {
                (Some(cached_uri.clone()), None)
            } else if item
                .relative_preview_path
                .as_deref()
                .is_some_and(|p| p.starts_with("data:image/"))
            {
                (item.relative_preview_path.clone(), None)
            } else if let Some(fresh_uri) = generate_base64_micro_thumbnail_with_previews(
                item,
                output_root,
                Some(existing_previews),
                is_local,
            ) {
                (
                    Some(fresh_uri.clone()),
                    Some((item.bundle_id.clone(), fresh_uri)),
                )
            } else {
                (None, None)
            };

            (
                preview_url,
                thumb_src,
                embedded_thumb_data_uri,
                new_thumb_entry,
            )
        }
    };

    let current_path_rel = to_relative_string(&item.current_path, output_root);
    let local_src = current_path_rel.clone();

    let primary_filename = item
        .primary_image
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("image.jpg")
        .to_string();

    let companion_files: Vec<String> = item
        .companion_images
        .iter()
        .map(|p| to_relative_string(p, output_root))
        .collect();

    let sidecar_files: Vec<String> = item
        .sidecar_files
        .iter()
        .map(|p| to_relative_string(p, output_root))
        .collect();

    let top_preds: Vec<PayloadPrediction> = item
        .top_predictions
        .iter()
        .map(|p| PayloadPrediction {
            common_name: p.common_name.clone(),
            scientific_name: p.scientific_name.clone(),
            score: p.combined_score,
        })
        .collect();

    let tier_str = match item.routing_tier {
        RoutingTier::ConfirmedSpecies => "ConfirmedSpecies",
        RoutingTier::NeedsReview => "NeedsReview",
        RoutingTier::NoBirdDetected => "NoBirdDetected",
    };

    let primary_rel = to_relative_string(&item.primary_image, output_root);
    let primary_rel_path = Path::new(&primary_rel);
    let relative_path = if primary_rel_path.is_relative()
        && primary_rel_path
            .parent()
            .is_some_and(|p| !p.as_os_str().is_empty() && p.as_os_str() != ".")
    {
        Some(primary_rel)
    } else {
        item.subdirectory
            .as_ref()
            .map(|sub| format!("{sub}/{primary_filename}"))
    };

    let payload_item = CatalogPayloadItem {
        id: item.bundle_id.clone(),
        original_stem: item.original_stem.clone(),
        current_path: current_path_rel,
        primary_filename,
        preview_url,
        local_src,
        thumb_src,
        embedded_thumb_data_uri,
        is_local,
        assigned_species: item.assigned_species.clone(),
        scientific_name: item.scientific_name.clone(),
        routing_tier: tier_str.to_string(),
        confidence: item.confidence,
        capture_date: item.capture_date.clone(),
        location_name: item.location_name.clone(),
        location_source: item.location_source.clone(),
        subdirectory: item.subdirectory.clone(),
        companion_files,
        sidecar_files,
        top_predictions: top_preds,
        category: item.category.as_str().to_string(),
        review_state: item.review_state.as_str().to_string(),
        relative_path,
    };

    (payload_item, new_thumb_entry)
}

pub(super) fn load_species_taxonomy_list() -> Vec<String> {
    let mut candidate_paths = vec![
        PathBuf::from("models/taxonomy.json"),
        PathBuf::from("../models/taxonomy.json"),
    ];

    if let Ok(home) = std::env::var("HOME") {
        candidate_paths.push(
            PathBuf::from(home)
                .join(".cache")
                .join("avicull")
                .join("models")
                .join("taxonomy.json"),
        );
    }

    for path in candidate_paths {
        if path.exists() {
            if let Ok(content) = fs::read_to_string(&path) {
                if let Ok(parsed) = serde_json::from_str::<Vec<serde_json::Value>>(&content) {
                    let mut list = Vec::with_capacity(parsed.len());
                    for obj in parsed {
                        let slug = obj
                            .get("folder_slug")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        if crate::types::is_known_bird_slug(slug) {
                            if let Some(name) = obj.get("common_name").and_then(|v| v.as_str()) {
                                list.push(name.to_string());
                            }
                        }
                    }
                    if !list.is_empty() {
                        return list;
                    }
                }
            }
        }
    }

    // Default to authoritative embedded canonical eBird taxonomy
    let canonical = crate::types::canonical_bird_common_names();
    if !canonical.is_empty() {
        return canonical.to_vec();
    }

    fallback_curated_species()
}

/// Fallback list of prominent bird species across world families.
pub(super) fn fallback_curated_species() -> Vec<String> {
    vec![
        "House Sparrow",
        "Eurasian Tree Sparrow",
        "Black Redstart",
        "Common Redstart",
        "Tibetan Snowcock",
        "Himalayan Snowcock",
        "Lammergeier",
        "Golden Eagle",
        "Steppe Eagle",
        "Painted Stork",
        "Asian Openbill",
        "Black-necked Crane",
        "Common Crane",
        "Bar-headed Goose",
        "Ruddy Shelduck",
        "Mallard",
        "Common Kingfisher",
        "White-throated Kingfisher",
        "Pied Kingfisher",
        "Little Egret",
        "Great Egret",
        "Grey Heron",
        "Peregrine Falcon",
        "Common Kestrel",
        "Barn Owl",
        "Spotted Owlet",
        "Eurasian Eagle-Owl",
        "Blue Rock Thrush",
        "Great Tit",
        "Coal Tit",
        "Eurasian Magpie",
        "Red-billed Chough",
        "Yellow-billed Chough",
        "Brown-headed Gull",
        "Common Sandpiper",
        "Red-wattled Lapwing",
        "Little Ringed Plover",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}
