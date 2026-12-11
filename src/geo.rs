//! # Geospatial Parsing, EXIF Extraction & Provenance Cascades
//!
//! Accurate geographic metadata is vital for Bayesian species prior evaluation.
//! However, wildlife photographers frequently shoot with professional SLR bodies lacking built-in GPS receivers.
//!
//! This module resolves locations across photo collections using a four-tier cascading provenance architecture:
//!
//! 1. **Primary & Companion EXIF GPS**:
//!    Extracts hardware GPS coordinates directly from the primary image or companion JPEGs using fast zero-copy parsers.
//! 2. **Sibling Burst Median Propagation**:
//!    When a camera locks onto GPS for only a subset of shots in a trip folder, the median $(\text{lat}, \text{lon})$
//!    of geotagged siblings is automatically propagated to non-geotagged frames in the same trip cluster.
//! 3. **Gazetteer & TOML Heuristics**:
//!    Resolves location names from trip folder directory structures (e.g. `Pictures/2024-05-Bharatpur/`) by fuzzy matching
//!    against an embedded gazetteer of birding hotspots (IBAs) or custom `locations.toml` mappings.
//! 4. **CLI Fallback Coordinates**:
//!    Applies user-specified default coordinates (`--default-lat` / `--default-lon`).
//!
//! ## macOS FileProvider / iCloud Drive Dataless File Protection
//!
//! To prevent triggering accidental, network-heavy downloads of cloud-evicted files during fast directory scans,
//! [`is_dataless_file`] (re-exported from [`crate::types`]) inspects BSD file flags for Darwin [`SF_DATALESS`].
//! If set, files are never opened for EXIF parsing; instead, filesystem mtime is extracted via `symlink_metadata`.

use crate::types::{AssetBundle, GpsCoordinate, LocationSource};
use anyhow::Result;
use chrono::NaiveDateTime;
use rayon::prelude::*;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Component, Path};

pub use crate::types::{is_dataless_file, SF_DATALESS};

#[derive(Debug, Deserialize)]
struct TomlLocation {
    lat: f64,
    lon: f64,
}

/// Validates that `(lat, lon)` are finite WGS84 coordinates with $|\text{lat}| \le 90^\circ$ and $|\text{lon}| \le 180^\circ$.
#[must_use]
fn is_valid_wgs84(lat: f64, lon: f64) -> bool {
    lat.is_finite()
        && lon.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
}

