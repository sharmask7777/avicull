# Human Review State Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add an explicit `ReviewState` (`none`, `human_validated`, `human_corrected`) across `BundleDecision`, SQLite, `avicull correct --validate`, `in-place-rename`, `reconcile`, and `catalog.html` so human-reviewed items are promoted to `ConfirmedSpecies`, drop `Needs_Review_` in filenames, are protected from AI overwrites on normal re-runs, and render with secondary badges, filter pills, and one-click validation in `catalog.html`.

**Architecture:** `ReviewState` is stored on `BundleDecision` and persisted in SQLite (`bundles` and `bundle_decisions` tables) alongside `is_user_override` (kept `true` whenever `review_state != ReviewState::None`). `avicull correct` gains `--validate` to promote a `NeedsReview` item to `ConfirmedSpecies` with `HumanValidated` without changing species/category, while manual overrides set `HumanCorrected`; `in-place-rename` and `hierarchy` automatically drop `Needs_Review_` / `_Needs_Review/` when `routing_tier == ConfirmedSpecies`, and `catalog.html` updates card state immediately in-browser while queueing `avicull correct` commands.

**Tech Stack:** Rust (`clap`, `rusqlite`, `serde`, `serde_json`), Vanilla JS/HTML/CSS in `src/catalog/template.rs`, `cargo test --test test_suite`, `uv run pytest` (Playwright UI tests if applicable).

**Spec:** `docs/superpowers/specs/2026-12-11-human-review-state-design.md`

## Global Constraints

- Default `--mode in-place` is strictly read-only on source media; write only to `<input>/avicull_catalog_files/` (or `.avicull/`) and `<input>/catalog.html`.
- `Cargo.toml` denies `unsafe_code`, `pedantic`, `unwrap_used`, `panic`, `todo`, `redundant_clone`, and `cognitive_complexity`.
- TDD Iron Law: never write production code without a failing test first; register all Rust integration tests in `tests/test_suite/main.rs`.
- Backward compatibility: existing SQLite rows and `bundle_json` blobs without `review_state` must deserialize cleanly, mapping `is_user_override = 1` with missing/`none` `review_state` to `ReviewState::HumanCorrected`.
- `catalog.html` remains a zero-server static HTML file generating `avicull` CLI commands.

## Review Focus

1. **Legacy `bundle_json` & SQLite migration**: Opening a pre-existing `manifest.sqlite` where `is_user_override = 1` and `review_state` column is absent must migrate to `review_state = 'human_corrected'` without data loss (pinned in Task 2).
2. **`avicull correct --validate` on `NoBirdDetected` vs `NeedsReview`**: Validating a `NeedsReview` bird promotes it to `ConfirmedSpecies`, whereas validating a `NoBirdDetected` frame keeps `RoutingTier::NoBirdDetected` instead of corrupting it to `ConfirmedSpecies` (pinned in Task 3).
3. **`in-place-rename` stripping existing `Needs_Review_` on disk**: When a file on disk is already named `DSC_0042_Needs_Review_Bird_Painted_Stork_20251002.NEF` and is validated or corrected, `avicull correct` and `in-place-rename` must rename primary + companions + sidecars to drop `Needs_Review_` atomically (pinned in Task 4).
4. **Re-run protection for `HumanValidated`**: Normal `avicull organize` re-runs (without `--reclassify`) must not overwrite a `HumanValidated` bundle even when its AI confidence was low (pinned in Task 4).
5. **`catalog.html` immediate state & filter counts**: Clicking `✓ Validate` or overriding a species in `catalog.html` while filtered to `Needs Review` must immediately update stats/filter pills, promote the card to `Confirmed` + `Human-Validated` / `Human-Corrected`, and generate valid `avicull correct` commands (pinned in Task 5 & Task 6).

---

### Task 1: `ReviewState` Enum & `BundleDecision` Serialization

**Files:**
- Modify: `src/types.rs:665-745`
- Test: `tests/test_suite/test_classification_types.rs` (or `tests/test_suite/test_portable_deserialization.rs`)

