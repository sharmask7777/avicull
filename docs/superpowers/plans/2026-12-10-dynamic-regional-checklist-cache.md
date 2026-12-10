# Dynamic Regional Checklist Cache Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace hand-curated regional checklists with a lazily-fetched, cached, data-driven prior: eBird `spplist` for birds, iNaturalist `species_counts` for non-avians, static JSON as offline fallback, and apply the prior to mammals (fixing Impala/Tibetan-Gazelle-for-Chinkara) without breaking the existing soft-penalty / visual-dominance guardrails.

**Architecture:** Rust owns all network I/O (via `curl`, matching `src/update.rs`) and writes per-region cache files into `models_dir/region_cache/`. `scripts/infer.py` stays offline and overlays those files on the static sets. CLI adds `--update-region-cache`; engine resolves each region once before classification.

**Tech Stack:** Rust (edition 2021, `serde`/`serde_json`, `clap` 4.5), Python 3.10+ (`scripts/infer.py`, pytest).

**Spec:** `docs/superpowers/specs/2026-12-10-dynamic-regional-checklist-cache-design.md`

## Global Constraints

- TTL: **90 days** (`90 * 86400` seconds). iNaturalist radius: **50 km**.
- `--update-region-cache` forces refresh of every region present in the trip; default off.
- Cache dir: `models_dir/region_cache/`; file per region: `{REGION}.json`, schema (minimal — no species counts):
  ```json
  {"region_code":"IN-RJ","taxon_ids":["crseag1","mamm_chinkara1"],"source":"merged","fetched_at_unix_secs":1796872763}
  ```
- `EBIRD_API_KEY` absence → skip birds, print **one hint line per run**, fall back to static.
- iNaturalist iconic taxon ids: Mammalia 40151, Reptilia 26036, Amphibia 20978, Insecta 47158.
- Prior penalty softens to **0.05** for all biological categories (Bird/Mammalia/Reptilia/Amphibia/Insecta) absent from the resolved list; genres (Scenery/Architecture/Portrait/Abstract/No_Subject_Detected) stay 1.0. **No `unwrap`/`panic` in production Rust** (`Cargo.toml` lints deny them); all public functions need rustdoc.
- No new crates. Downloads via `curl` subprocess. No network in tests.
- Cargo tests live only under `tests/test_suite/` (registered in `tests/test_suite/main.rs`). Python tests under `tests/` (`test_infer_*.py`).
- **Full suite must pass before claiming done** — including `tests/test_suite/test_property_invariants.rs` (update binary-set assertion) and `tests/test_infer_guardrails.py`.

## Review Focus

1. **iNaturalist scientific-name mismatch** — e.g. taxonomy has `Panthera tigris tigris`, iNaturalist returns `Panthera tigris`. Expectation: species-level match still hits. *Pinned by test in Task 2.*
2. **No network / offline / `curl` missing** — expect silent fallback to static sets, never a hung or failed organize run. *Pinned by Task 3 test (fetch returns None on failure) and Task 6 manual gate.*
3. **Region present in static list but fetch returns empty** — expect static set preferred/full fallback, not an empty allowlist that penalizes everything. *Pinned by Task 5 test.*
4. **Mammal photo in a region with no cache and no network** — expect neutral prior (1.0), i.e. today's behaviour, never a hard zero. *Pinned by Task 4 test.*
5. **Stale/corrupt cache JSON** — expect ignored and refetched, never a panic. *Pinned by Task 1 test.*

## Task 1: Region cache types + TTL + I/O

**Files:**
- Modify: `src/classifier.rs` (append near `EMBEDDED_REGIONAL_CHECKLISTS`, ~line 257)
- Test: `tests/test_suite/test_region_cache.rs` (new), register in `tests/test_suite/main.rs`

