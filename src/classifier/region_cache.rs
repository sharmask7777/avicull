//! Regional checklist caching, taxonomy name mapping, and refresh orchestration.
//!
//! Persists per-region species checklists in `<models_dir>/region_cache/<region>.json`
//! using atomic file writes and a 90-day TTL.

use super::assets::EMBEDDED_REGIONAL_CHECKLISTS;
use super::inat_client::{
    fetch_ebird_region_checklist, fetch_inat_species_names_guarded_checked, INAT_ICONIC_TAXON_IDS,
    REGION_FETCH_TIMEOUT_SECS,
};
use anyhow::Result;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Default regional cache time-to-live: 90 days in seconds.
pub const REGION_CACHE_TTL_SECS: u64 = 90 * 86400;

/// Maximum number of regions whose checklist is refreshed from the network in one run.
///
/// Bounds worst-case latency; remaining regions keep their static checklist. `--update-region-cache`
/// bypasses the cap.
pub const REGION_FETCH_MAX_PER_RUN: usize = 15;

/// Provenance marker for cache entries built purely from the embedded checklist.
pub const REGION_SOURCE_STATIC: &str = "static";

/// Cached regional checklist entry persisted as JSON under `<models_dir>/region_cache/<region>.json`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RegionCacheEntry {
    /// ISO 3166-2 region code (e.g. `"IN-RJ"`).
    pub region_code: String,
    /// Union of taxon IDs documented in this region.
    pub taxon_ids: Vec<String>,
    /// Provenance marker (e.g. `"static"`, `"ebird"`, `"inat"`, `"ebird+inat"`).
    pub source: String,
    /// Unix timestamp (seconds) when this entry was last fetched or built.
    pub fetched_at_unix_secs: u64,
}

/// Returns the directory where per-region checklist caches are stored.
///
/// # Arguments
/// * `models_dir` - Root models directory.
///
/// # Returns
/// `<models_dir>/region_cache`.
#[must_use]
pub fn region_cache_dir(models_dir: &Path) -> PathBuf {
    models_dir.join("region_cache")
}

/// Computes the cache file path for `region` inside `models_dir/region_cache`,
/// rejecting path traversal (`..`, `/`, `\`) or empty region keys.
///
/// # Arguments
/// * `models_dir` - Root models directory.
/// * `region` - ISO 3166-2 region code (e.g. `"IN-RJ"`).
///
/// # Returns
/// `<models_dir>/region_cache/<region>.json`.
///
/// # Errors
/// Returns an error if `region` is empty or contains path separators or `..`.
pub fn region_cache_path(models_dir: &Path, region: &str) -> Result<PathBuf> {
    if region.is_empty() || region.contains("..") || region.contains('/') || region.contains('\\') {
        anyhow::bail!("invalid region cache key: {region:?}");
    }
    Ok(region_cache_dir(models_dir).join(format!("{region}.json")))
}

/// Checks whether a cached region file exists and is within `ttl_secs` of `now`.
///
/// # Arguments
/// * `path` - Path to the region cache JSON file.
/// * `ttl_secs` - Time-to-live in seconds.
/// * `now` - Current Unix timestamp in seconds.
///
/// # Returns
/// `true` if the cache entry is readable and fresh.
#[must_use]
pub fn is_region_cache_fresh(path: &Path, ttl_secs: u64, now: u64) -> bool {
    let Some(entry) = load_cached_region(path) else {
        return false;
    };
    now.saturating_sub(entry.fetched_at_unix_secs) <= ttl_secs
}

/// Loads a [`RegionCacheEntry`] from `path`, returning `None` on missing or corrupt JSON.
///
/// # Arguments
/// * `path` - Path to the region cache JSON file.
///
/// # Returns
/// `Some(entry)` on valid JSON, or `None` otherwise.
#[must_use]
pub fn load_cached_region(path: &Path) -> Option<RegionCacheEntry> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Atomically writes a [`RegionCacheEntry`] to `path` using [`crate::types::write_file_atomically`].
///
/// # Arguments
/// * `path` - Destination JSON file path.
/// * `entry` - Cache entry to serialize.
///
/// # Errors
/// Returns an error if serialization or atomic file writing fails.
pub fn write_region_cache(path: &Path, entry: &RegionCacheEntry) -> Result<()> {
    let payload = serde_json::to_vec_pretty(entry)?;
    crate::types::write_file_atomically(path, &payload)?;
    Ok(())
}

