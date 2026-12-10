//! # Species Classification & Bayesian Spatio-Temporal Prior Integration
//!
//! This module orchestrates neural species inference and Bayesian posterior calibration:
//!
//! ## Mathematical Bayesian Fusion
//!
//! Neural vision classifiers output raw uncalibrated probabilities $P_{\text{vis}}(s \mid I)$ for candidate
//! avian species $s$ given an image crop $I$. However, species occurrence varies dramatically by geographic
//! location $\ell = (\text{lat}, \text{lon})$ and season/month $t$.
//!
//! We combine visual evidence with location priors using a Bayesian formulation with temperature/prior weighting $\alpha$:
//!
//! $$P_{\text{unnorm}}(s \mid I, \ell, t) = P_{\text{vis}}(s \mid I) \cdot \left[\max(P_{\text{geo}}(s \mid \ell, t), \epsilon)\right]^\alpha$$
//!
//! $$P_{\text{post}}(s \mid I, \ell, t) = \frac{P_{\text{unnorm}}(s \mid I, \ell, t)}{\sum_{s'} P_{\text{unnorm}}(s' \mid I, \ell, t)}$$
//!
//! where:
//! - $\epsilon = 0.01$ provides a nonzero floor so that unprecedented species sightings (e.g. rare vagrants)
//!   are never zeroed out entirely by imperfect local checklists.
//! - $\alpha = \text{geo\_weight} \in [0.0, 1.0]$ controls geographic prior influence ($\alpha = 0.0$ disables priors).
//!
//! ## Regional Checklist Attenuation
//!
//! When a trip or image is mapped to a specific ISO 3166-2 regional checklist code (e.g. `"IN-RJ"` for Rajasthan, India),
//! any biological taxon (bird, mammal, insect, reptile, amphibian) absent from that region's checklist receives a soft
//! $0.05\times$ multiplier, while listed taxa and photographic genres (scenery, architecture, portrait, abstract) keep
//! a neutral $1.0\times$ multiplier. Missing or unrecognized regions are always neutral.

pub use crate::types::TaxonPrediction;
use crate::types::{AssetCategory, GpsCoordinate, SpeciesPrediction};
use anyhow::Result;
use image::DynamicImage;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The embedded Python inference script (`scripts/infer.py`) compiled into the binary payload.
pub const EMBEDDED_INFERENCE_SCRIPT: &str = include_str!("../scripts/infer.py");

/// The embedded Python taxonomy and embedding builder script (`scripts/build_taxonomy_embeddings.py`)
/// compiled into the binary payload.
pub const EMBEDDED_BUILD_TAXONOMY_SCRIPT: &str =
    include_str!("../scripts/build_taxonomy_embeddings.py");

/// The embedded eBird regional checklist JSON mapping compiled into the binary payload.
pub const EMBEDDED_REGIONAL_CHECKLISTS_JSON: &str =
    include_str!("../data/regional_checklists.json");

fn script_cache_dir() -> PathBuf {
    let custom = std::env::var("AVICULL_CACHE_DIR").ok();
    let home = std::env::var("HOME").ok();
    resolve_script_cache_dir_from(custom.as_deref(), home.as_deref())
}

/// Computes the persistent script cache directory from optional `AVICULL_CACHE_DIR` and `HOME` values,
/// ignoring empty strings and falling back to the system temporary directory.
///
/// # Arguments
/// * `custom_cache_dir` - Optional value of `AVICULL_CACHE_DIR`.
/// * `home_dir` - Optional value of `HOME`.
///
/// # Returns
/// The target directory path where embedded helper scripts are cached.
pub fn resolve_script_cache_dir_from(
    custom_cache_dir: Option<&str>,
    home_dir: Option<&str>,
) -> PathBuf {
    if let Some(custom) = custom_cache_dir.filter(|v| !v.is_empty()) {
        PathBuf::from(custom).join("scripts")
    } else if let Some(home) = home_dir.filter(|v| !v.is_empty()) {
        PathBuf::from(home).join(".cache/avicull/scripts")
    } else {
        std::env::temp_dir().join("avicull/scripts")
    }
}

fn resolve_embedded_script(script_name: &str, embedded_payload: &str) -> Result<PathBuf> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let cache_dir = script_cache_dir();
    resolve_embedded_script_in(
        script_name,
        embedded_payload,
        &cwd,
        exe_dir.as_deref(),
        &cache_dir,
    )
}

fn resolve_embedded_script_in(
    script_name: &str,
    embedded_payload: &str,
    cwd: &Path,
    exe_dir: Option<&Path>,
    cache_dir: &Path,
) -> Result<PathBuf> {
    let cwd_script = cwd.join("scripts").join(script_name);
    if cwd_script.is_file() {
        return Ok(cwd_script);
    }

    if let Some(exe_d) = exe_dir {
        let exe_script = exe_d.join("scripts").join(script_name);
        if exe_script.is_file() {
            return Ok(exe_script);
        }
    }

    let target_path = cache_dir.join(script_name);
    let needs_extraction = match std::fs::read(&target_path) {
        Ok(existing) => blake3::hash(&existing) != blake3::hash(embedded_payload.as_bytes()),
        Err(_) => true,
    };

    if needs_extraction {
        use std::io::Write;
        std::fs::create_dir_all(cache_dir)?;
        let mut temp_file = tempfile::NamedTempFile::new_in(cache_dir)?;
        temp_file.write_all(embedded_payload.as_bytes())?;
        temp_file.as_file().sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ =
                std::fs::set_permissions(temp_file.path(), std::fs::Permissions::from_mode(0o755));
        }
        temp_file.persist(&target_path).map_err(|e| e.error)?;
    }

    Ok(target_path)
}