**Interfaces:**
- Produces:
  ```rust
  pub const REGION_CACHE_TTL_SECS: u64 = 90 * 86400;
  pub struct RegionCacheEntry { pub region_code: String, pub taxon_ids: Vec<String>, pub source: String, pub fetched_at_unix_secs: u64 }
  pub fn region_cache_dir(models_dir: &Path) -> PathBuf
  pub fn region_cache_path(models_dir: &Path, region: &str) -> PathBuf
  pub fn is_region_cache_fresh(path: &Path, ttl_secs: u64, now: u64) -> bool
  pub fn load_cached_region(path: &Path) -> Option<RegionCacheEntry>
  pub fn write_region_cache(path: &Path, entry: &RegionCacheEntry) -> anyhow::Result<()>
  ```
- Consumes: nothing.

- [ ] **Step 1: Write the failing tests**

```rust
// tests/test_suite/test_region_cache.rs
use avicull::classifier::*;
use std::path::PathBuf;

#[test]
fn test_cache_fresh_within_ttl_and_stale_after() {
    let dir = tempfile::tempdir().unwrap();
    let path = region_cache_path(dir.path(), "IN-RJ");
    let entry = RegionCacheEntry { region_code: "IN-RJ".into(), taxon_ids: vec!["crseag1".into()], source: "merged".into(), fetched_at_unix_secs: 1_000 };
    write_region_cache(&path, &entry).unwrap();
    assert!(is_region_cache_fresh(&path, 90 * 86400, 1_000 + 10));
    assert!(!is_region_cache_fresh(&path, 90 * 86400, 1_000 + 90 * 86400 + 1));
    let loaded = load_cached_region(&path).unwrap();
    assert_eq!(loaded.taxon_ids, vec!["crseag1".to_string()]);
}

#[test]
fn test_corrupt_cache_is_missing_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = region_cache_path(dir.path(), "IN-RJ");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"{not json").unwrap();
    assert!(load_cached_region(&path).is_none());
    assert!(!is_region_cache_fresh(&path, 90 * 86400, 2_000));
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test --test test_suite -- test_cache_fresh_within_ttl_and_stale_after`
Expected: FAIL (functions not defined)

- [ ] **Step 3: Implement in `src/classifier.rs`**

Minimal types + JSON I/O: `write_region_cache` creates parent dir, serialises with `serde_json::to_string`, writes via temp file + rename (mirror `sync_regional_checklists`). `load_cached_region` returns `None` on any read/parse error. `is_region_cache_fresh` = loaded entry exists AND `now.saturating_sub(fetched) < ttl`.

- [ ] **Step 4: Run tests**

Run: `cargo test --test test_suite -- test_region_cache`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/classifier.rs tests/test_suite/test_region_cache.rs tests/test_suite/main.rs
git commit -m "feat(prior): region cache types, TTL and I/O"
```

## Task 2: Scientific-name → taxon_id mapping (pure)

**Files:**
- Modify: `src/classifier.rs`
- Test: `tests/test_suite/test_region_cache.rs` (extend)

**Interfaces:**
- Produces:
  ```rust
  pub struct TaxonomyRecord { pub taxon_id: String, pub category: String, pub common_name: String, pub scientific_name: String }
  pub fn load_taxonomy_records() -> Vec<TaxonomyRecord>          // from embedded data/taxonomy.json
  pub fn map_scientific_names_to_taxon_ids(names: &[String], taxonomy: &[TaxonomyRecord]) -> Vec<String>
  ```
- Consumes: `TaxonomyRecord` only.

Normalisation: trim, collapse internal whitespace, lowercase. Match on (a) full normalised scientific name, (b) first-two-words genus+species of both sides (handles `Panthera tigris tigris` vs `Panthera tigris`), (c) any entry in `aliases` normalisation is out of scope here — taxonomy records carry `aliases` only in curated file; (b) is the tiger path, (a) the chinkara path.

- [ ] **Step 1: Write failing tests**

```rust
#[test]
fn test_map_scientific_names_handles_subspecies_and_case() {
    let tax = vec![
        TaxonomyRecord { taxon_id: "mamm_chinkara1".into(), category: "Mammalia".into(), common_name: "Chinkara".into(), scientific_name: "Gazella bennettii".into() },
        TaxonomyRecord { taxon_id: "mamm_tiger1".into(), category: "Mammalia".into(), common_name: "Bengal Tiger".into(), scientific_name: "Panthera tigris tigris".into() },
    ];
    let got = map_scientific_names_to_taxon_ids(&["gazella  BENNETTII".into(), "Panthera tigris".into(), "Bogus bogus".into()], &tax);
    assert_eq!(got, vec!["mamm_chinkara1".to_string(), "mamm_tiger1".to_string()]);
}

