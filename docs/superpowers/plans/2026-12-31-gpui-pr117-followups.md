# GPUI PR #117 Follow-Up Fixes Implementation Plan

> **For the implementing agent:** Work through this plan one task at a time. Each task is dispatched to a fresh subagent; do not skip task reviews or batch commits across tasks. Every task starts with a failing test (TDD) and ends with focused verification and a commit on `fix/gpui-pr117-followups`.

**Goal:** Fix every verified follow-up finding from the staff review of merged PR #117 (`648543e`) and open a clean, mergeable PR with green CI.

**Architecture:** Keep all domain behavior in the `avicull` library crate; `avicull_gui` remains a pure-UI shell. Rollup/undo operations must be transactionally consistent across child and parent manifests and disk. GUI async state must never lie about persisted state or block the UI thread. Guardrails and CI must enforce the documented pure-UI contract.

**Tech Stack:** Rust (root `avicull` crate + standalone `avicull_gui` GPUI workspace), SQLite (`rusqlite` via `ManifestDb`), GPUI headless tests (`TestAppContext`), Python guardrails/validation scripts, GitHub Actions, bash bundler.

**Repo/worktree:** `/Users/shaleensharma/workplace/gemini_ws/avian_rearranger/.worktrees/fix-pr117-followups` on branch `fix/gpui-pr117-followups` (base `origin/main` = `648543e`). Never modify the user's primary checkout.

---

## Global Constraints

- **TDD iron law:** For every behavior change, write the failing test first, run it and capture the RED failure, implement, then run it to capture GREEN. Report both in the task report.
- **Rust safety/lints:** No `unsafe`, `unwrap()`, `expect()`, `panic!`, `todo!`, or `unimplemented!` in production code. Obey root `Cargo.toml` lints and `CODING_STANDARDS.md`. Avoid AI meta-comments (`// Step 1: ...`). No hardcoded personal paths or trip names.
- **Tests:** Root integration tests live in `tests/test_suite/` and must be registered in `tests/test_suite/main.rs`. GUI integration/headless tests live in `avicull_gui/tests/`. Do not create standalone `tests/test_*.rs` root files.
- **Public API:** Any public type/field/function change must update `ci/lint/public-api/lib.public-api.txt` in the same task commit (`RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss > ci/lint/public-api/lib.public-api.txt`). If that command is unavailable, record it clearly in the report; the controller will refresh the baseline.
- **Pure-UI boundary:** Do not add SQL, archive filesystem mutation, subprocess execution, or functional dependencies to `avicull_gui`. Domain fixes belong in `avicull`.
- **Formatting:** Run `cargo fmt` for changed crates. Root clippy is strict (`--all-targets --all-features -- -D warnings`); GUI crate runs `cargo clippy --all-targets -- -D warnings` from `avicull_gui/`.
- **Focused verification:** Each implementer runs the task's focused tests plus `cargo check`/`clippy` for affected crates. Do not run the full `scripts/verify.sh` inside every task; the controller runs final gates.
- **Shared local target cache (optional):** To avoid recompiling dependencies from scratch, root commands may set `CARGO_TARGET_DIR=/Users/shaleensharma/workplace/gemini_ws/avian_rearranger/.worktrees/feat-gpui-desktop-app/target` and GUI commands may set `CARGO_TARGET_DIR=/Users/shaleensharma/workplace/gemini_ws/avian_rearranger/.worktrees/feat-gpui-desktop-app/avicull_gui/target`. Run one build/test process at a time.
- **No subagents:** Implementers do their own task end-to-end and never spawn helpers or reviewers. The controller dispatches independent reviewers.
- **Commit:** One or more focused commits per task with a conventional message. Never amend or rewrite another task's commits.

---

## Task 1: Rollup write-through transactional integrity and undo metadata

**Files:**
- Modify: `src/organizer/rollup_sync.rs`
- Modify: `src/organizer/correct.rs`
- Modify: `src/db/rollup.rs`
- Test: `tests/test_suite/test_rollup_write_through.rs` (add to existing module; register new test modules in `tests/test_suite/main.rs` if created)

**Findings addressed:** P0 #1, #2, #3, #4.

**Behavior to implement:**

1. **Failed standalone/child correction or validation never leaves DB and disk diverged.**
   - In `apply_single_bundle_correction` (`src/organizer/correct.rs`): the manifest mutation must not remain committed if the subsequent disk relocation/rename fails. Capture pre-edit state and revert both DB and any disk/operation mutations on every error path (or reorder plus rollback so the observable invariant holds).
   - In `apply_single_bundle_validation` (`src/organizer/correct.rs`): if disk relocation/rename succeeds and the final `db.validate_bundle` fails, revert the disk move/rename and operation rows to the pre-edit state before returning the error.
   - The rollup caller (`run_edit_action` in `rollup_sync.rs`) must include the failing/in-flight target in rollback when a later step fails, not just earlier burst entries.
   - Add deterministic tests:
     - `test_rollup_correction_disk_failure_rolls_back_manifest`
     - `test_rollup_validation_db_failure_rolls_back_disk_and_manifest`
     - A parent-rollup failure test proving child manifest, child disk paths/inodes, parent manifest, and parent disk are unchanged after a post-partial-mutation failure.
   - Use real filesystem failure modes (read-only target directory / read-only manifest state) or a narrowly scoped non-production test hook if no deterministic injection exists. Do not add silent production environment-variable switches.

2. **Parent undo restores the parent's prior decision, not the child's.**
   - Extend public `BundleUndoEntry` with parent-specific prior metadata:
     - `pub previous_parent_decision: Option<BundleDecision>`
     - `pub previous_parent_category: Option<String>`
     - `pub previous_parent_species_slug: Option<String>`
   - In the child rollup branch (`run_edit_action`) capture these from the parent decision/category/slug **before** `mirror_edit_into_parent` overwrites them, and populate them on the undo entry. Standalone entries set them to `None`.
   - In `revert_child_only_entry`, `revert_edit_undo_entries`, and any other rollback helper, restore parent state from `previous_parent_*` (falling back to `previous_*` only when parent-specific fields are `None` for standalone entries). Child state continues to use `previous_*`.
   - `mirror_edit_into_parent`'s `ReviewState::HumanValidated` branch must persist the full mirrored classification (category, species slug, tier, confidence, `is_user_override`, review state), not only call `validate_bundle` after overwriting the in-memory decision. Use `update_bundle_override_with_category(..., ReviewState::HumanValidated)` or an equivalent full-decision SQL helper so parent DB matches parent in-memory decision.
   - Add tests:
     - `test_rollup_undo_restores_divergent_parent_decision` (parent initially has different decision/tier/category than child; edit then undo; assert both manifests and snapshot metadata restored).
     - `test_rollup_human_validated_mirror_persists_full_classification` (child validated with species/category different from parent; assert parent DB bundle + decision rows match mirrored classification and `review_state = human_validated`).