/// A single taxonomy entry carrying the fields needed to resolve a scientific name to a taxon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxonomyRecord {
    /// Canonical taxon identifier (e.g. `"indrol2"` or `"mammalia_panthera_tigris"`).
    pub taxon_id: String,
    /// Scientific name (e.g. `"Coracias benghalensis"`).
    pub scientific_name: String,
    /// Taxonomic or genre category (e.g. `"Bird"`, `"Mammalia"`).
    pub category: String,
    /// Common English name (e.g. `"Indian Roller"`).
    pub common_name: String,
}

/// Parses the embedded `taxonomy.json` (when present) into [`TaxonomyRecord`] entries.
///
/// # Returns
/// A vector of taxonomy records, or empty if the embedded payload is absent or malformed.
#[must_use]
pub fn load_embedded_taxonomy_records() -> Vec<TaxonomyRecord> {
    const EMBEDDED_TAXONOMY: &str = include_str!("../../data/taxonomy.json");
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(EMBEDDED_TAXONOMY) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| {
            let taxon_id = v.get("taxon_id")?.as_str()?.to_string();
            let scientific_name = v
                .get("scientific_name")
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .to_string();
            let category = v
                .get("category")
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .to_string();
            let common_name = v
                .get("common_name")
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .to_string();
            if scientific_name.is_empty() {
                None
            } else {
                Some(TaxonomyRecord {
                    taxon_id,
                    scientific_name,
                    category,
                    common_name,
                })
            }
        })
        .collect()
}

fn normalise_scientific_name(name: &str) -> String {
    name.split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn genus_species(name: &str) -> Option<String> {
    let mut parts = name.split_whitespace();
    let genus = parts.next()?.to_lowercase();
    let species = parts.next()?.to_lowercase();
    Some(format!("{genus} {species}"))
}

/// Maps iNaturalist scientific names to canonical `taxon_id`s using `taxonomy` records.
///
/// Matches exact normalized binomial/trinomial names first, then falls back to `genus species`
/// for subspecies.
///
/// # Arguments
/// * `names` - Scientific names returned by iNaturalist.
/// * `taxonomy` - Reference taxonomy records.
///
/// # Returns
/// Sorted, deduplicated matching `taxon_id`s.
#[must_use]
pub fn map_scientific_names_to_taxon_ids(
    names: &[String],
    taxonomy: &[TaxonomyRecord],
) -> Vec<String> {
    let mut exact_map: HashMap<String, Vec<String>> = HashMap::new();
    let mut binomial_map: HashMap<String, Vec<String>> = HashMap::new();

    for rec in taxonomy {
        let norm = normalise_scientific_name(&rec.scientific_name);
        if norm.is_empty() {
            continue;
        }
        exact_map
            .entry(norm.clone())
            .or_default()
            .push(rec.taxon_id.clone());
        if let Some(binom) = genus_species(&norm) {
            binomial_map
                .entry(binom)
                .or_default()
                .push(rec.taxon_id.clone());
        }
    }

    let mut out = BTreeSet::new();
    for name in names {
        let norm = normalise_scientific_name(name);
        if let Some(ids) = exact_map.get(&norm) {
            out.extend(ids.iter().cloned());
        } else if let Some(binom) = genus_species(&norm) {
            if let Some(ids) = binomial_map.get(&binom) {
                out.extend(ids.iter().cloned());
            }
        }
    }
    out.into_iter().collect()
}

/// Unions static, eBird, and iNaturalist taxon IDs into a sorted, deduplicated vector.
///
/// # Arguments
/// * `static_ids` - Embedded static checklist IDs.
/// * `ebird_ids` - Live eBird checklist IDs.
/// * `inat_ids` - Live iNaturalist-mapped taxon IDs.
///
/// # Returns
/// Sorted, deduplicated union of all three sources.
#[must_use]
pub fn merge_region_sources(
    static_ids: &[String],
    ebird_ids: &[String],
    inat_ids: &[String],
) -> Vec<String> {
    let mut set = BTreeSet::new();
    set.extend(static_ids.iter().cloned());
    set.extend(ebird_ids.iter().cloned());
    set.extend(inat_ids.iter().cloned());
    set.into_iter().collect()
}

/// Per-run outcome of [`ensure_region_checklist`] for the refresh summary line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionRefreshOutcome {
    /// Live fetch succeeded for every configured source.
    Fetched,
    /// A configured source failed or no live fetch was possible; result not pinned fresh.
    Failed,
    /// Fresh cache reused; no network fetch attempted.
    SkippedFresh,
}

