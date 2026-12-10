//! # Location Precedence Cascade & Interactive Disambiguation
//!
//! Evaluates and enforces the strict four-tier geographic precedence hierarchy:
//!
//! 1. **Embedded EXIF GPS (`ExifGps`)**:
//!    Direct hardware camera coordinates take highest priority and are strictly immutable.
//! 2. **Explicit Image-Level Override (`ImageLocationOverride`)**:
//!    Curation overrides assigned via HTML catalog or `avicull set-location --file`.
//! 3. **Hierarchical Subdirectory Override (`SubdirectoryGazetteer`)**:
//!    Overrides assigned to specific subdirectories (e.g. `Leh/Shey_Marshes/`).
//! 4. **Top-Level Trip Folder / Default Gazetteer (`TripFolderGazetteer`)**:
//!    Hotspot inferred from the trip root folder name or nearest gazetteer match.

use crate::location::gazetteer::GazetteerEngine;
use crate::manifest::ManifestDb;
use crate::types::{AssetBundle, GpsCoordinate, LocationSource};
use anyhow::Result;
use std::collections::HashMap;
use std::io::{BufRead, Write};

/// Helper to resolve candidate location tokens from a path component against the embedded gazetteer.
fn resolve_path_tokens_via_gazetteer(p: &std::path::Path) -> Option<(String, GpsCoordinate)> {
    let gazetteer = GazetteerEngine::get_embedded().ok()?;
    let candidate_tokens = crate::location::path_parser::extract_candidate_location_tokens(p);
    for token in &candidate_tokens {
        let matches = gazetteer.search(token, 1);
        if let Some((entry, score)) = matches.into_iter().next() {
            if score >= 0.80 {
                return Some((
                    entry.name,
                    GpsCoordinate {
                        latitude: entry.latitude,
                        longitude: entry.longitude,
                        source: LocationSource::SubdirectoryGazetteer,
                    },
                ));
            }
        }
    }
    None
}

/// Applies strict four-tier location precedence to an AssetBundle:
/// 1. Embedded EXIF GPS (hardware camera coordinates are strictly immutable)
/// 2. Image-level explicit location override (bundle_locations table)
/// 3. Subdirectory / parent hierarchical location override (directory_locations table)
/// 4. Default / existing gazetteer fallback
///
/// # Arguments
///
/// * `bundle` - The mutable photo asset bundle whose location is to be resolved.
/// * `manifest` - Manifest database connection to query bundle and directory overrides.
///
/// # Returns
///
/// Returns `Ok(())` upon successful precedence evaluation and resolution.
///
/// # Errors
///
/// Returns `Err` if querying manifest overrides fails.
pub fn apply_location_precedence(bundle: &mut AssetBundle, manifest: &ManifestDb) -> Result<()> {
    // Tier 1: Hardware EXIF GPS coordinates strictly override everything
    if let Some(coords) = bundle.gps_coords {
        if coords.source == LocationSource::ExifGps {
            return Ok(());
        }
    }

    // Tier 2: Explicit image-level override
    if let Some(img_loc) = manifest.get_bundle_location(&bundle.bundle_id)? {
        bundle.resolved_location_name = Some(img_loc.name);
        bundle.gps_coords = Some(GpsCoordinate {
            latitude: img_loc.latitude,
            longitude: img_loc.longitude,
            source: LocationSource::ImageLocationOverride,
        });
        return Ok(());
    }

    // Tier 3: Hierarchical directory/subdirectory override
    let dir_to_check = if let Some(ref rel) = bundle.relative_path {
        rel.parent().map(std::path::Path::to_path_buf)
    } else {
        bundle
            .primary_image
            .parent()
            .map(std::path::Path::to_path_buf)
    };

    if let Some(ref dir_path) = dir_to_check {
        let is_subfolder = dir_path.components().count() > 1;
        let mut curr = Some(dir_path.as_path());
        while let Some(p) = curr {
            let is_trip_root = p == std::path::Path::new(&bundle.trip_folder_name)
                || p.file_name().and_then(|n| n.to_str()) == Some(&bundle.trip_folder_name);

            let s = p.to_string_lossy();
            if !s.is_empty() && s != "." {
                if let Some(dir_loc) = manifest.get_directory_location(s.as_ref())? {
                    let source = if !is_trip_root && is_subfolder {
                        LocationSource::SubdirectoryGazetteer
                    } else {
                        LocationSource::TripFolderGazetteer
                    };
                    bundle.resolved_location_name = Some(dir_loc.name);
                    bundle.gps_coords = Some(GpsCoordinate {
                        latitude: dir_loc.latitude,
                        longitude: dir_loc.longitude,
                        source,
                    });
                    return Ok(());
                }

                // If this subfolder is not the trip root, check if its name matches the gazetteer
                if !is_trip_root {
                    if let Some((name, coords)) = resolve_path_tokens_via_gazetteer(p) {
                        bundle.resolved_location_name = Some(name);
                        bundle.gps_coords = Some(coords);
                        return Ok(());
                    }
                }
            }

            if is_trip_root {
                break;
            }
            curr = p.parent();
        }
    }

    // Tier 4: Trip folder name fallback if present in directory_locations
    if let Some(trip_loc) = manifest.get_directory_location(&bundle.trip_folder_name)? {
        bundle.resolved_location_name = Some(trip_loc.name);
        bundle.gps_coords = Some(GpsCoordinate {
            latitude: trip_loc.latitude,
            longitude: trip_loc.longitude,
            source: LocationSource::TripFolderGazetteer,
        });
    }

    Ok(())
}