3. **Parent-sync rollback attempts every cleanup step and escalates loudly.**
   - Replace `revert_child_only_entry` with a helper that attempts child disk/DB cleanup AND parent hardlink/bundle/decision cleanup independently, collecting errors instead of early-returning or ignoring `let _ =` / `if let Ok`.
   - `rollback_after_parent_sync_failure` must return a message containing `CRITICAL` whenever any child or parent rollback step fails, naming both manifest paths and every failed step.
   - Add `test_rollup_parent_sync_failure_reports_critical_when_parent_cleanup_fails`.

4. **`ManifestDb::import_child_manifest` is one real transaction and never swallows sub-import errors.**
   - In `src/db/rollup.rs`, acquire the SQLite mutex guard **once** for the whole import, execute `BEGIN IMMEDIATE`, and run all pruning/run/bundle/location/skip/thumbnail/decision child-sync writes on that same `&Connection` (add private `_on_conn` helper variants as needed).
   - Replace swallowed child sub-import results (`if let Ok(...)`, `let _ = ...`) with `?` so any failure rolls back the entire import and no `parent_child_sync` fingerprint is committed.
   - Propagate commit/rollback failures; never return `Ok` if COMMIT fails.
   - Add `test_import_child_manifest_failure_rolls_back_all_rows`: create a valid child manifest, make one imported table/query fail (e.g. drop a child table used by a later import phase), call `import_child_manifest`, assert `Err`, assert parent has no `parent_child_sync` row for the child and no imported bundles/runs/locations, and assert a subsequent retry after restoring the child succeeds.

**Verification:**
- `cargo test --test test_suite -- test_rollup_write_through -- --test-threads=1` (with shared `CARGO_TARGET_DIR`)
- `cargo test --test test_suite -- test_import_child_manifest`
- `cargo clippy --lib --bins -- -D warnings` (or full `--all-targets` if practical)
- Update `ci/lint/public-api/lib.public-api.txt` for `BundleUndoEntry` fields.

---

## Task 2: Location undo, directory catalog refresh, and location UI correctness

**Files:**
- Modify: `src/organizer/rollup_sync.rs`
- Modify: `src/organizer/mod.rs` and/or `src/lib.rs` / `src/cli_runtime.rs` re-exports as needed
- Modify: `avicull_gui/src/app.rs`
- Modify: `avicull_gui/src/secondary_views.rs` (only if UI state fields/tests require it)
- Test: `tests/test_suite/test_rollup_write_through.rs`, `avicull_gui/tests/secondary_views.rs`, `avicull_gui/tests/rapid_curation.rs` (update existing `undo_stack` assertions for the new batch type)

**Findings addressed:** P0 #5, P0 #6, P1 #15, plus location dirty-root cleanup/premature dirty marking, and partial `LocationOutcome` public shape.

**Behavior to implement:**

1. **Public location undo reversal.**
   - Add `pub fn revert_location_entries(entries: &[LocationUndoEntry]) -> Result<Vec<PathBuf>>` in `src/organizer/rollup_sync.rs` and re-export it from the same places `LocationUndoEntry` is exported.
   - For each entry in reverse order:
     - Child manifest (when `child_manifest_path` is `Some`): restore/delete bundle location (`bundle_id`) or directory location (`child_directory_key`) using `previous_location`.
     - Parent manifest (when `parent_manifest_path` is `Some`): restore/delete the parent override using `parent_previous_location` (`bundle_id` or `directory_key`).
     - Standalone entries have no child manifest: restore once on `parent_manifest_path` using `previous_location`/`parent_previous_location`.
   - Return deduplicated dirty catalog roots (child and parent operating roots). Attempt all entries even if an earlier restore fails and aggregate errors rather than silently returning Ok.
   - Mark `LocationOutcome` `#[non_exhaustive]` (public API baseline update).
   - Tests: standalone bundle location undo (including removing an override when previous was `None`), standalone directory undo, child rollup directory undo restoring child+parent and removing previous override, and error/escalation behavior.

2. **Directory location edits honor `refresh_catalog` and return parent catalog path.**
   - In `apply_location_ext` directory branch:
     - When `opts.refresh_catalog` is true, regenerate the owning child catalog (if any) and the parent/standalone catalog; set `catalog_path` to the parent/standalone regenerated path.
     - Do not silently swallow child/parent catalog regeneration errors in the new path; either propagate with context or record an explicit error consistently and test it.
     - Push both child and parent dirty roots as today.
   - Test: directory edit with `refresh_catalog: true` returns `Some(catalog_path)` and updated child+parent catalogs reflect the override; with `refresh_catalog: false`, no catalog files are written/modified but dirty roots still returned.

3. **GUI location undo stack.**
   - Introduce a public `UndoBatch` (in `app.rs`) holding `pub edits: Vec<BundleUndoEntry>` and `pub locations: Vec<LocationUndoEntry>` with `len()`/`is_empty()` so existing tests that assert `undo_stack[0].len()` continue to express the number of touched records.
   - Change `AvicullApp.undo_stack` to `Vec<UndoBatch>`.
   - Correction/validation paths push `UndoBatch { edits, locations: Vec::new() }`; single/batch location paths push `UndoBatch { edits: Vec::new(), locations }` from `outcome.location_undo` / each outcome. Never discard `location_undo` silently.
   - Add `DbWriteJob::UndoLocation { entries, reply }` invoking `revert_location_entries`; `undo_last_edit` handles both variants.
   - On successful location undo, restore the GUI snapshot display state and maps to the pre-edit state (capture prior row `location_name`/`location_source` + prior `bundle_locations`/`directory_locations` entries in the batch, or implement a targeted core snapshot refresh helper; do not leave stale optimistic location text). Prefer the captured-display approach for exact EXIF/directory fallback restoration.
   - On failed location/correction undo, preserve the batch on the stack for retry only if nothing was reverted; for partial/unknown failures surface the error clearly (Task 6 refines general undo failure semantics; coordinate by leaving `UndoBatch` shape stable).
   - Tests: GUI single location edit + `⌘Z` restores prior DB + snapshot; GUI batch location edit + undo; rollup child location edit + undo restores child and parent manifests; location undo failure surfaces error without silent success.