impl RegionRefreshOutcome {
    /// Stable lowercase tag for log lines.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            RegionRefreshOutcome::Fetched => "fetched",
            RegionRefreshOutcome::Failed => "failed",
            RegionRefreshOutcome::SkippedFresh => "skipped-fresh",
        }
    }
}

/// Tallies per-region refresh outcomes for the one-line-per-run summary.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RegionRefreshSummary {
    /// Regions whose live fetch completed for every configured source.
    pub fetched: usize,
    /// Regions with a partial-source failure or offline fallback.
    pub failed: usize,
    /// Regions reused from a fresh cache entry without fetching.
    pub skipped_fresh: usize,
    /// Regions in the trip beyond the per-run fetch cap (forced refresh bypasses).
    pub over_cap: usize,
}

impl RegionRefreshSummary {
    /// Records one region outcome.
    pub fn record(&mut self, outcome: RegionRefreshOutcome) {
        match outcome {
            RegionRefreshOutcome::Fetched => self.fetched += 1,
            RegionRefreshOutcome::Failed => self.failed += 1,
            RegionRefreshOutcome::SkippedFresh => self.skipped_fresh += 1,
        }
    }

    /// One-line summary, e.g. `region cache refresh: fetched=1 skipped-fresh=0 failed=0 over-cap=0`.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "region cache refresh: fetched={} skipped-fresh={} failed={} over-cap={}",
            self.fetched, self.skipped_fresh, self.failed, self.over_cap
        )
    }
}

fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn static_region_ids(region: &str) -> Vec<String> {
    EMBEDDED_REGIONAL_CHECKLISTS
        .get(region)
        .map_or_default(|s| {
            let mut v: Vec<String> = s.iter().cloned().collect();
            v.sort();
            v
        })
}

/// Returns `true` when `entry` is absent, static-only, or expired relative to `REGION_CACHE_TTL_SECS`.
#[must_use]
pub fn is_region_cache_fresh_ensure_static(entry: Option<RegionCacheEntry>) -> bool {
    is_region_cache_fresh_ensure_static_at(entry, unix_now_secs(), REGION_CACHE_TTL_SECS)
}

fn is_region_cache_fresh_ensure_static_at(
    entry: Option<RegionCacheEntry>,
    now: u64,
    ttl_secs: u64,
) -> bool {
    let Some(e) = entry else {
        return false;
    };
    if e.source == REGION_SOURCE_STATIC {
        return false;
    }
    now.saturating_sub(e.fetched_at_unix_secs) <= ttl_secs
}

fn fetch_non_avian_ids_checked(lat: f64, lng: f64, needs_taxonomy: bool) -> (Vec<String>, bool) {
    if !needs_taxonomy || (lat == 0.0 && lng == 0.0) {
        return (Vec::new(), false);
    }
    let taxonomy = load_embedded_taxonomy_records();
    if taxonomy.is_empty() {
        return (Vec::new(), false);
    }
    fetch_inat_taxon_ids_checked(lat, lng, &taxonomy)
}

fn resolve_ebird_api_key(explicit: Option<&str>) -> Option<String> {
    explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("EBIRD_API_KEY")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
}

fn fetch_inat_taxon_ids_checked(
    lat: f64,
    lng: f64,
    taxonomy: &[TaxonomyRecord],
) -> (Vec<String>, bool) {
    let mut all_names = Vec::new();
    let mut any_failed = false;
    for taxon_id in INAT_ICONIC_TAXON_IDS {
        let (names, failed) = fetch_inat_species_names_guarded_checked(
            lat,
            lng,
            taxon_id,
            REGION_FETCH_TIMEOUT_SECS,
            true,
        );
        if failed {
            any_failed = true;
        }
        all_names.extend(names);
    }
    (
        map_scientific_names_to_taxon_ids(&all_names, taxonomy),
        any_failed,
    )
}

