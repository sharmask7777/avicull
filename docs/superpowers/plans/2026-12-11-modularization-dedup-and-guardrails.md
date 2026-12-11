# `avicull` Deterministic Modularization, Deduplication, and Static Guardrails Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:subagent-driven-development` to implement this plan task-by-task, and dispatch `correctness-safety-reviewer`, `rust-readability-reviewer`, and `spec-conformance-reviewer` concurrently after every task per `AGENTS.md` and `REVIEW.md`. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eliminate cross-module duplication, decompose monolithic Rust and Python modules into cohesive subsystems, remediate latent correctness/safety bugs via TDD guardrails first, complete all in-code documentation (`//!`, `///`, LaTeX, Python docstrings), expand static/contract guardrails, and land a clean, CI-green PR.

**Architecture:** Establish shared test fixtures and static architecture guardrails first (Task 1) so every subsequent refactor runs under tight automated contracts. Then refactor bottom-up along dependency layers: pure domain types/geo/location (Tasks 2–3), ML inference & burst consensus (Task 4), SQLite manifest store (Task 5), scanner/storage/WebDAV/CLI runtime (Task 6), organizer pipeline (Task 7), catalog projection & UI template (Task 8), Python pipelines & Rust-Python embedded parity (Task 9), and final rustdoc/coverage/E2E/PR hardening (Task 10).

**Tech Stack:** Rust 2021 (`clap`, `rusqlite`, `serde`, `thiserror`, `walkdir`, `opendal`, `dav-server`, `tokio`, `rayon`, `proptest`), Python >=3.10 via `uv` (`ruff`, `mypy`, `import-linter`, `pytest`, `torch`, `ultralytics`, `open-clip-torch`), Node.js + Playwright (`chromium`), `cargo-deny`, `cargo-llvm-cov`.

**Spec / Canonical Sources:** [`CONCEPTS.md`](../../../CONCEPTS.md), [`CODING_STANDARDS.md`](../../../CODING_STANDARDS.md), [`CONTRIBUTING.md`](../../../CONTRIBUTING.md), [`REVIEW.md`](../../../REVIEW.md), [`AGENTS.md`](../../../AGENTS.md).

---

## Global Constraints

1. **Source Immutability (`CODING_STANDARDS.md`)**: Default `--mode in-place` and `scan` are strictly read-only; never create, move, rename, modify, or unlink source assets or `birds_hierarchy` during read-only operations.
2. **In-Place Rename & Hardlink Parity (`CODING_STANDARDS.md`)**: `--mode in-place-rename` must journal intent in SQLite *before* disk rename; `--mode hierarchy` must use `std::fs::hard_link` and verify `dst_meta.ino() == src_ino`.
3. **Dataless & Traversal Guards (`CODING_STANDARDS.md`)**: Define `SF_DATALESS` (`0x4000_0000`) once; check `is_dataless_file` before opening source media; route every directory walker through `should_skip_dir` skipping `birds_hierarchy`, `avicull_catalog_files`, `.avicull`, `*.photoslibrary`, `@eaDir`, `.*`.
4. **Decoupled View & Single-`<script>` UI Contract (`CODING_STANDARDS.md`)**: `src/catalog/template/` must have zero image-I/O imports, keep `.modal-backdrop` and `.catalog-toast` z-index contracts intact, and emit a single `<script>\n  let CATALOG_DATA` block so existing Node & Playwright tests continue working.
5. **Single-Binary Rust Integration Harness (`CODING_STANDARDS.md`)**: Register all new Rust integration test modules in `tests/test_suite/main.rs` (never standalone `tests/test_*.rs` files).
6. **Rust & Python Toolchain Gates (`Cargo.toml`, `pyproject.toml`)**: Zero `unsafe` outside strictly necessary, audited platform FFI (or eliminate it), zero `.unwrap()` / `panic!` / `todo!` / `redundant_clone` / `cognitive_complexity` lint bypasses in production Rust; Python passes `ruff check .`, `ruff format --check .`, `mypy scripts/`, `lint-imports`, `@dataclass(frozen=True)`/`NamedTuple` purity, and `>= 95%` pytest coverage; Rust maintains `>= 84.1%` lines, `>= 78.6%` regions, `>= 79.8%` functions (`src/main.rs` excluded) and zero `RUSTDOCFLAGS="-D warnings"` warnings.
7. **Standalone Binary Python Embedding (`CODING_STANDARDS.md`)**: Every Python module imported at runtime by `scripts/infer.py` or `scripts/build_taxonomy_embeddings.py` MUST be embedded via `include_str!` and extracted into `~/.cache/avicull/scripts/` by `src/classifier.rs`.
8. **TDD Iron Law**: Every behavioral fix and structural split writes a failing test or static guardrail FIRST (RED), verifies it fails for the expected reason, implements the minimal refactor/fix + complete documentation (GREEN), and runs verification before committing.

## Review Focus

1. **Non-ASCII / Shell Metacharacters / XSS Payloads in Asset Names & Locations**: Filenames or trip/species names containing `</script>`, `"`, `'`, `<img onerror=...>`, `$HOME`, backticks, or `_` / `%` SQL `LIKE` wildcards must never break HTML, execute JS, inject shell commands, or match unrelated SQLite rows.
2. **Partial Failure & Crash Recovery During Multi-File Bundles**: A failed rename, hardlink, or child-manifest import on file 2 of a 3-file `AssetBundle` (`primary + companion + .xmp`) must leave SQLite and disk consistent without orphaned renames, detached sidecars, or deleted parent records.
3. **NaN / Zero-Norm / Empty-Input Degeneracy in Math & ML**: `NaN` or zero-norm vectors in `compute_posterior`, `cosine_similarity`, `select_and_pad_bird_crop`, `haversine_distance_km`, `infer.py` vision embeddings, or `softmax` must never propagate `NaN` into JSON/SQLite or trigger `assert_eq!` panics.
4. **Dataless Cloud Files & Unreadable Subtrees**: Unhydrated `SF_DATALESS` files or `0o000` directories must never be hydrated by eager reads or silently reported as `UpToDate` by directory probes.
5. **Standalone Binary & Working-Directory Independence**: Running `avicull` from outside the repo must extract all required Python helper modules and honor explicit `models_dir/regional_checklists.json` without reading stale repo files or writing into the source tree.

---

## File Structure Map