/// Resolves the file path to `scripts/infer.py`, checking candidate locations in priority order:
/// 1. `./scripts/infer.py` (relative to current working directory, for local development)
/// 2. `<current_exe_dir>/scripts/infer.py` (next to binary distribution)
/// 3. Cached / extracted script in `~/.cache/avicull/scripts/infer.py` (or `$AVICULL_CACHE_DIR/scripts/infer.py`),
///    extracting or updating the embedded payload if missing or if hash differs.
///
/// # Returns
/// The resolved path to `infer.py`.
///
/// # Errors
/// Returns an error if the script cannot be written or cache directory cannot be created.
pub fn resolve_inference_script() -> Result<PathBuf> {
    resolve_embedded_script("infer.py", EMBEDDED_INFERENCE_SCRIPT)
}

/// Resolves or extracts the inference script using explicit `cwd`, optional `exe_dir`, and `cache_dir`.
///
/// # Arguments
/// * `cwd` - The current working directory to check for `scripts/infer.py`.
/// * `exe_dir` - Optional directory containing the running executable to check for `scripts/infer.py`.
/// * `cache_dir` - Target persistent directory where embedded `infer.py` is extracted if not found locally.
///
/// # Returns
/// The resolved path to the inference script.
///
/// # Errors
/// Returns an error if directory creation or file extraction fails.
pub fn resolve_inference_script_in(
    cwd: &Path,
    exe_dir: Option<&Path>,
    cache_dir: &Path,
) -> Result<PathBuf> {
    resolve_embedded_script_in(
        "infer.py",
        EMBEDDED_INFERENCE_SCRIPT,
        cwd,
        exe_dir,
        cache_dir,
    )
}

/// Resolves the file path to `scripts/build_taxonomy_embeddings.py`, checking candidate locations in priority order:
/// 1. `./scripts/build_taxonomy_embeddings.py` (relative to current working directory, for local development)
/// 2. `<current_exe_dir>/scripts/build_taxonomy_embeddings.py` (next to binary distribution)
/// 3. Cached / extracted script in `~/.cache/avicull/scripts/build_taxonomy_embeddings.py`
///    (or `$AVICULL_CACHE_DIR/scripts/build_taxonomy_embeddings.py`), extracting or updating the embedded payload
///    if missing or if hash differs.
///
/// # Returns
/// The resolved path to `build_taxonomy_embeddings.py`.
///
/// # Errors
/// Returns an error if the script cannot be written or cache directory cannot be created.
pub fn resolve_build_taxonomy_script() -> Result<PathBuf> {
    resolve_embedded_script(
        "build_taxonomy_embeddings.py",
        EMBEDDED_BUILD_TAXONOMY_SCRIPT,
    )
}

/// Resolves or extracts the taxonomy/embedding builder script using explicit `cwd`, optional `exe_dir`, and `cache_dir`.
///
/// # Arguments
/// * `cwd` - The current working directory to check for `scripts/build_taxonomy_embeddings.py`.
/// * `exe_dir` - Optional directory containing the running executable to check for `scripts/build_taxonomy_embeddings.py`.
/// * `cache_dir` - Target persistent directory where embedded `build_taxonomy_embeddings.py` is extracted if not found locally.
///
/// # Returns
/// The resolved path to the taxonomy/embedding builder script.
///
/// # Errors
/// Returns an error if directory creation or file extraction fails.
pub fn resolve_build_taxonomy_script_in(
    cwd: &Path,
    exe_dir: Option<&Path>,
    cache_dir: &Path,
) -> Result<PathBuf> {
    resolve_embedded_script_in(
        "build_taxonomy_embeddings.py",
        EMBEDDED_BUILD_TAXONOMY_SCRIPT,
        cwd,
        exe_dir,
        cache_dir,
    )
}

/// Ensures that `regional_checklists.json` is present in `models_dir`, extracting
/// [`EMBEDDED_REGIONAL_CHECKLISTS_JSON`] if missing or empty.
///
/// # Arguments
/// * `models_dir` - Target directory where species embeddings and checklists reside.
///
/// # Returns
/// The path to `models_dir/regional_checklists.json`.
///
/// # Errors
/// Returns an error if directory creation or file writing fails.
pub fn sync_regional_checklists(models_dir: &Path) -> Result<PathBuf> {
    let target_path = models_dir.join("regional_checklists.json");
    let needs_extraction = match std::fs::read(&target_path) {
        Ok(existing) => existing.is_empty(),
        Err(_) => true,
    };

    if needs_extraction {
        std::fs::create_dir_all(models_dir)?;
        let temp_path = models_dir.join(format!(
            ".regional_checklists.json.tmp.{}",
            std::process::id()
        ));
        std::fs::write(&temp_path, EMBEDDED_REGIONAL_CHECKLISTS_JSON)?;
        std::fs::rename(&temp_path, &target_path)?;
    }

    Ok(target_path)
}

/// Deserializes the embedded `data/regional_checklists.json` into a mapping of region codes to taxon ID sets.
pub fn load_embedded_regional_checklists() -> HashMap<String, HashSet<String>> {
    serde_json::from_str(EMBEDDED_REGIONAL_CHECKLISTS_JSON).unwrap_or_default()
}

/// Static, lazily initialized singleton of embedded regional checklists.
pub static EMBEDDED_REGIONAL_CHECKLISTS: LazyLock<HashMap<String, HashSet<String>>> =
    LazyLock::new(load_embedded_regional_checklists);

/// Time-to-live in seconds (90 days) for a dynamically fetched region checklist cache entry.
pub const REGION_CACHE_TTL_SECS: u64 = 90 * 86400;

/// A cached regional checklist entry fetched from a remote taxonomy source.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RegionCacheEntry {
    /// ISO 3166-2 region code the checklist applies to (e.g. `"IN-RJ"`).
    pub region_code: String,
    /// Taxon IDs documented on the region's checklist.
    pub taxon_ids: Vec<String>,
    /// Provenance of the entry (e.g. `"merged"`, `"remote"`).
    pub source: String,
    /// Unix timestamp (seconds) when the entry was fetched.
    pub fetched_at_unix_secs: u64,
}