/// Ensures a regional checklist is available, refreshing from eBird/iNaturalist if stale or forced.
///
/// # Arguments
/// * `region` - ISO 3166-2 region code.
/// * `lat` - Representative latitude.
/// * `lng` - Representative longitude.
/// * `models_dir` - Root models directory.
/// * `force` - Bypass fresh-cache check.
/// * `ttl_secs` - Cache TTL in seconds.
/// * `ebird_api_key` - Optional eBird API key.
///
/// # Returns
/// The resolved [`RegionCacheEntry`].
#[must_use]
pub fn ensure_region_checklist(
    region: &str,
    lat: f64,
    lng: f64,
    models_dir: &Path,
    force: bool,
    ttl_secs: u64,
    ebird_api_key: Option<&str>,
) -> RegionCacheEntry {
    ensure_region_checklist_outcome(region, lat, lng, models_dir, force, ttl_secs, ebird_api_key).0
}

/// Ensures a regional checklist is available and returns both the [`RegionCacheEntry`] and
/// [`RegionRefreshOutcome`].
///
/// # Arguments
/// * `region` - ISO 3166-2 region code.
/// * `lat` - Representative latitude.
/// * `lng` - Representative longitude.
/// * `models_dir` - Root models directory.
/// * `force` - Bypass fresh-cache check.
/// * `ttl_secs` - Cache TTL in seconds.
/// * `ebird_api_key` - Optional eBird API key.
///
/// # Returns
/// `(entry, outcome)` where `outcome` is [`RegionRefreshOutcome::Fetched`] only when live
/// network data was retrieved without partial failure.
#[must_use]
pub fn ensure_region_checklist_outcome(
    region: &str,
    lat: f64,
    lng: f64,
    models_dir: &Path,
    force: bool,
    ttl_secs: u64,
    ebird_api_key: Option<&str>,
) -> (RegionCacheEntry, RegionRefreshOutcome) {
    let Ok(cache_path) = region_cache_path(models_dir, region) else {
        return (
            RegionCacheEntry {
                region_code: region.to_string(),
                taxon_ids: static_region_ids(region),
                source: REGION_SOURCE_STATIC.to_string(),
                fetched_at_unix_secs: unix_now_secs(),
            },
            RegionRefreshOutcome::Failed,
        );
    };
    let now = unix_now_secs();

    if !force {
        let cached = load_cached_region(&cache_path);
        let is_fresh = is_region_cache_fresh_ensure_static_at(cached.clone(), now, ttl_secs);
        if let (Some(entry), true) = (cached, is_fresh) {
            return (entry, RegionRefreshOutcome::SkippedFresh);
        }
    }

    let static_ids = static_region_ids(region);
    let ebird_key = resolve_ebird_api_key(ebird_api_key);
    let ebird_result: Option<Vec<String>> = ebird_key
        .as_deref()
        .and_then(|key| fetch_ebird_region_checklist(region, key, REGION_FETCH_TIMEOUT_SECS));
    let ebird_failed = ebird_key.is_some() && ebird_result.is_none();
    let ebird_ids = ebird_result.unwrap_or_default();
    let (inat_ids, inat_failed) =
        fetch_non_avian_ids_checked(lat, lng, !ebird_ids.is_empty() || !static_ids.is_empty());

    let fetched_live = !(ebird_ids.is_empty() && inat_ids.is_empty());
    let partial_failure = ebird_failed || inat_failed;
    let taxon_ids = merge_region_sources(&static_ids, &ebird_ids, &inat_ids);

    let source = if partial_failure {
        REGION_SOURCE_STATIC.to_string()
    } else {
        match (ebird_ids.is_empty(), inat_ids.is_empty()) {
            (true, true) => REGION_SOURCE_STATIC.to_string(),
            (true, false) => "inat".to_string(),
            (false, true) => "ebird".to_string(),
            (false, false) => "ebird+inat".to_string(),
        }
    };

    let entry = RegionCacheEntry {
        region_code: region.to_string(),
        taxon_ids,
        source,
        fetched_at_unix_secs: now,
    };

    if fetched_live && !entry.taxon_ids.is_empty() && !partial_failure {
        let _ = write_region_cache(&cache_path, &entry);
    }
    let outcome = if partial_failure || !fetched_live {
        RegionRefreshOutcome::Failed
    } else {
        RegionRefreshOutcome::Fetched
    };
    (entry, outcome)
}
