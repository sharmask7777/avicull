//! # Core Domain Models and Shared Types
//!
//! This module defines the foundational data contracts used throughout `avicull`:
//! - [`AssetBundle`]: The atomic representation of an image asset along with companion files (e.g. RAW + JPEG) and sidecars (`.xmp`).
//! - [`AssetCategory`]: High-level taxonomic domain or photographic category (e.g. Bird, Mammalia, Insecta, Scenery).
//! - [`SpeciesPrediction`]: Multi-class avian predictions with visual probabilities and Bayesian geographic priors.
//! - [`BundleDecision`]: The finalized classification, routing tier, and consensus confidence for an asset.
//! - [`RoutingTier`]: The tri-state sorting tier determining directory routing (`ConfirmedSpecies`, `NeedsReview`, `NoBirdDetected`).
//! - [`OrganizationMode`]: The file organization strategy (`InPlace`, `InPlaceRename`, `HierarchicalHardlinkHierarchy`).

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::LazyLock;

/// Canonical unhidden directory name for catalog internal SQLite manifests and previews
/// Default presentation output filename
pub const DEFAULT_CATALOG_FILENAME: &str = "catalog.html";
pub const CATALOG_FILES_DIR: &str = "avicull_catalog_files";

/// Backward-compatible legacy hidden directory name for catalog manifests
pub const LEGACY_CATALOG_FILES_DIR: &str = ".avicull";

pub const CURATED_MULTI_TAXA_JSON: &str = include_str!("../data/curated_multi_taxa.json");
static INAT_VERTEBRATES_JSON_GZ: &[u8] = include_bytes!("../data/inat_vertebrates.json.gz");
static TAXONOMY_JSON: &str = include_str!("../data/taxonomy.json");

/// Decompresses and returns the embedded iNaturalist vertebrate species JSON.
#[must_use]
pub fn inat_vertebrates_json() -> &'static str {
    static INAT_JSON: LazyLock<String> = LazyLock::new(|| {
        let mut decoder = flate2::read::GzDecoder::new(INAT_VERTEBRATES_JSON_GZ);
        let mut out = String::new();
        let _ = std::io::Read::read_to_string(&mut decoder, &mut out);
        out
    });
    &INAT_JSON
}

static KNOWN_BIRD_SET: LazyLock<std::collections::HashSet<String>> = LazyLock::new(|| {
    let mut set = std::collections::HashSet::new();

    // Ingest authoritative eBird taxonomy (11,240+ species) from canonical dataset
    if let Ok(records) = serde_json::from_str::<Vec<serde_json::Value>>(TAXONOMY_JSON) {
        for r in records {
            let cat = r.get("category").and_then(|v| v.as_str()).unwrap_or("Bird");
            if cat == "Bird" {
                if let Some(tid) = r.get("taxon_id").and_then(|v| v.as_str()) {
                    set.insert(tid.to_lowercase());
                }
                if let Some(cname) = r.get("common_name").and_then(|v| v.as_str()) {
                    let lower = cname.to_lowercase();
                    set.insert(lower.clone());
                    let slug = lower.replace(' ', "_");
                    set.insert(slug.clone());
                    set.insert(slug.replace('-', "_"));
                    set.insert(lower.replace('-', " "));
                }
                if let Some(slug) = r.get("folder_slug").and_then(|v| v.as_str()) {
                    let lower = slug.to_lowercase();
                    set.insert(lower.clone());
                    set.insert(lower.replace('-', "_"));
                    set.insert(lower.replace('_', " "));
                }
                if let Some(sci) = r.get("scientific_name").and_then(|v| v.as_str()) {
                    let lower = sci.to_lowercase();
                    set.insert(lower.clone());
                    set.insert(lower.replace(' ', "_"));
                }
            }
        }
    }

    set
});

static CANONICAL_BIRD_COMMON_NAMES: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut names = Vec::new();
    if let Ok(records) = serde_json::from_str::<Vec<serde_json::Value>>(TAXONOMY_JSON) {
        for r in records {
            let cat = r.get("category").and_then(|v| v.as_str()).unwrap_or("Bird");
            if cat == "Bird" {
                if let Some(cname) = r.get("common_name").and_then(|v| v.as_str()) {
                    names.push(cname.to_string());
                }
            }
        }
    }
    names.sort();
    names.dedup();
    names
});

/// Returns the slice of all canonical eBird bird common names.
#[must_use]
pub fn canonical_bird_common_names() -> &'static [String] {
    &CANONICAL_BIRD_COMMON_NAMES
}

/// Checks whether an entity slug or species name belongs to authoritative eBird taxonomy.
#[must_use]
pub fn is_known_bird_slug(slug: &str) -> bool {
    let lower = slug.to_lowercase();
    let clean = lower.trim_start_matches('_');
    if clean.is_empty() {
        return false;
    }
    if KNOWN_BIRD_SET.contains(clean) {
        return true;
    }
    let hyph = clean.replace('-', "_");
    if KNOWN_BIRD_SET.contains(&hyph) {
        return true;
    }
    let spaces = clean.replace('_', " ");
    if KNOWN_BIRD_SET.contains(&spaces) {
        return true;
    }
    let spaces_hyph = clean.replace('-', " ");
    KNOWN_BIRD_SET.contains(&spaces_hyph)
}

static KNOWN_BOTANICAL_SET: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    let mut set = HashSet::new();
    let names = [
        "banyan_tree",
        "sacred_lotus",
        "rhododendron",
        "rhododendron_arboreum",
        "wild_mushroom",
        "indian_lotus",
        "water_lily",
        "indian_banyan",
        "vada_tree",
        "ficus_benghalensis",
        "nelumbo_nucifera",
        "lotus",
    ];
    for name in names {
        set.insert(name);
    }
    set
});

/// Checks whether an entity slug or name corresponds to a known botanical or flora motif.
///
/// # Arguments
/// * `slug` - Raw species or entity string.
///
/// # Returns
/// `true` if the slug matches a known botanical/flora entity.
#[must_use]
pub fn is_known_botanical_slug(slug: &str) -> bool {
    let lower = slug.to_lowercase();
    let clean = lower.trim_start_matches('_');
    if clean.is_empty() {
        return false;
    }
    if KNOWN_BOTANICAL_SET.contains(clean) {
        return true;
    }
    let hyph = clean.replace('-', "_");
    if KNOWN_BOTANICAL_SET.contains(hyph.as_str()) {
        return true;
    }
    let spaces = clean.replace('_', " ");
    KNOWN_BOTANICAL_SET.contains(spaces.as_str())
}