/// Extracts EXIF GPS coordinates and capture timestamp from an image file if available.
///
/// Honors macOS dataless file protection via [`is_dataless_file`]: cloud-evicted placeholders
/// are never opened, falling back to `symlink_metadata` modification time. Otherwise parses EXIF
/// tags via `nom-exif` with a `kamadak-exif` fallback, validating WGS84 bounds
/// ($|\text{lat}| \le 90^\circ$, $|\text{lon}| \le 180^\circ$) and falling back to file `mtime`
/// when EXIF timestamps are absent.
///
/// # Arguments
/// * `path` - Filesystem path to the image file to inspect.
///
/// # Returns
/// A tuple `(gps_coords, capture_timestamp_ms)` where either component is `None` if unavailable
/// or out of bounds.
pub fn extract_exif_metadata(path: &Path) -> (Option<GpsCoordinate>, Option<i64>) {
    if is_dataless_file(path) {
        // File is a dataless fault in Apple FileProvider.
        // Do NOT open it to prevent eager hydration during pre-scan.
        let ts = std::fs::symlink_metadata(path)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);
        return (None, ts);
    }

    let mut coords: Option<GpsCoordinate> = None;
    let mut timestamp_ms: Option<i64> = None;

    // Method 1: Try nom-exif parse_metadata
    if let Ok(file) = File::open(path) {
        let mut buf_reader = BufReader::new(file);
        #[allow(deprecated)]
        if let Ok(entries) = nom_exif::parse_metadata(&mut buf_reader) {
            let mut lat: Option<f64> = None;
            let mut lon: Option<f64> = None;

            for (key, val) in entries {
                let lower_key = key.to_lowercase();
                if lower_key.contains("gpslatitude") && !lower_key.contains("ref") {
                    if let nom_exif::EntryValue::F64(v) = val {
                        lat = Some(v);
                    }
                } else if lower_key.contains("gpslongitude") && !lower_key.contains("ref") {
                    if let nom_exif::EntryValue::F64(v) = val {
                        lon = Some(v);
                    }
                } else if lower_key.contains("datetimeoriginal") || lower_key.contains("create") {
                    match val {
                        nom_exif::EntryValue::Time(t) => {
                            timestamp_ms = Some(t.timestamp_millis());
                        }
                        nom_exif::EntryValue::NaiveDateTime(ndt) => {
                            timestamp_ms = Some(ndt.and_utc().timestamp_millis());
                        }
                        nom_exif::EntryValue::Text(s) => {
                            if let Ok(ndt) = NaiveDateTime::parse_from_str(&s, "%Y:%m:%d %H:%M:%S")
                            {
                                timestamp_ms = Some(ndt.and_utc().timestamp_millis());
                            }
                        }
                        _ => {}
                    }
                }
            }

            if let (Some(la), Some(lo)) = (lat, lon) {
                if is_valid_wgs84(la, lo) {
                    coords = Some(GpsCoordinate {
                        latitude: la,
                        longitude: lo,
                        source: LocationSource::ExifGps,
                    });
                }
            }
        }
    }

    // Method 2: Try kamadak-exif (exif crate)
    if coords.is_none() || timestamp_ms.is_none() {
        if let Ok(file) = File::open(path) {
            let mut buf_reader = BufReader::new(file);
            if let Ok(exif_reader) = exif::Reader::new().read_from_container(&mut buf_reader) {
                if coords.is_none() {
                    let lat_field =
                        exif_reader.get_field(exif::Tag::GPSLatitude, exif::In::PRIMARY);
                    let lat_ref =
                        exif_reader.get_field(exif::Tag::GPSLatitudeRef, exif::In::PRIMARY);
                    let lon_field =
                        exif_reader.get_field(exif::Tag::GPSLongitude, exif::In::PRIMARY);
                    let lon_ref =
                        exif_reader.get_field(exif::Tag::GPSLongitudeRef, exif::In::PRIMARY);

                    if let (Some(la_f), Some(la_r), Some(lo_f), Some(lo_r)) =
                        (lat_field, lat_ref, lon_field, lon_ref)
                    {
                        if let (Some(la), Some(lo)) = (
                            parse_kamadak_dms(&la_f.value, &la_r.display_value().to_string(), 90.0),
                            parse_kamadak_dms(
                                &lo_f.value,
                                &lo_r.display_value().to_string(),
                                180.0,
                            ),
                        ) {
                            if is_valid_wgs84(la, lo) {
                                coords = Some(GpsCoordinate {
                                    latitude: la,
                                    longitude: lo,
                                    source: LocationSource::ExifGps,
                                });
                            }
                        }
                    }
                }

                if timestamp_ms.is_none() {
                    if let Some(dto) =
                        exif_reader.get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)
                    {
                        let s = dto.display_value().to_string();
                        if let Ok(ndt) = NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M:%S") {
                            timestamp_ms = Some(ndt.and_utc().timestamp_millis());
                        } else if let Ok(ndt) =
                            NaiveDateTime::parse_from_str(&s, "%Y:%m:%d %H:%M:%S")
                        {
                            timestamp_ms = Some(ndt.and_utc().timestamp_millis());
                        }
                    }
                }
            }
        }
    }

    // Method 3: Fallback timestamp to file mtime if EXIF has no timestamp
    if timestamp_ms.is_none() {
        if let Ok(meta) = fs::metadata(path) {
            if let Ok(modified) = meta.modified() {
                if let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH) {
                    timestamp_ms = Some(dur.as_millis() as i64);
                }
            }
        }
    }

    (coords, timestamp_ms)
}

/// Converts a `kamadak-exif` rational DMS triple and cardinal reference into signed decimal degrees,
/// validating finite bounds within `[-max_abs, max_abs]`.
fn parse_kamadak_dms(val: &exif::Value, ref_str: &str, max_abs: f64) -> Option<f64> {
    if let exif::Value::Rational(rationals) = val {
        if rationals.len() >= 3 {
            if rationals[0].denom == 0 || rationals[1].denom == 0 || rationals[2].denom == 0 {
                return None;
            }
            let deg = f64::from(rationals[0].num) / f64::from(rationals[0].denom);
            let min = f64::from(rationals[1].num) / f64::from(rationals[1].denom);
            let sec = f64::from(rationals[2].num) / f64::from(rationals[2].denom);
            let mut dec = deg + min / 60.0 + sec / 3600.0;
            let ref_upper = ref_str.trim().to_ascii_uppercase();
            if ref_upper.starts_with('S') || ref_upper.starts_with('W') {
                dec = -dec;
            }
            if dec.is_finite() && (-max_abs..=max_abs).contains(&dec) {
                return Some(dec);
            }
        }
    }
    None
}