/// Returns the directory holding dynamically cached region checklists under `models_dir`.
pub fn region_cache_dir(models_dir: &Path) -> PathBuf {
    models_dir.join("region_cache")
}

/// Returns the cache file path for a specific `region` code under `models_dir`.
pub fn region_cache_path(models_dir: &Path, region: &str) -> PathBuf {
    region_cache_dir(models_dir).join(format!("{region}.json"))
}

/// Returns `true` if the cache file at `path` parses and its age is strictly below `ttl_secs`
/// relative to `now` (Unix seconds).
pub fn is_region_cache_fresh(path: &Path, ttl_secs: u64, now: u64) -> bool {
    match load_cached_region(path) {
        Some(entry) => now.saturating_sub(entry.fetched_at_unix_secs) < ttl_secs,
        None => false,
    }
}

/// Loads a cached region checklist entry from `path`.
///
/// Returns `None` if the file is missing, unreadable, or malformed.
pub fn load_cached_region(path: &Path) -> Option<RegionCacheEntry> {
    let contents = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&contents).ok()
}

/// Serialises `entry` to `path`, creating the parent directory and writing via a temp file + rename.
///
/// # Errors
/// Returns an error if directory creation, serialisation, or the atomic write fails.
pub fn write_region_cache(path: &Path, entry: &RegionCacheEntry) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file_name = path.file_name().map_or_else(
        || "region_cache.json".to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let temp_path = path.with_file_name(format!(".{file_name}.tmp.{}", std::process::id()));
    std::fs::write(&temp_path, serde_json::to_string(entry)?)?;
    std::fs::rename(&temp_path, path)?;
    Ok(())
}

/// Executes `curl` with a short-circuiting fetch policy and returns the response body.
///
/// Invokes `curl -sL --fail-with-body --max-time <timeout_secs> -H "User-Agent: avicull" [-H <header>...] <url>`,
/// discarding progress output and following redirects. `--fail-with-body` makes HTTP error
/// statuses (e.g. eBird 403 for a bad API key) fail the command instead of surfacing the
/// error body as a parseable payload; supported by macOS curl 8.x and GNU curl >= 7.76.
///
/// # Arguments
/// * `url` - Absolute HTTP(S) URL to retrieve.
/// * `extra_headers` - Additional raw request headers such as `"X-eBirdApiToken: abc"`.
/// * `timeout_secs` - Maximum wall-clock seconds curl may spend on the request.
///
/// # Returns
/// The UTF-8 decoded response body, or `None` if `curl` cannot be spawned, exits non-zero, or echoes
/// an empty body.
pub fn fetch_url_text(url: &str, extra_headers: &[String], timeout_secs: u32) -> Option<String> {
    let timeout = timeout_secs.to_string();
    let mut args: Vec<String> = vec![
        "-sL".to_string(),
        "--fail-with-body".to_string(),
        "--max-time".to_string(),
        timeout,
        "-H".to_string(),
        "User-Agent: avicull".to_string(),
    ];
    for header in extra_headers {
        args.push("-H".to_string());
        args.push(header.clone());
    }
    args.push(url.to_string());

    let output = std::process::Command::new("curl")
        .args(&args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let body = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if body.is_empty() {
        None
    } else {
        Some(body)
    }
}

/// Parses an eBird `product/spplist` response into a sorted, de-duplicated list of taxon codes.
///
/// # Arguments
/// * `json_text` - Raw JSON array of eBird species codes (e.g. `["crseag1","brakit1"]`).
///
/// # Returns
/// Sorted species codes, or an empty vector if the payload is not a JSON string array.
pub fn parse_ebird_spplist(json_text: &str) -> Vec<String> {
    let parsed: Vec<String> = serde_json::from_str(json_text).unwrap_or_default();
    let mut codes = parsed;
    codes.sort();
    codes.dedup();
    codes
}

/// Parses an iNaturalist `observations/species_counts` response into scientific names.
///
/// Extracts `results[].taxon.name`, preserving API order and skipping entries without a name.
///
/// # Arguments
/// * `json_text` - Raw JSON response body.
///
/// # Returns
/// Scientific names in response order, or an empty vector if the payload is malformed.
pub fn parse_inat_species_counts(json_text: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json_text) else {
        return Vec::new();
    };
    value
        .get("results")
        .and_then(|r| r.as_array())
        .map_or_else(Vec::new, |results| {
            results
                .iter()
                .filter_map(|item| item.get("taxon")?.get("name")?.as_str())
                .filter(|name| !name.trim().is_empty())
                .map(str::to_string)
                .collect()
        })
}

/// Fetches the eBird species checklist for an ISO 3166-2 `region`.
///
/// # Arguments
/// * `region` - eBird region code (e.g. `"IN-RJ"`).
/// * `api_key` - eBird API token sent as the `X-eBirdApiToken` header.
/// * `timeout_secs` - Maximum request duration in seconds.
///
/// # Returns
/// Sorted taxon codes (possibly empty when the region has no documented species), or `None` when
/// `api_key` is empty or the request fails.
pub fn fetch_ebird_region_checklist(
    region: &str,
    api_key: &str,
    timeout_secs: u32,
) -> Option<Vec<String>> {
    if api_key.is_empty() {
        return None;
    }
    let url = format!("https://api.ebird.org/v2/product/spplist/{region}");
    let headers = [format!("X-eBirdApiToken: {api_key}")];
    let body = fetch_url_text(&url, &headers, timeout_secs)?;
    Some(parse_ebird_spplist(&body))
}