static CURATED_MULTI_TAXA_MAP: LazyLock<HashMap<String, AssetCategory>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    if let Ok(records) = serde_json::from_str::<Vec<serde_json::Value>>(CURATED_MULTI_TAXA_JSON) {
        for r in records {
            if let Some(cat_str) = r.get("category").and_then(|v| v.as_str()) {
                let cat = match cat_str {
                    "Mammalia" => AssetCategory::Mammalia,
                    "Insecta" => AssetCategory::Insecta,
                    "Reptilia" => AssetCategory::Reptilia,
                    "Amphibia" => AssetCategory::Amphibia,
                    "Scenery" => AssetCategory::Scenery,
                    "Architecture" => AssetCategory::Architecture,
                    "Portrait" => AssetCategory::Portrait,
                    "Abstract" => AssetCategory::Abstract,
                    _ => AssetCategory::NoSubjectDetected,
                };
                if let Some(tid) = r.get("taxon_id").and_then(|v| v.as_str()) {
                    let lower = tid.to_lowercase();
                    map.insert(lower.clone(), cat.clone());
                    map.insert(lower.replace('-', "_"), cat.clone());
                }
                if let Some(cname) = r.get("common_name").and_then(|v| v.as_str()) {
                    let lower = cname.to_lowercase();
                    map.insert(lower.clone(), cat.clone());
                    map.insert(lower.replace('-', "_"), cat.clone());
                    map.insert(lower.replace('_', " "), cat.clone());
                    let slug = lower.replace(' ', "_");
                    map.insert(slug.clone(), cat.clone());
                    map.insert(slug.replace('-', "_"), cat.clone());
                }
                if let Some(slug) = r.get("folder_slug").and_then(|v| v.as_str()) {
                    let lower = slug.to_lowercase();
                    map.insert(lower.clone(), cat.clone());
                    map.insert(lower.replace('-', "_"), cat.clone());
                    map.insert(lower.replace('_', " "), cat.clone());
                }
                if let Some(aliases) = r.get("aliases").and_then(|v| v.as_array()) {
                    for a in aliases {
                        if let Some(s) = a.as_str() {
                            let lower = s.to_lowercase();
                            map.insert(lower.clone(), cat.clone());
                            map.insert(lower.replace('-', "_"), cat.clone());
                            map.insert(lower.replace('_', " "), cat.clone());
                            let slug = lower.replace(' ', "_");
                            map.insert(slug.clone(), cat.clone());
                            map.insert(slug.replace('-', "_"), cat.clone());
                        }
                    }
                }
            }
        }
    }
    map
});

static INAT_VERTEBRATES_MAP: LazyLock<HashMap<String, AssetCategory>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    if let Ok(records) = serde_json::from_str::<Vec<serde_json::Value>>(inat_vertebrates_json()) {
        for r in records {
            let Some(cat_str) = r.get("category").and_then(|v| v.as_str()) else {
                continue;
            };
            let cat = match cat_str {
                "Mammalia" => AssetCategory::Mammalia,
                "Reptilia" => AssetCategory::Reptilia,
                "Amphibia" => AssetCategory::Amphibia,
                _ => continue,
            };
            if let Some(cname) = r.get("common_name").and_then(|v| v.as_str()) {
                let lower = cname.to_lowercase();
                map.insert(lower.clone(), cat.clone());
                map.insert(lower.replace(' ', "_"), cat.clone());
            }
            if let Some(sname) = r.get("scientific_name").and_then(|v| v.as_str()) {
                let lower = sname.to_lowercase();
                map.insert(lower.clone(), cat.clone());
                map.insert(lower.replace(' ', "_"), cat);
            }
        }
    }
    map
});

/// Returns a reference to the shared curated multi-taxa category map.
#[must_use]
pub fn curated_multi_taxa_map() -> &'static HashMap<String, AssetCategory> {
    &CURATED_MULTI_TAXA_MAP
}

/// Returns the canonical embedded eBird and multi-taxa taxonomy JSON content.
#[must_use]
pub fn raw_taxonomy_json() -> &'static str {
    TAXONOMY_JSON
}

/// High-level taxonomic domain or photographic genre category.
///
/// Categories are strictly singular:
/// - Avian fauna: [`AssetCategory::Bird`]
/// - Mammals: [`AssetCategory::Mammalia`]
/// - Insects: [`AssetCategory::Insecta`]
/// - Reptiles: [`AssetCategory::Reptilia`]
/// - Amphibians: [`AssetCategory::Amphibia`]
/// - Scenery and landscapes: [`AssetCategory::Scenery`]
/// - Architecture (buildings, monuments): [`AssetCategory::Architecture`]
/// - Portrait (people, portraits): [`AssetCategory::Portrait`]
/// - Abstract (patterns, textures): [`AssetCategory::Abstract`]
/// - Unclassified or empty frames: [`AssetCategory::NoSubjectDetected`]
/// - Extensible custom genres: [`AssetCategory::Other`]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum AssetCategory {
    /// Unclassified or zero-detection empty frames (`_No_Bird_Detected` / `_No_Subject_Detected`).
    #[default]
    NoSubjectDetected,
    /// Avian species.
    Bird,
    /// Class Mammalia (mammals).
    Mammalia,
    /// Class Insecta (insects, butterflies, dragonflies).
    Insecta,
    /// Class Reptilia (reptiles: snakes, lizards, turtles, crocodilians).
    Reptilia,
    /// Class Amphibia (amphibians: frogs, toads, salamanders).
    Amphibia,
    /// Scenery, landscape, and environmental motifs.
    Scenery,
    /// Built architecture, monuments, buildings, and structures.
    Architecture,
    /// Portraits and human figures.
    Portrait,
    /// Abstract, textures, patterns, and minimalist geometry.
    Abstract,
    /// Extensible photographic genres.
    Other(String),
}