- **Shared Rust Test Harness & Static Guardrails**: `tests/test_suite/common/mod.rs` (new), `tests/test_suite/main.rs`, `tests/test_suite/test_architecture_contracts.rs`, `tests/test_suite/test_static_architecture_guardrails.rs`, `tests/test_suite/test_rust_python_contracts.rs` (new)
- **Domain, CLI, Geo & Location**: `src/types.rs`, `src/cli.rs`, `src/geo.rs`, `src/dataset.rs`, `src/lib.rs`, `src/location/{mod.rs, coord_parser.rs, gazetteer.rs, path_parser.rs, resolver.rs}`
- **ML & Burst**: `src/classifier/{mod.rs, assets.rs, inat_client.rs, region_cache.rs, posterior.rs, models.rs}` (replacing monolithic `src/classifier.rs`), `src/detector.rs`, `src/burst.rs`
- **SQLite Manifest Store**: `src/db/{mod.rs, schema.rs, bundles.rs, operations.rs, locations.rs, search.rs, rollup.rs, embeddings.rs}` (replacing monolithic `src/db.rs`)
- **Scanner, Storage, Mount & CLI Runtime**: `src/scanner.rs`, `src/scanner/probe.rs`, `src/storage/{mod.rs, local.rs, cloud.rs, cache.rs, network.rs, opendal_backend.rs, preview_extractor.rs, webdav_server.rs, mount_service.rs}`, `src/cli_runtime.rs`, `src/help.rs`, `src/update.rs`, `src/main.rs`
- **Organizer**: `src/organizer/{mod.rs, naming.rs, hardlinks.rs, engine.rs, inference_runner.rs, region_sync.rs, reclassify.rs, batch.rs, chunk.rs, correct.rs, inplace.rs, reconcile.rs}`
- **Catalog**: `src/catalog/{mod.rs, model.rs, paths.rs, previews.rs}`, `src/catalog/template/{mod.rs, styles.css, markup.rs, app.js}` (replacing monolithic `src/catalog/template.rs`)
- **Python & Packaging**: `pyproject.toml`, `scripts/pyproject.toml`, `scripts/verify_python.sh`, `scripts/_shared.py` (new), `scripts/infer.py`, `scripts/build_gazetteer.py`, `scripts/build_taxonomy_embeddings.py`, `scripts/export_models.py`, `scripts/build_inat_vertebrates.py`, `tests/conftest.py`, `tests_python/conftest.py`

---

### Task 1: Shared Test Harness & Static Architecture Guardrails

**Files:**
- Create: `tests/test_suite/common/mod.rs`
- Create: `tests/test_suite/test_rust_python_contracts.rs`
- Modify: `tests/test_suite/main.rs`
- Modify: `tests/test_suite/test_architecture_contracts.rs`
- Modify: `tests/test_suite/test_static_architecture_guardrails.rs`
- Modify: `tests/test_suite/test_catalog.rs`, `test_cli_correct.rs`, `test_cli_e2e.rs`, `test_portable_deserialization.rs`, `test_reconcile_moves.rs`, `test_region_cache.rs`, `test_human_override_preservation.rs`, `test_inplace_no_rename.rs`, `test_inplace_catalog.rs`, `test_render_catalog_cli.rs`, `test_parent_rollup.rs`, `test_fast_reclassify.rs`, `test_incremental_skip.rs`, `test_catalog_portability.rs`, `test_dual_thumbnails.rs`, `test_catalog_html_generation.rs`, `test_catalog_snapshot.rs`, `test_delta_catalog_thumbnail_cache.rs`
- Modify: `pyproject.toml`, `scripts/verify.sh`

**Interfaces:**
- Produces `tests/test_suite/common/mod.rs` helpers:
  - `pub fn copy_models_fixture_to_temp(dest: &Path)`
  - `pub fn setup_fixture_models_dir(dest: &Path)`
  - `pub fn make_test_organize_args(input: PathBuf, output: Option<PathBuf>, models_dir: PathBuf) -> OrganizeArgs`
  - `pub fn make_test_bundle(id: &str, primary: PathBuf) -> AssetBundle`
  - `pub fn make_test_catalog_item(id: &str, species: &str) -> CatalogItem`
  - `pub fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()>`
  - `pub fn extract_catalog_payload(html: &str) -> serde_json::Value`
  - `pub fn run_catalog_js_in_node(html: &str, test_snippet: &str) -> std::process::Output`

- [ ] **Step 1: Write failing static guardrail tests (RED)**
  Add tests in `tests/test_suite/test_architecture_contracts.rs` and `tests/test_suite/test_rust_python_contracts.rs` verifying:
  1. Multi-line `use crate::{...}` and inline `crate::<mod>::` parsing in `parse_crate_imports`, plus `storage` -> `organizer` prohibition and expanded subsystem list (`detector`, `manifest`, `dataset`, `update`, `location/*`).
  2. Every `.rs` file in `src/` starts with a `//!` module header (currently fails on `src/storage/cloud.rs`).
  3. `is_human_reviewed()` usage across all of `src/` (currently fails on `src/catalog/mod.rs` and `src/db.rs` raw `.is_user_override` reads).
  4. `SF_DATALESS` constant appears in at most one file in `src/` (currently fails: `geo.rs` and `storage/local.rs`).
  5. Every `WalkDir::new` in `src/` uses `should_skip_dir` (currently fails on `scanner.rs::discover_child_manifests`).
  6. `AssetCategory` values in `scripts/infer.py` match Rust `AssetCategory` variants (currently fails on `Herpetofauna` and `Unknown`).
  7. `tests/test_suite/test_catalog_snapshot.rs` fails if a snapshot file is missing unless `UPDATE_SNAPSHOTS=1` is set; `test_catalog.rs:3357` writes to `tempdir()` instead of repo `fixtures/`; `test_fast_reclassify.rs:428-435` avoids process-wide `env::set_var`.
- [ ] **Step 2: Run targeted tests to confirm RED failures**
  Run: `cargo test --test test_suite -- test_architecture_contracts test_rust_python_contracts`
  Expected: FAIL on the newly added contract assertions (except the ones deferred to Tasks 2–9, which should be clearly tagged or implemented alongside their task — keep Task 1 focused on: test harness consolidation, fixing `parse_crate_imports`, snapshot missing-file guard, `test_catalog.rs` `tempdir` isolation, `test_fast_reclassify.rs` env race fix, `verify.sh` `AVICULL_NO_UPDATE_CHECK=1`, and `pyproject.toml` `import-linter` updates).
  *Note for implementer*: For static guardrails that check production code fixed in Tasks 2–9 (e.g. `SF_DATALESS` single definition, `is_human_reviewed()` across all `src/`, `src/storage/cloud.rs` `//!`, Rust↔Python `AssetCategory` parity), add them inside each owning task's Step 1 (RED) so `test_suite` stays green at the end of every single task! In Task 1, add the **harness** guardrails + `parse_crate_imports` fix + `import-linter` `build_inat_vertebrates` / `infer` independence contracts + `test_catalog_snapshot.rs` / `test_catalog.rs` / `test_fast_reclassify.rs` fixes + `common/mod.rs` deduplication.
- [ ] **Step 3: Implement `tests/test_suite/common/mod.rs`, update duplicate test suites to use it, harden `parse_crate_imports`, fix `test_catalog_snapshot.rs` / `test_catalog.rs` / `test_fast_reclassify.rs`, update `pyproject.toml` & `scripts/verify.sh`**
- [ ] **Step 4: Run verification**
  Run: `cargo test --test test_suite` and `./scripts/verify_python.sh`
  Expected: PASS across all tests and linters.