#[test]
fn test_impala_not_returned_for_rajasthan_names() {
    let tax = load_taxonomy_records();
    let got = map_scientific_names_to_taxon_ids(&["Gazella bennettii".into()], &tax);
    assert!(got.contains(&"mamm_chinkara1".to_string()));
    assert!(!got.contains(&"mamm_impala1".to_string()));
}
```

- [ ] **Step 2: Run, verify fail**

Run: `cargo test --test test_suite -- test_map_scientific_names`
Expected: FAIL (not defined)

- [ ] **Step 3: Implement**

`load_taxonomy_records` parses the embedded `TAXONOMY_JSON` (already `include_str!`ed in `types.rs` — reuse via `crate::types::raw_taxonomy_json()` if exposed; otherwise add the same include here). `map_…` builds a `HashMap<normalised_full, taxon_id>` and a `HashMap<genus_species, taxon_id>`, iterates input names in order, dedupes output preserving first-seen order, returns sorted-unique (sort + dedup) for deterministic cache files.

- [ ] **Step 4: Run, verify pass**

Run: `cargo test --test test_suite -- test_map_scientific_names test_impala_not_returned`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/classifier.rs tests/test_suite/test_region_cache.rs
git commit -m "feat(prior): map iNaturalist scientific names to taxon ids"
```

## Task 3: Network fetchers (curl, injectable failure)

**Files:**
- Modify: `src/classifier.rs`
- Test: `tests/test_suite/test_region_cache.rs` (parser tests only; no live network)

**Interfaces:**
- Produces:
  ```rust
  pub fn parse_ebird_spplist(json_text: &str) -> Vec<String>            // pure
  pub fn parse_inat_species_counts(json_text: &str) -> Vec<String>      // pure; scientific names from results[].taxon.name
  pub fn fetch_url_text(url: &str, extra_headers: &[String], timeout_secs: u32) -> Option<String>
  pub fn fetch_ebird_region_checklist(region: &str, api_key: &str, timeout_secs: u32) -> Option<Vec<String>>
  pub fn fetch_inat_species_names(lat: f64, lng: f64, taxon_id: u32, timeout_secs: u32) -> Vec<String>
  ```
- Consumes: `curl` subprocess (same pattern as `src/update.rs::fetch_latest_release`).

- [ ] **Step 1: Write failing tests (pure parsers)**

```rust
#[test]
fn test_parse_ebird_spplist() {
    assert_eq!(parse_ebird_spplist(r#"["crseag1","brakit1"]"#), vec!["brakit1".to_string(), "crseag1".to_string()]);
    assert!(parse_ebird_spplist("not json").is_empty());
}

#[test]
fn test_parse_inat_species_counts() {
    let body = r#"{"total_results":2,"results":[{"taxon":{"name":"Gazella bennettii"}},{"taxon":{"name":"Panthera tigris"}}]}"#;
    assert_eq!(parse_inat_species_counts(body), vec!["Gazella bennettii".to_string(), "Panthera tigris".to_string()]);
}

#[test]
fn test_fetch_failure_is_none_not_panic() {
    assert!(fetch_ebird_region_checklist("IN-RJ", "", 1).is_none()); // empty key short-circuits
}
```

- [ ] **Step 2: Run, verify fail**

Run: `cargo test --test test_suite -- test_parse_ebird_spplist`
Expected: FAIL (not defined)

- [ ] **Step 3: Implement**