**Interfaces:**
- Produces:
  - `pub enum ReviewState { None, HumanValidated, HumanCorrected }` with `Default` (`ReviewState::None`), `Copy`, `Clone`, `Debug`, `PartialEq`, `Eq`, `Serialize`, `Deserialize` (`#[serde(rename_all = "snake_case")]`), `as_str(&self) -> &'static str`, and `FromStr`.
  - `BundleDecision.review_state: ReviewState` (`#[serde(default)]`).
  - `BundleDecision::is_human_reviewed(&self) -> bool` returning `self.is_user_override || self.review_state != ReviewState::None`.

- [ ] **Step 1: Write failing deserialization and helper tests**

In `tests/test_suite/test_classification_types.rs`, add tests:
- `test_review_state_defaults_and_legacy_deserialization`: deserializes a legacy `BundleDecision` JSON without `review_state` and `is_user_override: false` -> `ReviewState::None`; deserializes legacy JSON without `review_state` and `is_user_override: true` -> `ReviewState::HumanCorrected` (or verifies explicit `"human_validated"` / `"human_corrected"` round-trip).
- `test_bundle_decision_is_human_reviewed`: asserts `is_human_reviewed()` is `false` for `None` + `is_user_override: false`, and `true` for `HumanValidated` or `HumanCorrected`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test test_suite -- test_review_state_defaults_and_legacy_deserialization`
Expected: FAIL with compile error (`ReviewState` not found).

- [ ] **Step 3: Implement `ReviewState` and update `BundleDecision` in `src/types.rs`**

Add `pub enum ReviewState` with `#[serde(rename_all = "snake_case")]`, `as_str()`, `FromStr`, and `Default`. Add `pub review_state: ReviewState` to `BundleDecision` and `BundleDecisionHelper` (`#[serde(default)]`). In `Deserialize for BundleDecision`, if `helper.review_state == ReviewState::None && helper.is_user_override`, normalize to `ReviewState::HumanCorrected`. Add `pub fn is_human_reviewed(&self) -> bool` on `BundleDecision`. Update any struct literals in `src/` and `tests/` that construct `BundleDecision` directly (e.g., `src/burst.rs:275`, `src/catalog/mod.rs`, test fixtures) to include `review_state: ReviewState::None` (or `..Default::default()` where applicable).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --test test_suite -- test_classification_types`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/types.rs src/burst.rs tests/test_suite/
git commit -m "feat(types): add ReviewState enum to BundleDecision with legacy deserialization"
```

---

### Task 2: SQLite `review_state` Column, Migration, & `ManifestDb` Methods

**Files:**
- Modify: `src/db.rs:260-285,380-415,565-605,630-665,1280-1350,2620-2640,2805-2980`
- Test: `tests/test_suite/test_db.rs`

**Interfaces:**
- Consumes: `ReviewState` from `src/types.rs`.
- Produces:
  - `ManifestDb::update_bundle_override_with_review_state(&self, bundle_id: &str, category: &str, new_species_slug: &str, routing_tier: RoutingTier, final_conf: f32, review_state: ReviewState) -> Result<()>` (or adds `review_state: ReviewState` parameter to `update_bundle_override_with_category` and updates callers).
  - `ManifestDb::validate_bundle(&self, bundle_id: &str, routing_tier: RoutingTier) -> Result<()>` (sets `routing_tier`, `final_conf = 1.0`, `is_user_override = 1`, `review_state = 'human_validated'`).

- [ ] **Step 1: Write failing DB migration and persistence tests**

In `tests/test_suite/test_db.rs`, add tests:
- `test_db_migrates_legacy_user_override_to_human_corrected`: creates a legacy SQLite schema without `review_state`, inserts a row with `is_user_override = 1`, opens via `ManifestDb::open`, and asserts `get_all_bundles` / `query_decisions` returns `ReviewState::HumanCorrected`.
- `test_db_persists_human_validated_state`: inserts a `NeedsReview` bundle, calls `validate_bundle`, and asserts `routing_tier == RoutingTier::ConfirmedSpecies`, `is_user_override == true`, and `review_state == ReviewState::HumanValidated`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test test_suite -- test_db_migrates_legacy_user_override_to_human_corrected`
Expected: FAIL (`validate_bundle` not found / `review_state` not persisted).