- [ ] **Step 5: Commit**
  `git commit -m "test: consolidate shared test harness and harden architecture contracts"`

---

### Task 2: Core Domain Purity & Canonical Safety Primitives (`types.rs`, `cli.rs`, `geo.rs`, `dataset.rs`)

**Files:**
- Modify: `src/types.rs`, `src/cli.rs`, `src/geo.rs`, `src/dataset.rs`, `src/lib.rs`, `src/storage/local.rs`
- Test: `tests/test_suite/test_types.rs`, `test_geo.rs`, `test_dataset_generator.rs`, `test_architecture_contracts.rs`, `test_static_architecture_guardrails.rs`

**Interfaces:**
- Move `OrganizeArgs` and `OrganizeAllArgs` (and extract shared `SharedOrganizeOptions` flattened via `#[command(flatten)]`) from `src/types.rs` to `src/cli.rs`; re-export in `src/lib.rs` if needed by callers while keeping `src/types.rs` free of `clap`.
- Canonical `pub const SF_DATALESS: u32 = 0x4000_0000;` and `pub fn is_dataless_file(path: &Path) -> bool` in `src/types.rs` (or `src/geo.rs` imported by `src/storage/local.rs`).
- Canonical `pub fn write_file_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()>` using `tempfile::NamedTempFile::new_in`.
- Unified single-pass `TaxonomyIndex` (`LazyLock`) in `src/types.rs` replacing triple `TAXONOMY_JSON` parsing.

- [ ] **Step 1: Write failing RED tests**
  - `test_architecture_contracts.rs`: assert `src/types.rs` does not import `clap`; assert `SF_DATALESS` appears in only 1 file across `src/`.
  - `test_types.rs`: assert `SpeciesPrediction { folder_slug: "Unrecognized_Slug", taxon_id: "paisto1", .. }.category() == AssetCategory::Bird`; assert legacy `BundleDecision` JSON with no `classification` and no `assigned_species_slug` does not default to `AssetCategory::Bird`; assert `Classification::from_slug("_foo")` and `Classification::from_db_fields(AssetCategory::Bird, "_foo")` agree.
  - `test_geo.rs`: assert `extract_missing_exif_in_parallel` / `resolve_locations` still extracts EXIF GPS when `capture_timestamp_ms` is `Some(...)`; assert invalid `--locations-file` path returns `Err`; assert `parse_kamadak_dms` / `nom_exif` rejects `|lat| > 90.0`; assert `/Users/leh/Unknown_Trip/IMG_1.JPG` does not match `"Leh"` from OS username path segments.
  - `test_dataset_generator.rs`: assert `src/dataset.rs` contains no hardcoded personal trip names (`ranthambore`, `coorg`, `K Gudi`) and generated `gazetteer.toml` parses cleanly via `geo::load_locations_toml`.
- [ ] **Step 2: Run tests to verify RED**
  Run: `cargo test --test test_suite -- test_types test_geo test_dataset_generator test_architecture_contracts`
  Expected: FAIL on the new assertions.
- [ ] **Step 3: Implement refactor & fixes + fill in complete `//!` and `///` (`# Arguments`, `# Returns`, `# Errors`) docs**
  - Move `OrganizeArgs`/`OrganizeAllArgs` to `src/cli.rs` with `#[command(flatten)]` shared option structs (`ArchiveIoArgs`, `SharedOrganizeOptions`).
  - Consolidate `SF_DATALESS` + `is_dataless_file` and `write_file_atomically`.
  - Fix `SpeciesPrediction::category()`, `BundleDecision::deserialize`, `Classification` helpers, and unify `TAXONOMY_JSON` parsing.
  - Fix `geo.rs` EXIF extraction, bounds validation, error propagation, and clean `dataset.rs` generic fixture generation + TOML keys (`lat`/`lon`).
  - Update `src/lib.rs` `//!` header to list all modules accurately and document all `pub` items in `types.rs`, `cli.rs`, `geo.rs`, `dataset.rs`.
- [ ] **Step 4: Run verification**
  Run: `cargo test --test test_suite -- test_types test_geo test_dataset_generator test_architecture_contracts test_static_architecture_guardrails` and `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`
  Expected: PASS.
- [ ] **Step 5: Commit**
  `git commit -m "refactor(core): isolate pure domain types, deduplicate SF_DATALESS, and fix geo/taxonomy bugs"`

---

### Task 3: Location Parsing, Gazetteer & Precedence Unification (`src/location/*`)

**Files:**
- Modify: `src/location/mod.rs`, `src/location/coord_parser.rs`, `src/location/gazetteer.rs`, `src/location/path_parser.rs`, `src/location/resolver.rs`, `src/geo.rs`
- Test: `tests/test_suite/test_location_precedence.rs`, `test_location_resolver.rs`, `test_path_parser.rs`, `test_gazetteer.rs`, `test_property_invariants.rs`

**Interfaces:**
- Define `pub trait LocationLookup` in `src/location/resolver.rs` implemented for `&ManifestDb` and `CachedLocationMap` so a single `apply_location_precedence_with_lookup(...)` serves both `apply_location_precedence` and `apply_location_precedence_cached`.
- Export canonical `extract_candidate_location_tokens` / `tokenize_location_phrase` from `src/location/path_parser.rs` for `src/geo.rs` to reuse.
- Introduce enums `LocationResolutionSource` / `GazetteerCategory` (or strongly typed helpers) where appropriate while preserving serialized compatibility.

- [ ] **Step 1: Write failing RED tests**
  - `test_location_resolver.rs` / `test_property_invariants.rs`: assert `"-34.1526° S, 77.5771° E"` parses to `(-34.1526, 77.5771)` (no double negation); assert `"34° 75' 0\" N"` and `"-34° -10' 0\" N"` return `None`; assert `"77.5771° E 34.1526° N"` and `"https://www.google.com/maps/@34.1526,77.5771?entry=ttu"` parse cleanly; add `proptest!` over arbitrary strings checking finite bounds and no panics.
  - `test_path_parser.rs`: assert `extract_candidate_location_tokens(Path::new("/Trips/Mt. Abu/IMG_0001.JPG"))` preserves `"mt abu"` (not popped by `.extension().is_some()`); assert `"Sector 10s"` / `"5n"` are not stripped as day ordinals.
  - `test_gazetteer.rs`: assert `haversine_distance_km(0.0, 0.0, 0.0, 180.0)` is finite (`~20015.08`); assert JSON entry missing `lat`/`lon` returns `Err` instead of `(0.0, 0.0)`.
  - `test_location_precedence.rs`: assert `apply_location_precedence` and `apply_location_precedence_cached` produce identical results when `relative_path` has parent `"."` and `directory_locations` contains `"."`.