`fetch_url_text`: `curl -sL --max-time <t> -H "User-Agent: avicull" [-H ...] <url>`, stdout → `String`, `None` on any failure. `fetch_ebird_region_checklist`: `None` if `api_key` empty; else GET `https://api.ebird.org/v2/product/spplist/{region}` with `X-eBirdApiToken: {key}` header, parse via `parse_ebird_spplist`. `fetch_inat_species_names`: paginate `per_page=200` while page ≤ ceil(total/200), URL `https://api.inaturalist.org/v1/observations/species_counts?lat={lat}&lng={lng}&radius=50&taxon_id={id}&quality_grade=research&per_page=200&page={n}`; collect names; on any page failure return what was collected so far (empty on first-page failure).

- [ ] **Step 4: Run, verify pass**

Run: `cargo test --test test_suite -- test_parse_`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/classifier.rs tests/test_suite/test_region_cache.rs
git commit -m "feat(prior): eBird spplist + iNaturalist fetchers (curl)"
```

## Task 4: Prior multiplier for all biological categories (Rust)

**Files:**
- Modify: `src/classifier.rs` (`get_regional_prior_multiplier`, `MockSpeciesClassifier::classify_with_region`)
- Modify: `tests/test_suite/test_regional_prior.rs`, `tests/test_suite/test_property_invariants.rs`, `tests/test_suite/test_classifier.rs` (line ~114: unknown-region expectations)
- Test: above files

**Interfaces:**
- Changes `get_regional_prior_multiplier` penalty **0.001 → 0.05**; removes the `mammal*/insect*` prefix exemption.
- New signature (category-aware; existing call sites updated):
  ```rust
  pub fn get_regional_prior_multiplier(
      region_code: Option<&str>, taxon_id: &str,
      category: &AssetCategory,
      checklists: &HashMap<String, HashSet<String>>,
  ) -> f64
  ```
  Returns 1.0 for genres (Scenery/Architecture/Portrait/Abstract/NoSubjectDetected) or missing/unknown region; else 1.0 if listed, 0.05 if a recognised region list exists and taxon absent.
- Consumes: `AssetCategory` (`src/types.rs`), `SpeciesPrediction::category()`.

- [ ] **Step 1: Write/adjust failing tests**

```rust
#[test]
fn test_mammal_prior_applies_in_rj() {
    let mut m = HashMap::new();
    m.insert("IN-RJ".into(), HashSet::from(["mamm_chinkara1".to_string(), "crseag1".to_string()]));
    assert_eq!(get_regional_prior_multiplier(Some("IN-RJ"), "mamm_chinkara1", &AssetCategory::Mammalia, &m), 1.0);
    assert_eq!(get_regional_prior_multiplier(Some("IN-RJ"), "mamm_impala1", &AssetCategory::Mammalia, &m), 0.05);
    assert_eq!(get_regional_prior_multiplier(Some("IN-RJ"), "scen_desert", &AssetCategory::Scenery, &m), 1.0);
}
```
Update `test_property_invariants.rs` binary assertion to `{1.0, 0.05}` and fix all existing call sites in the three test files above.

- [ ] **Step 2: Run, verify fail**

Run: `cargo test --test test_suite -- test_mammal_prior_applies_in_rj`
Expected: FAIL (signature/exemption mismatch)

- [ ] **Step 3: Implement**

In `get_regional_prior_multiplier`: match on category first (genres → 1.0), then region/list membership (0.05). Update `MockSpeciesClassifier::classify_with_region` to pass `pred.category()`. Update `OrtSpeciesClassifier` call site similarly (it classifies bird fallback preds).

- [ ] **Step 4: Run, verify pass**

Run: `cargo test --test test_suite -- test_regional_prior test_property_invariants test_classifier`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/classifier.rs tests/test_suite/test_regional_prior.rs tests/test_suite/test_property_invariants.rs tests/test_suite/test_classifier.rs
git commit -m "feat(prior): apply soft regional prior to mammals and all biota"
```

## Task 5: `ensure_region_checklist` orchestration + static fallback

**Files:**
- Modify: `src/classifier.rs`
- Test: `tests/test_suite/test_region_cache.rs`

**Interfaces:**
- Produces:
  ```rust
  pub fn ensure_region_checklist(
      region: &str, lat: f64, lng: f64, models_dir: &Path,
      force: bool, ttl_secs: u64, ebird_api_key: Option<&str>,
  ) -> RegionCacheEntry
  ```