- [ ] **Step 3: Implement schema migration, read/write SQL, and `validate_bundle` in `src/db.rs`**

Add `review_state TEXT NOT NULL DEFAULT 'none'` to `CREATE TABLE` for `bundles` and `bundle_decisions`, add `has_column` + `ALTER TABLE ... ADD COLUMN review_state TEXT NOT NULL DEFAULT 'none'` migration, and run `UPDATE ... SET review_state = 'human_corrected' WHERE is_user_override = 1 AND review_state = 'none'` during migration. Update `SELECT`/`INSERT`/`UPDATE` queries in `src/db.rs` to read and write `review_state`, and add `validate_bundle` (and pass `ReviewState::HumanCorrected` in `update_bundle_override_with_category`).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --test test_suite -- test_db`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/db.rs tests/test_suite/test_db.rs
git commit -m "feat(db): persist and migrate review_state in manifest SQLite tables"
```

---

### Task 3: `avicull correct --validate` CLI & Organizer Logic

**Files:**
- Modify: `src/cli.rs:419-443`
- Modify: `src/main.rs` (where `Commands::Correct` is dispatched)
- Modify: `src/organizer/correct.rs:653-850`
- Test: `tests/test_suite/test_cli_correct.rs`

**Interfaces:**
- Consumes: `ReviewState` (`src/types.rs`), `ManifestDb::validate_bundle` (`src/db.rs`).
- Produces:
  - `CorrectArgs.validate: bool` (`--validate`).
  - `apply_bundle_validation(db: &ManifestDb, operating_root: &Path, mode: OrganizationMode, file_query: &str, input_root: Option<&Path>, propagate_burst: bool) -> Result<Vec<(BundleDecision, AssetBundle)>>` (or `review_state: ReviewState` branching inside `apply_bundle_correction_with_category`).

- [ ] **Step 1: Write failing tests for `avicull correct --validate` and manual override**

In `tests/test_suite/test_cli_correct.rs`, add tests:
- `test_correct_validate_promotes_needs_review_to_human_validated`: creates a `NeedsReview` bundle (`Bird` / `Painted_Stork`), calls validation without `--species`, and asserts `routing_tier == ConfirmedSpecies`, `review_state == ReviewState::HumanValidated`, `is_user_override == true`, and species remains `Painted_Stork`.
- `test_correct_validate_preserves_no_bird_detected_tier`: creates a `NoBirdDetected` bundle, runs `--validate`, and asserts `routing_tier == NoBirdDetected` and `review_state == ReviewState::HumanValidated`.
- `test_correct_manual_override_sets_human_corrected`: runs `apply_bundle_correction_with_category` with a new species and asserts `review_state == ReviewState::HumanCorrected` and `routing_tier == ConfirmedSpecies`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test test_suite -- test_correct_validate_promotes_needs_review_to_human_validated`
Expected: FAIL (`--validate` / `apply_bundle_validation` not defined).

- [ ] **Step 3: Implement `--validate` in `src/cli.rs`, `src/main.rs`, and `src/organizer/correct.rs`**

Add `#[arg(long, default_value_t = false)] pub validate: bool` to `CorrectArgs`. In `src/main.rs`, when `args.validate` is `true`, dispatch to `apply_bundle_validation` (which preserves existing species/category, promotes `NeedsReview` -> `ConfirmedSpecies` while keeping `NoBirdDetected`, sets `ReviewState::HumanValidated`, and runs the active `mode` file relocation/rename + `catalog.html` update). Ensure normal `apply_bundle_correction_with_category` sets `ReviewState::HumanCorrected`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --test test_suite -- test_cli_correct`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/cli.rs src/main.rs src/organizer/correct.rs tests/test_suite/test_cli_correct.rs
git commit -m "feat(correct): add --validate flag to mark bundles HumanValidated"
```

---

### Task 4: `in-place-rename`, `reconcile`, and `should_reclassify_bundle` Protection

**Files:**
- Modify: `src/organizer/inplace.rs`
- Modify: `src/organizer/reconcile.rs:240-270,560-645`
- Modify: `src/organizer/mod.rs:668-686`
- Modify: `src/organizer/engine.rs:1292-1306`
- Test: `tests/test_suite/test_inplace_rename.rs`, `tests/test_suite/test_reconcile_moves.rs`, `tests/test_suite/test_human_override_preservation.rs`

**Interfaces:**
- Consumes: `BundleDecision::is_human_reviewed(&self) -> bool`, `ReviewState`.
- Produces: Atomic `in-place-rename` stripping of `Needs_Review_` for validated/corrected bundles, `reconcile` setting `HumanValidated` vs `HumanCorrected`, and `should_reclassify_bundle` locking both.

- [ ] **Step 1: Write failing tests for `in-place-rename`, `reconcile`, and re-run lock**

- In `tests/test_suite/test_inplace_rename.rs`: `test_inplace_rename_strips_needs_review_after_validation` — starts with `DSC_0042_Needs_Review_Bird_Painted_Stork_20251002.NEF` (+ `.xmp` sidecar) on disk, runs `avicull correct --validate --mode in-place-rename`, and asserts the file + sidecar are renamed to `DSC_0042_Bird_Painted_Stork_20251002.NEF` (+ `.xmp`) with no `Needs_Review_` token.
- In `tests/test_suite/test_reconcile_moves.rs`: `test_reconcile_manual_needs_review_removal_sets_human_validated` — renames an in-place file on disk to drop `Needs_Review_` without changing species, runs `reconcile`, and asserts `review_state == ReviewState::HumanValidated`.
- In `tests/test_suite/test_human_override_preservation.rs`: `test_human_validated_preserved_across_organize_rerun` — asserts `should_reclassify_bundle` returns `false` when `review_state == ReviewState::HumanValidated` and `force_reclassify == false`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --test test_suite -- test_inplace_rename_strips_needs_review_after_validation test_reconcile_manual_needs_review_removal_sets_human_validated test_human_validated_preserved_across_organize_rerun`
Expected: FAIL