- [ ] **Step 2: Run tests to verify RED**
  Run: `cargo test --test test_suite -- test_location_ test_path_parser test_gazetteer test_property_invariants`
  Expected: FAIL on new assertions.
- [ ] **Step 3: Refactor `src/location/*` and `src/geo.rs` + complete rustdocs & LaTeX**
  - Deduplicate `coord_parser.rs` Google Maps `@` parsing and fix double-negation, DMS bounds, reversed `E/W N/S`, and `?entry=ttu`.
  - Deduplicate `path_parser.rs` noise lists and `YYYYMMDD` date parser; fix `Mt. Abu` directory extension bug and `is_day` regex/check.
  - Fix `gazetteer.rs` `haversine_distance_km` `.clamp(0.0, 1.0)` and `GazetteerEntryRaw` coordinate validation.
  - Unify `resolver.rs` 4-tier precedence via `LocationLookup` trait, deduplicate interactive/non-interactive prompt+persist branches in `resolve_trip_locations`, unify `geo::resolve_bundle_gazetteer_coords` with `resolver`, and complete `src/location/mod.rs` (`coord_parser` included) + all `# Arguments`/`# Returns`/`# Errors`/LaTeX docs (`haversine_distance_km`, `calculate_trigram_similarity`).
- [ ] **Step 4: Run verification**
  Run: `cargo test --test test_suite -- test_location_ test_path_parser test_gazetteer test_property_invariants test_geo`
  Expected: PASS.
- [ ] **Step 5: Commit**
  `git commit -m "refactor(location): unify precedence trait, fix coordinate/path parsing bugs, and complete docs"`

---

### Task 4: ML Inference & Burst Consensus Hardening (`classifier/`, `detector.rs`, `burst.rs`)

**Files:**
- Replace `src/classifier.rs` with `src/classifier/{mod.rs, assets.rs, inat_client.rs, region_cache.rs, posterior.rs, models.rs}`
- Modify: `src/detector.rs`, `src/burst.rs`
- Test: `tests/test_suite/test_classifier.rs`, `test_detector.rs`, `test_burst.rs`, `test_regional_prior.rs`, `test_region_cache.rs`

**Interfaces:**
- `src/classifier/mod.rs` re-exports all existing public symbols (`TaxonClassifier`, `MockSpeciesClassifier`, `OrtSpeciesClassifier`, `compute_posterior`, `apply_regional_priors`, `resolve_embedded_script_in`, `ensure_region_checklist_outcome`, `RegionRefreshOutcome`, etc.) so callers compile unchanged.
- `compute_posterior(visual_probs: &[f32], geo_weights: &[f32]) -> anyhow::Result<Vec<f32>>` (or length-checked safe return without `assert_eq!` panic).
- `compute_burst_routing_tier(final_conf: f32, det_conf: f32, min_conf: f32, min_detect: f32) -> RoutingTier`.

- [ ] **Step 1: Write failing RED tests**
  - `test_classifier.rs`: test `compute_posterior` with mismatched slice lengths returns error/safe result without panicking, and `NaN` inputs never emit `NaN`; test concurrent multi-threaded `write_region_cache` calls do not fail on `.tmp.{pid}` collisions; test `region_cache_path` rejects `..` traversal; test `fetch_inat_species_names_guarded_checked` stops after 2 consecutive empty pages even after a non-empty page 1.
  - `test_burst.rs`: test `cosine_similarity` with `NaN` elements returns `0.0`; test `smooth_burst_consensus` honors parameterized `min_detect` instead of hardcoded `0.35`/`0.50`; test duplicate `bundle_id` entries are not silently dropped; test `ConfidenceMode::PerFrame` keeps `classification` consistent with `final_confidence`.
  - `test_detector.rs`: test `select_and_pad_bird_crop` ignores detections with `NaN` `bbox_xyxy` and handles `target_size = (0, 0)` safely.
- [ ] **Step 2: Run tests to verify RED**
  Run: `cargo test --test test_suite -- test_classifier test_burst test_detector test_regional_prior test_region_cache`
  Expected: FAIL on the new assertions.
- [ ] **Step 3: Decompose `src/classifier/` and fix `classifier/`, `detector.rs`, `burst.rs` + docs**
  - Split `src/classifier.rs` into `assets.rs`, `inat_client.rs`, `region_cache.rs`, `posterior.rs`, `models.rs`, `mod.rs`.
  - Use `write_file_atomically` (Task 2) in `sync_regional_checklists` and `write_region_cache`; sanitize region keys in `region_cache_path`; fix `page_names.is_empty()` runaway check; avoid holding `INAT_REACHABILITY` mutex during blocking `curl`; fix offline `RegionRefreshOutcome`.
  - Share `apply_regional_priors_and_sort` between `MockSpeciesClassifier` and `OrtSpeciesClassifier`; replace `assert_eq!` with error return and add `NaN` guards in `compute_posterior`, `cosine_similarity`, and `select_and_pad_bird_crop`.
  - Parameterize `compute_burst_routing_tier` with `min_detect` and fix duplicate `bundle_id` / `PerFrame` handling.
  - Fix all inaccurate docs (`square aspect-ratio` -> `15% per-axis padding with resize_exact`, `geo_weight ∈ [0.0, 2.0]`, `Ort*` doc honesty, LaTeX equations on `compute_posterior` and `cosine_similarity`, `# Arguments`/`# Returns`/`# Errors`).
- [ ] **Step 4: Run verification**
  Run: `cargo test --test test_suite -- test_classifier test_burst test_detector test_regional_prior test_region_cache` and `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`
  Expected: PASS.
- [ ] **Step 5: Commit**
  `git commit -m "refactor(ml): modularize classifier, eliminate NaN/panic hazards, and fix burst/cache bugs"`

---

### Task 5: SQLite Manifest Store Modularization & Transaction Safety (`db/`)

**Files:**
- Replace `src/db.rs` with `src/db/{mod.rs, schema.rs, bundles.rs, operations.rs, locations.rs, search.rs, rollup.rs, embeddings.rs}`
- Test: `tests/test_suite/test_db.rs`, `test_db_network_resilience.rs`, `test_classification_db.rs`, `test_architecture_contracts.rs`

**Interfaces:**
- `src/db/mod.rs` preserves `ManifestDb`, `ExistingBundleMap`, `HardlinkOperation`, `PendingFailure`, `ChildSyncRecord`, `DirectorySyncState`, `serialize_embedding_512`, `deserialize_embedding_512`, and all existing public methods.
- Helper `escape_like_pattern(raw: &str) -> String` used with `ESCAPE '\'` in all SQL `LIKE` queries.
- Helper `RoutingTier::as_db_str(&self) -> &'static str` / `RoutingTier::from_db_str(s: &str) -> Self`.