- Consumes: Tasks 1–3. Loads taxonomy internally via `load_taxonomy_records()`.

Behaviour: fresh cache & !force → load it. Else: birds = eBird (if key) ∪ static[region] birds; non-avians = iNat 4 iconic taxa mapped via taxonomy; union + static non-avian ids; write cache (`source`: `"ebird+inat"` / `"inat"` / `"static"`). **If the fetched union is empty, return static subset with `source="static"` and do not write an empty cache file.** Pure-merge helper `merge_region_sources(static_ids, ebird_ids, inat_ids) -> Vec<String>` extracted for testing.

- [ ] **Step 1: Write failing tests (merge helper)**

```rust
#[test]
fn test_merge_prefers_static_when_fetch_empty() {
    let got = merge_region_sources(&["crseag1".into()], &[], &[]);
    assert_eq!(got, vec!["crseag1".to_string()]);
}

#[test]
fn test_merge_unions_bird_and_mammal_sources() {
    let got = merge_region_sources(&["crseag1".into()], &["brakit1".into()], &["mamm_chinkara1".into()]);
    assert_eq!(got, vec!["brakit1".to_string(), "crseag1".to_string(), "mamm_chinkara1".to_string()]);
}
```

- [ ] **Step 2: Run, verify fail**

Run: `cargo test --test test_suite -- test_merge_`
Expected: FAIL (not defined)

- [ ] **Step 3: Implement**

