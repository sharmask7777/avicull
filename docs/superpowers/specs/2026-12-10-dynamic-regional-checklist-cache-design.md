# Dynamic Regional Checklist Cache — Design

- **Date:** 2026-12-10
- **Status:** Proposed (awaiting approval)
- **Module:** `src/classifier.rs`, `scripts/infer.py`, `src/types.rs`, `src/cli.rs`

## Intent

Stop hand-curating `data/regional_checklists.json` so every new trip region works out of the box.

Today the static file has 2 defects, both reproduced in the Ranthambore 2026 run:

1. **Birds:** the only rescue for a misclassified bird is the visual-dominance
   override in `scripts/infer.py:_rank_category_predictions` (line ~814). When
   BioCLIP's top-1 is an out-of-region species with `P_vis ≥ 0.15` and >5× the
   best in-region candidate, its prior is force-set to 1.0. That override
   rescued "Western Capercaillie" (`wescap1`, `vis=0.74, geo=1.0, post=0.99`)
   over any in-region species — the prior mechanism itself created the
   mislabel. The `IN-RJ` list does contain `crseag1` (Crested Serpent-Eagle),
   but the checklist is stale and small (317 taxa), and there is no mechanism
   to refresh it per-region.
2. **Mammals:** the prior is never applied at all. `infer.py` line ~799 gates
   on `target_category == "Bird"`, and Rust `get_regional_prior_multiplier`
   returns 1.0 for any `mammal*`/`insect*` prefix. So Chinkara photo → nearest
   text embedding among 188 mammals → Impala / Tibetan Gazelle, with no
   geographic penalty. The static `IN-RJ` list carries only 5 mammals.

## Goals

- Static `data/regional_checklists.json` remains the **offline fallback**.
- On first classification for a region, fetch the authoritative checklist:
  - **Birds:** eBird `GET /v2/product/spplist/{regionCode}` → taxon IDs,
    cached per region (requires `EBIRD_API_KEY` env var; absent key → skip
    birds, fall back to static).
  - **Non-avians (Mammalia, Reptilia, Amphibia, Insecta):** iNaturalist
    `GET /v1/observations/species_counts?lat=&lng=&radius=50&taxon_id=
    {iconic}&quality_grade=research&per_page=200` (no key; 40151 Mammalia,
    26036 Reptilia, 20978 Amphibia, 47158 Insecta), paginated, filtered to
    taxonomy scientific names, cached per region.
- Cache lives in `~/.cache/avicull/models/region_cache/{REGION}.json` with a
  TTL (default 90 days) and a `source` field (`ebird` | `inat` | `static`).
- `avicull organize --update-region-cache` force-refreshes every region
  present in the trip. Network failures are non-fatal: warn and use static
  fallback.
- The resolved-region metadata (`region_code`, `latitude`, `longitude`)
  is already computed in `engine.rs` and sent per-bundle as `BatchTask.
  region_code` — extend the task to also carry `latitude`/`longitude`
  (already present) so the Python side can key its own cache by region.
- Apply the prior to **all** biological categories (Bird, Mammalia,
  Reptilia, Amphibia, Insecta), not just Bird. Genres (Scenery,
  Architecture, Portrait, Abstract) stay neutral (1.0).
- Keep the visual-dominance override, but only for species proven to be
  *locally present* via either source — never resurrect a species absent
  from both the fetched list and the static fallback when a fetched list
  exists.

## Non-goals

- No change to detection, category gating, burst consensus, or routing
  tiers.
- No live network during `cargo test` (all fetch/parse logic is unit-tested
  against fixtures; the network call is behind an injectable fetcher).
- No new crates (downloads go through `curl`, matching `src/update.rs`;
  JSON parsing via serde_json).
- No pre-fetching of every region in `data/regional_checklists.json`.

## Constraints found in the code

- `scripts/infer.py` loads checklists in `load_regional_checklists()`
  (line 488) from `data/regional_checklists.json` or
  `models_dir/regional_checklists.json`. It is invoked **inside the
  `uv run` subprocess** whose env already sets `HF_HUB_OFFLINE=1`. The
  dynamic fetch must therefore live Rust-side (or in a small helper),
  writing the merged cache into `models_dir`, because the inference
  subprocess is intentionally offline.
- Rust `get_regional_prior_multiplier` (classifier.rs:266) hardcodes the
  mammal/insect exemption and a 0.001 penalty. The Python path uses 0.05.
  These must converge: soft 0.05 penalty everywhere, exemptions only for
  genres.
- `OrganizeArgs` is constructed literally in
  `src/organizer/batch.rs`, `src/cli.rs`, and 5 test files — adding a
  field requires touching all of them, acceptable.
- `should_reclassify_bundle` re-runs when `gps_coords` change, so a newly
  fetched checklist only affects bundles whose region is newly resolved or
  whose cache entry is refreshed; unchanged regions reuse cached decisions
  (existing invariant in CODING_STANDARDS.md).

## Approaches considered

### A. Rust-side fetcher writes merged cache file (chosen)

Rust (`src/classifier.rs`) owns: cache-dir resolution, TTL check, `curl`
fetch (eBird spplist + iNaturalist species_counts), scientific-name →
`taxon_id` matching against the taxonomy loaded from `data/taxonomy.json`,
and writing `region_cache/{REGION}.json` in the **same shape as the static
file** (`{"IN-RJ": ["crseag1", "mamm_chinkara1", ...]}`).

`infer.py` then:
- still loads the static file as its base,
- overlays any `region_cache/*.json` found in `models_dir`,
- drops the `target_category == "Bird"` gate.

`--update-region-cache` forces a refresh; otherwise refresh only when the
cache file is missing or older than the TTL.