- [ ] **Step 1: Write failing RED tests**
  - `test_db.rs`:
    1. Seed `2024_05_A` and `2024X05_A`; assert `prune_child_records("2024_05_A")` and `count_child_bundles("2024_05_A")` do not match `2024X05_A` (unescaped `_` wildcard bug). Same for `update_hardlink_destination_by_filename` with `DSC_0001.JPG` vs `DSCX0001.JPG` and two `.xmp` files (`IMG.CR2.xmp` vs `IMG.JPG.xmp`).
    2. Seed parent manifest with `trip_a`, then call `import_child_manifest` with a missing/corrupt `child_db_path`; assert existing `trip_a` rows in parent are preserved atomically.
    3. Verify `update_bundle_override_with_category`, `validate_bundle`, `update_bundle_cleansed`, and `insert_bundle_decision` preserve `bundles` ↔ `bundle_decisions` parity atomically and do not overwrite `HumanValidated` state when checking `is_human_reviewed()`.
    4. Verify `rollback_inplace_renames` checks `symlink_metadata` / `source_inode` and does not silently clobber an existing `source_path`.
- [ ] **Step 2: Run tests to verify RED**
  Run: `cargo test --test test_suite -- test_db`
  Expected: FAIL on the newly added SQLite safety tests.
- [ ] **Step 3: Decompose `src/db/` and implement fixes + complete rustdocs**
  - Split `src/db.rs` into `schema.rs`, `bundles.rs`, `operations.rs`, `locations.rs`, `search.rs`, `rollup.rs`, `embeddings.rs`, `mod.rs`.
  - Extract `RoutingTier` DB codec, shared row mappers (`HardlinkOperation`, `ResolvedLocation`, `ChildSyncRecord`), shared `has_column`, and single-predicate `prune_child_records`.
  - Escape all `LIKE` patterns with `ESCAPE '\'`; wrap dual-table mutations and `import_child_manifest` in `unchecked_transaction()` (opening/reading `child_db` BEFORE pruning); remove `let _ =` error swallowing on DML/migrations; surface JSON serialization errors instead of `unwrap_or_default`; fix `is_human_reviewed()` parity in `db.rs` (`1488, 1503, 2850+`); optimize `find_candidate_bundle_entries_by_query` with SQL pre-filtering where safe; fill in all `//!` and `///` (`# Arguments`, `# Returns`, `# Errors`).
- [ ] **Step 4: Run verification**
  Run: `cargo test --test test_suite -- test_db test_db_network_resilience test_classification_db test_architecture_contracts`
  Expected: PASS.
- [ ] **Step 5: Commit**
  `git commit -m "refactor(db): split manifest store into submodules and harden transactions/LIKE escaping"`

---

### Task 6: Scanner, Storage Backends, WebDAV Mount & CLI Runtime

**Files:**
- Modify: `src/scanner.rs`, `src/scanner/probe.rs`, `src/storage/{mod.rs, local.rs, cloud.rs, cache.rs, network.rs, opendal_backend.rs, preview_extractor.rs, webdav_server.rs, mount_service.rs}`, `src/cli_runtime.rs`, `src/help.rs`, `src/update.rs`, `src/main.rs`
- Test: `tests/test_suite/test_scanner.rs`, `test_dav_fs.rs`, `test_mount_lifecycle.rs`, `test_cli_runtime.rs`, `test_cli_mount.rs`, `test_cloud_resilience.rs`, `test_remote_cache.rs`, `test_remote_opendal.rs`, `test_preview_extractor.rs`, `test_help.rs`, `test_update.rs`, `test_architecture_contracts.rs`

**Interfaces:**
- Canonical `storage::retry_io_twice` (shared by `cloud.rs` and `network.rs`).
- Shared TIFF/embedded-JPEG preview helper in `storage::preview_extractor` used by `scanner.rs` (single checked-arithmetic parser).
- `MountService::bind_listener` retains/returns the live `TcpListener` (no drop) and `main.rs` wires `create_dav_handler()`.
- `cli_runtime.rs` delegates catalog/relink business logic cleanly and converts `ReportFormat`/`ModelsAction` to clap `ValueEnum`.

- [ ] **Step 1: Write failing RED tests**
  - `test_cli_runtime.rs`: assert `Commands::Scan` with `output: None` does NOT create `<input>/birds_hierarchy`; assert `Commands::Location(LocationArgs { reclassify: true, .. })` triggers reclassification; assert nested `<root>/trip/sub1/sub2/IMG.JPG` resolves catalog refresh to `<root>/catalog.html`.
  - `test_scanner.rs`: assert `discover_child_manifests` skips `.*` and `birds_hierarchy` via `should_skip_dir`; assert `0o000` unreadable subdir in `probe` surfaces I/O error rather than `Ok(UpToDate)`.
  - `test_dav_fs.rs` & `test_mount_lifecycle.rs`: assert `VirtualDavFile::seek(Start(4))` + `read_bytes(4)` returns bytes `[4..8]`; assert `/catalog.html` `metadata().len() == read_bytes().len()`; assert `MountService` live listener accepts TCP connection + WebDAV `PROPFIND /`.
  - `test_remote_opendal.rs` & `test_update.rs`: assert `sanitize_uri("https://example.com/photos/@trip/a.jpg?X-Amz-Signature=secret")` keeps `@trip`; assert `perform_self_update` catches `PermissionDenied` via `root_cause()`.
  - `test_architecture_contracts.rs`: assert every `WalkDir::new` in `src/` filters with `should_skip_dir` and check `#[allow(unsafe_code)]` audit (strictly scoped only to audited macOS `evict` FFI with null checks + `@autoreleasepool` if `objc` FFI cannot be replaced by safe `brctl`/crate).
- [ ] **Step 2: Run tests to verify RED**
  Run: `cargo test --test test_suite -- test_scanner test_dav_fs test_mount_lifecycle test_cli_runtime test_remote_opendal test_update`
  Expected: FAIL on new assertions.
- [ ] **Step 3: Implement fixes & deduplication + complete rustdocs**
  - Fix `scanner.rs` (`discover_child_manifests` -> `should_skip_dir`, explicit `LEGACY_CATALOG_FILES_DIR`, `scan` skip `create_dir_all` during read-only scan, checked TIFF preview sharing `preview_extractor.rs`, fix doc typo `369-370`) and `probe.rs` (handle `WalkDir` errors, sub-second mtime).
  - Deduplicate `cloud.rs` / `network.rs` retry loop; fix `network.rs` lock-across-I/O & atomic staging; fix `cache.rs` atomic write via `write_file_atomically` (and accurate docs); fix `opendal_backend.rs` authority `@` parsing; harden `cloud.rs` `macos_evict_ubiquitous_item` (`@autoreleasepool` + null checks on all ObjC pointers, add `//!` header & `new` doc, scope `unsafe` tightly instead of `#![allow(unsafe_code)]` if feasible, or document safety contract strictly and update `storage/mod.rs` to remove unnecessary `#![allow(unsafe_code)]`).
  - Fix `webdav_server.rs` (`seek` cursor, `/catalog.html` size, stable mtime, `is_macos_metadata_noise`), `mount_service.rs` (retain `TcpListener` / `serve`), and `main.rs` (`execute_mount` wiring).
  - Fix `cli_runtime.rs`, `update.rs`, and `help.rs` (`HelpTopic::Organize` `--reclassify` override preservation, complete topic list, accurate `update.rs` docs).