4. **Location override optimistic updates must respect EXIF GPS precedence.**
   - In both `apply_location_override` and `apply_location_override_batch` success handlers, do **not** overwrite `row.location_name`/`location_source` for rows whose `location_source == Some("ExifGps")` (tier-1 EXIF GPS strictly wins in `src/location/resolver.rs`). Leave displayed EXIF location/status truthful and, if helpful, note in status message that stored override is superseded by EXIF GPS.
   - Add headless GUI test with an EXIF-GPS fixture row: applying a location override persists the override in DB but the optimistic row display stays EXIF; after undo display/maps unchanged.

5. **“Whole Trip” location scope resolves on nested and rollup archives.**
   - Stop deriving the whole-trip key from `archive_root.file_name()` alone. For `LocationTargetScope::WholeTrip`, apply to the actual canonical scope that the resolver matches, e.g.:
     - If `directory_key == "."`/archive root semantic is intended, apply to each distinct trip/subdirectory key or use the same root key convention as the CLI (`"."` for whole archive where supported) and verify resolver matches.
     - For a parent rollup, target the selected/whole archive appropriately across owning children (distinct `trip_folder_name` keys or `"."` root override) so nested `Day1` / `TripA` rows actually resolve.
   - Validate empty target outcome is surfaced as an error, never a success toast with zero rows updated.
   - Add tests: nested archive root `MyTrip/Day1/IMG.JPG` whole-trip override updates row + resolves via `apply_location_precedence_cached`; parent rollup `Parent/TripA/...` whole-trip override writes to owning child/parent and resolves.

6. **Location dirty roots only marked after success.**
   - Remove premature `html_sync.mark_dirty(snap.archive_root)` before DB outcome in location single/batch handlers; mark dirty only from `outcome.dirty_catalog_roots` on success (or restore previous dirty state on error). Ensure no dirty root remains for a failed location write.
   - Test: force location write failure (e.g. insert failure/read-only DB or invalid target) and assert `html_sync` dirty state unchanged and no success toast.

**Verification:**
- `cargo test --test test_suite -- test_rollup_write_through`
- `cd avicull_gui && cargo test --test secondary_views --test rapid_curation`
- `cargo clippy --all-targets --all-features -- -D warnings` (root) and `(cd avicull_gui && cargo clippy --all-targets -- -D warnings)`
- Update `ci/lint/public-api/lib.public-api.txt`.

---

## Task 3: Harden preview and snapshot file access against symlinks and SF_DATALESS

**Files:**
- Modify: `src/catalog/previews.rs`
- Modify: `src/types.rs`
- Modify: `src/catalog/service.rs` (CatalogSnapshot::load active path checks)
- Test: `tests/test_suite/test_catalog_previews.rs`, `tests/test_suite/test_catalog_service.rs` (or add to existing relevant modules and register in `tests/test_suite/main.rs`)

**Findings addressed:** P0 #7.

**Behavior to implement:**

1. **`is_dataless_file` must not be fooled by symlinks.**
   - Keep using `symlink_metadata` first (never open), and if the path is a symlink also inspect target metadata (`fs::metadata(path)` / symlink_metadata of resolved target) without opening file contents so a symlink pointing at an `SF_DATALESS` target still reports `true`. Preserve non-macOS behavior and never trigger reads/opens.
   - On macOS, add a test that marks a temp file with `SF_DATALESS` (e.g. via `chflags`/`setattrlist` or existing test helper; if setting BSD flags is unavailable in unit tests, use a test-only metadata abstraction behind `#[cfg(test)]` plus a macOS integration check) and asserts direct + symlinked paths report dataless without reading. If constructing a real `SF_DATALESS` flag requires privileges, test via a narrow helper pure function over metadata flags and an integration symlink-preservation test.

2. **Preview cache/source resolution cannot escape `output_root` via symlinks.**
   - In `try_read_validated_image` / `preview_cache_candidates` / `try_read_cached_preview`:
     - Canonicalize the candidate's existing parent/root and require the resolved candidate to stay within canonical `output_root` before reading. Reject candidate paths that are symlinks (especially cache entries inside `avicull_catalog_files/previews` and `.avicull/previews`) or use `O_NOFOLLOW` semantics. Lexical `is_safe_single_component`/`sanitize_subdirectory` checks remain.
     - Do not follow symlinked subdirectories in `row.subdirectory` outside `output_root`.
   - Add tests:
     - `test_preview_rejects_symlink_escape_outside_archive_root` (symlink preview cache file -> outside image; function returns Missing/CloudEvicted and bytes are not returned).
     - `test_preview_rejects_symlink_to_dataless_target` (symlink preview/source -> dataless-marked file; returns CloudEvicted and target is never opened).
     - `test_preview_rejects_symlinked_subdirectory_escape`.

3. **`CatalogSnapshot::load` uses the hardened dataless check.**
   - Ensure `is_evicted = is_dataless_file(active_path)` covers symlink targets and does not follow/read evicted contents; avoid other eager opens for dataless rows. Add snapshot load test with symlinked dataless/evicted path if practical.

**Verification:**
- `cargo test --test test_suite -- test_catalog_previews`
- `cargo test --test test_suite -- test_catalog_service`
- `cargo clippy --all-targets --all-features -- -D warnings`

---

## Task 4: Non-mutating core previews/dry-run, semver ordering, taxonomy search, and non-interactive legacy API