/// Applies strict four-tier location precedence using in-memory pre-fetched override maps.
/// Eliminates thousands of redundant SQLite queries over NFS/network storage.
///
/// # Arguments
///
/// * `bundle` - The mutable photo asset bundle whose location is to be resolved.
/// * `bundle_locations` - Pre-fetched map of image-level bundle location overrides keyed by `bundle_id`.
/// * `directory_locations` - Pre-fetched map of directory location overrides keyed by normalized directory path string.
pub fn apply_location_precedence_cached(
    bundle: &mut AssetBundle,
    bundle_locations: &HashMap<String, ResolvedLocation>,
    directory_locations: &HashMap<String, ResolvedLocation>,
) {
    // Tier 1: Hardware EXIF GPS coordinates strictly override everything
    if let Some(coords) = bundle.gps_coords {
        if coords.source == LocationSource::ExifGps {
            return;
        }
    }

    // Tier 2: Explicit image-level override
    if let Some(img_loc) = bundle_locations.get(&bundle.bundle_id) {
        bundle.resolved_location_name = Some(img_loc.name.clone());
        bundle.gps_coords = Some(GpsCoordinate {
            latitude: img_loc.latitude,
            longitude: img_loc.longitude,
            source: LocationSource::ImageLocationOverride,
        });
        return;
    }

    // Tier 3: Hierarchical directory/subdirectory override
    let dir_to_check = if let Some(ref rel) = bundle.relative_path {
        rel.parent().map(std::path::Path::to_path_buf)
    } else {
        bundle
            .primary_image
            .parent()
            .map(std::path::Path::to_path_buf)
    };

    if let Some(ref dir_path) = dir_to_check {
        let is_subfolder = dir_path.components().count() > 1;
        let mut curr = Some(dir_path.as_path());
        while let Some(p) = curr {
            let is_trip_root = p == std::path::Path::new(&bundle.trip_folder_name)
                || p.file_name().and_then(|n| n.to_str()) == Some(&bundle.trip_folder_name);

            let s = p.to_string_lossy();
            if !s.is_empty() && s != "." {
                if let Some(dir_loc) = directory_locations.get(s.as_ref()) {
                    let source = if !is_trip_root && is_subfolder {
                        LocationSource::SubdirectoryGazetteer
                    } else {
                        LocationSource::TripFolderGazetteer
                    };
                    bundle.resolved_location_name = Some(dir_loc.name.clone());
                    bundle.gps_coords = Some(GpsCoordinate {
                        latitude: dir_loc.latitude,
                        longitude: dir_loc.longitude,
                        source,
                    });
                    return;
                }

                // If this subfolder is not the trip root, check if its name matches the gazetteer
                if !is_trip_root {
                    if let Some((name, coords)) = resolve_path_tokens_via_gazetteer(p) {
                        bundle.resolved_location_name = Some(name);
                        bundle.gps_coords = Some(coords);
                        return;
                    }
                }
            }

            if is_trip_root {
                break;
            }
            curr = p.parent();
        }
        if let Some(dir_loc) = directory_locations.get(".") {
            let source = if is_subfolder {
                LocationSource::SubdirectoryGazetteer
            } else {
                LocationSource::TripFolderGazetteer
            };
            bundle.resolved_location_name = Some(dir_loc.name.clone());
            bundle.gps_coords = Some(GpsCoordinate {
                latitude: dir_loc.latitude,
                longitude: dir_loc.longitude,
                source,
            });
            return;
        }
    }

    // Tier 4: Trip folder name fallback if present in directory_locations
    if let Some(trip_loc) = directory_locations.get(&bundle.trip_folder_name) {
        bundle.resolved_location_name = Some(trip_loc.name.clone());
        bundle.gps_coords = Some(GpsCoordinate {
            latitude: trip_loc.latitude,
            longitude: trip_loc.longitude,
            source: LocationSource::TripFolderGazetteer,
        });
    }
}