- [ ] **Step 4: Run verification**
  Run: `cargo test --test test_suite -- test_scanner test_dav_fs test_mount_lifecycle test_cli_runtime test_cli_mount test_cloud_resilience test_remote_cache test_remote_opendal test_preview_extractor test_help test_update test_architecture_contracts`
  Expected: PASS.
- [ ] **Step 5: Commit**
  `git commit -m "refactor(io): unify storage retries/previews, fix WebDAV seek/listener, scanner read-only scan, and CLI/help docs"`

---

### Task 7: Organizer Subsystem Decomposition & Invariant Fixes (`src/organizer/*`)

**Files:**
- Modify: `src/organizer/{mod.rs, engine.rs, batch.rs, chunk.rs, correct.rs, inplace.rs, reconcile.rs}`
- Create: `src/organizer/{naming.rs, hardlinks.rs, inference_runner.rs, region_sync.rs, reclassify.rs}`
- Test: `tests/test_suite/test_organizer.rs`, `test_inplace_rename.rs`, `test_inplace_no_rename.rs`, `test_multi_category_correct.rs`, `test_cli_correct.rs`, `test_fast_reclassify.rs`, `test_reclassify_unclassified_bundles.rs`, `test_reconcile_moves.rs`, `test_organize_all.rs`, `test_human_override_preservation.rs`, `test_region_cache.rs`, `test_architecture_contracts.rs`

**Interfaces:**
- `src/organizer/naming.rs`: pure stem/compound-ext splitting, slug sanitization, sentinel helpers, category alias normalization, destination path/filename builders.
- `src/organizer/hardlinks.rs`: bundle hardlink materialization (atomic co-suffixing + inode parity assertion + rollback on failure) and `clean_run_*` rollback.
- `src/organizer/region_sync.rs`: `RegionCollection`, `regions_for_bundle`, `bundle_region_code` (single canonical cascade).
- `src/organizer/reclassify.rs`: `should_reclassify_bundle`, `restore_human_reviewed_decision`, `reclassify_from_cached_embeddings` + disk mode sync for `Hierarchy` / `InPlaceRename`.

- [ ] **Step 1: Write failing RED tests**
  - `test_region_cache.rs`: test `RegionCollection::sibling_regions` & `plan` with 2 regions in the same trip folder (`IN-RJ` due, `IN-UT` fresh) plus >15 unrelated regions; assert `IN-UT` is prioritized and no `bundle_id`s appear as region codes.
  - `test_organizer.rs`: test colliding bundles where Bundle B has `DSC_0001.CR2` + `DSC_0001.CR2.xmp`; assert both receive identical `_1` suffix before `.CR2` (`..._1.CR2` and `..._1.CR2.xmp`) and `dst_meta.ino() == src_ino`.
  - `test_inplace_rename.rs`: test rollback / pre-mutation journaling with explicit `bundle_id` so partial failure leaves zero dummy `{stem}_inplace` rows and clean rollback.
  - `test_multi_category_correct.rs` / `test_cli_correct.rs`: test `apply_bundle_validation` rebases moved archives and creates `_No_Bird_Detected` compat symlink; test read-only target dir failure during `apply_bundle_correction_with_category` / `apply_bundle_validation` does NOT mutate SQLite.
  - `test_fast_reclassify.rs`: test `--mode hierarchy --reclassify --reclassify-mode fast --min-confidence 0.99` moves hardlinks on disk into `_Needs_Review/` (and `--mode in-place-rename` renames files to `Needs_Review_...`).
  - `test_organize_all.rs`: test switching `--mode in-place` -> `--mode hierarchy` (and `--update-region-cache`) without `--force` does NOT skip child dirs.
  - `test_reconcile_moves.rs`: test `reconcile_inplace_manual_renames` with `IMG_1_Mallard.JPG`, `IMG_1.CR2.xmp`, `IMG_1.JPG.xmp`, and `IMG_1_edit.JPG` leaves `IMG_1_edit.JPG` untouched and keeps distinct `dest_path`s on both `.xmp` rows; test `reconcile_manual_disk_moves` deduplicates `reconciled_bundle_ids`.
- [ ] **Step 2: Run tests to verify RED**
  Run: `cargo test --test test_suite -- test_region_cache test_organizer test_inplace_rename test_multi_category_correct test_fast_reclassify test_organize_all test_reconcile_moves`
  Expected: FAIL on the new assertions.
- [ ] **Step 3: Decompose `src/organizer/` and implement all fixes + complete rustdocs**
  - Extract `naming.rs`, `hardlinks.rs`, `inference_runner.rs`, `region_sync.rs`, `reclassify.rs`; break up `run_organize` into clean, shallow-nested helper stages (removing `#[allow(clippy::cognitive_complexity)]` and `#[allow(clippy::too_many_arguments)]`).
  - Deduplicate `resolve_manifest_db_path`, RAW preview selection, `restore_human_reviewed_decision`, `ClassifiedBundleItem` construction, `trip_name` extraction, `correct` vs `validate` orchestration, and `reconcile` `WalkDir`/override/catalog-artifact-skip helpers.
  - Fix all 7 organizer bug classes above; remove `std::env::current_exe()` `"test_suite"` check in `correct.rs` (use explicit non-interactive/test parameter or stdin `IsTerminal`).
  - Fill in & fix all `src/organizer/` rustdocs and stale comments (`chunk.rs`, `mod.rs`, `engine.rs`, `inplace.rs`, `batch.rs`, `correct.rs`, `reconcile.rs`).
- [ ] **Step 4: Run verification**
  Run: `cargo test --test test_suite -- test_organizer test_inplace_rename test_inplace_no_rename test_multi_category_correct test_cli_correct test_fast_reclassify test_reclassify_unclassified_bundles test_reconcile_moves test_organize_all test_human_override_preservation test_region_cache test_clean_rollback` and `cargo clippy --all-targets --all-features -- -D warnings`
  Expected: PASS.
- [ ] **Step 5: Commit**
  `git commit -m "refactor(organizer): modularize engine/mod/correct, unify naming/hardlinks, and fix reclassify/journal/reconcile invariants"`

---

### Task 8: Catalog Projection & UI Template Modularization + Security/UX Fixes (`src/catalog/`)