/// Tokenizes a folder name for gazetteer lookup.
fn tokenize_folder_name(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Loads a `locations.toml` file mapping keyword tables to `(latitude, longitude)` pairs.
///
/// # Arguments
/// * `path` - Filesystem path to the TOML location mappings file.
///
/// # Returns
/// A lowercase keyword map of `(lat, lon)` coordinate tuples.
///
/// # Errors
/// Returns an error if `path` cannot be read, contains invalid TOML syntax, or defines
/// non-finite / out-of-range WGS84 coordinates.
pub fn load_locations_toml(path: &Path) -> Result<HashMap<String, (f64, f64)>> {
    let content = fs::read_to_string(path)?;
    let parsed: HashMap<String, TomlLocation> = toml::from_str(&content)?;
    let mut map = HashMap::new();
    for (k, v) in parsed {
        if !is_valid_wgs84(v.lat, v.lon) {
            anyhow::bail!(
                "Invalid WGS84 coordinates for '{k}' in '{}': ({}, {})",
                path.display(),
                v.lat,
                v.lon
            );
        }
        map.insert(k.to_lowercase(), (v.lat, v.lon));
    }
    Ok(map)
}

/// Extracts missing EXIF GPS and timestamps across bundles in parallel via Rayon.
fn extract_missing_exif_in_parallel(bundles: &mut [AssetBundle]) {
    bundles.par_iter_mut().for_each(|bundle| {
        if bundle.gps_coords.is_none() || bundle.capture_timestamp_ms.is_none() {
            let (gps, ts) = extract_exif_metadata(&bundle.primary_image);
            if bundle.gps_coords.is_none() {
                bundle.gps_coords = gps;
            }
            if bundle.capture_timestamp_ms.is_none() {
                bundle.capture_timestamp_ms = ts;
            }

            if bundle.gps_coords.is_none() || bundle.capture_timestamp_ms.is_none() {
                for comp in &bundle.companion_images {
                    let (cgps, cts) = extract_exif_metadata(comp);
                    if bundle.gps_coords.is_none() && cgps.is_some() {
                        bundle.gps_coords = cgps;
                    }
                    if bundle.capture_timestamp_ms.is_none() && cts.is_some() {
                        bundle.capture_timestamp_ms = cts;
                    }
                    if bundle.gps_coords.is_some() && bundle.capture_timestamp_ms.is_some() {
                        break;
                    }
                }
            }
        }
    });
}

/// Calculates median GPS coordinates for each trip cluster based on bundles with direct EXIF GPS.
fn compute_trip_gps_medians(bundles: &[AssetBundle]) -> HashMap<String, (f64, f64)> {
    let mut trip_lats: HashMap<String, Vec<f64>> = HashMap::new();
    let mut trip_lons: HashMap<String, Vec<f64>> = HashMap::new();

    for bundle in bundles {
        if let Some(gps) = bundle.gps_coords {
            if gps.source == LocationSource::ExifGps {
                trip_lats
                    .entry(bundle.trip_folder_name.clone())
                    .or_default()
                    .push(gps.latitude);
                trip_lons
                    .entry(bundle.trip_folder_name.clone())
                    .or_default()
                    .push(gps.longitude);
            }
        }
    }

    let mut trip_gps_medians = HashMap::new();
    for (trip, mut lats) in trip_lats {
        if let Some(mut lons) = trip_lons.remove(&trip) {
            lats.sort_by(f64::total_cmp);
            lons.sort_by(f64::total_cmp);
            let mid = lats.len() / 2;
            let med_lat = lats[mid];
            let med_lon = lons[mid];
            trip_gps_medians.insert(trip, (med_lat, med_lon));
        }
    }
    trip_gps_medians
}

/// Extracts sanitized directory tokens from `path`, skipping OS account/mount prefixes
/// (`Users/<name>`, `home/<name>`, `Volumes/<vol>`) and any trailing file component.
fn extract_safe_directory_tokens(path: &Path) -> Vec<String> {
    let mut raw_components: Vec<String> = path
        .components()
        .filter_map(|comp| match comp {
            Component::Normal(os_str) => os_str.to_str().map(str::to_string),
            _ => None,
        })
        .collect();

    if let Some(last) = raw_components.last() {
        if path.extension().is_some()
            || crate::location::path_parser::is_structural_noise_token(last)
        {
            raw_components.pop();
        }
    }

    let skip_prefix_count = match raw_components.first().map(|s| s.to_lowercase()).as_deref() {
        Some("users" | "home" | "volumes") if raw_components.len() >= 2 => 2,
        _ => 0,
    };

    let mut tokens = Vec::new();
    for comp in raw_components.iter().skip(skip_prefix_count) {
        if !crate::location::path_parser::is_structural_noise_token(comp) {
            tokens.extend(tokenize_folder_name(comp));
        }
    }
    tokens
}

/// Attempts to resolve location coordinates for a bundle from TOML mappings or embedded gazetteer.
fn resolve_bundle_gazetteer_coords(
    bundle: &AssetBundle,
    toml_map: Option<&HashMap<String, (f64, f64)>>,
    gazetteer_engine: Option<&crate::location::gazetteer::GazetteerEngine>,
) -> Option<(f64, f64)> {
    let mut candidate_tokens = crate::location::path_parser::extract_candidate_location_tokens(
        Path::new(&bundle.trip_folder_name),
    );
    for t in crate::location::path_parser::extract_candidate_location_tokens(&bundle.primary_image)
    {
        if !candidate_tokens.contains(&t) {
            candidate_tokens.push(t);
        }
    }

    let mut tokens = Vec::new();
    let trip_lower = bundle.trip_folder_name.to_lowercase();
    if !trip_lower.is_empty() {
        tokens.push(trip_lower);
    }
    tokens.extend(tokenize_folder_name(&bundle.trip_folder_name));
    tokens.extend(extract_safe_directory_tokens(&bundle.primary_image));

    // Check toml mapping
    if let Some(map) = toml_map {
        for token in &candidate_tokens {
            if let Some(&coords) = map.get(token) {
                return Some(coords);
            }
        }
        for token in &tokens {
            if let Some(&coords) = map.get(token) {
                return Some(coords);
            }
        }
    }

    // Check embedded gazetteer engine
    if let Some(engine) = gazetteer_engine {
        for token in &candidate_tokens {
            let matches = engine.search(token, 1);
            if let Some((entry, score)) = matches.into_iter().next() {
                if score >= 0.60 {
                    return Some((entry.latitude, entry.longitude));
                }
            }
        }
        for token in &tokens {
            if token.len() >= 3 && !crate::location::path_parser::is_structural_noise_token(token) {
                let matches = engine.search(token, 1);
                if let Some((entry, score)) = matches.into_iter().next() {
                    if score >= 0.60 {
                        return Some((entry.latitude, entry.longitude));
                    }
                }
            }
        }
    }

    None
}

/// Resolves locations across all bundles adhering to the 4-tier provenance cascade:
/// 1. Direct EXIF GPS (primary or companion images)
/// 2. Sibling EXIF propagation (median GPS within the same trip folder)
/// 3. Trip folder name gazetteer (explicit `locations.toml` mapping or embedded IBA table)
/// 4. Fallback CLI default coordinates
///
/// # Arguments
/// * `bundles` - Mutable slice of discovered [`AssetBundle`] records to populate with coordinates.
/// * `locations_toml_path` - Optional path to a user-supplied `locations.toml` mapping file.
/// * `default_coords` - Optional `(latitude, longitude)` fallback coordinates for remaining bundles.
///
/// # Returns
/// `Ok(())` once location resolution completes across all bundles.
///
/// # Errors
/// Returns an error if `locations_toml_path` is provided (`Some`) and cannot be read, parsed,
/// or contains invalid WGS84 coordinates.
pub fn resolve_locations(
    bundles: &mut [AssetBundle],
    locations_toml_path: Option<&Path>,
    default_coords: Option<(f64, f64)>,
) -> Result<()> {
    // 1. Extract missing EXIF GPS and timestamps from primary or companion images in parallel
    extract_missing_exif_in_parallel(bundles);

    // 2. Propagate sibling median GPS within each trip cluster
    let trip_gps_medians = compute_trip_gps_medians(bundles);
    for bundle in bundles.iter_mut() {
        if bundle.gps_coords.is_none() {
            if let Some(&(med_lat, med_lon)) = trip_gps_medians.get(&bundle.trip_folder_name) {
                bundle.gps_coords = Some(GpsCoordinate {
                    latitude: med_lat,
                    longitude: med_lon,
                    source: LocationSource::SiblingPropagation,
                });
            }
        }
    }

    // 3. Match trip folder candidate tokens against locations.toml and embedded gazetteer
    let toml_map = locations_toml_path.map(load_locations_toml).transpose()?;
    let gazetteer_engine = crate::location::gazetteer::GazetteerEngine::load_embedded().ok();

    for bundle in bundles.iter_mut() {
        if bundle.gps_coords.is_none() {
            if let Some((lat, lon)) = resolve_bundle_gazetteer_coords(
                bundle,
                toml_map.as_ref(),
                gazetteer_engine.as_ref(),
            ) {
                bundle.gps_coords = Some(GpsCoordinate {
                    latitude: lat,
                    longitude: lon,
                    source: LocationSource::TripFolderGazetteer,
                });
            }
        }
    }

    // 4. Apply user-provided default CLI fallback coordinates
    if let Some((def_lat, def_lon)) = default_coords {
        for bundle in bundles.iter_mut() {
            if bundle.gps_coords.is_none() {
                bundle.gps_coords = Some(GpsCoordinate {
                    latitude: def_lat,
                    longitude: def_lon,
                    source: LocationSource::UserDefaultRegion,
                });
            }
        }
    }

    Ok(())
}