impl AssetCategory {
    /// Backward-compatible alias for [`AssetCategory::NoSubjectDetected`].
    #[allow(non_upper_case_globals)]
    pub const NoBirdDetected: Self = Self::NoSubjectDetected;

    /// Returns the canonical singular string representation of this category.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Bird => "Bird",
            Self::Mammalia => "Mammalia",
            Self::Insecta => "Insecta",
            Self::Reptilia => "Reptilia",
            Self::Amphibia => "Amphibia",
            Self::Scenery => "Scenery",
            Self::Architecture => "Architecture",
            Self::Portrait => "Portrait",
            Self::Abstract => "Abstract",
            Self::NoSubjectDetected => "No_Subject_Detected",
            Self::Other(s) => s.as_str(),
        }
    }

    /// Returns whether this category denotes a biological taxon subject to regional occurrence priors.
    ///
    /// True for [`Self::Bird`], [`Self::Mammalia`], [`Self::Insecta`], [`Self::Reptilia`], and
    /// [`Self::Amphibia`]; false for photographic genres and [`Self::NoSubjectDetected`].
    #[must_use]
    pub fn is_biological(&self) -> bool {
        matches!(
            self,
            Self::Bird | Self::Mammalia | Self::Insecta | Self::Reptilia | Self::Amphibia
        )
    }

    /// Resolves an asset category from an assigned species or entity slug.
    ///
    /// # Arguments
    /// * `slug` - Assigned taxon or motif directory slug.
    ///
    /// # Returns
    /// The resolved [`AssetCategory`], returning [`AssetCategory::NoSubjectDetected`]
    /// for unknown or unclassified entities. Under no circumstance does this method
    /// assume that unknown slugs are birds.
    #[must_use]
    pub fn from_slug(slug: &str) -> Self {
        let lower = slug.to_lowercase();
        let clean = lower.trim_start_matches('_');
        if clean.starts_with("no_bird_detected")
            || clean.starts_with("no_subject_detected")
            || clean.starts_with("nobirddetected")
            || clean.starts_with("nosubjectdetected")
            || clean.is_empty()
            || clean == "unknown"
        {
            return Self::NoSubjectDetected;
        }

        // 1. Explicit Category Prefixes (e.g. "Bird/...", "Bird_...", "Mammalia_...")
        if clean.starts_with("bird/") || clean.starts_with("bird_") {
            return Self::Bird;
        } else if clean.starts_with("mammalia") || clean.starts_with("mammal") {
            return Self::Mammalia;
        } else if clean.starts_with("insecta") || clean.starts_with("insect") {
            return Self::Insecta;
        } else if clean.starts_with("reptilia") || clean.starts_with("reptile") {
            return Self::Reptilia;
        } else if clean.starts_with("amphibia") || clean.starts_with("amphibian") {
            return Self::Amphibia;
        } else if clean.starts_with("scenery") || clean.starts_with("landscape") {
            return Self::Scenery;
        } else if clean.starts_with("architecture") || clean.starts_with("building") {
            return Self::Architecture;
        } else if clean.starts_with("portrait") {
            return Self::Portrait;
        } else if clean.starts_with("abstract") {
            return Self::Abstract;
        }

        // 2. Direct match in curated non-avian registry (exact taxon_id, common_name, or folder_slug)
        if let Some(cat) = CURATED_MULTI_TAXA_MAP
            .get(clean)
            .or_else(|| INAT_VERTEBRATES_MAP.get(clean))
        {
            return cat.clone();
        }
        let clean_hyph = clean.replace('-', "_");
        if let Some(cat) = CURATED_MULTI_TAXA_MAP
            .get(&clean_hyph)
            .or_else(|| INAT_VERTEBRATES_MAP.get(&clean_hyph))
        {
            return cat.clone();
        }
        let with_spaces = clean.replace('_', " ");
        if let Some(cat) = CURATED_MULTI_TAXA_MAP
            .get(&with_spaces)
            .or_else(|| INAT_VERTEBRATES_MAP.get(&with_spaces))
        {
            return cat.clone();
        }

        // 3. Exact match against folder slug suffix (e.g. "portrait/cultural_street_portrait" -> "cultural_street_portrait")
        if let Some(pos) = clean.rfind('/') {
            let suffix = &clean[pos + 1..];
            if let Some(cat) = CURATED_MULTI_TAXA_MAP.get(suffix) {
                return cat.clone();
            }
        }

        // 4. Known bird taxonomy validation
        if is_known_bird_slug(clean)
            || is_known_bird_slug(&clean_hyph)
            || is_known_bird_slug(&with_spaces)
        {
            return Self::Bird;
        }

        // 5. Unrecognized, ambiguous, or unclassified slug:
        // Invariant: NEVER assume unknown entities are birds!
        Self::NoSubjectDetected
    }
}

impl std::fmt::Display for AssetCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl std::str::FromStr for AssetCategory {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("bird") || trimmed.eq_ignore_ascii_case("birds") {
            Ok(Self::Bird)
        } else if trimmed.eq_ignore_ascii_case("mammalia")
            || trimmed.eq_ignore_ascii_case("mammal")
            || trimmed.eq_ignore_ascii_case("mammals")
        {
            Ok(Self::Mammalia)
        } else if trimmed.eq_ignore_ascii_case("insecta")
            || trimmed.eq_ignore_ascii_case("insect")
            || trimmed.eq_ignore_ascii_case("insects")
        {
            Ok(Self::Insecta)
        } else if trimmed.eq_ignore_ascii_case("reptilia")
            || trimmed.eq_ignore_ascii_case("reptile")
            || trimmed.eq_ignore_ascii_case("reptiles")
        {
            Ok(Self::Reptilia)
        } else if trimmed.eq_ignore_ascii_case("amphibia")
            || trimmed.eq_ignore_ascii_case("amphibian")
            || trimmed.eq_ignore_ascii_case("amphibians")
        {
            Ok(Self::Amphibia)
        } else if trimmed.eq_ignore_ascii_case("scenery")
            || trimmed.eq_ignore_ascii_case("landscape")
        {
            Ok(Self::Scenery)
        } else if trimmed.eq_ignore_ascii_case("architecture")
            || trimmed.eq_ignore_ascii_case("building")
            || trimmed.eq_ignore_ascii_case("buildings")
        {
            Ok(Self::Architecture)
        } else if trimmed.eq_ignore_ascii_case("portrait")
            || trimmed.eq_ignore_ascii_case("portraits")
        {
            Ok(Self::Portrait)
        } else if trimmed.eq_ignore_ascii_case("abstract") {
            Ok(Self::Abstract)
        } else if trimmed.eq_ignore_ascii_case("no_subject_detected")
            || trimmed.eq_ignore_ascii_case("_no_subject_detected")
            || trimmed.eq_ignore_ascii_case("no subject detected")
            || trimmed.eq_ignore_ascii_case("no_bird_detected")
            || trimmed.eq_ignore_ascii_case("_no_bird_detected")
            || trimmed.eq_ignore_ascii_case("no bird detected")
        {
            Ok(Self::NoSubjectDetected)
        } else {
            Ok(Self::Other(trimmed.to_string()))
        }
    }
}