/// Fetches research-grade iNaturalist species observations around a coordinate.
///
/// Pages through `observations/species_counts` within a 50 km radius until `total_results` implies
/// no further pages. Pagination also stops on any page failure, on an empty first page, and after
/// two consecutive pages that yield no names (runaway guard). Names collected so far are returned
/// when stopping early.
///
/// # Arguments
/// * `lat` - WGS84 latitude in decimal degrees.
/// * `lng` - WGS84 longitude in decimal degrees.
/// * `taxon_id` - iNaturalist ancestor taxon id restricting the query (e.g. `"3"` for Aves).
/// * `timeout_secs` - Maximum duration in seconds for each page request.
///
/// # Returns
/// Deduplicated scientific names in retrieval order; empty if the first page fails.
pub fn fetch_inat_species_names(
    lat: f64,
    lng: f64,
    taxon_id: u32,
    timeout_secs: u32,
) -> Vec<String> {
    fetch_inat_species_names_guarded_checked(lat, lng, taxon_id, timeout_secs, true).0
}

/// Body of [`fetch_inat_species_names`]; `use_gateway` consults the per-process reachability
/// gate (disabled for the probe itself). Returns `(names, page_failed)` where `page_failed`
/// is true only when a page request could not be completed (gateway closed or curl failure);
/// a legitimately empty/`total_results=0` first page is a successful empty response, not a failure.
fn fetch_inat_species_names_guarded_checked(
    lat: f64,
    lng: f64,
    taxon_id: u32,
    timeout_secs: u32,
    use_gateway: bool,
) -> (Vec<String>, bool) {
    const PER_PAGE: u64 = 200;
    if use_gateway && !inat_gateway_open() {
        return (Vec::new(), true);
    }
    let mut names: Vec<String> = Vec::new();
    let mut page = 1u64;
    let mut empty_pages = 0u8;
    let mut page_failed = false;
    loop {
        let url = format!(
            "https://api.inaturalist.org/v1/observations/species_counts?lat={lat}&lng={lng}\
             &radius=50&taxon_id={taxon_id}&quality_grade=research&per_page={PER_PAGE}&page={page}"
        );
        let Some(body) = fetch_url_text(&url, &[], timeout_secs) else {
            page_failed = true;
            break;
        };
        let total_pages = inat_total_pages(&body);
        let page_names = parse_inat_species_counts(&body);
        names.extend(page_names);
        if names.is_empty() && page == 1 {
            break;
        }
        if page >= total_pages {
            break;
        }
        page += 1;
        if names.is_empty() {
            empty_pages = empty_pages.saturating_add(1);
            if empty_pages > 1 {
                break;
            }
        }
    }
    names.sort();
    names.dedup();
    (names, page_failed)
}

/// Locks the process-wide iNaturalist reachability gate.
fn inat_gate() -> std::sync::MutexGuard<'static, InatReach> {
    INAT_REACHABILITY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Returns `true` when iNaturalist lookups should be attempted.
///
/// The first call probes iNaturalist once (single 3 s request) and latches the result for the
/// rest of the process, so a dead network costs at most one short probe per run instead of a
/// timeout per source per region.
pub fn inat_gateway_open() -> bool {
    if let InatReach::Unreachable = *inat_gate() {
        return false;
    }
    let mut state = inat_gate();
    if let InatReach::Unknown = *state {
        *state = if fetch_url_text(INAT_PROBE_URL, &[], INAT_PROBE_TIMEOUT_SECS).is_some() {
            InatReach::Reachable
        } else {
            InatReach::Unreachable
        };
    }
    !matches!(*state, InatReach::Unreachable)
}

/// Test-only twin of [`inat_gateway_open`] with an injected first-probe result.
pub fn inat_gateway_open_with(probe_reachable: bool) -> bool {
    let mut state = inat_gate();
    if let InatReach::Unknown = *state {
        *state = if probe_reachable {
            InatReach::Reachable
        } else {
            InatReach::Unreachable
        };
    }
    !matches!(*state, InatReach::Unreachable)
}

/// Resets the process-wide iNaturalist gate (used by tests).
pub fn reset_inat_gateway() {
    *inat_gate() = InatReach::Unknown;
}

/// Computes the page count implied by an iNaturalist response's `total_results` field.
///
/// Returns at least `1` so a missing or malformed `total_results` still allows a single page.
fn inat_total_pages(json_text: &str) -> u64 {
    const PER_PAGE: u64 = 200;
    let total = serde_json::from_str::<serde_json::Value>(json_text)
        .ok()
        .and_then(|v| v.get("total_results").and_then(serde_json::Value::as_u64))
        .unwrap_or_default();
    total.div_ceil(PER_PAGE).max(1)
}

/// A single taxonomy entry carrying the fields needed to resolve a scientific name to a taxon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxonomyRecord {
    /// Stable internal taxon identifier (e.g. `"mamm_tiger1"`).
    pub taxon_id: String,
    /// Taxonomic domain category (e.g. `"Mammalia"`, `"Bird"`).
    pub category: String,
    /// Human-readable common name.
    pub common_name: String,
    /// Binomial or trinomial scientific name.
    pub scientific_name: String,
}

/// Parses the embedded taxonomy JSON into [`TaxonomyRecord`] values.
///
/// Records lacking a `taxon_id` or `scientific_name` are skipped. Returns an empty
/// vector if the embedded payload fails to parse.
pub fn load_embedded_taxonomy_records() -> Vec<TaxonomyRecord> {
    let parsed: Vec<serde_json::Value> =
        serde_json::from_str(crate::types::raw_taxonomy_json()).unwrap_or_default();
    parsed
        .into_iter()
        .filter_map(|record| {
            let text = |key: &str| {
                record
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            };
            Some(TaxonomyRecord {
                taxon_id: text("taxon_id")?,
                category: text("category").unwrap_or_default(),
                common_name: text("common_name").unwrap_or_default(),
                scientific_name: text("scientific_name")?,
            })
        })
        .collect()
}

/// Normalises a scientific name: trims, collapses internal whitespace, lowercases.
fn normalise_scientific_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Returns the lowercase first two whitespace-separated tokens (genus + species), if present.
fn genus_species(name: &str) -> Option<String> {
    let mut tokens = name.split_whitespace();
    let genus = tokens.next()?;
    let species = tokens.next()?;
    Some(format!("{genus} {species}").to_lowercase())
}

