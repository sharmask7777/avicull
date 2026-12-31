# `avicull` GPUI Desktop App & Shared-Core Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver a polished, fast, low-memory native macOS GPUI desktop app (`avicull_gui`) powered 100% by the shared `avicull` library core, with full active CLI parity, instant implicit SQLite/disk curation (including consistent parent-rollup write-through for both CLI and GUI), statically enforced pure-UI boundaries, shift-left CI tests, and a final multimodal UAT.

**Architecture:** All functional/domain logic — including parent-rollup write-through, catalog snapshot filtering/sorting/tally/burst, debounced HTML sync, undo snapshot reversal, preview byte resolution (`SF_DATALESS`-safe), taxonomy search, command descriptors (`clap`-derived), `preview_reclassify`, and `hydrate_dataless_files` — lives exclusively in the root `avicull` crate and is shared identically by `src/cli_runtime.rs` and `avicull_gui`. The standalone `avicull_gui/` Cargo workspace contains strictly UI-specific code (GPUI views, layout, theme tokens, keybindings, scroll virtualization, decoded GPU texture LRU cache, and tiny prefs JSON), statically enforced via `scripts/assert_gui_ui_only.py` and `avicull_gui/clippy.toml`.

**Tech Stack:** Rust (`rustc 1.100.0` / stable), `avicull` library (`rusqlite`, `clap`, `image`, `webp`, `chrono`, `serde`), `gpui` (separate workspace under `avicull_gui/`, macOS Apple Silicon / Metal), Python stdlib CI guardrails, GitHub Actions `macos-15`.