/// An atomic multi-file photo bundle representing a single shutter capture.
///
/// Avian photography workflows frequently produce companion files alongside primary RAW files,
/// such as in-camera JPEGs (`.JPG`), manufacturer metadata (`.THM`), voice annotations (`.WAV`),
/// and editor metadata sidecars (`.xmp`, `.CR2.xmp`).
///
/// An `AssetBundle` encapsulates these related files to ensure they are moved, hard-linked,
/// renamed, or reclassified as an indivisible unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetBundle {
    /// BLAKE3 hash of the canonical absolute path of the primary image.
    pub bundle_id: String,
    /// APFS `st_ino` (inode number) of the primary image used for $O(1)$ duplicate detection.
    pub source_inode: u64,
    /// Immediate parent or top-level trip folder name (e.g., `"Leh"`, `"Bharatpur"`).
    pub trip_folder_name: String,
    /// Original file stem without extensions (e.g., `"DSC_4011"`).
    pub original_stem: String,
    /// The highest-priority image file (Priority order: RAW > JPEG > HEIC > PNG > TIFF).
    pub primary_image: PathBuf,
    /// Companion image files (e.g., `["DSC_4011.JPG"]` when primary is `DSC_4011.ARW`).
    pub companion_images: Vec<PathBuf>,
    /// Metadata sidecar files (e.g., `["DSC_4011.xmp", "DSC_4011.ARW.xmp"]`).
    pub sidecar_files: Vec<PathBuf>,
    /// Capture timestamp in UTC epoch milliseconds extracted from EXIF `DateTimeOriginal`.
    pub capture_timestamp_ms: Option<i64>,
    /// Geospatial coordinates from EXIF GPS tags or companion sidecars.
    pub gps_coords: Option<GpsCoordinate>,
    /// Human-readable location inferred from GPS, gazetteers, or trip folder names.
    #[serde(default)]
    pub resolved_location_name: Option<String>,
    /// Relative path of the bundle within the source archive root.
    #[serde(default)]
    pub relative_path: Option<PathBuf>,
}

/// Geospatial WGS84 coordinate pair with provenance source tracking.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GpsCoordinate {
    /// WGS84 latitude in decimal degrees (-90.0 to +90.0).
    pub latitude: f64,
    /// WGS84 longitude in decimal degrees (-180.0 to +180.0).
    pub longitude: f64,
    /// Provenance origin of this coordinate.
    pub source: LocationSource,
}

/// Provenance hierarchy indicating how a geographic location was resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LocationSource {
    /// Directly extracted from image EXIF GPS tags (`GPSLatitude`, `GPSLongitude`).
    ExifGps,
    /// Explicit user override defined per image stem or bundle ID.
    ImageLocationOverride,
    /// Inferred by matching an immediate subdirectory name against the gazetteer.
    SubdirectoryGazetteer,
    /// Inferred by matching the top-level trip root directory against the gazetteer.
    TripFolderGazetteer,
    /// Propagated from an adjacent image within the same temporal capture burst.
    SiblingPropagation,
    /// User-configured default fallback region.
    UserDefaultRegion,
}

/// A single candidate species prediction produced by neural inference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeciesPrediction {
    /// eBird / AviList 6-letter taxonomic code (e.g., `"paisto1"` for Painted Stork).
    pub taxon_id: String,
    /// Standardized English common name (e.g., `"Painted Stork"`).
    pub common_name: String,
    /// Filesystem-safe sanitized directory slug (e.g., `"Painted_Stork"`).
    pub folder_slug: String,
    /// Binomial scientific name (e.g., `"Mycteria leucocephala"`).
    pub scientific_name: String,
    /// Raw probability from the visual vision backbone classifier in `[0.0, 1.0]`.
    pub visual_prob: f32,
    /// Geographic prior probability conditioned on location and day of year in `[0.0, 1.0]`.
    pub geo_prior: f32,
    /// Bayesian posterior combination score in `[0.0, 1.0]`.
    pub combined_score: f32,
}

impl SpeciesPrediction {
    /// Resolves the taxonomic or photographic category of this prediction.
    #[must_use]
    pub fn category(&self) -> AssetCategory {
        let from_slug = AssetCategory::from_slug(&self.folder_slug);
        if from_slug != AssetCategory::Bird {
            return from_slug;
        }
        let from_tid = AssetCategory::from_slug(&self.taxon_id);
        if from_tid != AssetCategory::Bird {
            return from_tid;
        }
        AssetCategory::from_slug(&self.common_name)
    }
}

/// Domain-extensible alias for [`SpeciesPrediction`].
pub type TaxonPrediction = SpeciesPrediction;

/// Strongly-typed classification target encompassing broad category and optional granular entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Classification {
    /// Domain category: Bird, Mammalia, Reptilia, Amphibia, Insecta,
    /// Scenery, Portrait, Architecture, Abstract, NoSubjectDetected
    pub category: AssetCategory,

    /// Granular entity or species slug, or `None` for top-level kingdom or genre filing.
    /// e.g. `Some("Snow_Leopard")`, `Some("Mountain")`, or `None` for top-level "Mammalia" / "Scenery".
    pub entity_slug: Option<String>,
}

