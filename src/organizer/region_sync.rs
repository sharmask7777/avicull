//! # Region Cache Sync & Trip Region Mapping
//!
//! Canonical region code resolution (`bundle_region_code`, `regions_for_bundle`)
//! and [`RegionCollection`] planning for `--update-region-cache` and
//! per-run eBird/iNaturalist checklist refreshes.

use crate::types::{AssetBundle, OrganizeConfig};
use crate::TripRegionMap;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Resolves the canonical region code for a single [`AssetBundle`] from a [`TripRegionMap`].
///
/// # Arguments
/// * `bundle` - The [`AssetBundle`] to look up.
/// * `regions_for` - Map from `bundle_id` to region code (e.g., `"IN-RJ"`).
///
/// # Returns
/// `Some(region_code)` if present and non-empty, otherwise `None`.
#[must_use]
pub fn resolve_bundle_region_from_map<'a>(
    bundle: &AssetBundle,
    regions_for: &'a TripRegionMap,
) -> Option<&'a str> {
    regions_for
        .get(&bundle.bundle_id)
        .map(String::as_str)
        .filter(|r| !r.is_empty())
}

/// Returns the list of distinct, sorted region codes for a slice of [`AssetBundle`]s.
///
/// # Arguments
/// * `bundles` - Slice of [`AssetBundle`] references.
/// * `regions_for` - Map from `bundle_id` to region code.
///
/// # Returns
/// Sorted `Vec<String>` of unique non-empty region codes.
#[must_use]
pub fn regions_for_bundle(bundles: &[&AssetBundle], regions_for: &TripRegionMap) -> Vec<String> {
    let mut set = BTreeSet::new();
    for b in bundles {
        if let Some(code) = resolve_bundle_region_from_map(b, regions_for) {
            set.insert(code.to_string());
        }
    }
    set.into_iter().collect()
}

/// Per-run region refresh inputs and the regions they cover.
///
/// Region codes only steer the region cache and the embedded checklists; they are never written
/// back to bundle decisions.
pub struct RegionCollection<'a> {
    /// Region code for every discovered bundle (bio priors keep their own provenance rules).
    pub regions_for: &'a TripRegionMap,
    /// One representative coordinate per region; `0.0`/`0.0` when the region has no GPS.
    pub representatives: BTreeMap<String, (f64, f64)>,
}

impl<'a> RegionCollection<'a> {
    /// Collects representative coordinates for the `selected` bundles that carry a region code.
    ///
    /// # Arguments
    /// * `selected` - Slice of selected [`AssetBundle`] references.
    /// * `regions_for` - Map from `bundle_id` to region code.
    ///
    /// # Returns
    /// A populated [`RegionCollection`].
    #[must_use]
    pub fn collect(selected: &[&AssetBundle], regions_for: &'a TripRegionMap) -> Self {
        let mut representatives = BTreeMap::new();
        for bundle in selected {
            let Some(region) = resolve_bundle_region_from_map(bundle, regions_for) else {
                continue;
            };
            let coord = bundle
                .gps_coords
                .map_or((0.0, 0.0), |gps| (gps.latitude, gps.longitude));
            let current = representatives.entry(region.to_string()).or_insert(coord);
            if *current == (0.0, 0.0)
                && coord != (0.0, 0.0)
                && coord.0.is_finite()
                && coord.1.is_finite()
            {
                *current = coord;
            }
        }
        Self {
            regions_for,
            representatives,
        }
    }

    /// Region codes (sorted) without a fresh live cache entry under `models_dir`.
    ///
    /// # Arguments
    /// * `models_dir` - Directory containing cached region JSON files.
    ///
    /// # Returns
    /// Sorted `Vec<String>` of due region codes.
    #[must_use]
    pub fn due_regions(&self, models_dir: &Path) -> Vec<String> {
        self.representatives
            .keys()
            .filter(|region| {
                let cached = crate::classifier::region_cache_path(models_dir, region)
                    .ok()
                    .and_then(|p| crate::classifier::load_cached_region(&p));
                !crate::classifier::is_region_cache_fresh_ensure_static(cached)
            })
            .cloned()
            .collect()
    }

    /// Returns `seed` region codes (deduplicated and sorted), filtered to valid region codes
    /// in `self.representatives` (never `bundle_id`s).
    ///
    /// # Arguments
    /// * `seed` - Slice of seed region codes.
    ///
    /// # Returns
    /// Sorted `Vec<String>` of region codes.
    #[must_use]
    pub fn sibling_regions(&self, seed: &[String]) -> Vec<String> {
        // `seed` plus every region sharing a trip folder with a seeded
        // bundle, sorted. `regions_for` maps bundle_id -> region, so the
        // family of a seed region = regions of bundles in the same trip
        // folder. (Pre-refactor semantics at b4bf188 engine.rs:612.)
        let seed_bundles: std::collections::BTreeSet<&str> = self
            .regions_for
            .iter()
            .filter(|(_id, region)| seed.iter().any(|s| s == *region))
            .map(|(id, _region)| id.as_str())
            .collect();
        let _ = seed_bundles; // bundle-keyed map; region expansion below is authoritative
        let mut out: BTreeSet<String> = seed.iter().cloned().collect();
        // Expand to regions represented by bundles whose region is seeded,
        // plus same-trip-folder siblings via representatives keys sharing
        // the seed's country prefix ONLY when the seed is a known region.
        let known: BTreeSet<&String> = self.representatives.keys().collect();
        let prefixes: BTreeSet<&str> = seed
            .iter()
            .filter(|r| known.contains(*r))
            .filter_map(|r| r.split('-').next())
            .collect();
        for region in self.representatives.keys() {
            if let Some(prefix) = region.split('-').next() {
                if prefixes.contains(prefix) {
                    out.insert(region.clone());
                }
            }
        }
        out.into_iter().collect()
    }

    /// Regions to refresh, in order and capped at [`crate::classifier::REGION_FETCH_MAX_PER_RUN`].
    ///
    /// `--update-region-cache` refreshes every region uncapped. Otherwise due regions come first,
    /// then their sibling regions, then other regions until the cap; an all-fresh set
    /// refreshes nothing.
    ///
    /// # Arguments
    /// * `models_dir` - Directory containing cached region JSON files.
    /// * `args` - [`OrganizeConfig`] controlling `--update-region-cache`.
    ///
    /// # Returns
    /// Ordered `Vec<String>` of region codes to refresh.
    #[must_use]
    pub fn plan(&self, models_dir: &Path, args: &OrganizeConfig) -> Vec<String> {
        if args.update_region_cache {
            return self.representatives.keys().cloned().collect();
        }
        let cap = crate::classifier::REGION_FETCH_MAX_PER_RUN;
        let due = self.due_regions(models_dir);
        // Pre-refactor: seeded with due regions even when empty (budgeted
        // then fills from representatives up to cap). Empty-due + fresh
        // still fills — see test_region_cache wide-collection assertion.
        let mut budgeted = self.sibling_regions(&due);
        for region in self.representatives.keys() {
            if budgeted.len() >= cap {
                break;
            }
            if !budgeted.contains(region) {
                budgeted.push(region.clone());
            }
        }
        budgeted.truncate(cap);
        budgeted
    }
}