**Files:**
- Modify: `src/organizer/engine.rs`
- Modify: `src/classifier/assets.rs` (if a read-only checklist loader helper is needed)
- Modify: `src/update.rs`
- Modify: `src/organizer/taxonomy_search.rs` (and `src/organizer/gazetteer.rs` only if shared normalization helper belongs there)
- Modify: `src/cli_runtime.rs` (`apply_location` legacy no_prompt)
- Test: `tests/test_suite/` modules: add to `test_engine_immutability`/existing engine tests, `test_update.rs`, `taxonomy_search` tests (search for existing modules and add there; register any new modules in `main.rs`).

**Findings addressed:** P1 #14; P2 smaller #22 items (semver, taxonomy apostrophe/perf, legacy `apply_location` prompt, preview/dry-run immutability).

**Behavior to implement:**

1. **`preview_reclassify` and `reclassify_from_cached_embeddings` with `dry_run == true` perform zero filesystem mutations.**
   - Split model-dir resolution from model cache preparation: add a read-only resolver path (e.g. `resolve_models_dir_readonly(requested, no_prompt)` or a `sync_checklists: bool` parameter to the private helper) that never calls `sync_regional_checklists` and never creates directories/files.
   - `preview_reclassify` must use the read-only resolver. `reclassify_from_cached_embeddings` must skip `sync_regional_checklists` when `args.dry_run` (and when only reading cached scoring).
   - Test: create a temp models dir with a sentinel file and a writable location where `regional_checklists.json` does not exist; call `preview_reclassify` and `reclassify_from_cached_embeddings` with `dry_run: true`; assert directory contents and mtimes are unchanged and SQLite has no decision changes; normal non-dry-run still refreshes checklist as before. Also test a nonexistent requested models dir is not created by preview/dry-run.

2. **Semantic version ordering covers prerelease and build metadata.**
   - Replace the numeric-only comparison in `is_newer_version` with full SemVer 2.0 precedence:
     - Accept optional leading `v`/`V`; accept `+build` metadata (ignored for precedence).
     - Release `X.Y.Z` > prerelease `X.Y.Z-rc1`; prerelease identifiers compare numerically if both numeric, otherwise lexically; shorter prerelease set lower precedence when prefix matches (SemVer rules).
     - `parse_semver` public signature must stay backwards-compatible; add a private `Semver` struct/parser used by `is_newer_version`.
   - Tests: `0.3.0-rc1` vs `v0.3.0` → newer true; `0.3.0` vs `0.3.0-rc1` → false; `0.2.82` vs `0.3.0-beta.1` → true; `0.2.82` vs `v0.3.0+build.5` → true; equal versions/build differences not newer; malformed returns false.

3. **Taxonomy search handles apostrophe-dropped spellings and avoids unnecessary fuzzy work.**
   - Normalize apostrophes consistently so `"stellers eider"` (and `"steller's eider"`) direct-matches `Steller's Eider` rather than falling through as a typo. Keep existing typo suggestion for genuine typos.
   - Make search two-pass: collect direct/prefix/direct-name matches first and only run `score_fuzzy` when direct hits do not already satisfy `limit` (or preserve ranking exactly while skipping fuzzy scoring/allocation when no fuzzy scoring is needed). Avoid per-entry temporary allocations in the hot search loop by precomputing normalized searchable forms in `TaxonomyIndex` where reasonable.
   - Tests: direct match for apostrophe-dropped forms with `is_typo_suggestion == false`; existing typo tests still pass; fuzzy fallback still returns candidates when no direct hits; case/punctuation variants remain consistent.

4. **Legacy `cli_runtime::apply_location` is non-interactive.**
   - Change its `EditOptions { no_prompt: false, ... }` to `no_prompt: true` so library/CLI callers do not block on stdin for ambiguous queries. Keep explicit CLI user-facing flows (if any interactive confirmation is intended) using `confirm_location` with `no_prompt: true` as already implemented.
   - Add/adjust test asserting ambiguous query returns Err promptly without reading stdin.

**Verification:**
- Focused new tests via `cargo test --test test_suite -- <filter>`
- `cargo test --lib` or targeted module tests for taxonomy/update
- `cargo clippy --all-targets --all-features -- -D warnings`

---

## Task 5: Thread progress and cooperative cancellation through shared core and CLI dispatch

**Files:**
- Modify: `src/organizer/engine.rs`
- Modify: `src/organizer/batch.rs`
- Modify: `src/organizer/reclassify.rs` (if needed for progress emission)
- Modify: `src/cli_runtime.rs`
- Modify: `src/types.rs` (only if progress/cancel helpers need extension)
- Test: `tests/test_suite/` progress/cancel tests (existing or new module registered in `main.rs`)

**Findings addressed:** P1 #13 (core/CLI side; GUI action-sheet behavior is in Task 7).

**Behavior to implement:**

1. **`run_organize_with_options` checks cancellation and emits progress throughout the pipeline.**
   - Keep existing public signature (`progress: Option<&ProgressSink>, cancel: Option<&CancelToken>`).
   - Check `check_cancelled` / `cancel.is_cancelled()` before and between long-running stages (model/taxonomy inference, scanning/bundle loop, hardlink/rename phase, catalog generation) and inside per-bundle loops where safe; return a clear cancelled error without leaving partial catalog/DB corruption beyond documented partial-run state. Emit `emit_progress` at start, stage transitions, and periodic item counts.
   - For fast reclassify path, check cancellation and emit progress before/after scoring/writing; pass token into a new internal helper `reclassify_from_cached_embeddings_with_control(db, root, args, progress, cancel)` while keeping existing public `reclassify_from_cached_embeddings` as wrapper with `None, None`.
   - Add tests:
     - Cancel before start returns error without DB writes.
     - Cancel triggered by progress observer after first event mid-organize/reclassify stops promptly and leaves manifest consistent (no partial bundle decisions from an interrupted batch; or restore savepoint).
     - Progress events are monotonic and include stage names.