impl Default for Classification {
    fn default() -> Self {
        Self {
            category: AssetCategory::NoSubjectDetected,
            entity_slug: None,
        }
    }
}

impl std::fmt::Display for Classification {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(ref slug) = self.entity_slug {
            write!(f, "{}:{}", self.category, slug)
        } else {
            write!(f, "{}", self.category)
        }
    }
}

impl Classification {
    /// Constructs a top-level category classification without a granular species/entity.
    ///
    /// # Arguments
    /// * `category` - Broad domain category ([`AssetCategory`]).
    ///
    /// # Returns
    /// A top-level [`Classification`] with `entity_slug: None`.
    #[must_use]
    pub fn top_level(category: AssetCategory) -> Self {
        Self {
            category,
            entity_slug: None,
        }
    }

    /// Constructs a granular species or entity classification.
    ///
    /// # Arguments
    /// * `category` - Broad domain category ([`AssetCategory`]).
    /// * `entity_slug` - Granular entity or species directory slug.
    ///
    /// # Returns
    /// A granular [`Classification`] with `entity_slug: Some(slug)`.
    #[must_use]
    pub fn granular(category: AssetCategory, entity_slug: impl Into<String>) -> Self {
        let slug = entity_slug.into();
        let entity_slug = if slug.trim().is_empty() {
            None
        } else {
            Some(slug)
        };
        Self {
            category,
            entity_slug,
        }
    }

    /// Resolves classification from a species or entity slug.
    ///
    /// # Arguments
    /// * `slug` - Raw species or entity directory slug.
    ///
    /// # Returns
    /// The resolved [`Classification`] target.
    #[must_use]
    pub fn from_slug(slug: &str) -> Self {
        let cat = AssetCategory::from_slug(slug);
        let trimmed = slug.trim();
        let entity_slug = if trimmed.is_empty() {
            None
        } else if trimmed == "_No_Bird_Detected" || trimmed == "No_Bird_Detected" {
            Some(RoutingTier::SENTINEL_NO_BIRD_DETECTED.to_string())
        } else if trimmed == "_No_Subject_Detected" || trimmed == "No_Subject_Detected" {
            Some(RoutingTier::SENTINEL_NO_SUBJECT_DETECTED.to_string())
        } else if trimmed.eq_ignore_ascii_case(cat.as_str()) {
            None
        } else {
            Some(trimmed.to_string())
        };
        Self {
            category: cat,
            entity_slug,
        }
    }

    /// Reconstructs a [`Classification`] from database fields (`category` and `assigned_species_slug`).
    ///
    /// # Arguments
    /// * `category` - Resolved taxonomic category ([`AssetCategory`]).
    /// * `assigned_species_slug` - Stored species or entity slug string.
    ///
    /// # Returns
    /// A structured [`Classification`] with normalized entity slug.
    #[must_use]
    pub fn from_db_fields(category: AssetCategory, assigned_species_slug: &str) -> Self {
        let trimmed = assigned_species_slug.trim();
        let entity_slug = if trimmed.is_empty() {
            None
        } else if trimmed == RoutingTier::SENTINEL_NO_BIRD_DETECTED
            || trimmed == "No_Bird_Detected"
            || trimmed == "NoBirdDetected"
        {
            Some(RoutingTier::SENTINEL_NO_BIRD_DETECTED.to_string())
        } else if trimmed == RoutingTier::SENTINEL_NO_SUBJECT_DETECTED
            || trimmed == "No_Subject_Detected"
            || trimmed == "NoSubjectDetected"
        {
            Some(RoutingTier::SENTINEL_NO_SUBJECT_DETECTED.to_string())
        } else if trimmed.eq_ignore_ascii_case(category.as_str()) || trimmed.starts_with('_') {
            None
        } else {
            Some(trimmed.to_string())
        };

        Self {
            category,
            entity_slug,
        }
    }
}

/// Human review status for a [`BundleDecision`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    /// Not yet reviewed by a human.
    #[default]
    None,
    /// Human confirmed the machine classification is accurate.
    HumanValidated,
    /// Human corrected or overrode the machine classification.
    HumanCorrected,
}

impl ReviewState {
    /// Returns the snake_case string representation of this review state.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::HumanValidated => "human_validated",
            Self::HumanCorrected => "human_corrected",
        }
    }
}

impl std::str::FromStr for ReviewState {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "none" => Ok(Self::None),
            "human_validated" => Ok(Self::HumanValidated),
            "human_corrected" => Ok(Self::HumanCorrected),
            _ => Err(format!("invalid review_state: {s}")),
        }
    }
}

/// Final classification, routing tier, and confidence decision for an [`AssetBundle`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BundleDecision {
    /// Identifier matching [`AssetBundle::bundle_id`].
    pub bundle_id: String,
    /// Identifier of the temporal burst cluster this bundle belongs to, if clustered.
    pub burst_id: Option<String>,
    /// Visual detector confidence that an avian subject is present in the frame in `[0.0, 1.0]`.
    pub detection_confidence: f32,
    /// Normalized bounding box coordinates `[ymin, xmin, ymax, xmax]` in `[0.0, 1.0]`.
    pub bbox_xyxy_norm: Option<[f32; 4]>,
    /// Top species predictions sorted descending by combined posterior probability.
    pub top_predictions: Vec<SpeciesPrediction>,
    /// Top-1 confidence score of this single frame prior to burst consensus smoothing.
    pub frame_confidence: f32,
    /// Final confidence score (after burst consensus pooling) written to filenames.
    pub final_confidence: f32,
    /// Strongly-typed classification target.
    pub classification: Classification,
    /// Destination sorting tier based on detection and classification thresholds.
    pub routing_tier: RoutingTier,
    /// Whether this decision was forced by explicit human curation or manual override.
    #[serde(default)]
    pub is_user_override: bool,
    /// Human review state for this decision.
    #[serde(default)]
    pub review_state: ReviewState,
}