- [ ] **Step 3: Update `inplace.rs`, `reconcile.rs`, `mod.rs`, and `engine.rs`**

- Verify `inplace.rs` (`plan_inplace_renames` / `rename_bundle_inplace`) strips `Needs_Review_` when `routing_tier == RoutingTier::ConfirmedSpecies` and `decompose_filename` extracts the true `original_stem` from `Needs_Review_`-prefixed filenames.
- In `reconcile.rs`, set `updated_dec.review_state = if is_species_diff { ReviewState::HumanCorrected } else { ReviewState::HumanValidated }` when `is_promoted` or `is_species_diff` occurs.
- In `should_reclassify_bundle` (`src/organizer/mod.rs`) and `engine.rs`, use `existing_decision.is_human_reviewed()` so both `HumanValidated` and `HumanCorrected` are preserved when `!force_reclassify`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --test test_suite -- test_inplace_rename test_reconcile_moves test_human_override_preservation`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/organizer/inplace.rs src/organizer/reconcile.rs src/organizer/mod.rs src/organizer/engine.rs tests/test_suite/
git commit -m "feat(organizer): strip Needs_Review_ on review, infer ReviewState in reconcile, and lock HumanValidated"
```

---

### Task 5: `catalog.html` Badges, Filter Pills, Quick-Validate Button, & Immediate State

**Files:**
- Modify: `src/catalog/mod.rs:250-380,507-580`
- Modify: `src/catalog/template.rs` (filter bar, card rendering, detail modal, bulk bar, JS state & command generator)
- Test: `tests/test_suite/test_catalog.rs`, `tests/test_suite/test_catalog_html_generation.rs`

**Interfaces:**
- Consumes: `ReviewState` (`src/types.rs`).
- Produces:
  - `CatalogItem.review_state: ReviewState` (`#[serde(default)]`).
  - `CatalogStats.human_validated_count: usize`, `CatalogStats.human_corrected_count: usize`.
  - Rendered `catalog.html` with `Human-Validated` / `Human-Corrected` filter pills, secondary badges, `✓ Validate` buttons (card footer, modal, bulk bar), and immediate in-browser state updates + `avicull correct --validate` command generation.