**Spec:** [2026-12-31-gpui-desktop-app-design.md](../specs/2026-12-31-gpui-desktop-app-design.md)  
**Tracked Follow-Ups:** [#115](https://github.com/sharmask7777/avicull/issues/115) (`mount`/`unmount` deferred), [#116](https://github.com/sharmask7777/avicull/issues/116) (`update` check-only in v1)

## Global Constraints

- Root crate `Cargo.toml` lints: `unsafe_code = "deny"`, `clippy::all/pedantic = "deny"`, `unwrap_used = "deny"`, `panic = "deny"`, `todo = "deny"`, `redundant_clone = "deny"`, `cognitive_complexity = "deny"`.
- Root crate normal dependencies remain untouched (`scripts/assert_crate_module_edges.py` `FROZEN` set).
- Root crate public API changes MUST regenerate `ci/lint/public-api/lib.public-api.txt` in the same commit using `RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss > ci/lint/public-api/lib.public-api.txt`.
- Human-review checks in `src/organizer/` MUST use `BundleDecision::is_human_reviewed()` (enforced by `avicull_hir`).
- Default `--mode in-place` never modifies, moves, renames, or unlinks source files.
- Traversal strictly skips `birds_hierarchy`, `avicull_catalog_files`, `.avicull`, `*.photoslibrary`, `@eaDir`, and `.*`; never eagerly opens Darwin `SF_DATALESS` (`0x40000000`) files.
- `avicull_gui/` MUST NOT contain SQL, business logic, or direct archive `std::fs` mutations (enforced by `scripts/assert_gui_ui_only.py` and `avicull_gui/clippy.toml`).
- `avicull_gui` MUST NEVER invoke `avicull::update::perform_self_update(false)`.
- `mount`/`unmount` are deferred in v1 ([#115](https://github.com/sharmask7777/avicull/issues/115)); `update` is check-only in v1 ([#116](https://github.com/sharmask7777/avicull/issues/116)).
- Register all root Rust integration tests in `tests/test_suite/main.rs`.
- Target platform: macOS Apple Silicon (`macos-15` CI runner).
- Pre-completion review: run concurrent `correctness-safety-reviewer`, `rust-readability-reviewer`, and `spec-conformance-reviewer` subagents before finishing.

## Review Focus

1. **Parent rollup write-through when the child directory was moved or its `manifest_path` in `parent_child_sync` is stale/missing:** must fail cleanly without mutating the parent DB or silently dropping edits (tested in Task 4).
2. **Double-undo or out-of-order undo after a file is renamed on disk externally (`in-place-rename` / `hierarchy`):** undo must verify the current expected path/inode before restoring and surface a clear error instead of clobbering an unrelated file (tested in Task 4).
3. **`preview_reclassify` / `Review Diff` triggered on a bundle that lacks a 512-d embedding or is `is_human_reviewed()`:** rows without embeddings are skipped cleanly (flagged `missing_embedding`), and human-reviewed rows are marked preserved rather than proposed for overwrite (tested in Task 3).
4. **Rapid `V` / `1` / `C` curation across 20+ items with debounced `catalog.html` sync while user hits `Open HTML ↗` or quits:** pending dirty flush must run synchronously before opening/exiting so `catalog.html` never shows stale state (tested in Task 5 & Task 8).
5. **Ambiguous bare filename or corrupt/truncated preview WebP on disk:** `resolve_preview_bytes` must fall back cleanly to companion/placeholder without panicking or stalling the UI, and `correct` must never block on stdin waiting for user disambiguation (tested in Task 4 & Task 5).

---

## File Map

| Area | Files | Responsibility |
|---|---|---|
| Static Guardrails | `scripts/assert_gui_ui_only.py`, `avicull_gui/clippy.toml` | Enforce pure-UI dependency allowlist and disallow archive `std::fs` mutations / arbitrary `Command::new` |
| Shared Core Hooks | `src/types.rs`, `src/update.rs`, `src/cli.rs`, `src/cli_runtime.rs`, `src/storage/cloud.rs` | `ProgressEvent`/`ProgressSink`/`CancelToken`, read-only update check, `reclassify --db` fix, `hydrate_dataless_files` |
| Shared DB Reads | `src/db/mod.rs`, `src/db/bundles.rs`, `src/db/locations.rs`, `src/db/operations.rs`, `src/db/rollup.rs` | Lightweight bundle snapshot (no 512-d embeddings), `list_runs`, `list_*_locations`, parent-child ownership lookup |
| Shared Reclassify Preview | `src/organizer/engine.rs`, `src/organizer/reclassify.rs` | Fix `dry_run` DB mutation bug; add non-mutating `preview_reclassify` |
| Shared Rollup Write-Through & Undo | `src/organizer/correct.rs`, `src/organizer/rollup_sync.rs`, `src/cli_runtime.rs` | Child-first write-through for `correct`/`validate`/`location` (CLI + GUI), rollback-on-partial-failure, undo snapshots & reversal, `refresh_catalog: bool`, `no_prompt: bool` |
| Shared App-Core Services | `src/catalog/service.rs`, `src/catalog/previews.rs`, `src/organizer/taxonomy_search.rs`, `src/cli_descriptors.rs` | Filter/sort/tally/burst index, debounced HTML sync coordinator, `SF_DATALESS`-safe `resolve_preview_bytes`, fuzzy taxonomy search, `clap`-derived command descriptors & CLI preview formatter |
| Pure-UI Workspace | `avicull_gui/Cargo.toml`, `avicull_gui/src/main.rs`, `avicull_gui/src/theme.rs`, `avicull_gui/src/prefs.rs`, `avicull_gui/src/os_open.rs`, `avicull_gui/src/texture_cache.rs` | GPUI bootstrap, Light/Dark tokens, tiny UI prefs JSON, isolated `open`/`open -R` helper, bounded GPU LRU cache with viewport cancellation |
| Pure-UI Views | `avicull_gui/src/app.rs`, `avicull_gui/src/sidebar.rs`, `avicull_gui/src/catalog_grid.rs`, `avicull_gui/src/inspector.rs`, `avicull_gui/src/loupe.rs`, `avicull_gui/src/palette.rs`, `avicull_gui/src/secondary_views.rs`, `avicull_gui/src/action_sheet.rs`, `avicull_gui/src/help_view.rs` | Hybrid A+C workspace, virtualized grid, rapid curation inspector, Loupe, `⌘K` palette, Species Tally, Review Diff, Locations, Evicted Files, descriptor-driven Action Sheets, Help Guide |
| CI & Packaging | `.github/workflows/pr_checks.yml`, `scripts/bundle_gui_app.sh` | `avicull-gui` macOS-15 CI job, `Avicull.app` bundler |
| Tests | `tests/test_suite/test_gui_core_*.rs`, `avicull_gui/tests/*.rs` | Root core/CLI integration tests + headless `#[gpui::test]` UI integration suite |

---

### Task 1: Pure-UI Guardrail Script & `avicull_gui/` Workspace Scaffold

**Files:**
- Create: `scripts/assert_gui_ui_only.py`
- Create: `avicull_gui/Cargo.toml`
- Create: `avicull_gui/clippy.toml`
- Create: `avicull_gui/src/main.rs`
- Test: `tests_python/test_assert_gui_ui_only.py`

**Interfaces:**
- Produces:
  - `scripts/assert_gui_ui_only.py` (CLI exit 0 when `avicull_gui/Cargo.toml` deps are subset of `ALLOWED_GUI_DEPS`; exit 1 printing offending crates)
  - `avicull_gui/clippy.toml` denying `std::fs::rename`, `std::fs::hard_link`, `std::fs::remove_file`, `std::fs::remove_dir`, `std::fs::remove_dir_all`, `std::fs::copy`, `std::process::Command::new`, and `rusqlite::Connection`
  - Building `avicull_gui` binary crate with `avicull = { path = ".." }` and a pinned `gpui` version compatible with `rustc 1.100.0` (verify exact available version during Step 3)

- [ ] **Step 1: Write failing Python tests for `assert_gui_ui_only.py`**

In `tests_python/test_assert_gui_ui_only.py`, test:
- `test_allowed_ui_deps_pass`: manifest with `["gpui", "avicull", "anyhow", "serde", "serde_json", "image"]` exits 0.
- `test_forbidden_functional_dep_fails`: manifest adding `"rusqlite"` or `"walkdir"` or `"rayon"` or `"clap"` exits 1 and names the crate in stderr.
- `test_missing_manifest_exits_2`: nonexistent path exits 2.

- [ ] **Step 2: Run Python test to confirm failure**

Run: `uv run pytest tests_python/test_assert_gui_ui_only.py -v`
Expected: FAIL (script not found).

- [ ] **Step 3: Implement `scripts/assert_gui_ui_only.py`, `avicull_gui/Cargo.toml`, `avicull_gui/clippy.toml`, and minimal `avicull_gui/src/main.rs`**

- `scripts/assert_gui_ui_only.py`: stdlib-only (mirrors `scripts/assert_crate_module_edges.py`), accepts optional `--manifest-path` (default `avicull_gui/Cargo.toml`), runs `cargo metadata --format-version 1 --no-deps`, enforces `declared_normal_deps <= ALLOWED_GUI_DEPS`. Explicitly document forbidden crates (`rusqlite`, `walkdir`, `blake3`, `nom-exif`, `kamadak-exif`, `rayon`, `opendal`, `dav-server`, `webp`, `toml`, `clap`, `tokio`).
- `avicull_gui/Cargo.toml`: standalone `[workspace]` with `avicull = { path = ".." }`, `gpui` (select latest crates.io release or pinned git rev that compiles cleanly on `rustc 1.100.0` / macOS Apple Silicon), `anyhow`, `serde`, `serde_json`, `image` (default-features = false, jpeg/png/webp solely for RGBA pixel decoding of bytes returned by `avicull`). Add `[lints.clippy]` enabling `disallowed_methods = "deny"` and `disallowed_types = "deny"`.
- `avicull_gui/clippy.toml`: deny `std::fs::rename`, `std::fs::hard_link`, `std::fs::remove_file`, `std::fs::remove_dir`, `std::fs::remove_dir_all`, `std::fs::copy`, `std::process::Command::new`.
- `avicull_gui/src/main.rs`: minimal empty GPUI window with title `"avicull"` proving toolchain + Metal link works cleanly.

- [ ] **Step 4: Verify script, tests, clippy, and build**

Run:
```bash
uv run pytest tests_python/test_assert_gui_ui_only.py -v && \
python3 scripts/assert_gui_ui_only.py && \
(cd avicull_gui && cargo clippy --all-targets -- -D warnings && cargo test)
```
Expected: all PASS, zero warnings.

- [ ] **Step 5: Commit**

```bash
git add scripts/assert_gui_ui_only.py tests_python/test_assert_gui_ui_only.py avicull_gui/
git commit -m "chore(gui): scaffold pure-UI avicull_gui workspace with static guardrails"
```

---

### Task 2: Shared Control Primitives, Read-Only Update Check, `reclassify --db` Fix, Cloud Hydration & Lightweight DB Reads

**Files:**
- Modify: `src/types.rs`
- Modify: `src/update.rs`
- Modify: `src/cli.rs`
- Modify: `src/cli_runtime.rs`
- Modify: `src/storage/cloud.rs`
- Modify: `src/db/mod.rs`
- Modify: `src/db/bundles.rs`
- Modify: `src/db/locations.rs`
- Modify: `src/db/operations.rs`
- Modify: `src/db/rollup.rs`
- Test: `tests/test_suite/test_gui_core_hooks.rs` (register in `tests/test_suite/main.rs`)

**Interfaces:**
- Produces:
  - `avicull::types::{ProgressEvent, ProgressSink, CancelToken}`:
    - `ProgressEvent { pub stage: String, pub current: usize, pub total: Option<usize>, pub message: String, pub is_warning: bool }`
    - `pub type ProgressSink = std::sync::Arc<dyn Fn(&ProgressEvent) + Send + Sync>;`
    - `CancelToken` wrapping `Arc<AtomicBool>` with `new()`, `cancel()`, `is_cancelled() -> bool`
  - `avicull::update::check_latest_release_readonly(current_version: &str) -> Result<UpdateCheckResult>` (never calls `atomic_replace_binary` or writes binary paths)
  - `avicull::cli_runtime::resolve_reclassify_paths(args: &ReclassifyArgs) -> (PathBuf, Option<PathBuf>)` (preserves explicit `--db` by resolving its operating root & passing DB cleanly into `run_organize_with_options`)
  - `avicull::storage::cloud::hydrate_dataless_files(paths: &[PathBuf], progress: Option<&ProgressSink>, cancel: Option<&CancelToken>) -> Result<HydrationStats>`
  - `ManifestDb::get_all_bundles_lightweight(&self, run_id: Option<&str>) -> Result<Vec<(BundleDecision, AssetBundle)>>` (omits `visual_embedding` BLOB column from SQL SELECT)
  - `ManifestDb::list_runs(&self) -> Result<Vec<RunSummary>>` (`run_id`, `started_at`, `completed_at`, `mode`, `dry_run`, `bundle_count`, `op_count`)
  - `ManifestDb::list_directory_location_entries(&self) -> Result<Vec<(String, ResolvedLocation)>>`
  - `ManifestDb::list_bundle_location_entries(&self) -> Result<Vec<(String, ResolvedLocation)>>`
  - `ManifestDb::get_child_sync_records(&self) -> Result<Vec<ChildSyncRecord>>`
  - `ManifestDb::find_owning_child_for_bundle(&self, bundle: &AssetBundle) -> Result<Option<ChildSyncRecord>>`

- [ ] **Step 1: Write failing tests in `tests/test_suite/test_gui_core_hooks.rs`**

Cover:
- `test_cancel_token_propagates_across_clones`: `cancel()` flips `is_cancelled()` on cloned handle.
- `test_list_runs_returns_counts_and_mode`: two runs recorded, verifies order, `mode`, `bundle_count`, `op_count`.
- `test_get_all_bundles_lightweight_matches_decisions_without_blob`: verifies identical `(BundleDecision, AssetBundle)` fields for rows carrying 512-d embeddings.
- `test_find_owning_child_for_bundle_matches_nested_subdir`: parent DB with imported child `2026_Leh` resolves `2026_Leh/day1/IMG_001.ARW` to `2026_Leh`.
- `test_hydrate_dataless_files_respects_cancel_token`: pre-cancelled token stops immediately with `stats.cancelled == true` and zero reads; normal local temp file increments `hydrated`.
- `test_reclassify_preserves_explicit_db_path`: `ReclassifyArgs` with explicit `--db /tmp/.../manifest.sqlite` resolves that DB instead of silently defaulting to `in-place` input path.
- `test_check_latest_release_readonly_does_not_touch_executable`: unit test verifying `UpdateCheckResult` parsing for newer vs equal vs invalid semver without invoking filesystem replacement.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --test test_suite -- test_gui_core_hooks`
Expected: FAIL (missing types/methods).

- [ ] **Step 3: Implement minimal additive primitives and DB reads across the listed files**

Keep existing CLI entry points (`perform_self_update`, `get_all_bundles`, `run_command`) 100% backwards compatible. Follow `missing_errors_doc = "deny"` and `unsafe_code = "deny"`.

- [ ] **Step 4: Run tests and clippy on root crate**

Run: `cargo test --test test_suite -- test_gui_core_hooks && cargo clippy --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ tests/test_suite/main.rs tests/test_suite/test_gui_core_hooks.rs
git commit -m "feat(core): add progress/cancel tokens, lightweight DB reads, hydration, and reclassify --db fix"
```

---

### Task 3: Non-Mutating `preview_reclassify` & `dry_run` Immutability Fix

**Files:**
- Modify: `src/organizer/engine.rs` (`reclassify_from_cached_embeddings` around lines 1895–1965)
- Modify: `src/organizer/reclassify.rs`
- Modify: `src/organizer/mod.rs` (re-export `ReclassifyDiffRow`, `preview_reclassify`)
- Test: `tests/test_suite/test_preview_reclassify.rs` (register in `tests/test_suite/main.rs`)

**Interfaces:**
- Consumes: `ManifestDb`, `OrganizeArgs`, `BundleDecision::is_human_reviewed()`
- Produces:
  - `pub struct ReclassifyDiffRow { pub bundle_id: String, pub original_stem: String, pub relative_path: Option<String>, pub current_category: AssetCategory, pub current_species_slug: String, pub current_tier: RoutingTier, pub current_confidence: f32, pub proposed_category: AssetCategory, pub proposed_species_slug: String, pub proposed_tier: RoutingTier, pub proposed_confidence: f32, pub is_human_reviewed: bool, pub missing_embedding: bool, pub changed: bool }`
  - `pub fn preview_reclassify(db: &ManifestDb, operating_root: &Path, args: &OrganizeArgs) -> Result<Vec<ReclassifyDiffRow>>`
  - Fixed `reclassify_from_cached_embeddings`: skips `db.insert_bundle_decision` and catalog regeneration when `args.dry_run == true`.

- [ ] **Step 1: Write failing tests in `tests/test_suite/test_preview_reclassify.rs`**

Cover:
- `test_reclassify_dry_run_makes_zero_db_writes`: snapshot `bundles` + `bundle_decisions` before and after `dry_run = true`; assert byte-equal decisions & no new rows.
- `test_preview_reclassify_reports_changes_without_mutating_db`: change directory location prior on fixture with 512-d embeddings; assert `preview_reclassify` returns `changed == true` row while DB still holds original species.
- `test_preview_reclassify_preserves_human_reviewed_and_flags_missing_embedding` (Review Focus #3): one `HumanCorrected` row keeps `is_human_reviewed == true` and `changed == false`; one row without a 512-d embedding returns `missing_embedding == true` and `changed == false`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --test test_suite -- test_preview_reclassify`
Expected: FAIL.

- [ ] **Step 3: Implement `dry_run` guard and `preview_reclassify` in `src/organizer/engine.rs` & `src/organizer/reclassify.rs`**

Factor the embedding re-scoring loop into a pure scoring helper called by both `reclassify_from_cached_embeddings` and `preview_reclassify` so predictions can never diverge. Use `BundleDecision::is_human_reviewed()` (enforced by `avicull_hir`).

- [ ] **Step 4: Run tests + `avicull_hir` dylint**

Run: `cargo test --test test_suite -- test_preview_reclassify && cargo dylint --path avicull_lints/avicull_hir -- --lib --bins`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/organizer/ tests/test_suite/main.rs tests/test_suite/test_preview_reclassify.rs
git commit -m "fix(reclassify): prevent dry_run DB writes and add non-mutating preview_reclassify"
```

---

### Task 4: Parent Rollup Write-Through (Fixes CLI & GUI), Deferred HTML, Non-Interactive Guard & Undo Snapshots

**Files:**
- Create: `src/organizer/rollup_sync.rs`
- Modify: `src/organizer/mod.rs`
- Modify: `src/organizer/correct.rs`
- Modify: `src/cli_runtime.rs`
- Test: `tests/test_suite/test_rollup_write_through.rs` (register in `tests/test_suite/main.rs`)

**Interfaces:**
- Consumes: `ManifestDb::find_owning_child_for_bundle`, `ManifestDb::get_child_sync_records`, `BundleDecision::is_human_reviewed()`
- Produces:
  - `pub struct EditOptions { pub no_prompt: bool, pub refresh_catalog: bool, pub propagate_burst: bool }`
  - `pub struct BundleUndoEntry { pub bundle_id: String, pub previous_decision: BundleDecision, pub previous_category: String, pub previous_species_slug: String, pub previous_primary_path: PathBuf, pub new_primary_path: PathBuf, pub new_primary_inode: u64, pub child_manifest_path: Option<PathBuf>, pub child_operating_root: Option<PathBuf>, pub child_mode: Option<OrganizationMode>, pub parent_manifest_path: Option<PathBuf>, pub parent_operating_root: Option<PathBuf>, pub parent_mode: Option<OrganizationMode> }`
  - `pub struct EditOutcome { pub updated: Vec<(BundleDecision, AssetBundle)>, pub undo_entries: Vec<BundleUndoEntry>, pub dirty_catalog_roots: Vec<PathBuf> }`
  - `pub fn apply_bundle_correction_ext(db: &ManifestDb, operating_root: &Path, mode: OrganizationMode, file_query: &str, category: &str, new_species: &str, input_root: Option<&Path>, opts: EditOptions) -> Result<EditOutcome>`
  - `pub fn apply_bundle_validation_ext(db: &ManifestDb, operating_root: &Path, mode: OrganizationMode, file_query: &str, input_root: Option<&Path>, opts: EditOptions) -> Result<EditOutcome>`
  - `pub fn apply_location_ext(db: &ManifestDb, db_path: &Path, directory_key: &str, file_target: Option<&str>, resolved: &ResolvedLocation, opts: EditOptions) -> Result<LocationOutcome>`
  - `pub fn revert_edit_undo_entries(entries: &[BundleUndoEntry]) -> Result<Vec<PathBuf>>` (returns dirty catalog roots)
  - Existing `apply_bundle_correction_with_category`, `apply_bundle_validation`, and `apply_location` delegate to `*_ext` so **CLI `avicull correct` and `avicull location` automatically gain parent-rollup write-through!**

- [ ] **Step 1: Write failing tests in `tests/test_suite/test_rollup_write_through.rs`**

Cover:
- `test_rollup_correct_in_place_writes_child_and_parent_and_survives_organize_all`: parent rollup + child trip; run correction on parent via **both** `apply_bundle_correction_ext` AND CLI `run_command(Commands::Correct(...))`; assert child DB and parent DB both have `HumanCorrected` + `is_user_override = 1`; re-run `run_parent_rollup`; assert override survives!
- `test_rollup_correct_in_place_rename_renames_child_disk_and_updates_both_dbs`: verifies renamed file on disk in child dir + both DBs updated.
- `test_rollup_correct_hierarchy_relinks_child_and_parent`: verifies hard-link inode equality and relocation in both child and parent hierarchies.
- `test_rollup_location_writes_through_to_child_and_parent`: directory & single-bundle location override persists in child DB and survives rollup re-import.
- `test_rollup_missing_child_manifest_fails_without_mutating_parent` (Review Focus #1): delete/corrupt child DB path in `parent_child_sync`; assert explicit error and parent DB unchanged.
- `test_undo_reverts_child_and_parent_and_refuses_external_clobber` (Review Focus #2): normal undo restores both DBs and filename/inode; if target file was externally replaced with a different inode, undo returns explicit error instead of overwriting.
- `test_no_prompt_ambiguous_query_returns_error_without_stdin` (Review Focus #5): duplicate stem with `no_prompt: true` returns `Err` immediately listing disambiguation paths.
- `test_deferred_refresh_catalog_false_skips_html_write_and_returns_dirty_roots`: both child and parent roots returned in `dirty_catalog_roots`, `catalog.html` mtime unchanged.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --test test_suite -- test_rollup_write_through`
Expected: FAIL.

- [ ] **Step 3: Implement `src/organizer/rollup_sync.rs` and wire into `correct.rs` + `cli_runtime.rs`**

Enforce strict ordering:
1. Detect parent rollup via `parent_child_sync`.
2. Update child first (authoritative DB + disk op), capturing `BundleUndoEntry`.
3. Mirror exact decision/location/override/rebased path into parent DB (and parent hierarchy link if applicable).
4. If parent sync fails after child succeeded, roll back child via `revert_edit_undo_entries`; if rollback also fails, return error naming both child and parent manifest paths.
5. Respect `opts.refresh_catalog` (true for CLI, false for GUI rapid curation) and `opts.no_prompt`.

- [ ] **Step 4: Run tests + `avicull_hir` + clippy**

Run: `cargo test --test test_suite -- test_rollup_write_through && cargo dylint --path avicull_lints/avicull_hir -- --lib --bins && cargo clippy --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/organizer/ src/cli_runtime.rs tests/test_suite/main.rs tests/test_suite/test_rollup_write_through.rs
git commit -m "feat(rollup): write through edits child-first with rollback and undo across CLI and GUI"
```

---

### Task 5: Shared App-Core Services, `SF_DATALESS`-Safe Preview Bytes, Taxonomy Search, `clap`-Derived Command Descriptors & Public API Baseline

**Files:**
- Create: `src/catalog/service.rs`
- Modify: `src/catalog/mod.rs`
- Modify: `src/catalog/previews.rs`
- Create: `src/organizer/taxonomy_search.rs`
- Modify: `src/organizer/mod.rs`
- Create: `src/cli_descriptors.rs`
- Modify: `src/lib.rs`
- Modify: `ci/lint/public-api/lib.public-api.txt`
- Test: `tests/test_suite/test_shared_app_services.rs` (register in `tests/test_suite/main.rs`)

**Interfaces:**
- Produces:
  - `avicull::catalog::service::{CatalogSnapshot, CatalogFilter, CatalogSort, CatalogRow, SpeciesTallyEntry, HtmlSyncCoordinator}`:
    - `CatalogSnapshot::load(archive_root: &Path, mode_hint: Option<OrganizationMode>) -> Result<Self>` (uses `resolve_manifest_db_path` + `get_all_bundles_lightweight`; zero HTML parsing, zero base64, zero 512-d embeddings)
    - `filter_and_sort(&self, filter: &CatalogFilter, sort: CatalogSort) -> Vec<usize>`
    - `species_tally(&self) -> Vec<SpeciesTallyEntry>`
    - `evicted_indices(&self) -> Vec<usize>`
    - `burst_group(&self, burst_id: &str) -> Vec<usize>`
    - `owning_child_for(&self, bundle_id: &str) -> Option<&ChildSyncRecord>`
    - `HtmlSyncCoordinator`: `mark_dirty(root: PathBuf)`, `take_due(debounce: Duration) -> Vec<PathBuf>`, `flush_all() -> Result<Vec<PathBuf>>`
  - `avicull::catalog::previews::{PreviewBytesResult, resolve_preview_bytes}`:
    - `pub enum PreviewBytesResult { Bytes { data: Vec<u8>, mime: &'static str, source_label: &'static str }, CloudEvicted, Missing }`
    - `pub fn resolve_preview_bytes(row: &CatalogRow, output_root: &Path, high_res: bool) -> PreviewBytesResult` (checks `is_dataless_file` before ANY open; priority: `previews/{stem}.webp` → legacy `.avicull/previews/` / `.jpg` → local companion JPEG → on-demand RAW embedded preview)
  - `avicull::organizer::taxonomy_search::{TaxonomyIndex, TaxonomyMatch}`:
    - `TaxonomyIndex::load_embedded() -> Self` (loads 11,167 eBird birds + curated multi-taxa once)
    - `search(&self, query: &str, category_filter: Option<&str>, limit: usize) -> Vec<TaxonomyMatch>` (includes `find_species_typo_suggestion` fallback)
  - `avicull::cli_descriptors::{CommandId, CommandGroup, SafetyBadge, FieldKind, FieldDescriptor, CommandDescriptor, all_command_descriptors, format_cli_preview}`:
    - Covers all 14 active commands (`Scan`, `Organize`, `OrganizeAll`, `Reclassify`, `RenderCatalog`, `Correct`, `Location`, `Relink`, `Clean`, `Report`, `CompactPreviews`, `Models`, `UpdateCheck`, `CreateMockDataset`, plus `Help`); marks `Mount`/`Unmount` as explicitly deferred (`#115`).
    - Reads default values and long flag names from `clap::CommandFactory` (`Cli::command()`) wherever applicable.
    - `format_cli_preview(id: CommandId, values: &BTreeMap<String, String>) -> String` produces exact shell-quoted `avicull ...` strings.

- [ ] **Step 1: Write failing tests in `tests/test_suite/test_shared_app_services.rs`**

Cover:
- `test_command_descriptors_cover_every_active_cli_variant_and_roundtrip_clap`: iterates `Cli::command().get_subcommands()`; asserts every subcommand except `mount`/`unmount` has a `CommandDescriptor` with non-empty title, plain-English description, safety badge, and field help; asserts `format_cli_preview` output parses cleanly with `Cli::try_parse_from` for every command!
- `test_catalog_snapshot_filters_sorts_tallies_and_bursts`: verifies status, category, subdirectory, search query, sort modes, `species_tally`, and `burst_group`.
- `test_resolve_preview_bytes_prefers_webp_and_never_opens_dataless_or_panics_on_corrupt` (Review Focus #5): verifies WebP preferred over legacy JPG, corrupt zero-byte WebP falls back gracefully to companion JPEG / `Missing`, and `CloudEvicted` returned without file read when flagged dataless.
- `test_taxonomy_index_prefix_fuzzy_and_typo_suggestion`: searches `"painted st"` → Painted Stork, `"paynted stork"` → typo suggestion.
- `test_html_sync_coordinator_debounce_and_flush_all` (Review Focus #4): rapid `mark_dirty` within debounce yields empty `take_due`; `flush_all` renders and clears dirty set immediately.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --test test_suite -- test_shared_app_services`
Expected: FAIL.

- [ ] **Step 3: Implement shared services & regenerate `ci/lint/public-api/lib.public-api.txt`**

Run: `RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss > ci/lint/public-api/lib.public-api.txt` after implementing.

- [ ] **Step 4: Run tests, dylint, public-api diff, and `assert_crate_module_edges.py`**

Run:
```bash
cargo test --test test_suite -- test_shared_app_services && \
cargo dylint --path avicull_lints/avicull_hir -- --lib --bins && \
python3 scripts/assert_crate_module_edges.py && \
cargo clippy --all-targets -- -D warnings
```
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ ci/lint/public-api/lib.public-api.txt tests/test_suite/main.rs tests/test_suite/test_shared_app_services.rs
git commit -m "feat(core): add shared catalog service, safe preview bytes, taxonomy search, and CLI descriptors"
```

---

### Task 6: `avicull_gui` Theme Tokens, Prefs JSON, OS Open Helper & Bounded LRU Texture Cache

**Files:**
- Create: `avicull_gui/src/theme.rs`
- Create: `avicull_gui/src/prefs.rs`
- Create: `avicull_gui/src/os_open.rs`
- Create: `avicull_gui/src/texture_cache.rs`
- Modify: `avicull_gui/src/main.rs`
- Test: `avicull_gui/tests/texture_cache_and_prefs.rs`

**Interfaces:**
- Consumes: `avicull::catalog::previews::{PreviewBytesResult, resolve_preview_bytes}`
- Produces:
  - `ThemePalette::for_appearance(is_dark: bool) -> ThemePalette` (macOS-native Light & Dark surface, border, text, accent, confirmed/review/error/human-badge colors)
  - `GuiPrefs` (`recent_archives: Vec<PathBuf>`, `left_sidebar_open: bool`, `right_inspector_open: bool`, `left_width: f32`, `right_width: f32`, `thumb_size: f32`, `propagate_burst: bool`, `window_size: Option<(f32, f32)>`) with `load()` / `save()` (strictly under `~/Library/Application Support/avicull/gui_state.json`)
  - `os_open::{open_path_in_default_app, reveal_in_finder, open_url}` (single scoped `#[allow(clippy::disallowed_methods)]` module for macOS `/usr/bin/open`)
  - `TextureCache` with `DEFAULT_GRID_BUDGET_BYTES = 256 * 1024 * 1024`, `DEFAULT_LOUPE_BUDGET_BYTES = 128 * 1024 * 1024`, `set_viewport_generation(gen: u64)`, `request(key, row, root, high_res, gen)`, `get(&key) -> Option<Arc<CachedImage>>`, `stats() -> CacheStats { entry_count, bytes_used, evicted_count, cancelled_count }`

- [ ] **Step 1: Write failing tests in `avicull_gui/tests/texture_cache_and_prefs.rs`**

Cover:
- `test_lru_cache_evicts_oldest_when_byte_budget_exceeded`: tiny 64 KB budget, insert 3 items of 32 KB → oldest evicted, `bytes_used <= budget`.
- `test_stale_viewport_generation_cancels_before_decode`: queue job at gen 1, bump to gen 2 → cancelled before running decode.
- `test_prefs_roundtrip_and_corrupt_file_falls_back_to_defaults`: round-trip serialization + corrupt JSON safely resets to defaults.
- `test_theme_palettes_have_distinct_light_and_dark_surfaces`.

- [ ] **Step 2: Run tests to verify failure**

Run: `(cd avicull_gui && cargo test --test texture_cache_and_prefs)`
Expected: FAIL.

- [ ] **Step 3: Implement `theme.rs`, `prefs.rs`, `os_open.rs`, `texture_cache.rs`**

- `prefs.rs` scopes `#[allow(clippy::disallowed_methods)]` only on the atomic prefs save helper if needed (`std::fs::write`/`rename` strictly for `gui_state.json` — or better, place `save_gui_prefs` in `avicull` if you want zero allows in `avicull_gui`!). Zero archive mutation anywhere.
- `texture_cache.rs` fetches raw encoded bytes ONLY via `avicull::catalog::previews::resolve_preview_bytes`, decodes RGBA on a fixed 2–4 thread pool, checks generation before decoding, and enforces the LRU byte budget.

- [ ] **Step 4: Verify tests, clippy, and pure-UI guardrail**

Run: `python3 scripts/assert_gui_ui_only.py && (cd avicull_gui && cargo clippy --all-targets -- -D warnings && cargo test --test texture_cache_and_prefs)`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add avicull_gui/
git commit -m "feat(gui): add Light/Dark theme, prefs persistence, OS open helper, and bounded LRU texture cache"
```

---

### Task 7: Hybrid A + C Workspace Shell, Left Sidebar, Status Bar, `⌘K` Palette & Help Guide

**Files:**
- Create: `avicull_gui/src/app.rs`
- Create: `avicull_gui/src/sidebar.rs`
- Create: `avicull_gui/src/palette.rs`
- Create: `avicull_gui/src/help_view.rs`
- Modify: `avicull_gui/src/main.rs`
- Test: `avicull_gui/tests/shell_navigation.rs`

**Interfaces:**
- Consumes: `avicull::catalog::service::{CatalogSnapshot, HtmlSyncCoordinator}`, `avicull::cli_descriptors::all_command_descriptors`, `avicull::help::{HelpTopic, list_topics}`, `ThemePalette`, `GuiPrefs`
- Produces:
  - `AvicullApp` root GPUI entity holding active archive snapshot, active view enum (`CatalogGrid`, `NeedsReview`, `SpeciesTally`, `ReviewDiff`, `EvictedFiles`, `Locations`, `HelpGuide`), active Action Sheet, open Loupe state, `CommandPalette` open state, toast queue, active job progress + `CancelToken`, undo stack (`Vec<Vec<BundleUndoEntry>>`), and `HtmlSyncCoordinator`
  - Title bar (archive path, mode badge, `Rollup` badge when applicable, clickable location pill, `Open HTML ↗`, `⌘K Actions`)
  - Collapsible left sidebar (Archives + `+ Open Folder…`, Views with live counts, grouped Actions from `all_command_descriptors`, subtle deferred `Mount (issue #115)` note)
  - Bottom status bar (instant-save confirmation toast, active job progress bar + Cancel button, cache/RSS readout)
  - `⌘K` fuzzy Command Palette across all views, actions, and help topics
  - Help Guide rendering all 9 `avicull::help::HelpTopic` manuals with search & jump-to-action buttons

- [ ] **Step 1: Write failing `#[gpui::test]` tests in `avicull_gui/tests/shell_navigation.rs`**

Cover:
- `test_empty_launch_shows_open_archive_prompt`: clean startup with no recent archives renders empty state CTA.
- `test_open_corrupt_manifest_surfaces_error_toast_without_panic`: pointing at corrupt SQLite file displays error banner, keeps app responsive.
- `test_sidebar_collapse_and_view_switching`: toggles left sidebar and switches between `CatalogGrid`, `SpeciesTally`, `HelpGuide`.
- `test_cmd_k_palette_filters_commands_and_help_topics`: opening palette and typing `"reclass"` matches `Reclassify` action and `organize` help topic.

- [ ] **Step 2: Run tests to verify failure**

Run: `(cd avicull_gui && cargo test --test shell_navigation)`
Expected: FAIL.

- [ ] **Step 3: Implement `app.rs`, `sidebar.rs`, `palette.rs`, `help_view.rs`, wire `main.rs`**

Ensure clean native macOS spacing, crisp Light/Dark mode adherence, zero clipping at `1280×800` and `1728×1117`, and zero business logic inside `avicull_gui`.

- [ ] **Step 4: Run tests, clippy, and pure-UI guardrail**

Run: `python3 scripts/assert_gui_ui_only.py && (cd avicull_gui && cargo clippy --all-targets -- -D warnings && cargo test --test shell_navigation)`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add avicull_gui/
git commit -m "feat(gui): implement hybrid A+C shell, collapsible sidebar, status bar, palette, and help guide"
```

---

### Task 8: Virtualized Catalog Grid, Rapid Curation Right Inspector, Loupe & Keyboard Flow

**Files:**
- Create: `avicull_gui/src/catalog_grid.rs`
- Create: `avicull_gui/src/inspector.rs`
- Create: `avicull_gui/src/loupe.rs`
- Modify: `avicull_gui/src/app.rs`
- Test: `avicull_gui/tests/rapid_curation.rs`

**Interfaces:**
- Consumes: `CatalogSnapshot`, `HtmlSyncCoordinator`, `TaxonomyIndex`, `TextureCache`, `apply_bundle_correction_ext`, `apply_bundle_validation_ext`, `revert_edit_undo_entries`
- Produces:
  - Virtualized uniform-height photo grid (renders visible rows + small overscan only; smooth over 100k+ items)
  - Search input, Status pills (`All`, `Confirmed`, `Needs Review`, `No Subject`, `Human-Validated`, `Human-Corrected`), Category filter, Subdirectory/Trip filter, Sort selector, density slider
  - Floating multi-selection bar (2+ selected): `Clear`, `Mark Validated`, `Correct Selected…`, `Set Location…`
  - Right collapsible Inspector: preview, filename/path, owning trip badge + `Open Owning Trip` (rollup mode), companion/sidecar chips, capture date, location + source badge, burst badge, **one-click AI candidate buttons (`1`/`2`/`3`)**, category pills, fuzzy species autocomplete (with typo suggestion), `Propagate to burst` checkbox, `✓ Validate (V)`, `Save & Next`, `Set Location…`, `Reveal in Finder`, `Hydrate from Cloud`, `Undo Last Edit (⌘Z)`
  - High-res `Loupe` overlay (`Space`/`Enter`, `←`/`→` stepping, shows preview instantly then upgrades to high-res)
  - Keybindings: `←→↑↓`/`J`/`K`, `Space`/`Enter`, `V`, `C`, `1`/`2`/`3`, `B`, `L`, `I`, `⌘A`/`Shift`/`⌘`, `⌘Z`, `⌘K`, `Esc`
  - Synchronous HTML flush hook on `Open HTML ↗`, archive switch, and app quit

- [ ] **Step 1: Write failing `#[gpui::test]` integration tests in `avicull_gui/tests/rapid_curation.rs`**

Cover (using real temp archives created with `avicull::db::ManifestDb`):
- `test_search_status_category_filters_and_multiselect`: verifies counts and filtered order update accurately.
- `test_rapid_curation_v_1_c_b_and_undo`: presses `V` (validates & advances), `1` (applies top-1 candidate), `B` (toggles burst propagation), types species autocomplete in Inspector + confirms, then `⌘Z` undo — asserting real SQLite + disk outcomes at every step!
- `test_parent_rollup_edit_writes_through_to_child_and_marks_both_dirty`: editing inside parent rollup updates child manifest, child files, parent manifest, and marks both HTML roots dirty.
- `test_open_html_flushes_dirty_catalog_synchronously` (Review Focus #4): rapid edits followed by `flush_html_now()` produce updated `catalog.html` matching `manifest.sqlite`.
- `test_loupe_opens_steps_and_closes_with_escape`.

- [ ] **Step 2: Run tests to verify failure**

Run: `(cd avicull_gui && cargo test --test rapid_curation)`
Expected: FAIL.

- [ ] **Step 3: Implement `catalog_grid.rs`, `inspector.rs`, `loupe.rs` and wire into `app.rs`**

Keep all writes on a single serialized background DB worker calling `avicull::organizer::correct::*_ext` with `EditOptions { no_prompt: true, refresh_catalog: false, propagate_burst }`; update UI optimistically and roll back cleanly on error with a toast. Schedule debounced HTML refresh (2s idle) via `HtmlSyncCoordinator`.

- [ ] **Step 4: Run tests, clippy, and pure-UI guardrail**

Run: `python3 scripts/assert_gui_ui_only.py && (cd avicull_gui && cargo clippy --all-targets -- -D warnings && cargo test --test rapid_curation)`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add avicull_gui/
git commit -m "feat(gui): add virtualized catalog grid, rapid curation inspector, loupe, and undo"
```

---

### Task 9: Secondary Views (`Species Tally`, `Review Diff`, `Locations`, `Evicted Files`)

**Files:**
- Create: `avicull_gui/src/secondary_views.rs`
- Modify: `avicull_gui/src/app.rs`
- Test: `avicull_gui/tests/secondary_views.rs`

**Interfaces:**
- Consumes: `CatalogSnapshot`, `preview_reclassify`, `apply_location_ext`, `hydrate_dataless_files`, `apply_bundle_correction_ext`
- Produces:
  - **Species Tally:** Searchable species sidebar, Count/Name sort toggle, category filter pills, detail panel with counts, locations, sample thumbnails, and click-to-filter jump into Catalog Grid
  - **Review Diff:** Non-mutating preview table showing Current vs Proposed species (badges for `Human-Reviewed · Preserved` and `No Embedding`), `Take All`, `Keep All`, per-row toggle, and instant `Apply Selected Changes` button
  - **Locations:** Single/Selection/Whole-Trip tab + Bulk Subdirectory Overrides tab; accepts place names, `lat, lon`, DMS, or Google Maps URL; instant apply + optional `Preview Reclassify` button opening `Review Diff`
  - **Evicted Files:** Lists `is_local == false` files with paths & count, plus live `Hydrate Selected` / `Hydrate All` button calling `avicull::storage::cloud::hydrate_dataless_files` with progress bar and Cancel

- [ ] **Step 1: Write failing `#[gpui::test]` tests in `avicull_gui/tests/secondary_views.rs`**

Cover:
- `test_species_tally_filters_and_jumps_to_grid`.
- `test_review_diff_is_non_mutating_until_apply_and_preserves_human_overrides`: verifies DB unchanged when viewing diff, then selective `Take` writes only toggled rows.
- `test_location_single_and_bulk_write_through`: sets trip and subdirectory locations and verifies SQLite + parent rollup sync.
- `test_evicted_files_hydrate_updates_progress_and_supports_cancel`.

- [ ] **Step 2: Run tests to verify failure**

Run: `(cd avicull_gui && cargo test --test secondary_views)`
Expected: FAIL.

- [ ] **Step 3: Implement `secondary_views.rs` and connect sidebar/header triggers in `app.rs`**

- [ ] **Step 4: Run tests, clippy, and pure-UI guardrail**

Run: `python3 scripts/assert_gui_ui_only.py && (cd avicull_gui && cargo clippy --all-targets -- -D warnings && cargo test --test secondary_views)`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add avicull_gui/
git commit -m "feat(gui): add Species Tally, Review Diff preview, Locations overrides, and Evicted Files hydration"
```

---

### Task 10: Descriptor-Driven CLI Action Sheets (All 14 Active Commands)

**Files:**
- Create: `avicull_gui/src/action_sheet.rs`
- Modify: `avicull_gui/src/app.rs`
- Test: `avicull_gui/tests/action_sheets.rs`

**Interfaces:**
- Consumes: `avicull::cli_descriptors::{all_command_descriptors, format_cli_preview, CommandDescriptor, CommandId}`, `avicull::cli_runtime::run_command`, `avicull::update::check_latest_release_readonly`, `ManifestDb::list_runs`
- Produces:
  - Single generic Action Sheet renderer driven 100% by `CommandDescriptor`:
    - Title, 1-line summary, **Safety Badge** (`Read-Only`, `Safe Default`, `Modifies Filenames`, `Hard Links`, `Overwrites Edits`, `Network`)
    - Visual mode cards (`In-Place` / `In-Place Rename` / `Hierarchy`; `Incremental` / `Fast` / `Forced` / `Forced-All`)
    - Common options visible; expert thresholds under collapsible `▸ Advanced thresholds & runtime` with plain-English help on every field
    - Read-only **Equivalent CLI Command** preview + Copy button
    - `Reset Defaults`, Run button, live progress bar + bounded ring-buffer log drawer + Cancel button
  - Special polished flows built on the same sheet:
    - `relink` / `clean` / `report` auto-populate `run_id` dropdown from `ManifestDb::list_runs()`
    - `clean` shows explicit confirmation naming run ID and operation count before rollback
    - `report` renders native sortable table + JSON/CSV preview with Copy/Save
    - `models` shows native status card (`taxonomy.json`, `species_embeddings.safetensors`, age) + Update button
    - `update` runs **check-only** (`check_latest_release_readonly`) and displays link to GitHub Releases with note referencing `#116` (never calls `perform_self_update(false)`)
    - `mount`/`unmount` remain deferred (referencing `#115`)

- [ ] **Step 1: Write failing `#[gpui::test]` tests in `avicull_gui/tests/action_sheets.rs`**

Cover:
- `test_every_active_command_descriptor_opens_and_renders_cli_preview`: opens sheet for every `CommandId` and checks title, description, safety badge, and non-empty CLI preview.
- `test_organize_mode_cards_and_reset_defaults_update_preview`.
- `test_scan_and_render_catalog_execute_and_display_results`: executes real `scan` and `render-catalog` on temp archive, asserts progress updates + `catalog.html` generated.
- `test_clean_requires_explicit_confirmation_before_rollback`.
- `test_update_check_never_calls_self_replace`.

- [ ] **Step 2: Run tests to verify failure**

Run: `(cd avicull_gui && cargo test --test action_sheets)`
Expected: FAIL.

- [ ] **Step 3: Implement `action_sheet.rs` and wire background `ActionRunner` in `app.rs`**

Every mutating action refreshes the open `CatalogSnapshot` on completion. Zero duplicated flag schemas in `avicull_gui`.

- [ ] **Step 4: Run tests, clippy, and pure-UI guardrail**

Run: `python3 scripts/assert_gui_ui_only.py && (cd avicull_gui && cargo clippy --all-targets -- -D warnings && cargo test --test action_sheets)`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add avicull_gui/
git commit -m "feat(gui): implement descriptor-driven CLI action sheets with live progress and cancellation"
```

---

### Task 11: Shift-Left CI Workflow, `Avicull.app` Packaging, Final Concurrent Review & Detailed Multimodal UAT

**Files:**
- Modify: `.github/workflows/pr_checks.yml` (add `avicull-gui` job on `macos-15`)
- Create: `scripts/bundle_gui_app.sh`
- Create: `docs/superpowers/uat/2026-12-31-gpui-multimodal-uat.md` (UAT report & evidence checklist)

**Interfaces:**
- Produces:
  - CI job `avicull-gui` in `.github/workflows/pr_checks.yml` running:
    1. `python3 scripts/assert_gui_ui_only.py`
    2. `(cd avicull_gui && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test)`
    3. Fixture HTML parity check (`python3 scripts/validate_archive_parity.py`) on GUI-edited archive output
  - `scripts/bundle_gui_app.sh` producing `target/Avicull.app` (Info.plist, Apple Silicon binary, icon slot)
  - Full multimodal UAT capture & visual review report

- [ ] **Step 1: Add `avicull-gui` CI job to `.github/workflows/pr_checks.yml` and create `scripts/bundle_gui_app.sh`**

- [ ] **Step 2: Run full repository verification gates**

Run:
```bash
./scripts/verify.sh && \
python3 scripts/assert_gui_ui_only.py && \
(cd avicull_gui && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test) && \
./scripts/bundle_gui_app.sh
```
Expected: all stages PASS and `Avicull.app` launches cleanly.

- [ ] **Step 3: Execute detailed multimodal UAT across every interaction & UX state**

Capture real screenshots of the running `Avicull.app` (using deterministic fixture archives + a 10k-item synthetic archive for RSS/scroll benchmarking) and visually inspect every image via `read_file` against the spec's rubric:
1. Empty state, single-trip archive, parent rollup archive (`1280×800` & `1728×1117`, collapsed sidebar/inspector combos, **Light Mode & Dark Mode**).
2. Catalog grid WebP rendering, search + status/category pills, multi-select bar, Inspector (AI candidates, burst badge, companion/sidecar chips, fuzzy autocomplete + typo suggestion), post-`V` validate toast, post-edit + `⌘Z` undo, Loupe overlay, Species Tally, Review Diff (`Take`/`Keep`), Evicted Files, Locations (Single + Bulk).
3. Parent rollup edit → confirm child + parent + `catalog.html` parity.
4. Every Action Sheet (`Organize`, `Organize All`, `Reclassify`, `Scan`, `Locations`, `Render HTML`, `Relink`, `Clean` confirmation, `Report` table/JSON/CSV, `Compact Previews`, `Models`, `Update Check`, `Create Mock Dataset`, `Help Guide`, `⌘K` Palette).
5. Active progress bar + Cancel + live log drawer; invalid-input error banner; 10k+ archive RSS before/after scrolling.

Record every screenshot, RSS number, defect found, fix applied, and shift-left regression test added in `docs/superpowers/uat/2026-12-31-gpui-multimodal-uat.md`.

- [ ] **Step 4: Dispatch concurrent review crew & remediate all findings**

Run `correctness-safety-reviewer`, `rust-readability-reviewer`, and `spec-conformance-reviewer` concurrently (per `AGENTS.md` §4 & `REVIEW.md`), remediate findings, and re-run affected tests + CI checks.

- [ ] **Step 5: Commit CI job, bundler, UAT report, and any final fixes**

```bash
git add .github/workflows/pr_checks.yml scripts/bundle_gui_app.sh docs/superpowers/uat/
git commit -m "ci(gui): enable shift-left GPUI CI checks, app bundler, and multimodal UAT report"
```

---

## Self-Review Check

- **Spec coverage:** All 14 active CLI commands (Task 10), `mount`/`unmount` deferred `#115` (Tasks 5/7/10), `update` check-only `#116` (Tasks 2/10), parent-rollup write-through for CLI + GUI (Task 4), `preview_reclassify` / `dry_run` fix (Task 3), pure-UI boundary + static enforcement (Tasks 1/5/6/11), shift-left `#[gpui::test]` suite in CI (Tasks 6–11), detailed multimodal UAT (Task 11), `lib.public-api.txt` refresh (Task 5), `Avicull.app` bundler (Task 11).
- **Type consistency:** `EditOptions`, `BundleUndoEntry`, `EditOutcome`, `CatalogSnapshot`, `HtmlSyncCoordinator`, `PreviewBytesResult`, `TaxonomyIndex`, `CommandDescriptor`, `CommandId`, `ReclassifyDiffRow`, `ProgressEvent`, `ProgressSink`, `CancelToken` match verbatim across every consuming task.
- **Review Focus:** All 5 high-risk failure modes mapped directly to explicit failing tests in Tasks 3, 4, 5, and 8.
- **Proportion:** Concise signatures, exact file paths, explicit assertions, zero code-transcript bloat.