#[derive(Deserialize)]
struct BundleDecisionHelper {
    bundle_id: String,
    #[serde(default)]
    burst_id: Option<String>,
    detection_confidence: f32,
    #[serde(default)]
    bbox_xyxy_norm: Option<[f32; 4]>,
    #[serde(default)]
    top_predictions: Vec<SpeciesPrediction>,
    frame_confidence: f32,
    final_confidence: f32,
    #[serde(default)]
    classification: Option<Classification>,
    #[serde(default)]
    assigned_species_slug: Option<String>,
    routing_tier: RoutingTier,
    #[serde(default)]
    is_user_override: bool,
    #[serde(default)]
    review_state: ReviewState,
}

impl<'de> Deserialize<'de> for BundleDecision {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let helper = BundleDecisionHelper::deserialize(deserializer)?;
        let classification = if let Some(cls) = helper.classification {
            cls
        } else if let Some(slug) = helper.assigned_species_slug {
            Classification::from_slug(&slug)
        } else {
            Classification::top_level(AssetCategory::Bird)
        };
        let review_state = if helper.review_state == ReviewState::None && helper.is_user_override {
            ReviewState::HumanCorrected
        } else {
            helper.review_state
        };
        Ok(Self {
            bundle_id: helper.bundle_id,
            burst_id: helper.burst_id,
            detection_confidence: helper.detection_confidence,
            bbox_xyxy_norm: helper.bbox_xyxy_norm,
            top_predictions: helper.top_predictions,
            frame_confidence: helper.frame_confidence,
            final_confidence: helper.final_confidence,
            classification,
            routing_tier: helper.routing_tier,
            is_user_override: helper.is_user_override,
            review_state,
        })
    }
}

impl BundleDecision {
    /// Returns `true` if this decision has been reviewed (validated or corrected) by a human.
    #[must_use]
    pub fn is_human_reviewed(&self) -> bool {
        self.is_user_override || self.review_state != ReviewState::None
    }

    /// Returns the primary domain category.
    ///
    /// # Returns
    /// A reference to the [`AssetCategory`] of this bundle decision.
    #[must_use]
    pub fn category(&self) -> &AssetCategory {
        &self.classification.category
    }

    /// Returns the optional granular species or entity slug.
    ///
    /// # Returns
    /// `Some(&str)` containing the entity slug, or `None` if classified at the top-level genre.
    #[must_use]
    pub fn entity_slug(&self) -> Option<&str> {
        self.classification.entity_slug.as_deref()
    }

    /// Backwards-compatible slug accessor for logging and legacy formatters.
    ///
    /// # Returns
    /// A string slice of the assigned species slug, or sentinel if unclassified.
    #[must_use]
    pub fn assigned_species_slug(&self) -> &str {
        if let Some(slug) = self.classification.entity_slug.as_deref() {
            slug
        } else if self.routing_tier == RoutingTier::NoBirdDetected {
            RoutingTier::SENTINEL_NO_BIRD_DETECTED
        } else {
            ""
        }
    }

    /// Returns destination path tokens: `(category, optional_subfolder)`.
    ///
    /// # Returns
    /// A tuple of `(&str, Option<&str>)` representing the category name and optional subfolder.
    #[must_use]
    pub fn destination_path_tokens(&self) -> (&str, Option<&str>) {
        (self.category().as_str(), self.entity_slug())
    }
}

/// Sorting tier governing where an asset is organized within the destination hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoutingTier {
    /// Confidence exceeds `--min-confidence` threshold (default 0.65). Routed to species directory.
    ConfirmedSpecies,
    /// Bird detected, but confidence is below `--min-confidence`. Routed to `_Needs_Review/`.
    NeedsReview,
    /// Bird detector confidence is below `--min-detection-confidence` (default 0.25). Routed to `_No_Bird_Detected/`.
    NoBirdDetected,
}

impl RoutingTier {
    /// Domain-extensible alias for [`RoutingTier::NoBirdDetected`].
    #[allow(non_upper_case_globals)]
    pub const NoSubjectDetected: Self = Self::NoBirdDetected;

    /// Directory name for assets requiring human review.
    pub const DIR_NEEDS_REVIEW: &'static str = "_Needs_Review";

    /// Path prefix for items in the Needs Review hierarchy (`_Needs_Review/`).
    pub const PREFIX_NEEDS_REVIEW: &'static str = "_Needs_Review/";

    /// Directory name for assets where no focal subject was detected.
    pub const DIR_NO_SUBJECT_DETECTED: &'static str = "_No_Subject_Detected";

    /// Legacy directory name for backward compatibility with older archives.
    pub const DIR_NO_BIRD_DETECTED: &'static str = "_No_Bird_Detected";

    /// Directory name for corrupted or unreadable images.
    pub const DIR_CORRUPTED: &'static str = "_Corrupted_Images";

    /// Default output hierarchy root directory name.
    pub const DEFAULT_OUTPUT_DIR: &'static str = "birds_hierarchy";

    /// Sentinel species slug for assets where no bird or focal subject was detected.
    pub const SENTINEL_NO_BIRD_DETECTED: &'static str = "_No_Bird_Detected";

    /// Sentinel species slug for generic non-avian or unclassified subjects.
    pub const SENTINEL_NO_SUBJECT_DETECTED: &'static str = "_No_Subject_Detected";

    /// Descriptive in-place filename token for items needing human review.
    pub const TOKEN_NEEDS_REVIEW: &'static str = "Needs_Review";

    /// Descriptive in-place filename token for unclassified assets without a focal subject.
    pub const TOKEN_NO_SUBJECT_DETECTED: &'static str = "No_Subject_Detected";

    /// Descriptive in-place filename token for legacy avian zero-detection frames.
    pub const TOKEN_NO_BIRD_DETECTED: &'static str = "No_Bird_Detected";

    /// Returns the canonical directory name within the organized hierarchy for this routing tier,
    /// or `None` if the asset is routed directly under its confirmed species/category directory.
    #[must_use]
    pub const fn dir_name(&self) -> Option<&'static str> {
        match self {
            Self::ConfirmedSpecies => None,
            Self::NeedsReview => Some(Self::DIR_NEEDS_REVIEW),
            Self::NoBirdDetected => Some(Self::DIR_NO_SUBJECT_DETECTED),
        }
    }
}