**Files:**
- Modify: `src/catalog/mod.rs`
- Create: `src/catalog/{model.rs, paths.rs, previews.rs}`
- Replace `src/catalog/template.rs` with `src/catalog/template/{mod.rs, styles.css, markup.rs, app.js}` (assembling single `<script>\n  let CATALOG_DATA` without `format!` `{{`/`}}` escaping)
- Modify: `tests/test_suite/test_static_architecture_guardrails.rs` (if scanning `src/catalog/template/` directory instead of single file `template.rs`), `test_catalog.rs`, `test_catalog_html_generation.rs`, `test_dual_thumbnails.rs`, `test_catalog_snapshot.rs`, `tests/e2e/bird_catalog.spec.ts`

**Interfaces:**
- `src/catalog/mod.rs` keeps all public re-exports (`avicull::catalog::*` and `template::render_catalog_html`) intact.
- `src/catalog/previews.rs`: single `find_existing_preview_rel(...)` using `existing_previews` zero-stat fast path, and single `resolve_decodable_image_source(...)` checking `is_dataless_file` before reading.
- `src/catalog/template/mod.rs`: `render_catalog_html(&CatalogPayload) -> String` escaping `</` (`<\/`) and `<!--` (`<\!--`) in JSON payload before embedding in `<script id="catalog-data">`.

- [ ] **Step 1: Write failing RED tests**
  - `test_catalog_html_generation.rs` / `test_catalog.rs` (using `common::run_catalog_js_in_node`):
    1. `openEvictedModal()` adds `'open'` and `closeEvictedModal()` removes `'open'` (matching `.modal-backdrop.open`).
    2. `.catalog-toast` `z-index` > `.modal-backdrop` `z-index`.
    3. `Escape` key closes `reclassifyModal`, `evictedModal`, and `speciesDeepDiveModal`.
    4. `generateEvictedBatchScriptContent(items)` and `openAssetInspector` Copy-All emit real `\n` newlines (zero literal `\\n` sequences).
    5. XSS breakout prevention: `</script><script>alert(1)</script>` in `trip_name`/`assigned_species`/`current_path` does not create extra `</script>` tags; `renderGallery()`, `openAssetInspector()`, and `handleSpeciesAutocomplete()` HTML-escape `<img src=x onerror=...>` and quotes.
    6. Shell quoting: `buildCorrectionAction` and `renderBatchItemBlock` escape `$`, `` ` ``, `"`, `\` across all modes (`hierarchy`, `in-place-rename`, `in-place`).
    7. `renderGallery()` with 0 filtered items still increments `thumbnailBatchToken` and clears `highResUpgradeQueue` / `highResActiveWorkers`.
  - `test_dual_thumbnails.rs`: assert `existing_previews` `HashSet` short-circuits root lookup without disk `stat()` on misses, and child subdirectory path resolution consistently trims leading/trailing `/`.
- [ ] **Step 2: Run tests to verify RED**
  Run: `cargo test --test test_suite -- test_catalog_html_generation test_dual_thumbnails test_catalog`
  Expected: FAIL on the new UI/security/preview assertions.
- [ ] **Step 3: Decompose `src/catalog/` & `src/catalog/template/`, implement all fixes, regenerate fixtures/snapshots, and fill in rustdocs**
  - Split `src/catalog/mod.rs` into `model.rs`, `paths.rs`, `previews.rs`, `mod.rs`; deduplicate preview lookup, RAW decode, `catalog.html` alias, `resolve_manifest_db_path`, `load_species_taxonomy_list`, and `is_human_reviewed()` (`mod.rs:297`!).
  - Split `src/catalog/template.rs` into `template/{mod.rs, styles.css, markup.rs, app.js}` (`include_str!` + clean placeholder replacement, removing `#[allow(clippy::cognitive_complexity)]`); remove `.is-evicted` and dead `IntersectionObserver`; deduplicate JS category lists, location modal controls, subdir tree formatter, command builders, copy/download helpers, and sentinel checks; align JS `sanitizeSlug` & `AssetCategory` with Rust.
  - Fix all 8 XSS/modal/toast/newline/Escape/shell-quoting/pagination-token bugs and atomic `catalog.html` replacement (`tempfile::NamedTempFile::persist` or atomic rename without deleting target first).
  - Update `test_static_architecture_guardrails.rs` (`280-300`, `477-513`) to scan `src/catalog/template/` directory files cleanly; update `src/catalog/mod.rs` header (`bounded pagination`, multi-taxa) and fill all struct field & function rustdocs.
  - Regenerate static HTML fixtures (`cargo run --example generate_fixture_catalog`) and update `tests/fixtures/snapshots/*.snap` intentionally (`UPDATE_SNAPSHOTS=1`).
- [ ] **Step 4: Run verification**
  Run: `cargo test --test test_suite -- test_catalog test_dual_thumbnails test_static_architecture_guardrails` and `npm --prefix tests/e2e test -- --project=chromium`
  Expected: PASS (all 7 Playwright specs green!).
- [ ] **Step 5: Commit**
  `git commit -m "refactor(catalog): modularize catalog/template, harden XSS/shell quoting, and fix modal/preview/toast bugs"`

---

### Task 9: Python Pipelines Modularization, Data Integrity & Embedded Parity

**Files:**
- Create: `scripts/_shared.py`, `tests/conftest.py`, `tests_python/conftest.py`
- Modify: `scripts/infer.py`, `scripts/build_gazetteer.py`, `scripts/build_taxonomy_embeddings.py`, `scripts/export_models.py`, `scripts/build_inat_vertebrates.py`
- Modify: `src/classifier/assets.rs` (embed & extract `scripts/_shared.py` alongside `infer.py` and `build_taxonomy_embeddings.py`)
- Modify: `pyproject.toml`, `scripts/pyproject.toml`, `tests/test_build_gazetteer.py`, `tests/test_infer_guardrails.py`, `tests/test_infer_regional.py`, `tests_python/test_*.py`, `tests/test_suite/test_rust_python_contracts.rs`, `tests/test_suite/test_standalone_inference_resolution.rs`
- Regenerate if needed: `data/gazetteer.json` (and verify `data/taxonomy.json` / `models/taxonomy.json` sync)

**Interfaces:**
- `scripts/_shared.py` (pure, frozen dataclasses/NamedTuples, zero ML runtime imports): `compute_sha256(path: Path) -> str`, `build_artifact_manifest(directory: Path) -> dict[str, dict[str, Any]]`, `sanitize_species_slug(name: str) -> str`, `AssetCategory`, `CANONICAL_CATEGORIES`, `normalize_category(raw: str) -> str`, `CATEGORY_MAPPING`.
- `src/classifier/assets.rs` embeds `scripts/_shared.py` via `include_str!("../../scripts/_shared.py")` and writes it into the same cache directory whenever `infer.py` or `build_taxonomy_embeddings.py` is extracted.