2. **`run_command_with_progress` forwards progress/cancel to every long-running command.**
   - Wire token/progress through `run_clean`, `run_report`, `run_correct`, `run_location`, `run_render_catalog`, `run_organize_all`, and `Commands::Update` where cancellation can be honored. For `run_organize_all`, add `run_organize_all_with_progress(..., progress, cancel)` (or internal parameters) while keeping `pub fn run_organize_all` wrapper signature for API compatibility; check cancellation between child trips and emit per-trip progress.
   - Ensure no path ignores a cancelled token and later reports success; cancellation returns an `Err` containing "cancel".
   - Tests: `run_command_with_progress` cancellation for at least `organize-all` (multiple fixture trips) and one command such as `render-catalog` or `report`; verify progress events emitted and cancel error surfaces. Keep command descriptor/CLI tests green.

**Verification:**
- `cargo test --test test_suite -- <progress/cancel filter>`
- `cargo test --lib`
- `cargo clippy --all-targets --all-features -- -D warnings`
- Avoid public API breakage; if any public additions are needed update `lib.public-api.txt`.

---

## Task 6: Fix GUI curation state, stale async updates, dirty-root tracking, and snapshot path truth

**Files:**
- Modify: `avicull_gui/src/app.rs`
- Modify: `avicull_gui/src/catalog_grid.rs`
- Modify: `avicull_gui/src/inspector.rs`
- Modify: `avicull_gui/src/secondary_views.rs`
- Modify: `avicull_gui/src/loupe.rs` only if snapshot path updates require it
- Test: `avicull_gui/tests/rapid_curation.rs`, `avicull_gui/tests/secondary_views.rs`, `avicull_gui/tests/shell_navigation.rs`, plus new test file `avicull_gui/tests/state_regressions.rs` if appropriate (Cargo auto-discovers tests in `tests/`)

**Findings addressed:** P0 #8, P0 #9 (GUI undo failure), P1 #10, P1 #16, P1 #17 (search focus, filtered cursor, inspector thumbnail, failed write dirty, schedule retry/dirty restore), P0 #8 stale Review Diff.

**Behavior to implement:**

1. **Snapshot file paths stay truthful after in-place-rename/hierarchy edits.**
   - `apply_updated_pairs` must not blindly set `row.primary_image` / `row.current_path` to a pre-rename `bundle.primary_image` from `apply_single_bundle_correction`/`validation`.
   - After path-mutating edits (or in `apply_single_bundle_*` return values/secondary lookup), derive the post-edit active path/current_path from actual operations/disk (e.g. reload affected rows from `ManifestDb`/snapshot or expose a core helper that returns post-edit `(BundleDecision, AssetBundle)` rebased to the actual destination for `InPlaceRename`/`Hierarchy`). Ensure parent rollup and standalone paths are consistent; in hierarchy mode current_path remains the hardlink destination, not source.
   - Test: GUI edit in `InPlaceRename` updates row paths to existing renamed file (Inspector filename/reveal/Loupe use new path); hierarchy edit preserves hardlink `current_path`.

2. **Stale Review Diff cannot overwrite newer human edits.**
   - In `DbWriteJob::ApplyDiffBatch` (DB worker), re-read current live decision/row state for each requested row and ignore/return conflict for rows that became human-reviewed or changed since preview was generated. Do not rely solely on stale `row.is_human_reviewed`/`changed` flags captured in the preview. Return per-row skip/conflict info in outcomes/error so GUI toast is accurate and does not mark skipped rows applied.
   - Invalidate or reload `review_diff.rows` when any human edit/correction/validation/location change occurs (or mark preview stale so Take requires refreshed preview); ensure undo/path edits don't leave stale proposals active.
   - Test: load preview, apply a human correction to same bundle, then Take stale preview row -> newer override survives, UI reports skipped/conflict; no undo entry or DB mutation for skipped row.

3. **Undo failure does not wedge the stack.**
   - `undo_last_edit` must not push back a batch that partially reverted; on full failure before mutation it may retain entry for retry. Surface which batch failed and partial state. If `revert_edit_undo_entries` can partially fail, make it attempt all and return structured error; GUI should drop/annotate partial batch rather than wedging identical retries. Mark dirty roots only after successful/actual changes and restore prior dirty state on failure.
   - Test: force rollback failure on second entry after first reverts -> error surfaced naming partial rollback, stack doesn't retry already-reverted entry blindly; or if rolled back atomically, retry works. Prefer making core rollback all-or-nothing where feasible.

4. **`pending_dirty_roots` are acknowledged and never replay.**
   - Stop accumulating every historical dirty root until `drain_db_writer`. Either have each DB job return its `dirty_catalog_roots` in its reply so completion marks them directly, or drain/acknowledge only roots from jobs completed since last barrier; ensure a barrier does not re-mark already-cleared roots. Keep cross-archive dirty handling (late completion after archive switch still marks correct root).
   - Test: edit archive A, flush/reset dirty, switch/open archive B or call `drain_db_writer` -> A is not re-marked dirty and B does not render A; switching back does not cause repeated renders; pending collection stays bounded.

5. **Sticky async flags and stale completions reset safely.**
   - `open_archive` / `apply_archive_load_result` (Ok and Err paths) must reset operation flags that can wedge UI: `is_loading_archive`, `review_diff.is_loading/is_applying`, `locations.is_applying`, `evicted.is_hydrating`, `active_job`, and related pending state. On stale completion (generation mismatch), avoid leaving flags stuck; use operation tokens/generation per operation or ensure completion always clears its own flag when it belongs to the current archive.
   - Failed archive load must not leave the previous archive permanently disabled from Preview/Hydrate/Run; either restore previous flags cleanly or reset operation state while keeping snapshot usable.
   - Test in headless GPUI: failed load after successful archive leaves controls usable; slow superseded location/review/hydrate completion does not leave `is_applying`/`is_loading`/`active_job` stuck on new archive.