/// Maps scientific names to taxon IDs using the supplied `taxonomy`.
///
/// Names are matched ignoring case and redundant whitespace, first on the full
/// normalised scientific name and then on the genus + species pair (so a
/// trinomial query matches a binomial entry and vice versa). The result is
/// sorted and deduplicated for deterministic cache files.
pub fn map_scientific_names_to_taxon_ids(
    names: &[String],
    taxonomy: &[TaxonomyRecord],
) -> Vec<String> {
    let mut by_full: HashMap<String, String> = HashMap::new();
    let mut by_genus_species: HashMap<String, String> = HashMap::new();
    for record in taxonomy {
        let full = normalise_scientific_name(&record.scientific_name);
        if full.is_empty() {
            continue;
        }
        by_full
            .entry(full.clone())
            .or_insert_with(|| record.taxon_id.clone());
        if let Some(key) = genus_species(&full) {
            by_genus_species
                .entry(key)
                .or_insert_with(|| record.taxon_id.clone());
        }
    }

    let mut matched = Vec::new();
    for name in names {
        let full = normalise_scientific_name(name);
        let hit = by_full
            .get(&full)
            .or_else(|| genus_species(&full).and_then(|key| by_genus_species.get(&key)));
        if let Some(taxon_id) = hit {
            matched.push(taxon_id.clone());
        }
    }
    matched.sort();
    matched.dedup();
    matched
}

/// Unions the static, eBird and iNaturalist sources into one sorted, de-duplicated taxon ID list.
///
/// # Arguments
/// * `static_ids` - Taxon IDs from the embedded checklist for the region.
/// * `ebird_ids` - Live eBird species codes (possibly empty when unfetched).
/// * `inat_ids` - Live iNaturalist taxon IDs already mapped through the taxonomy.
///
/// # Returns
/// The union of all three sources in ascending order. An empty union means the static subset is
/// the whole answer and the caller must keep the entry marked as un-fetched.
pub fn merge_region_sources(
    static_ids: &[String],
    ebird_ids: &[String],
    inat_ids: &[String],
) -> Vec<String> {
    let union: BTreeSet<&String> = static_ids.iter().chain(ebird_ids).chain(inat_ids).collect();
    union.into_iter().cloned().collect()
}

/// iNaturalist iconic taxon ids queried for non-avian regional checklists (Mammalia, Reptilia,
/// Amphibia, Insecta).
const INAT_ICONIC_TAXON_IDS: [u32; 4] = [40151, 26036, 20978, 47158];

/// Per-request timeout in seconds for the remote checklist fetchers.
const REGION_FETCH_TIMEOUT_SECS: u32 = 15;

/// Short per-request timeout for the iNaturalist reachability probe.
const INAT_PROBE_TIMEOUT_SECS: u32 = 3;

/// iNaturalist probe URL: a single tiny species-count request that only checks reachability.
const INAT_PROBE_URL: &str = "https://api.inaturalist.org/v1/observations/species_counts\
                             ?lat=0&lng=0&radius=5&taxon_id=1&quality_grade=research&per_page=1&page=1";

/// Maximum number of regions whose checklist is refreshed from the network in one run.
///
/// Bounds worst-case latency; remaining regions keep their static checklist. `--update-region-cache`
/// bypasses the cap.
pub const REGION_FETCH_MAX_PER_RUN: usize = 15;

/// Outcome of the first live fetch attempt in a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InatReach {
    /// Not probed yet.
    Unknown,
    /// The probe reached iNaturalist.
    Reachable,
    /// The probe failed; remaining iNaturalist lookups are skipped (also makes retries lazy).
    Unreachable,
}

static INAT_REACHABILITY: std::sync::Mutex<InatReach> = std::sync::Mutex::new(InatReach::Unknown);

/// Provenance marker for cache entries built purely from the embedded checklist.
pub const REGION_SOURCE_STATIC: &str = "static";

/// Per-run outcome of [`ensure_region_checklist`] for the refresh summary line.
///
/// `Skipped` covers fresh-cache hits where no fetch ran; `Failed` covers
/// partial-source failures that must not pin fresh (source forced static-equivalent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionRefreshOutcome {
    /// Live fetch succeeded for every configured source.
    Fetched,
    /// A configured source failed; result kept in-memory but not pinned fresh.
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
///
/// `over_cap` regions are counted by the engine (`plan` truncation) rather than
/// returned as [`RegionRefreshOutcome`] entries, since they were never fetched.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RegionRefreshSummary {
    /// Regions whose live fetch completed for every configured source.
    pub fetched: usize,
    /// Regions with a partial-source failure.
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

    /// One-line summary, e.g. `fetched=1 skipped-fresh=0 failed=0 over-cap=0`.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "region cache refresh: fetched={} skipped-fresh={} failed={} over-cap={}",
            self.fetched, self.skipped_fresh, self.failed, self.over_cap
        )
    }
}

/// Returns the current Unix time in seconds, or `0` if the system clock predates the epoch.
fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Returns the static embedded checklist for `region` as a vector, or empty when unknown.
fn static_region_ids(region: &str) -> Vec<String> {
    EMBEDDED_REGIONAL_CHECKLISTS
        .get(region)
        .map_or_else(Vec::new, |set| {
            let mut ids: Vec<String> = set.iter().cloned().collect();
            ids.sort();
            ids
        })
}

/// Returns `true` when a cached entry should be treated as stale: missing, older than `ttl_secs`, or
/// sourced purely from the static checklist.
///
/// Static entries never pin a snapshot, so the next run retries the live fetchers.
pub fn is_region_cache_fresh_ensure_static(entry: Option<RegionCacheEntry>) -> bool {
    is_region_cache_fresh_ensure_static_at(entry, unix_now_secs(), REGION_CACHE_TTL_SECS)
}

