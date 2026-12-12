//! HTTP client and response parsers for eBird and iNaturalist regional checklists.
//!
//! Provides rate-limited, process-wide reachability-gated fetching of species checklists
//! from eBird (`v2/product/spplist`) and iNaturalist (`v1/observations/species_counts`).

use anyhow::Result;

/// Non-avian iconic taxon IDs queried on iNaturalist: Mammalia, Reptilia, Amphibia, Insecta.
pub(crate) const INAT_ICONIC_TAXON_IDS: [u32; 4] = [40151, 26036, 20978, 47158];

/// Per-request timeout in seconds for the remote checklist fetchers.
pub(crate) const REGION_FETCH_TIMEOUT_SECS: u32 = 15;

/// Short per-request timeout for the iNaturalist reachability probe.
const INAT_PROBE_TIMEOUT_SECS: u32 = 3;

/// iNaturalist probe URL: a single tiny species-count request that only checks reachability.
const INAT_PROBE_URL: &str = "https://api.inaturalist.org/v1/observations/species_counts\
                             ?lat=0&lng=0&radius=5&taxon_id=1&quality_grade=research&per_page=1&page=1";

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

/// Fetches a URL as trimmed UTF-8 text via `curl` with optional headers and timeout.
///
/// # Arguments
/// * `url` - Target HTTP(S) URL.
/// * `extra_headers` - Additional `Header: Value` strings passed via `-H`.
/// * `timeout_secs` - Maximum request duration in seconds.
///
/// # Returns
/// `Some(body)` when `curl` exits 0 with non-empty stdout, or `None` on failure/empty body.
#[must_use]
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
#[must_use]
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
#[must_use]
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
#[must_use]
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

/// Paginates an iNaturalist species-counts source with a runaway guard that stops after
/// two consecutive empty pages.
///
/// # Arguments
/// * `max_pages` - Upper bound on pages to fetch.
/// * `fetch_page` - Callback receiving 1-based `page` and returning `Ok((names, total_pages))`.
///
/// # Returns
/// `(deduplicated_sorted_names, page_failed)` where `page_failed` is `true` if any page failed.
///
/// # Errors
/// Propagates errors only if `fetch_page` itself returns an error on a non-network path;
/// in practice `fetch_inat_species_names_guarded_checked` maps `None` to `page_failed = true`.
pub fn paginate_inat_species_names<F>(
    max_pages: u64,
    mut fetch_page: F,
) -> Result<(Vec<String>, bool)>
where
    F: FnMut(u64) -> Result<Option<(Vec<String>, u64)>>,
{
    let mut names: Vec<String> = Vec::new();
    let mut page = 1u64;
    let mut consecutive_empty = 0u8;
    let mut page_failed = false;

    loop {
        let Some((page_names, total_pages)) = fetch_page(page)? else {
            page_failed = true;
            break;
        };

        let page_is_empty = page_names.is_empty();
        names.extend(page_names);

        if page_is_empty && page == 1 {
            break;
        }
        if page_is_empty {
            consecutive_empty = consecutive_empty.saturating_add(1);
            if consecutive_empty >= 2 {
                break;
            }
        } else {
            consecutive_empty = 0;
        }

        if page >= total_pages || page >= max_pages {
            break;
        }
        page += 1;
    }

    names.sort();
    names.dedup();
    Ok((names, page_failed))
}

/// Fetches research-grade iNaturalist species observations around a coordinate.
///
/// # Arguments
/// * `lat` - WGS84 latitude in decimal degrees.
/// * `lng` - WGS84 longitude in decimal degrees.
/// * `taxon_id` - iNaturalist ancestor taxon id restricting the query (e.g. `3` for Aves).
/// * `timeout_secs` - Maximum duration in seconds for each page request.
///
/// # Returns
/// Deduplicated scientific names in retrieval order; empty if the first page fails.
#[must_use]
pub fn fetch_inat_species_names(
    lat: f64,
    lng: f64,
    taxon_id: u32,
    timeout_secs: u32,
) -> Vec<String> {
    fetch_inat_species_names_guarded_checked(lat, lng, taxon_id, timeout_secs, true).0
}

/// Body of [`fetch_inat_species_names`]; `use_gateway` consults the per-process reachability
/// gate (disabled for the probe itself). Returns `(names, page_failed)`.
pub(crate) fn fetch_inat_species_names_guarded_checked(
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
    paginate_inat_species_names(u64::MAX, |page| {
        let url = format!(
            "https://api.inaturalist.org/v1/observations/species_counts?lat={lat}&lng={lng}\
             &radius=50&taxon_id={taxon_id}&quality_grade=research&per_page={PER_PAGE}&page={page}"
        );
        let Some(body) = fetch_url_text(&url, &[], timeout_secs) else {
            return Ok(None);
        };
        let total_pages = inat_total_pages(&body);
        let page_names = parse_inat_species_counts(&body);
        Ok(Some((page_names, total_pages)))
    })
    .unwrap_or_else(|_| (Vec::new(), true))
}

/// Locks the process-wide iNaturalist reachability gate.
fn inat_gate() -> std::sync::MutexGuard<'static, InatReach> {
    INAT_REACHABILITY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Returns `true` when iNaturalist lookups should be attempted.
///
/// The first call probes iNaturalist once (single 3 s request) without holding the mutex
/// during the blocking network call, then latches the result for the rest of the process.
#[must_use]
pub fn inat_gateway_open() -> bool {
    {
        let state = inat_gate();
        match *state {
            InatReach::Reachable => return true,
            InatReach::Unreachable => return false,
            InatReach::Unknown => {}
        }
    }

    let reachable = fetch_url_text(INAT_PROBE_URL, &[], INAT_PROBE_TIMEOUT_SECS).is_some();
    let mut state = inat_gate();
    if let InatReach::Unknown = *state {
        *state = if reachable {
            InatReach::Reachable
        } else {
            InatReach::Unreachable
        };
    }
    !matches!(*state, InatReach::Unreachable)
}

/// Test-only twin of [`inat_gateway_open`] with an injected first-probe result.
#[must_use]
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