6. **Rapid curation state bugs.**
   - Clear `grid.search_focused` on grid card click and when switching away from CatalogGrid (and any other focus handoff), so keyboard shortcuts aren't swallowed into hidden search.
   - In `CatalogGridState::recompute`, preserve the next nearest active row when the active bundle is filtered out (e.g. choose next row at same index in new filtered list rather than always 0) so `Save & Next`/optimistic removal doesn't skip rows; preserve cursor for normal edits.
   - `render_inspector` must request the missing grid thumbnail (using grid cache request API) when preview is absent and not evicted, so Inspector doesn't stall on “Loading preview…”. Ensure not called every render duplicate (texture cache dedups in-flight).
   - Failed writes (correction/validation/location/review diff/undo) must restore prior dirty state exactly when they had marked it dirty; remove premature `mark_dirty` or capture previous state before marking. Already partly handled in Task 2 for locations; cover review diff and undo/validation/correction consistency.
   - `schedule_debounced_html_sync`: on render failure, mark root dirty AND schedule a retry (bounded backoff or re-debounce) instead of only toasting; `open_html_catalog` restores dirty state on render error (it has restore flag—verify path covers all errors and `drain_db_writer` after Task 7 async changes).
   - Add headless tests for: search focus + card click shortcut routing; filtered view validate+advance does not skip next row; Inspector requests missing preview; review diff apply failure cleans dirty state; render failure retries/reschedules (can test by injected bad root or pure helper).

**Verification:**
- `cd avicull_gui && cargo test --test rapid_curation --test secondary_views --test shell_navigation --test state_regressions`
- `(cd avicull_gui && cargo clippy --all-targets -- -D warnings)`
- `cargo check --all-targets` root if core helper changed; avoid touching `app.rs` only superficially—model with helpers to keep complexity manageable.

---

## Task 7: GUI UI-thread responsiveness, texture cache invariants, action-sheet cancellation, and quit safety

**Files:**
- Modify: `avicull_gui/src/app.rs`
- Modify: `avicull_gui/src/texture_cache.rs`
- Modify: `avicull_gui/src/catalog_grid.rs`
- Modify: `avicull_gui/src/loupe.rs`
- Modify: `avicull_gui/src/action_sheet.rs`
- Modify: `avicull_gui/src/main.rs`
- Modify: `avicull_gui/src/os_open.rs`
- Modify: `avicull_gui/src/prefs.rs`
- Modify: `avicull_gui/src/secondary_views.rs` / `inspector.rs` if per-render exists stats touched
- Test: `avicull_gui/tests/texture_cache_and_prefs.rs`, `avicull_gui/tests/action_sheets.rs`, `avicull_gui/tests/state_regressions.rs`, `avicull_gui/tests/shell_navigation.rs`

**Findings addressed:** P1 #11, P1 #12, P1 #13 GUI side, P1 #17 UI-thread I/O items, P2 #22 minor UI-thread/path-stat issues; quit race with action-sheet job.

**Behavior to implement:**

1. **Archive open / Open HTML / quit no longer block the UI thread.**
   - `open_archive`: move `drain_db_writer` + dirty HTML flush (`flush_html_now` semantics) to a background task or sequence barrier/flush off the UI thread before loading/switching; show loading state and only switch snapshot on completion. Do not call `rx.recv_timeout` on UI thread.
   - `flush_html_now` / `HtmlSyncCoordinator::flush_all` must not run on UI thread from click handlers; `open_html_catalog` should asynchronously drain/flush/render then open the HTML path in default app, restoring dirty on all error paths.
   - `main.rs` `on_app_quit`: cancel running action-sheet job, drain/flush off UI thread or wait bounded on background/worker while preserving last state; avoid racing a running action-sheet worker. Add a testable `prepare_for_quit`/shutdown helper on `AvicullApp` exercised headlessly, and main uses it.
   - Replacing sync `sync_channel(0)` barrier with bounded async barrier is fine; ensure no UI-thread `block_on`/sleep.

2. **Texture cache generation and over-budget behavior.**
   - Use one monotonic viewport generation source shared by `grid_cache`, `loupe_cache`, and `grid.viewport_generation`, or make `TextureCache::reset` not desynchronize loupe/grid generations. After archive reload, loupe high-res requests must not be rejected as stale, and setting grid generation after reset must never lower a cache's current generation (use `fetch_max`/monotonic helper).
   - `run_job`: check `LruStore::insert` return value. When decoded image exceeds budget and cannot be inserted, record it in a bounded negative/oversize cache (and do not mark `dirty`), so it is not re-decoded/re-requested in an infinite loop. Ensure legitimate later requests after cache clear/negative clear can retry if budget changes/hydration.
   - Tests (extend `texture_cache_and_prefs.rs`):
     - `TextureCache` monotonic generation helper / reset preserves loupe high-res request acceptance after second `reset` and grid generation set.
     - Over-budget image inserted via `process_next_job` is negatively cached, not dirty, and subsequent `request` does not enqueue another decode; stats don't churn.
     - Loupe high-res request after archive reset is served (use deterministic worker_count=0).
   - Fix `catalog_grid.rs` `viewport_generation` update to use the shared/monotonic generation and never decrease.

3. **Action-sheet progress/cancel honest and safe.**
   - GUI worker commands must force non-interactive `no_prompt = true` for all command invocations (Correct/Location/Organize/Reclassify/OrganizeAll/Scan/etc.) per spec. Inspect `build_commands`/`ActionSheetState` conversion and set `no_prompt = true` for GUI-generated CLI commands (root core APIs also edited where needed).
   - Wire `CancelToken`/ProgressSink through `run_command_with_progress` and commands whose Task 5 implementation now supports cancellation/progress. For commands that cannot cancel (e.g. `Update`/`Report` checks/report generation or commands without loop check), either support cancel at safe points or hide/disable Cancel button and log "Cannot cancel"; ensure `request_cancel` does not claim cancellation that never happens, and `running` resets when worker finishes/errors.
   - `Report` cancel/Update cancel: stop ignoring cancel; at least check token before/after long work and update UI state; Cancel UI present only when `sheet.cancel.is_some()` and semantics honest.
   - Action-sheet `running`/`cancel`/`active_job` must clear on all completion/error paths including stale generation. Ensure closing/quit cancels worker and avoids stale updates touching new archive.
   - Tests: GUI action sheet generated commands have `no_prompt == true`; cancel during a cancellable long command stops and resets running/active_job; non-cancellable command hides/disables cancel or reports not cancellable and completes state cleanly; quit helper cancels active job.