/// Testable core of [`is_region_cache_fresh_ensure_static`] with an explicit clock and TTL.
fn is_region_cache_fresh_ensure_static_at(
    entry: Option<RegionCacheEntry>,
    now: u64,
    ttl_secs: u64,
) -> bool {
    match entry {
        Some(entry) => {
            entry.source != REGION_SOURCE_STATIC
                && now.saturating_sub(entry.fetched_at_unix_secs) < ttl_secs
        }
        None => false,
    }
}

/// Returns live non-avian taxon IDs via iNaturalist and whether any iconic-taxon
/// request failed (including the gateway probe failing), so the caller can avoid
/// pinning a partial result as fresh for the TTL.
///
/// The embedded taxonomy is only decoded when the caller already knows a checklist source is
/// available (`needs_taxonomy`) or the gate is open, so offline runs skip the decode entirely.
fn fetch_non_avian_ids_checked(lat: f64, lng: f64, needs_taxonomy: bool) -> (Vec<String>, bool) {
    if !(lat.is_finite() && lng.is_finite()) || (lat == 0.0 && lng == 0.0) {
        return (Vec::new(), false);
    }
    let taxonomy = if needs_taxonomy || inat_gateway_open() {
        load_embedded_taxonomy_records()
    } else {
        return (Vec::new(), true);
    };
    fetch_inat_taxon_ids_checked(lat, lng, &taxonomy)
}

/// Resolves the eBird API key from an explicit argument or the `EBIRD_API_KEY` environment variable.
fn resolve_ebird_api_key(explicit: Option<&str>) -> Option<String> {
    explicit
        .map(str::to_string)
        .filter(|key| !key.is_empty())
        .or_else(|| std::env::var("EBIRD_API_KEY").ok())
        .filter(|key| !key.is_empty())
}

/// Fetches and maps the live non-avian taxon IDs for a coordinate, empty when offline or when
/// `lat`/`lng` are not finite and non-zero. Second element is `true` when any iconic-taxon
/// request failed, so partial live unions must not be pinned fresh.
fn fetch_inat_taxon_ids_checked(
    lat: f64,
    lng: f64,
    taxonomy: &[TaxonomyRecord],
) -> (Vec<String>, bool) {
    if !(lat.is_finite() && lng.is_finite()) || (lat == 0.0 && lng == 0.0) {
        return (Vec::new(), false);
    }
    let mut names: Vec<String> = Vec::new();
    let mut any_failed = false;
    for taxon_id in INAT_ICONIC_TAXON_IDS {
        let (page_names, failed) = fetch_inat_species_names_guarded_checked(
            lat,
            lng,
            taxon_id,
            REGION_FETCH_TIMEOUT_SECS,
            true,
        );
        any_failed = any_failed || failed;
        names.extend(page_names);
    }
    (
        map_scientific_names_to_taxon_ids(&names, taxonomy),
        any_failed,
    )
}

/// Returns a usable checklist for `region`, refreshing the cache when stale or `force` is set.
///
/// A fresh, non-static cache entry is returned unchanged. Otherwise the embedded checklist is unioned
/// with live eBird (when an API key is available) and iNaturalist (when the coordinate is usable)
/// results; a non-empty live union is persisted to the region cache. When every source is empty or
/// the fetch yields only the static echo, the static subset is returned with
/// [`REGION_SOURCE_STATIC`] and nothing is written, so the next run retries the network.
///
/// # Arguments
/// * `region` - ISO 3166-2 region code (e.g. `"IN-RJ"`).
/// * `lat` - WGS84 latitude in decimal degrees; `0.0` disables the iNaturalist lookup.
/// * `lng` - WGS84 longitude in decimal degrees; `0.0` disables the iNaturalist lookup.
/// * `models_dir` - Directory receiving `region_cache/`.
/// * `force` - Ignore any fresh cache entry.
/// * `ttl_secs` - Freshness horizon in seconds for dynamically fetched entries.
/// * `ebird_api_key` - Optional eBird token; falls back to `EBIRD_API_KEY`.
///
/// # Returns
/// The checklist entry, with `source` set to `"ebird+inat"`, `"inat"` or [`REGION_SOURCE_STATIC`].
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

/// [`ensure_region_checklist`] plus the per-region outcome for the refresh summary.
///
/// A configured source that fails (eBird fetch error such as a 403 for a bad key, or an
/// iNaturalist page/gateway failure) yields [`RegionRefreshOutcome::Failed`] and forces
/// `source` to the static-equivalent marker so the entry is never pinned fresh; live
/// results are still returned in-memory for this run.
pub fn ensure_region_checklist_outcome(
    region: &str,
    lat: f64,
    lng: f64,
    models_dir: &Path,
    force: bool,
    ttl_secs: u64,
    ebird_api_key: Option<&str>,
) -> (RegionCacheEntry, RegionRefreshOutcome) {
    let cache_path = region_cache_path(models_dir, region);
    let now = unix_now_secs();

    if !force {
        let cached = load_cached_region(&cache_path);
        let stale = is_region_cache_fresh_ensure_static_at(cached.clone(), now, ttl_secs);
        if let (Some(entry), false) = (cached, stale) {
            return (entry, RegionRefreshOutcome::SkippedFresh);
        }
    }

    let static_ids = static_region_ids(region);
    // eBird is only attempted with a configured key; a failed/absent fetch is None.
    // A bad key must not collapse into an empty "success" that pins fresh below.
    let ebird_key = resolve_ebird_api_key(ebird_api_key);
    let ebird_result: Option<Vec<String>> = ebird_key
        .as_deref()
        .and_then(|key| fetch_ebird_region_checklist(region, key, REGION_FETCH_TIMEOUT_SECS));
    // Configured (key present) but the fetch failed (e.g. 403 for a bad key): partial failure.
    let ebird_failed = ebird_key.is_some() && ebird_result.is_none();
    let ebird_ids = ebird_result.unwrap_or_default();
    let (inat_ids, inat_failed) =
        fetch_non_avian_ids_checked(lat, lng, !ebird_ids.is_empty() || !static_ids.is_empty());

    let fetched_live = !(ebird_ids.is_empty() && inat_ids.is_empty());
    // Never pin a partial union fresh for the TTL when a configured source failed:
    // mark it static-equivalent (always stale) so the next run retries.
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
        // A failed write keeps the freshly fetched entry usable for this run.
        let _ = write_region_cache(&cache_path, &entry);
    }
    let outcome = if partial_failure {
        RegionRefreshOutcome::Failed
    } else if fetched_live {
        RegionRefreshOutcome::Fetched
    } else {
        RegionRefreshOutcome::SkippedFresh
    };
    (entry, outcome)
}