/// Mode governing how confidence scores are calculated across photo bursts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfidenceMode {
    /// Confidence-weighted pooling across all frames within a temporal burst ($\Delta t \le 3.0\text{s}$).
    BurstConsensus,
    /// Evaluates each frame independently without temporal smoothing.
    PerFrame,
}

/// Strategy for organizing the photo archive on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, Default, Serialize, Deserialize)]
pub enum OrganizationMode {
    /// Non-destructive in-place cataloging mode (default): keeps source files strictly untouched,
    /// writing all classification metadata, previews, and HTML catalog into `avicull_catalog_files/` and `catalog.html`.
    #[default]
    #[value(name = "in-place", alias = "no-rename")]
    InPlace,

    /// Atomically renames source files in-place with descriptive species, date, and location tokens.
    #[value(
        name = "in-place-rename",
        alias = "in-place-file-rename-to-descriptive-names"
    )]
    InPlaceRename,

    /// Materializes a zero-byte taxonomy hierarchy (`birds_hierarchy/`) using APFS hard links.
    #[value(
        name = "hierarchy",
        alias = "hierarchical-hardlink-hierarchy",
        alias = "hardlink"
    )]
    HierarchicalHardlinkHierarchy,
}

impl OrganizationMode {
    /// Backwards-compatible alias for [`OrganizationMode::InPlaceRename`].
    #[allow(non_upper_case_globals)]
    pub const InPlaceFileRenameToDescriptiveNames: Self = Self::InPlaceRename;
}

impl std::fmt::Display for OrganizationMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OrganizationMode::InPlace => write!(f, "in-place"),
            OrganizationMode::InPlaceRename => write!(f, "in-place-rename"),
            OrganizationMode::HierarchicalHardlinkHierarchy => write!(f, "hierarchy"),
        }
    }
}

/// Comprehensive error type representing failure modes across avicull operations.
#[derive(thiserror::Error, Debug)]
pub enum AvicullError {
    /// Source and destination reside on distinct filesystem volumes, preventing APFS hard links.
    #[error("Filesystem volume mismatch: input device {input_dev} != output device {output_dev}")]
    VolumeMismatch { input_dev: u64, output_dev: u64 },

    /// Destination directory is invalidly nested inside another monitored path.
    #[error("Disjointness violation: path '{nested}' is nested inside '{parent}'")]
    NestedPathDisjointness { nested: PathBuf, parent: PathBuf },

    /// macOS Transparency, Consent, and Control (TCC) prevented directory access.
    #[error(
        "Cannot read input directory: {}\n\n\
         macOS Privacy & Security (TCC) prevented reading this directory (Permission denied / Operation not permitted).\n\
         When accessing CloudStorage folders (Proton Drive, iCloud Drive, OneDrive, Dropbox, etc.), macOS requires Full Disk Access.\n\n\
         To resolve this:\n\
           1. Open macOS 'System Settings' -> 'Privacy & Security' -> 'Full Disk Access'.\n\
           2. Enable Full Disk Access for your Terminal, IDE (Antigravity / VS Code / Cursor), or shell application.\n\
           3. Re-run avicull.",
        path.display()
    )]
    CloudStorageAccessDenied { path: PathBuf },

    /// Operating system permission denied accessing the specified directory.
    #[error("Cannot read input directory: {} (Permission denied). Please check filesystem read permissions.", path.display())]
    DirectoryPermissionDenied { path: PathBuf },

    /// Hardlink hierarchy mode was requested on remote, cloud, or network-backed storage.
    #[error(
        "Hard-linked species hierarchy mode ('--mode hierarchy') is not supported on {storage_type}.\n\
         Creating hard-link hierarchies on cloud-synchronized or network drives triggers duplicate sync uploads\n\
         or cross-device link errors (EXDEV).\n\
         Please use the default '--mode in-place' for non-local storage."
    )]
    HierarchyModeUnsupportedOnRemote { storage_type: &'static str },

    /// Unrecognized confidence mode string passed on CLI.
    #[error("Unknown confidence mode: '{0}'. Expected 'burst-consensus' or 'per-frame'")]
    InvalidConfidenceMode(String),

    /// Database access or internal lock failure.
    #[error("Database error: {0}")]
    DatabaseError(String),
}

impl std::str::FromStr for ConfidenceMode {
    type Err = AvicullError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "burst-consensus" | "burstconsensus" => Ok(ConfidenceMode::BurstConsensus),
            "per-frame" | "perframe" => Ok(ConfidenceMode::PerFrame),
            other => Err(AvicullError::InvalidConfidenceMode(other.to_string())),
        }
    }
}

impl std::fmt::Display for ConfidenceMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfidenceMode::BurstConsensus => write!(f, "burst-consensus"),
            ConfidenceMode::PerFrame => write!(f, "per-frame"),
        }
    }
}

/// Execution mode for species re-classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, Default, Serialize, Deserialize)]
pub enum ReclassifyMode {
    /// Re-score species assignments and priors from stored visual embeddings in SQLite (Zero ML inference); preserves human-reviewed decisions.
    #[default]
    Fast,
    /// Force full neural network detection and classification on raw image files; preserves human-reviewed decisions.
    Forced,
    /// Force full neural network detection and classification on all raw image files, overwriting human-reviewed decisions.
    ForcedAll,
}

/// Arguments and options for the core `organize` pipeline.
#[derive(clap::Args, Debug, Clone)]
pub struct OrganizeArgs {
    /// Read-only root directory of trip-based bird photos
    #[arg(short, long)]
    pub input: PathBuf,

    /// Target root directory (defaults to <INPUT>/birds_hierarchy)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Compute classifications and write SQLite plan without creating filesystem hard links
    #[arg(long, default_value_t = false)]
    pub dry_run: bool,

    /// Force re-running ML detection and classification on all bundles, bypassing SQLite cache
    #[arg(long, default_value_t = false)]
    pub force: bool,

    /// Re-evaluate species classifications and priors across photo bundles. Defaults to fast software re-scoring from stored visual embeddings (--reclassify-mode fast). Pass '--reclassify-mode forced' to re-run neural detection on raw images.
    #[arg(long, default_value_t = false)]
    pub reclassify: bool,