/// Authoritative resolved geographic location for a trip directory.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ResolvedLocation {
    pub name: String,
    pub region_code: String,
    pub latitude: f64,
    pub longitude: f64,
    pub source: String,
}

pub fn format_coord(lat: f64, lon: f64) -> String {
    let lat_dir = if lat >= 0.0 { 'N' } else { 'S' };
    let lon_dir = if lon >= 0.0 { 'E' } else { 'W' };
    format!("{:.3}°{}, {:.3}°{}", lat.abs(), lat_dir, lon.abs(), lon_dir)
}

pub fn resolve_from_override(
    override_str: &str,
    engine: &GazetteerEngine,
) -> Option<ResolvedLocation> {
    if let Some(parsed) = crate::location::coord_parser::parse_coordinates(override_str) {
        let lat = parsed.latitude;
        let lon = parsed.longitude;

        // Find nearest gazetteer entry within territorial bounds (e.g. 300 km)
        // to avoid latching onto distant continental checklists in remote waters.
        let nearest = engine.find_nearest(lat, lon, Some(300.0));
        let (name, region_code) = if let Some((entry, dist_km)) = nearest {
            if dist_km < 25.0 {
                (entry.name.clone(), entry.region_code.clone())
            } else {
                (format!("{lat:.4}, {lon:.4}"), entry.region_code.clone())
            }
        } else {
            (format!("{lat:.4}, {lon:.4}"), String::new())
        };

        return Some(ResolvedLocation {
            name,
            region_code,
            latitude: lat,
            longitude: lon,
            source: "override_coord".to_string(),
        });
    }

    let matches = engine.search(override_str, 1);
    if let Some((entry, score)) = matches.into_iter().next() {
        if score >= 0.50 {
            return Some(ResolvedLocation {
                name: entry.name,
                region_code: entry.region_code,
                latitude: entry.latitude,
                longitude: entry.longitude,
                source: "override_gazetteer".to_string(),
            });
        }
    }

    None
}