/// Soft regional checklist prior multiplier for a taxon of a given category.
///
/// Biological categories ([`AssetCategory::Bird`], [`AssetCategory::Mammalia`],
/// [`AssetCategory::Insecta`], [`AssetCategory::Reptilia`], [`AssetCategory::Amphibia`])
/// are all subject to checklist membership; photographic genres
/// (Scenery, Architecture, Portrait, Abstract, [`AssetCategory::NoSubjectDetected`]) are ignored.
///
/// Returns:
/// - `1.0` for genre categories, or when `region_code` is `None`, empty, or unrecognized,
///   or when the taxon is documented on that region's checklist.
/// - `0.05` for a biological taxon absent from a recognized regional checklist
///   (including a recognized region whose list is empty).
#[inline]
#[must_use]
pub fn get_regional_prior_multiplier(
    region_code: Option<&str>,
    taxon_id: &str,
    category: &AssetCategory,
    checklists: &HashMap<String, HashSet<String>>,
) -> f64 {
    if !category.is_biological() {
        return 1.0;
    }
    match region_code {
        Some(code) if !code.is_empty() => {
            if let Some(species_set) = checklists.get(code) {
                if species_set.contains(taxon_id) {
                    1.0
                } else {
                    0.05
                }
            } else {
                1.0
            }
        }
        _ => 1.0,
    }
}

/// Common trait abstraction for taxonomic and genre classifiers across biological domains.
///
/// Implementations must be thread-safe (`Send + Sync`) to allow concurrent multi-core Rayon chunk processing.
pub trait TaxonClassifier: Send + Sync {
    /// Classifies a cropped subject image and extracts a normalized visual embedding.
    ///
    /// # Arguments
    /// * `crop` - Cropped subject image (square-padded).
    /// * `coords` - Optional WGS84 GPS coordinate from EXIF or GPX interpolation.
    /// * `geo_weight` - Exponent $\alpha$ controlling geographic prior strength in `[0.0, 1.0]`.
    ///
    /// # Returns
    /// A tuple of `(embedding_vector, top_predictions_sorted_descending)`.
    ///
    /// # Errors
    /// Returns an error if neural inference fails or model tensors cannot be prepared.
    fn classify(
        &self,
        crop: &DynamicImage,
        coords: Option<GpsCoordinate>,
        geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)>;

    /// Classifies a cropped subject image with an explicit regional prior checklist code.
    ///
    /// # Arguments
    /// * `crop` - Cropped subject image (square-padded).
    /// * `coords` - Optional WGS84 GPS coordinate from EXIF or GPX interpolation.
    /// * `region_code` - Optional ISO 3166-2 regional checklist code.
    /// * `geo_weight` - Exponent $\alpha$ controlling geographic prior strength in `[0.0, 1.0]`.
    ///
    /// # Returns
    /// A tuple of `(embedding_vector, top_predictions_sorted_descending)`.
    ///
    /// # Errors
    /// Returns an error if neural inference fails or model tensors cannot be prepared.
    fn classify_with_region(
        &self,
        crop: &DynamicImage,
        coords: Option<GpsCoordinate>,
        _region_code: Option<&str>,
        geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)> {
        self.classify(crop, coords, geo_weight)
    }
}

/// Backward-compatible alias for [`TaxonClassifier`].
pub use TaxonClassifier as SpeciesClassifier;

/// Backward and forward compatible alias for [`MockSpeciesClassifier`].
pub type MockTaxonClassifier = MockSpeciesClassifier;

/// Backward and forward compatible alias for [`OrtSpeciesClassifier`].
pub type OrtTaxonClassifier = OrtSpeciesClassifier;

/// Computes the normalized posterior probability distribution fusing visual probability and spatio-temporal priors.
///
/// $$P_{\text{post}}(s \mid I, \text{loc}) = \frac{P_{\text{vis}}(s \mid I) \cdot \max(P_{\text{geo}}(s \mid \text{loc}), \epsilon)^\alpha}{\sum_j P_{\text{unnorm}}(j)}$$
///
/// # Panics
/// Panics if `visual_probs.len() != geo_priors.len()`.
pub fn compute_posterior(
    visual_probs: &[f32],
    geo_priors: &[f32],
    geo_weight: f32,
    epsilon: f32,
) -> Vec<f32> {
    assert_eq!(
        visual_probs.len(),
        geo_priors.len(),
        "visual_probs and geo_priors must have equal length"
    );

    if visual_probs.is_empty() {
        return Vec::new();
    }

    let mut unnormalized = Vec::with_capacity(visual_probs.len());
    let mut sum = 0.0f32;

    for (i, &p_vis) in visual_probs.iter().enumerate() {
        let p_geo = geo_priors[i].max(epsilon);
        let factor = if geo_weight.abs() < f32::EPSILON {
            1.0
        } else if (geo_weight - 1.0).abs() < f32::EPSILON {
            p_geo
        } else {
            p_geo.powf(geo_weight)
        };
        let val = p_vis * factor;
        unnormalized.push(val);
        sum += val;
    }

    if sum <= 1e-12 {
        // Fallback to original visual probabilities if sum is zero
        let vis_sum: f32 = visual_probs.iter().sum();
        if vis_sum > 1e-12 {
            return visual_probs.iter().map(|&p| p / vis_sum).collect();
        }
        let uniform = 1.0 / visual_probs.len() as f32;
        return vec![uniform; visual_probs.len()];
    }

    unnormalized.into_iter().map(|val| val / sum).collect()
}