4. **Move remaining UI-thread/blocking I/O off the UI thread.**
   - Report “Save…” (`action_sheet.rs`): run `write_file_atomically` on `background_executor`/thread and update sheet state on completion; keep UI responsive.
   - `os_open` calls from click handlers (`open_url`, `open_path_in_default_app`, `reveal_in_finder`): invoke via background executor/task and report errors asynchronously instead of blocking click handler.
   - Prefs persistence: stop synchronous `create_dir_all` + write + `sync_all` + rename on every sidebar/inspector toggle on UI thread; batch/debounce saves on background worker (while preserving explicit `save_to` API behavior for tests) or move `save_prefs_if_enabled` to background executor. Ensure tests can await persistence deterministically (`persist=false` headless unaffected; add a test with explicit flush helper).
   - Avoid per-render `Path::exists()` stats on UI thread: cache `is_local`/`is_evicted` on `CatalogRow` and update only on load/hydration/edits; `CatalogRow::active_primary_path` itself should stay pure (no filesystem metadata). Remove `Path::exists()` from `inspector.rs` / `secondary_views.rs` render paths by using cached row flags.
   - Keep `os_open` narrow allow attribute function-level (Task 8 tightens clippy); prefs allow narrow function-level.

5. **Operation state and shutdown tests.**
   - Add headless tests in `state_regressions.rs` / `action_sheets.rs` for quit helper clearing running job, non-blocking open_html? (test async orchestration with TestAppContext timers), prefs background save flush, and no per-render stat regression if testable via `CatalogRow` field semantics.

**Verification:**
- `cd avicull_gui && cargo test --test texture_cache_and_prefs --test action_sheets --test state_regressions --test shell_navigation`
- `(cd avicull_gui && cargo clippy --all-targets -- -D warnings)`
- Root `cargo check --all-targets` if shared core APIs touched.

---

## Task 8: Guardrails, lockfile, bundler, CI, and documentation/UAT refresh

**Files:**
- Modify: `avicull_gui/Cargo.lock`
- Modify: `avicull_gui/Cargo.toml`
- Modify: `avicull_gui/clippy.toml`
- Modify: `avicull_gui/src/os_open.rs` (narrow allow to functions) and `avicull_gui/src/prefs.rs` (narrow allow to `save_to`/helper only)
- Modify: `scripts/assert_gui_ui_only.py`
- Modify: `scripts/bundle_gui_app.sh`
- Modify: `.github/workflows/pr_checks.yml`
- Modify: `.github/workflows/release_on_merge.yml`
- Modify: `docs/superpowers/uat/2026-12-31-gpui-multimodal-uat.md`
- Modify: `docs/superpowers/specs/2026-12-31-gpui-desktop-app-design.md`
- Modify: `README.md`, `CONTRIBUTING.md` (only drifted facts)
- Tests: Python guardrail tests (`tests/test_assert_gui_ui_only.py` or existing tests path—inspect `tests/` and add), shellcheck/bundler manual verification; maybe `tests/test_suite/test_guardrail_*`

**Findings addressed:** P2 #18, #19, #20, #21, #22 (docs/links/counts; UAT metadata; CI drift).

**Behavior to implement:**