/// Resolves geographic locations for trip directories using candidate tokens,
/// interactive disambiguation prompts, or non-interactive confident matching,
/// backed by persistent SQLite caching.
pub fn resolve_trip_locations<R: BufRead, W: Write>(
    trips_to_tokens: &[(String, Vec<String>)],
    engine: &GazetteerEngine,
    manifest: &ManifestDb,
    reader: &mut R,
    writer: &mut W,
    is_interactive: bool,
    location_override: Option<&str>,
) -> Result<HashMap<String, ResolvedLocation>> {
    let mut resolved_map = HashMap::new();

    // If an explicit location override was provided, apply it to all trips
    if let Some(override_str) = location_override {
        if let Some(loc) = resolve_from_override(override_str, engine) {
            for (trip_key, _) in trips_to_tokens {
                manifest.set_directory_location(trip_key, &loc)?;
                resolved_map.insert(trip_key.clone(), loc.clone());
            }
            return Ok(resolved_map);
        }
    }

    for (trip_key, candidate_tokens) in trips_to_tokens {
        // 1. Check SQLite cache first
        if let Some(cached) = manifest.get_directory_location(trip_key)? {
            resolved_map.insert(trip_key.clone(), cached);
            continue;
        }

        // If this directory was explicitly skipped in a past run, do not prompt again.
        // Explicitly notify the user that it was skipped earlier and show how to assign a location and reclassify.
        if manifest.is_directory_location_skipped(trip_key)? {
            writeln!(
                writer,
                "\nℹ Skipping location resolution for \"{trip_key}\" (previously skipped)."
            )?;
            writeln!(
                writer,
                "  To assign a location and reclassify this directory, run:\n    avicull location --dir \"{trip_key}\" --location \"<LOCATION>\" --reclassify\n"
            )?;
            continue;
        }

        // 2. Query candidates from tokens
        let mut candidate_map: HashMap<
            (String, String),
            (crate::location::gazetteer::GazetteerEntry, f64),
        > = HashMap::new();

        for (token_idx, token) in candidate_tokens.iter().enumerate() {
            let matches = engine.search(token, 5);
            for (entry, score) in matches {
                // Leaf tokens (earlier in candidate list) receive a slight rank boost
                let position_weight = 1.0 - (token_idx as f64 * 0.02);
                let adjusted_score = score * position_weight;
                let key = (entry.name.clone(), entry.region_code.clone());
                candidate_map
                    .entry(key)
                    .and_modify(|existing| {
                        if adjusted_score > existing.1 {
                            *existing = (entry.clone(), adjusted_score);
                        }
                    })
                    .or_insert((entry, adjusted_score));
            }
        }

        let mut ranked: Vec<(crate::location::gazetteer::GazetteerEntry, f64)> =
            candidate_map.into_values().collect();
        ranked.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.name.cmp(&b.0.name))
        });
        ranked.truncate(4);

        if is_interactive {
            if ranked.is_empty() {
                writeln!(
                    writer,
                    "\n📍 No automatic location matches for directory: \"{trip_key}\""
                )?;
                writeln!(
                    writer,
                    "   Supported input formats:\n   • Coordinates: \"34.1526, 77.5771\", \"34.1526° N, 77.5771° E\", \"34° 09' 09\" N, 77° 34' 37\" E\"\n   • Google Maps: \"https://maps.google.com/?q=...\" or URL with @lat,lon\n   • Place Name:  \"Leh\", \"Bharatpur\", \"Corbett\""
                )?;
                write!(
                    writer,
                    "Enter place name, coordinates, URL, or press Enter to skip: "
                )?;
                writer.flush()?;

                let mut line = String::new();
                reader.read_line(&mut line)?;
                let trimmed = line.trim();

                if trimmed.is_empty()
                    || trimmed.eq_ignore_ascii_case("s")
                    || trimmed.eq_ignore_ascii_case("skip")
                {
                    manifest.mark_directory_location_skipped(trip_key)?;
                } else if let Some(custom_loc) = resolve_from_override(trimmed, engine) {
                    writeln!(
                        writer,
                        "   ✔ Resolved: \"{}\" ({}) [Region: {}]",
                        custom_loc.name,
                        format_coord(custom_loc.latitude, custom_loc.longitude),
                        if custom_loc.region_code.is_empty() {
                            "None"
                        } else {
                            &custom_loc.region_code
                        }
                    )?;
                    manifest.set_directory_location(trip_key, &custom_loc)?;
                    resolved_map.insert(trip_key.clone(), custom_loc);
                } else {
                    writeln!(
                        writer,
                        "   ⚠ Could not resolve location from \"{trimmed}\". Skipping."
                    )?;
                    manifest.mark_directory_location_skipped(trip_key)?;
                }
            } else {
                writeln!(
                    writer,
                    "\n📍 Resolve location for directory: \"{trip_key}\""
                )?;
                writeln!(writer, "Candidate locations from gazetteer:")?;
                for (i, (entry, _score)) in ranked.iter().enumerate() {
                    let coord_str = format_coord(entry.latitude, entry.longitude);
                    let region_suffix = if entry.region_code.is_empty() {
                        String::new()
                    } else {
                        format!(", {}", entry.region_code)
                    };
                    writeln!(
                        writer,
                        "  [{}] {}{} ({}) [{}]",
                        i + 1,
                        entry.name,
                        region_suffix,
                        coord_str,
                        entry.category
                    )?;
                }
                writeln!(writer, "  [s] Skip / No location")?;
                writeln!(
                    writer,
                    "   Custom input examples:\n   • Coordinates: \"34.1526, 77.5771\" or \"34.1526° N, 77.5771° E\"\n   • DMS:         \"34° 09' 09\" N, 77° 34' 37\" E\"\n   • Google Maps: \"https://maps.google.com/?q=34.1526,77.5771\"\n   • Place Name:  \"Leh, Ladakh\" or \"Corbett\""
                )?;
                write!(
                    writer,
                    "Select option [1-{}], custom input, or 's' to skip: ",
                    ranked.len()
                )?;
                writer.flush()?;

                let mut line = String::new();
                reader.read_line(&mut line)?;
                let trimmed = line.trim();

                if trimmed.is_empty()
                    || trimmed.eq_ignore_ascii_case("s")
                    || trimmed.eq_ignore_ascii_case("skip")
                {
                    manifest.mark_directory_location_skipped(trip_key)?;
                    continue;
                }

                if let Ok(choice) = trimmed.parse::<usize>() {
                    if choice >= 1 && choice <= ranked.len() {
                        let entry = &ranked[choice - 1].0;
                        let loc = ResolvedLocation {
                            name: entry.name.clone(),
                            region_code: entry.region_code.clone(),
                            latitude: entry.latitude,
                            longitude: entry.longitude,
                            source: "interactive_gazetteer".to_string(),
                        };
                        writeln!(
                            writer,
                            "   ✔ Selected: \"{}\" ({}) [Region: {}]",
                            loc.name,
                            format_coord(loc.latitude, loc.longitude),
                            if loc.region_code.is_empty() {
                                "None"
                            } else {
                                &loc.region_code
                            }
                        )?;
                        manifest.set_directory_location(trip_key, &loc)?;
                        resolved_map.insert(trip_key.clone(), loc);
                        continue;
                    }
                }

                // If user entered custom text, coords, or Google Maps URL:
                if let Some(custom_loc) = resolve_from_override(trimmed, engine) {
                    writeln!(
                        writer,
                        "   ✔ Resolved: \"{}\" ({}) [Region: {}]",
                        custom_loc.name,
                        format_coord(custom_loc.latitude, custom_loc.longitude),
                        if custom_loc.region_code.is_empty() {
                            "None"
                        } else {
                            &custom_loc.region_code
                        }
                    )?;
                    manifest.set_directory_location(trip_key, &custom_loc)?;
                    resolved_map.insert(trip_key.clone(), custom_loc);
                } else {
                    writeln!(
                        writer,
                        "   ⚠ Could not resolve location from \"{trimmed}\". Skipping."
                    )?;
                }
            }
        } else {
            // Non-interactive mode: pick top match if score > 0.85
            if let Some((top_entry, score)) = ranked.first() {
                if *score > 0.85 {
                    let loc = ResolvedLocation {
                        name: top_entry.name.clone(),
                        region_code: top_entry.region_code.clone(),
                        latitude: top_entry.latitude,
                        longitude: top_entry.longitude,
                        source: "auto_gazetteer".to_string(),
                    };
                    manifest.set_directory_location(trip_key, &loc)?;
                    resolved_map.insert(trip_key.clone(), loc);
                }
            }
        }
    }

    Ok(resolved_map)
}