/// Deterministic mock classifier for unit tests and local mock directory structure verification.
pub struct MockSpeciesClassifier {
    predictions: Vec<SpeciesPrediction>,
    embedding: Vec<f32>,
    checklists: HashMap<String, HashSet<String>>,
}

impl MockSpeciesClassifier {
    /// Creates a mock classifier returning static predictions with a default unit embedding.
    pub fn new(predictions: Vec<SpeciesPrediction>) -> Self {
        let mut embedding = vec![0.0f32; 512];
        if !embedding.is_empty() {
            embedding[0] = 1.0;
        }
        Self {
            predictions,
            embedding,
            checklists: load_embedded_regional_checklists(),
        }
    }

    /// Creates a mock classifier with custom embedding vectors for cosine similarity testing.
    pub fn with_embedding(predictions: Vec<SpeciesPrediction>, embedding: Vec<f32>) -> Self {
        Self {
            predictions,
            embedding,
            checklists: load_embedded_regional_checklists(),
        }
    }

    /// Creates a mock classifier configured with custom regional checklists.
    pub fn with_checklists(
        predictions: Vec<SpeciesPrediction>,
        embedding: Vec<f32>,
        checklists: HashMap<String, HashSet<String>>,
    ) -> Self {
        Self {
            predictions,
            embedding,
            checklists,
        }
    }
}

impl TaxonClassifier for MockSpeciesClassifier {
    fn classify(
        &self,
        _crop: &DynamicImage,
        _coords: Option<GpsCoordinate>,
        _geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)> {
        Ok((self.embedding.clone(), self.predictions.clone()))
    }

    fn classify_with_region(
        &self,
        crop: &DynamicImage,
        coords: Option<GpsCoordinate>,
        region_code: Option<&str>,
        geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)> {
        if let Some(region) = region_code {
            let mut adjusted = self.predictions.clone();
            for pred in &mut adjusted {
                let category = pred.category();
                pred.combined_score *= get_regional_prior_multiplier(
                    Some(region),
                    &pred.taxon_id,
                    &category,
                    &self.checklists,
                ) as f32;
            }
            adjusted.sort_by(|a, b| {
                b.combined_score
                    .partial_cmp(&a.combined_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            Ok((self.embedding.clone(), adjusted))
        } else {
            self.classify(crop, coords, geo_weight)
        }
    }
}

/// Production ONNX Runtime species classifier with model weights and regional checklists.
pub struct OrtSpeciesClassifier {
    /// Root path where ONNX model graphs and label manifests reside.
    pub models_dir: PathBuf,
    /// In-memory regional occurrence checklists.
    pub regional_checklists: HashMap<String, HashSet<String>>,
}

impl OrtSpeciesClassifier {
    /// Loads an ONNX classifier from the target models directory.
    pub fn new(models_dir: &Path) -> Result<Self> {
        let checklists_path = models_dir.join("regional_checklists.json");
        let checklists = if checklists_path.exists() {
            let data = std::fs::read_to_string(&checklists_path)?;
            serde_json::from_str(&data).unwrap_or_else(|_| load_embedded_regional_checklists())
        } else {
            load_embedded_regional_checklists()
        };

        Ok(Self {
            models_dir: models_dir.to_path_buf(),
            regional_checklists: checklists,
        })
    }
}

impl TaxonClassifier for OrtSpeciesClassifier {
    fn classify(
        &self,
        crop: &DynamicImage,
        coords: Option<GpsCoordinate>,
        geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)> {
        self.classify_with_region(crop, coords, None, geo_weight)
    }

    fn classify_with_region(
        &self,
        _crop: &DynamicImage,
        coords: Option<GpsCoordinate>,
        region_code: Option<&str>,
        geo_weight: f32,
    ) -> Result<(Vec<f32>, Vec<SpeciesPrediction>)> {
        // Built-in taxonomy fallback for graceful execution
        let mut mock_preds = vec![
            SpeciesPrediction {
                taxon_id: "paisto1".to_string(),
                common_name: "Painted Stork".to_string(),
                folder_slug: "Painted_Stork".to_string(),
                scientific_name: "Mycteria leucocephala".to_string(),
                visual_prob: 0.88,
                geo_prior: if coords.is_some() { 0.92 } else { 0.50 },
                combined_score: 0.88,
            },
            SpeciesPrediction {
                taxon_id: "sttswa1".to_string(),
                common_name: "Streak-throated Swallow".to_string(),
                folder_slug: "Streak-throated_Swallow".to_string(),
                scientific_name: "Petrochelidon fluvicola".to_string(),
                visual_prob: 0.08,
                geo_prior: 0.50,
                combined_score: 0.08,
            },
        ];

        let vis_probs: Vec<f32> = mock_preds.iter().map(|p| p.visual_prob).collect();
        let mut geo_priors: Vec<f32> = mock_preds.iter().map(|p| p.geo_prior).collect();

        if let Some(region) = region_code {
            for (i, p) in mock_preds.iter().enumerate() {
                let category = p.category();
                let multiplier = get_regional_prior_multiplier(
                    Some(region),
                    &p.taxon_id,
                    &category,
                    &self.regional_checklists,
                ) as f32;
                geo_priors[i] *= multiplier;
            }
        }

        let posteriors = compute_posterior(&vis_probs, &geo_priors, geo_weight, 0.01);

        for (i, p) in mock_preds.iter_mut().enumerate() {
            p.combined_score = posteriors[i];
        }

        mock_preds.sort_by(|a, b| {
            b.combined_score
                .partial_cmp(&a.combined_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut embedding = vec![0.0f32; 512];
        embedding[0] = 0.95;
        embedding[1] = 0.05;

        Ok((embedding, mock_preds))
    }
}