- [ ] **Step 1: Write failing catalog serialization and HTML generation tests**

In `tests/test_suite/test_catalog.rs` and `tests/test_suite/test_catalog_html_generation.rs`, add tests:
- `test_catalog_stats_counts_human_validated_and_corrected`: builds `CatalogItem`s with `ReviewState::HumanValidated` and `ReviewState::HumanCorrected`, calls `count_catalog_stats`, and asserts `human_validated_count == 1`, `human_corrected_count == 1`, and `confirmed_count == 2`.
- `test_catalog_html_renders_review_pills_badges_and_validate_controls`: generates `catalog.html` with one `NeedsReview`, one `HumanValidated`, and one `HumanCorrected` item; asserts HTML contains `data-filter="HumanValidated"`, `data-filter="HumanCorrected"`, `Human-Validated`, `Human-Corrected`, and `avicull correct --validate`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --test test_suite -- test_catalog_stats_counts_human_validated_and_corrected test_catalog_html_renders_review_pills_badges_and_validate_controls`
Expected: FAIL

- [ ] **Step 3: Implement `CatalogItem`/`CatalogStats` fields and update `src/catalog/template.rs`**

- Add `review_state: ReviewState` to `CatalogItem` (populated from `decision.review_state` in `from_bundle_and_decision`) and `human_validated_count` / `human_corrected_count` to `CatalogStats` and `count_catalog_stats`.
- In `src/catalog/template.rs`:
  - Add `Human-Validated ({human_validated_count})` and `Human-Corrected ({human_corrected_count})` filter pills (`data-filter="HumanValidated"`, `data-filter="HumanCorrected"`), and update `setFilter` / `applyFilters` to filter by `item.review_state`.
  - Render secondary badges (`✓ Human-Validated`, `✎ Human-Corrected`) next to `Confirmed` on cards and in the detail modal.
  - Add `✓ Validate` quick-button on `NeedsReview` cards (`onclick="event.stopPropagation(); validateItem('...')"`), in the detail modal, and in the multi-select bulk action bar (`✓ Mark Validated`).
  - Update JS handlers for both `validateItem(id)` and species override application so they immediately mutate the in-memory `CATALOG_DATA` item (`routing_tier = 'ConfirmedSpecies'`, `review_state = 'human_validated'` or `'human_corrected'`), re-render stats/filter counts/grid, and append `avicull correct --validate --file "..."` (or `avicull correct --category ... --species ... --file "..."`) to the command output.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --test test_suite -- test_catalog`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/catalog/mod.rs src/catalog/template.rs tests/test_suite/test_catalog.rs tests/test_suite/test_catalog_html_generation.rs
git commit -m "feat(catalog): add Human-Validated and Human-Corrected badges, filter pills, and quick-validate UI"
```

---

### Task 6: Browser UI & Full Verification Gate

**Files:**
- Modify/Create: Playwright UI test (check `tests/` for existing Playwright catalog tests)
- Verify: `./scripts/verify.sh`

- [ ] **Step 1: Write Playwright test for `catalog.html` validate & override UI flow**

Locate the existing Playwright catalog test in `tests/` and add a test verifying:
- Opening a generated `catalog.html` with a `NeedsReview` card, clicking `✓ Validate` on the card immediately updates the card badge to `Confirmed` + `Human-Validated`, increments the `Human-Validated` filter pill count, decrements `Needs Review`, and outputs `avicull correct --validate --file "..."` in the command box.
- Filtering by `Human-Validated` and `Human-Corrected` pills shows only matching items.

- [ ] **Step 2: Run the Playwright test**

Run: `uv run pytest <playwright_test_file>`
Expected: PASS

- [ ] **Step 3: Run full verification gate**

Run: `./scripts/verify.sh`
Expected: All 8 stages pass (Rust clippy/pedantic, unit & integration tests, Python checks, Playwright, rustdoc).

- [ ] **Step 4: Commit**

```bash
git add tests/
git commit -m "test(ui): verify catalog.html human review badges, filters, and validate flow"
```