    /// Reclassification mode: [fast | forced | forced-all] (default: fast). `fast` and `forced` preserve human-reviewed decisions; `forced-all` overwrites them.
    #[arg(long, value_enum, default_value_t = ReclassifyMode::Fast)]
    pub reclassify_mode: ReclassifyMode,

    /// Regenerate HTML catalog view directly from SQLite manifest without re-scanning or running ML inference
    #[arg(long, default_value_t = false)]
    pub view_only: bool,

    /// Threshold for Confirmed vs _Needs_Review (default: 0.65)
    #[arg(long, default_value_t = 0.65)]
    pub min_confidence: f32,

    /// YOLO11 bird detection confidence floor (default: 0.25)
    #[arg(long, default_value_t = 0.25)]
    pub min_detect: f32,

    /// Max timestamp gap for burst clustering in ms (default: 3000)
    #[arg(long, default_value_t = 3000)]
    pub burst_window_ms: i64,

    /// Filename score: [burst-consensus | per-frame] (default: burst-consensus)
    #[arg(long, default_value = "burst-consensus")]
    pub confidence_mode: String,

    /// Organization mode: [in-place | in-place-rename | hierarchy] (default: in-place)
    #[arg(long, value_enum, default_value_t = OrganizationMode::InPlace)]
    pub mode: OrganizationMode,

    /// Strength of SINR geographical prior [0.0..2.0] (default: 1.0)
    #[arg(long, default_value_t = 1.0)]
    pub geo_prior_weight: f32,

    /// Optional TOML file mapping trip folder keywords to {lat, lon}
    #[arg(long)]
    pub locations_file: Option<PathBuf>,

    /// Fallback default latitude
    #[arg(long)]
    pub default_lat: Option<f64>,

    /// Fallback default longitude
    #[arg(long)]
    pub default_lon: Option<f64>,

    /// Directory containing exported .onnx and .safetensors files
    #[arg(long)]
    pub models_dir: Option<PathBuf>,

    /// Rayon worker thread count for I/O and preprocessing
    #[arg(long)]
    pub threads: Option<usize>,

    /// Override location name or coordinates (lat,lon) for photos lacking GPS
    #[arg(short = 'l', long)]
    pub location: Option<String>,

    /// Run non-interactively without prompting
    #[arg(long, default_value_t = false)]
    pub no_prompt: bool,

    /// Maximum cache size budget for chunked processing loop (default: 5GB)
    #[arg(long, default_value = "5GB")]
    pub max_cache_size: String,

    /// Enable verbose progress output
    #[arg(short, long, default_value_t = false)]
    pub verbose: bool,

    /// Force refreshing the dynamic regional checklist cache from eBird/iNaturalist
    #[arg(long, default_value_t = false)]
    pub update_region_cache: bool,
}

/// Arguments for the `organize-all` batch subcommand.
#[derive(clap::Args, Debug, Clone)]
pub struct OrganizeAllArgs {
    /// Read-only root directory containing trip subdirectories (defaults to current directory)
    #[arg(short, long, default_value = ".")]
    pub input: PathBuf,

    /// Target root directory in hierarchy mode (defaults to `<INPUT>/birds_hierarchy`)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Skip generating the aggregated root catalog after all subdirectories finish
    #[arg(long, default_value_t = false)]
    pub no_parent_catalog: bool,

    /// Organization mode: [in-place | in-place-rename | hierarchy] (default: in-place)
    #[arg(long, value_enum, default_value_t = OrganizationMode::InPlace)]
    pub mode: OrganizationMode,

    /// Run non-interactively without prompting
    #[arg(long, default_value_t = false)]
    pub no_prompt: bool,

    /// Force re-running detection and classification even if subdirectories are already organized
    #[arg(long, default_value_t = false)]
    pub force: bool,

    /// Reclassification mode: [fast | forced | forced-all] (default: fast). `fast` and `forced` preserve human-reviewed decisions; `forced-all` overwrites them.
    #[arg(long, value_enum, default_value_t = ReclassifyMode::Fast)]
    pub reclassify_mode: ReclassifyMode,

    /// Regenerate all child and parent HTML catalogs directly from SQLite manifests without re-scanning or running ML inference
    #[arg(long, default_value_t = false)]
    pub view_only: bool,

    /// Enable verbose progress reporting
    #[arg(short, long, default_value_t = false)]
    pub verbose: bool,

    /// Rayon worker thread count for I/O and preprocessing
    #[arg(long)]
    pub threads: Option<usize>,

    /// Directory containing exported .onnx and .safetensors files
    #[arg(long)]
    pub models_dir: Option<PathBuf>,

    /// Fallback default latitude
    #[arg(long)]
    pub default_lat: Option<f64>,

    /// Fallback default longitude
    #[arg(long)]
    pub default_lon: Option<f64>,

    /// Optional TOML file mapping trip folder keywords to {lat, lon}
    #[arg(long)]
    pub locations_file: Option<PathBuf>,

    /// Threshold for Confirmed vs _Needs_Review (default: 0.65)
    #[arg(long, default_value_t = 0.65)]
    pub min_confidence: f32,

    /// YOLO11 bird detection confidence floor (default: 0.25)
    #[arg(long, default_value_t = 0.25)]
    pub min_detect: f32,

    /// Force refreshing the dynamic regional checklist cache from eBird/iNaturalist
    #[arg(long, default_value_t = false)]
    pub update_region_cache: bool,
}

/// Arguments for the `render-catalog` (alias `catalog`) standalone view generator subcommand.
#[derive(clap::Args, Debug, Clone)]
pub struct RenderCatalogArgs {
    /// Source directory containing avicull_catalog_files/manifest.sqlite
    #[arg(short, long, default_value = ".")]
    pub input: PathBuf,

    /// Destination path for catalog HTML (defaults to <INPUT>/catalog.html)
    #[arg(short, long)]
    pub output_file: Option<PathBuf>,

    /// Custom gallery title display name
    #[arg(short, long)]
    pub trip_name: Option<String>,

    /// Organization mode override
    #[arg(short, long)]
    pub mode: Option<OrganizationMode>,

    /// Omit base64 micro-thumbnails to minimize HTML file size
    #[arg(long, default_value_t = false)]
    pub no_thumbnails: bool,
}