1. **Nested GUI lockfile and `--locked` enforcement.**
   - Refresh `avicull_gui/Cargo.lock` to match root `Cargo.toml` version (e.g. `cargo update --manifest-path avicull_gui/Cargo.toml -p avicull` or `cargo generate-lockfile`/`cargo check` with `--locked` verification) so `cd avicull_gui && cargo tree --locked -p avicull --depth 0` succeeds and shows current version.
   - Use `--locked` in GUI CI `cargo fmt --check`/`clippy`/`test` (fmt doesn't take locked; use for build/clippy/test) and in `scripts/bundle_gui_app.sh` cargo build.
   - Update `release_on_merge.yml` version bump job to regenerate and stage/commit `avicull_gui/Cargo.lock` when `avicull` version changes (or run `cargo update -p avicull` / `cargo check --manifest-path avicull_gui/Cargo.toml --locked` after bump? Need update lockfile via cargo update offline with path dep; ensure workflow succeeds in CI).

2. **Strengthen pure-UI guardrails to match spec.**
   - `avicull_gui/clippy.toml`: add missing disallowed methods/types relevant to archive/filesystem mutation: `std::fs::write`, `std::fs::create_dir`, `std::fs::create_dir_all`, `std::fs::set_permissions`, `std::fs::OpenOptions::open`, `std::fs::File::create`, `std::os::unix::fs::symlink`, `std::os::unix::fs::hard_link`, plus existing rename/hard_link/remove/copy and `std::process::Command::new`, `rusqlite::Connection`. Add `std::fs::read_to_string`? Only mutation guard required; keep reads allowed for prefs/view needs? Spec says deny archive filesystem mutations; include write/create/symlink.
   - `avicull_gui/Cargo.toml`: add root lint floor where applicable without breaking GPUI test code: `unsafe_code = "deny"` (if supported by Cargo lint config; set in `[lints.rust] unsafe_code = "deny"` or workspace lints), clippy `unwrap_used`, `expect_used`, `panic`, `todo` as `deny` for production if feasible; test code must not rely on unwrap/expect? Existing GUI tests likely use `expect`/`unwrap` heavily; check root style. If linting all targets would fail tests, configure `#![cfg_attr(not(test), deny(...))]` or crate-level lint attributes for lib/bin and allow in tests; guarantee production library/binary denies unsafe/panic/unwrap. Do not weaken existing root lint floor.
   - Narrow `os_open.rs` module-wide allow to only the specific function(s) using `Command::new`; narrow `prefs.rs` function-level allow to only persistence helper(s). Ensure clippy passes with newly disallowed methods.
   - Fix `scripts/assert_gui_ui_only.py`:
     - Enforce only `normal` dependency kind for GUI boundary? Review says dev/build deps can pull forbidden crates; spec says dependency firewall forbids functional crates. Decide: forbid forbidden functional crates in *all* dependency kinds (normal, dev, build), while still allowing dev utilities in an explicit allowed list or current allowlist applies to all kinds except documented dev deps? Simplest strong guard: check every dependency kind against `ALLOWED_GUI_DEPS` plus `ALLOWED_DEV_DEPS = {"tempfile", "gpui"}`? `gpui` dev has test-support feature same crate; tempfile allowed. Build deps must be in allowed normal deps (none currently). Use `ALLOWED_GUI_DEPS` for normal/build, `ALLOWED_GUI_DEV_DEPS` for dev (e.g. `tempfile`, `gpui` already normal) or forbid `FORBIDDEN_FUNCTIONAL_DEPS` in all kinds. Ensure `FORBIDDEN_FUNCTIONAL_DEPS` is actually used. Also check dependency source/provenance: reject path/git dependencies except `avicull` (and workspace/path `../`), reject patched crates? `cargo metadata --no-deps` gives dep dict fields `path`, `source`, `kind`, `name`, `rename`, `optional`, `uses_default_features`, `features`, `target`. Validate normal/build dependencies are in allowed set and their `path`/`source` matches allowed (e.g. avicull path ends `/avicull` or `kind` path; others must be registry/crates.io source not git/path). Handle workspace root package selection: select package whose `manifest_path` resolves to provided manifest path (canonicalize), not first `source is None`; if workspace root synthetic package maybe cargo metadata `--no-deps --manifest-path` returns target package? Verify with test. Add Python unit tests for: forbidden functional dep in dev/build fails; path dep aliased to allowed name fails; `[patch]` source path fails; allowed manifest passes; manifest selection works from nested cwd.
   - Add guardrail test verifying `clippy.toml` contains required methods? Existing Python tests maybe; add unit tests for script and perhaps a static test verifying os_open/prefs allow placements? Keep reasonable.

3. **Bundler and CI hardening.**
   - `scripts/bundle_gui_app.sh`:
     - Build with `--locked` (release and debug).
     - Resolve built binary path from `cargo metadata --format-version 1` `target_directory` (or `CARGO_TARGET_DIR`) and profile, respecting target triple/`--target` if used; do not hardcode `avicull_gui/target`.
     - After plist generation/write: run `plutil -lint`.
     - Codesign: default ad-hoc `codesign --force --deep --sign -` (allow `AVICULL_CODESIGN_IDENTITY` override), verify `codesign --verify --deep --strict --verbose=2`; support optional notarization via env (`AVICULL_NOTARIZATION_PROFILE` -> `xcrun notarytool submit --wait` + `xcrun stapler staple`) and document usage. Fix any malformed Info.plist duplicate closing tag found during audit.
     - Keep `rm -rf` safety checks (ensure output basename ends `.app`, non-root, canonicalization inside? Existing basename check; maybe reject `/Applications`? not necessary).
   - `.github/workflows/pr_checks.yml` GUI job:
     - Run `assert_gui_ui_only.py` (with new tests? root Python suite already covers script tests).
     - Use `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`.
     - Add macOS bundle smoke: `./scripts/bundle_gui_app.sh --debug --output target/Avicull.app`, `plutil -lint ...`, `codesign --verify --deep --strict --verbose=2 ...`.
     - Add GUI-edited HTML parity check: add a deterministic GUI test/example (e.g. `avicull_gui/tests/html_parity.rs` or an example binary) that loads/edits a fixture archive via shared core with refresh catalog, then run `scripts/validate_archive_parity.py` on its output in CI. If test output path needs persistence, use a new example or env-driven test writing under `target/e2e-fixtures`; ensure CI command works from repo root and cleans temp. Keep scope minimal and deterministic.
   - `CONTRIBUTING.md` update described CI commands/workflow runner (cargo test actual llvm-cov/nextest command; macos-15 release runner; GUI job) so docs match workflows.

4. **Docs/UAT metadata refresh.**
   - `docs/superpowers/specs/2026-12-31-gpui-desktop-app-design.md`: fix `shaleensharma/avicull` links to `sharmask7777/avicull`; say 15 active subcommands/action sheets (or clarify descriptor count including `help` consistently with `src/cli_descriptors.rs`).
   - `README.md` and any docs mentioning 14 commands: update to 15, consistent inventory.
   - `docs/superpowers/uat/2026-12-31-gpui-multimodal-uat.md`: update version to current root version, test counts to actual current counts after all tasks, add missing `Correct` action-sheet checklist item, and clearly record automated test evidence + honest visual capture status. If real screenshots cannot be captured in this environment, state that explicitly as remaining manual sign-off rather than claiming completion; include exact commands/results run and pending checklist. (Do not fabricate screenshots or test results.)
   - Add a short note documenting UAT/visual status in PR body later (controller).

5. **Small misc:**
   - Fix any docs/spec count mismatch (14 vs 15).
   - If Task 7 left `os_open`/`prefs` allow broad, this task narrows and re-runs clippy.
   - Verify `scripts/verify_python.sh`/Python tests include new `assert_gui_ui_only` tests and coverage ≥95%; run `uv run pytest tests/test_assert_gui_ui_only.py` (adjust path if tests live elsewhere).

**Verification:**
- `cd avicull_gui && cargo tree --locked -p avicull --depth 0`
- `python3 scripts/assert_gui_ui_only.py` and its Python tests
- `cd avicull_gui && cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked`
- `./scripts/bundle_gui_app.sh --debug --output target/Avicull.app && plutil -lint target/Avicull.app/Contents/Info.plist && codesign --verify --deep --strict --verbose=2 target/Avicull.app`
- Run workflow YAML syntax check if available (`ruby -e 'require "yaml"; YAML.load_file(...)'` or `python3 -c yaml`? Use installed tool; at least inspect).
- Python verification suite `uv run pytest` focused + `ruff`/`mypy` if configured.

---

## Final Controller Verification (after all tasks)

1. Dispatch final whole-branch review to a fresh independent subagent with `model: opencode/deepseek-v4.1-flash-free`; remediate BLOCKING findings via implementer + scoped re-review.
2. Run root focused tests + GUI tests + `./scripts/verify.sh` stages (fmt, check, clippy, dylint/public-api, root tests, Python, deny, Playwright/parity, rustdoc) and fix failures.
3. Commit any final fixes, push branch `fix/gpui-pr117-followups`, open PR against `main` with summary + test evidence + residual risk note if any.
4. Watch CI to green (using `gh pr checks --watch` or API), fix any failures, ensure PR mergeable.