*Trade-off:* the matching logic (bug-prone string work) lives in Rust;
Python stays a pure consumer. Fetch works even when the `uv run` env is
offline. Cost: scientific-name normalisation is duplicated in spirit
between the fetcher and `curated_multi_taxa.json` aliases — solved by
matching on normalised scientific names only, with alias fallback.

### B. Python-side fetcher inside `infer.py`

Add urllib fetches to `load_regional_checklists()`. Rejected: the batch
subprocess runs with `HF_HUB_OFFLINE=1` and is launched per chunk; a
network call there risks hangs on NFS/slow links, contradicts the offline
invariant documented in `build_inference_command`, and makes unit tests
need network mocking deep inside the engine. Also `infer.py` cannot see
the resolved `region_code`→coords mapping before the first image.

### C. Ship bigger static lists (regenerate JSON offline)

Generate complete per-region lists at model-build time. Rejected: doesn't
fix the "every new region" problem, bloats the binary payload, and goes
stale. The static file must shrink to a fallback, not grow.

## Design (Approach A)

### New Rust module surface (`src/classifier.rs`)

```rust
pub struct RegionCacheEntry {
    pub region_code: String,
    pub taxon_ids: Vec<String>,       // sorted, deduped
    pub source: String,                // "ebird" | "inat" | "static" | "merged"
    pub fetched_at_unix_secs: u64,
}

pub fn region_cache_dir(models_dir: &Path) -> PathBuf;          // models_dir/region_cache
pub fn region_cache_path(models_dir: &Path, region: &str) -> PathBuf;
pub fn is_region_cache_fresh(path: &Path, ttl_secs: u64, now: u64) -> bool;
pub fn load_cached_region(path: &Path) -> Option<RegionCacheEntry>;
pub fn write_region_cache(path: &Path, entry: &RegionCacheEntry) -> Result<()>;

/// Fetches eBird species list. Returns None if EBIRD_API_KEY unset or HTTP fails.
pub fn fetch_ebird_region_checklist(region: &str, timeout_secs: u32) -> Option<Vec<String>>;

/// Fetches iNaturalist species for a centre + iconic taxon; returns scientific names.
pub fn fetch_inat_species_names(lat: f64, lng: f64, taxon_id: u32, timeout_secs: u32)
    -> Vec<String>;

/// Pure mapping (unit-testable): iNat scientific names -> taxonomy taxon_ids.
pub fn map_scientific_names_to_taxon_ids(
    names: &[String], taxonomy: &[TaxonomyRecord],
) -> Vec<String>;

/// Orchestration: resolve region -> cache file (fetch if stale/missing/forced).
pub fn ensure_region_checklist(
    region: &str, lat: f64, lng: f64, models_dir: &Path,
    taxonomy: &[TaxonomyRecord], force: bool, ttl_secs: u64,
) -> RegionCacheEntry;   // falls back to static subset on any failure
```

`TaxonomyRecord` — a small deserialisable view of `data/taxonomy.json`
(`taxon_id`, `common_name`, `scientific_name`, `category`), reusing the
parse already done elsewhere in `types.rs`.

### CLI

`OrganizeArgs` gains `update_region_cache: bool` (`--update-region-cache`,
default false). `organize-all` propagates it to children. Engine calls
`ensure_region_checklist` once per distinct resolved region (from
`bundle_regions` + `gps_coords`) **before** the first classification chunk,
after `resolve_or_prompt_models_dir`, and passes the resulting cache dir
into `build_inference_command` via env `AVICULL_REGION_CACHE_DIR` (the
subprocess stays offline; it only reads files).

`infer.py`:
- `load_regional_checklists()` overlays `os.environ["AVICULL_REGION_CACHE_DIR"]/*.json`
  on top of the static sets (union).
- `_rank_category_predictions`: apply prior for Bird/Mammalia/Reptilia/
  Amphibia/Insecta; remove the `target_category == "Bird"` gate.
- Rust `get_regional_prior_multiplier`: drop the prefix exemption; penalty
  becomes 0.05 for non-listed biological taxa; genres keep 1.0. Category
  exemption test uses the passed category where available (mock path);
  the taxon-id-prefix heuristic is replaced by taxonomy lookup.

### Guardrails (existing tests to update/extend)

- `tests/test_suite/test_regional_prior.rs`: mammal in-region → 1.0, mammal
  out-of-region → 0.05; chinkara-in-IN-RJ fixture.
- `tests/test_property_invariants.rs`: multiplier ∈ {1.0, 0.05}.
- `tests/test_infer_guardrails.py` / `test_infer_regional.py`: prior tensor
  applied to Mammalia; region_cache overlay merge.
- New `tests/test_suite/test_region_cache.rs`: TTL freshness, cache
  write/read round-trip, scientific-name mapping (incl. alias + casefold),
  static fallback when fetch fails, `--update-region-cache` flag parsing.

### Verification

```bash
cargo test --test test_suite -- test_regional_prior
cargo test --test test_suite -- test_region_cache
uv run pytest tests/test_infer_regional.py tests/test_infer_guardrails.py -q
./scripts/verify.sh   # full gate before claiming done
```

Plus a live smoke check: run `avicull organize` on the Ranthambore folder
with a chinkara/mammal image and confirm the rendered catalog no longer
shows Impala/Tibetan Gazelle for IN-RJ mammals (manual, network-dependent;
not part of CI).

## Left to builder

- Exact TTL value (proposed 90 days) and iNaturalist radius (proposed 50 km
  — matches the 40-species Ranthambore result verified live).
- Whether `EBIRD_API_KEY` absence should print a one-line hint once per run.
- Whether the cache file should also record the fetched species counts
  (useful for debugging; keep minimal if it complicates the schema).

## Approval

Awaiting your approval of this design before implementation begins.