`merge_region_sources`: BTreeSet union → sorted Vec. `ensure_region_checklist`: as behaviour above; `now` from `SystemTime::now()`; eBird key from arg or `EBIRD_API_KEY` env; iNat fetch only when lat/lng finite and non-zero; write cache only when result non-empty and differs from a plain static echo *or* when fetched-live flag set (so an offline first run doesn't pin a static snapshot for 90 days — mark `source="static"`, and treat `source=="static"` entries as always-stale in `is_region_cache_fresh`).

- [ ] **Step 4: Run, verify pass**

Run: `cargo test --test test_suite -- test_merge_ test_cache_`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/classifier.rs tests/test_suite/test_region_cache.rs
git commit -m "feat(prior): ensure_region_checklist with static fallback"
```

## Task 6: CLI flag + engine wiring + Python overlay

**Files:**
- Modify: `src/types.rs` (`OrganizeArgs` + field; `OrganizeAllArgs` propagation in `src/organizer/batch.rs`), `src/cli.rs` (`impl From<ReclassifyArgs>`), `src/organizer/engine.rs` (`run_organize`: after `resolve_or_prompt_models_dir`, before chunk loop; `build_inference_command` env), `scripts/infer.py` (`load_regional_checklists` overlay; `_rank_category_predictions` gate removal)
- Test: `tests/test_suite/test_region_cache.rs` (flag parse), `tests/test_infer_regional.py`, `tests/test_infer_guardrails.py`

**Interfaces:**
- Produces: `OrganizeArgs.update_region_cache: bool` (`--update-region-cache`); env `AVICULL_REGION_CACHE_DIR` passed to `infer.py`; `infer.py` unions every `*.json` in that dir keyed by `region_code`.
- Consumes: `ensure_region_checklist` (Task 5), `region_cache_dir` (Task 1).

Engine: collect distinct `(region_code, representative lat/lng)` from `bundle_regions` + bundle coords; call `ensure_region_checklist` once per region; if `EBIRD_API_KEY` unset print once: `[avicull] Note: set EBIRD_API_KEY to fetch live eBird regional bird lists; using bundled checklist for birds.` Pass `AVICULL_REGION_CACHE_DIR=<models_dir/region_cache>` in `build_inference_command` envs (add param with default-empty → unset).

Python `load_regional_checklists()`: after static load, if env dir set and exists, glob `*.json`, union `taxon_ids` into `self.regional_checklists[region_code]`, and **invalidate `regional_prior_tensors`** for affected regions (clear dict). `_rank_category_predictions`: drop `target_category == "Bird"` from the prior gate (keep `region_code` non-empty); genres excluded because `get_regional_prior_tensor` returns per-taxon weights and ranking is per-category — scenery/architecture taxa simply won't be in any region list, so guard explicitly: apply prior only when `target_category` in {Bird, Mammalia, Reptilia, Amphibia, Insecta} (compare against `AssetCategory` values, fixing the current `target_category == "Bird"` string/enum ambiguity).

- [ ] **Step 1: Write failing tests**

```rust
#[test]
fn test_update_region_cache_flag_parses() {
    let cli = avicull::cli::Cli::try_parse_from(["avicull", "organize", "--input", ".", "--update-region-cache"]).unwrap();
    // assert the flag reaches OrganizeArgs via From/conversion path used by tests
}
```
```python
def test_region_cache_overlay_unions_mammals(tmp_path, monkeypatch):
    # engine with static IN-RJ missing chinkara; cache dir provides it;
    # prior tensor for mamm_chinkara1 must be 1.0, mamm_impala1 0.05
```
(Reuse the `mock_models_dir` fixture pattern from `tests/test_infer_regional.py`.)

- [ ] **Step 2: Run, verify fail**

Run: `cargo test --test test_suite -- test_update_region_cache_flag_parses && uv run pytest tests/test_infer_regional.py -x -q`
Expected: FAIL (flag/env/overlay missing)

- [ ] **Step 3: Implement** (3 sub-edits: Rust CLI+engine, Python overlay+gate, plumbing fixes in `batch.rs` constructors and every `OrganizeArgs {…}` literal in tests)

- [ ] **Step 4: Run tests**

Run: `cargo test --test test_suite -- test_region_cache && uv run pytest tests/test_infer_regional.py tests/test_infer_guardrails.py -q`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/types.rs src/cli.rs src/organizer/batch.rs src/organizer/engine.rs scripts/infer.py tests/test_suite/test_region_cache.rs tests/test_infer_regional.py
git commit -m "feat(prior): --update-region-cache flag, engine wiring, infer.py overlay"
```

## Task 7: Docs + full verification gate

**Files:**
- Modify: `README.md` (Environment section: `EBIRD_API_KEY`, `AVICULL_REGION_CACHE_DIR` is internal — document flag only), `src/help.rs` if organise flags are listed there
- Test: full suite

- [ ] **Step 1: Docs** — one short paragraph: checklists are fetched lazily (eBird + iNaturalist), cached 90 days under `~/.cache/avicull/models/region_cache/`, `--update-region-cache` refreshes, static file is fallback, `EBIRD_API_KEY` optional.

- [ ] **Step 2: Full gate**

Run: `./scripts/verify.sh`
Expected: PASS (Rust tests incl. `test_suite`, Python pytest + ruff + mypy)

- [ ] **Step 3: Live smoke (manual, not CI)**

Run: `avicull organize --input "/Users/shaleensharma/Pictures/ranthambore 2026" --mode in-place-rename --update-region-cache` on a scratch copy; confirm `region_cache/IN-RJ.json` contains `mamm_chinkara1` and excludes `mamm_impala1`, and reclassified mammal bundles no longer assign Impala/Tibetan Gazelle.

- [ ] **Step 4: Commit**

```bash
git add README.md src/help.rs
git commit -m "docs(prior): document dynamic region cache"
```

## Self-review notes

- **Spec coverage:** TTL 90d (T1/T5), radius 50 km (T3), static fallback (T5), EBIRD hint once (T6), minimal schema (T1), mammal prior (T4+T6), `--update-region-cache` (T6), docs (T7). ✅
- **Known approximation:** `source="static"` entries treated as always-stale — spec asked for "fetched_at" TTL only; this prevents an offline run pinning stale data for 90 days. Flagged here for reviewer.
- **Type consistency:** `RegionCacheEntry`, `ensure_region_checklist`, `merge_region_sources`, `map_scientific_names_to_taxon_ids`, `fetch_ebird_region_checklist`, `fetch_inat_species_names` used identically in T5/T6.
- **Proportion:** 7 tasks, each with its own red→green cycle; no task body transcripts.