- [ ] **Step 1: Write failing RED tests**
  - `tests_python/test_infer.py` / `tests/test_infer_guardrails.py` / `tests/test_infer_regional.py`:
    1. Zero-norm vision embeddings in `_evaluate_detected_crop` and `_evaluate_non_animal_fallback` never produce `NaN`; `compute_species_embeddings` guards zero-norm; `softmax([])` / `softmax([inf, 1.0])` and `geo_prior_weight < 0` or `NaN` raise `ValueError`.
    2. `detect_and_crop` handles `r.boxes is None` and sub-pixel 0-area crops safely; `AvianInferenceEngine` raises `ValueError` on `len(taxonomy) != species_embeddings.shape[0]`.
    3. `main --batch-file` validates `primary_image` presence and outputs `allow_nan=False` JSON; `process_image` error payloads emit consistent schema (`image_path`, `frame_confidence`, etc.).
    4. `AvianInferenceEngine(models_dir=...)` prioritizes `models_dir/regional_checklists.json` over repo `data/regional_checklists.json`.
    5. `InferencePrediction.to_dict()["folder_slug"]` uses `sanitize_species_slug` rules.
  - `tests/test_build_gazetteer.py` / `tests_python/test_build_taxonomy.py` / `tests_python/test_export_models.py`:
    1. `data/gazetteer.json` has zero duplicate normalized names; `INATURALIST_PLACE_IDS` has unique place IDs per region (`IN-GJ` != `AU-WA`, `US-FL` != `US-CA`).
    2. `build_taxonomy_embeddings.py` curated records match `data/curated_multi_taxa.json` (single source of truth).
    3. `export_models.DEFAULT_TAXONOMY` IDs and categories match `models/taxonomy.json` (`data/taxonomy.json == models/taxonomy.json`).
  - `tests/test_suite/test_rust_python_contracts.rs`:
    1. Rust `AssetCategory` variants match Python `AssetCategory` values (`Herpetofauna` / `Unknown` removed or mapped cleanly).
    2. Every Python helper imported by `infer.py` or `build_taxonomy_embeddings.py` (`_shared`) is extracted by `resolve_embedded_script_in` alongside them (`test_standalone_inference_resolution.rs`).
- [ ] **Step 2: Run tests to verify RED**
  Run: `uv run pytest tests/ tests_python/` and `cargo test --test test_suite -- test_rust_python_contracts test_standalone_inference_resolution`
  Expected: FAIL on the new assertions.
- [ ] **Step 3: Implement `scripts/_shared.py`, refactor Python modules, update `src/classifier/assets.rs` & `pyproject.toml`, deduplicate test fixtures, and complete docstrings**
  - Create `scripts/_shared.py`; update `src/classifier/assets.rs` to embed and extract `_shared.py`; update `pyproject.toml` `[tool.importlinter]` (`_shared` allowed, `build_inat_vertebrates` and `infer` added, `requires-python` unified, `scripts/test_export_mock.py` removed).
  - Refactor `infer.py`: remove dead `compute_iou`/`softmax`/`apply_regional_prior` or fix+use if tested, remove `# ruff: noqa: E402` and `PLR0913` via clean lazy imports / frozen config dataclass, fix checklist precedence, L2 norm epsilon guard, `r.boxes is None`, `Image.open` context manager, `allow_nan=False`, `encoding="utf-8"`, non-global `os.environ` mutation, accurate `11,463` + math docstrings.
  - Refactor `build_gazetteer.py`: remove dead `KARNATAKA_TAXON_IDS`/`RAJASTHAN_TAXON_IDS`, fix duplicate hotspots & colliding `INATURALIST_PLACE_IDS`, replace `assert` with explicit checks, convert mutable tables to tuples/`MappingProxyType`, regenerate `data/gazetteer.json`.
  - Refactor `build_taxonomy_embeddings.py` (load `data/curated_multi_taxa.json` directly instead of 1,545-line duplicate!), `export_models.py` (valid `DEFAULT_TAXONOMY` matching `models/taxonomy.json`, accurate docstrings), and `build_inat_vertebrates.py` (atomic download + timeout + `User-Agent`).
  - Consolidate Python test fixtures into `conftest.py` and remove `sys.path.insert` boilerplate.
- [ ] **Step 4: Run verification**
  Run: `./scripts/verify_python.sh` and `cargo test --test test_suite -- test_rust_python_contracts test_standalone_inference_resolution`
  Expected: PASS (ruff, mypy, import-linter, pytest >= 95% coverage, Rust contracts).
- [ ] **Step 5: Commit**
  `git commit -m "refactor(python): extract shared pure module, fix gazetteer/taxonomy/infer invariants, and enforce Rust-Python parity"`

---

### Task 10: Final Documentation Audit, Additional Guardrails, Full Verification & PR Creation

**Files:**
- Modify: `Cargo.toml` (tighten `missing_docs` / `missing_errors_doc` if clean), `tests/e2e/bird_catalog.spec.ts` (remove inline Python SQLite DDL / `cargo run` fallback in favor of Rust fixture helper), `tests/test_e2e_real_samples.rs` (deduplicate verification loops & query `bundle_decisions`), `scripts/verify.sh` (run all 7 Playwright specs + `AVICULL_NO_UPDATE_CHECK=1`), `.github/workflows/pr_checks.yml` (add Playwright / Node check if appropriate and supported on `macos-15`), any remaining `src/` or `tests/test_suite/` `//!` headers.

- [ ] **Step 1: Audit `Cargo.toml` doc lints & test-suite `//!` headers (RED)**
  Remove `missing_errors_doc = "allow"` in `Cargo.toml` (and enable `missing_docs = "warn"` / `"deny"` in `src/lib.rs` if all `pub` items pass) and add a static test checking `//!` headers across `tests/test_suite/*.rs`.
- [ ] **Step 2: Fill in any remaining rustdoc `# Errors` / `//!` headers until `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` and `cargo clippy --all-targets --all-features -- -D warnings` pass with zero warnings.**
- [ ] **Step 3: Deduplicate `tests/test_e2e_real_samples.rs` & clean up `tests/e2e/bird_catalog.spec.ts` SQLite/cargo-run fallback; ensure `scripts/verify.sh` runs all 7 Playwright specs with `AVICULL_NO_UPDATE_CHECK=1`.**
- [ ] **Step 4: Run full local & pre-push verification gates:**
  1. `cargo run --example generate_fixture_catalog`
  2. `./scripts/verify.sh`
  3. `./.githooks/pre-push` (full 8-step suite + `cargo llvm-cov` blocking thresholds + `test_e2e_real_samples` + `test_mock_directory_structure_e2e`)
  4. `npm --prefix tests/e2e test -- --project=chromium`
- [ ] **Step 5: Run final concurrent `AGENTS.md` review crew (`correctness-safety-reviewer`, `rust-readability-reviewer`, `spec-conformance-reviewer`) on the full branch diff (`git merge-base main HEAD..HEAD`), remediate any findings, re-run `./.githooks/pre-push`, push branch, create PR via `gh pr create`, and verify `gh pr checks --watch` passes 100% green.**
