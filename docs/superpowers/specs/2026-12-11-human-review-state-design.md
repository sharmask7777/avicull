# Human Review State Design (`Human-Validated` & `Human-Corrected`)

**Date:** 2026-12-11
**Status:** Draft (pending builder check & user approval)

## 1. Intent & Why

In `avicull`, uncertain AI classifications are routed to `NeedsReview` (`_Needs_Review/` in `hierarchy` mode, `Needs_Review_` filename token in `in-place-rename` mode, and the `Needs Review` badge/filter in `catalog.html`).

Two gaps currently break the human review workflow:
1. **Reclassifying doesn't clear the visual review state in `catalog.html`**: When a user manually overrides a `Needs Review` item in `catalog.html`, it still appears as `Needs Review` in the UI until external commands are run and the catalog is regenerated.
2. **No way to validate a correct `Needs Review` guess**: When the AI's low-confidence guess is actually right, there is no action in `catalog.html` or `avicull` to mark it as reviewed without changing its species.

This feature introduces an explicit human review state that distinguishes **Human-Validated** (human confirmed the AI's classification) from **Human-Corrected** (human overrode the species or category), promotes reviewed items to `ConfirmedSpecies`, adapts `in-place-rename` and `hierarchy`, and locks reviewed items against AI overwrites on normal re-runs.

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- Track explicit human review state per bundle in SQLite (`none`, `human_validated`, `human_corrected`).
- Promote any human-reviewed item (validated or corrected to a subject) to `RoutingTier::ConfirmedSpecies`.
- Adapt `in-place-rename` to omit `Needs_Review_` for reviewed items and strip `Needs_Review_` from previously renamed files on re-run or `avicull correct`.
- Keep `hierarchy` routing consistent (reviewed items route to `<Species>/` instead of `_Needs_Review/<Species>/`).
- Protect both `Human-Validated` and `Human-Corrected` items from AI overwrites on normal `avicull organize` / `reconcile` re-runs (unless `--reclassify` is explicitly supplied).
- Update `catalog.html` with:
  - Secondary badges (`✓ Human-Validated` and `✎ Human-Corrected`) alongside `Confirmed`.
  - Dedicated filter pills for `Human-Validated` and `Human-Corrected` with live counts.
  - One-click `✓ Validate` action on `Needs Review` cards, in the detail modal, and in the multi-select bulk bar.
  - Immediate in-browser state updates when validating or correcting, paired with generated `avicull correct` CLI commands.

### Non-Goals
- Turning `catalog.html` into a live HTTP server or adding a background daemon (`catalog.html` remains a static HTML file that generates `avicull` CLI commands).
- Changing neural detection or species classification confidence thresholds.

### Anti-Goals
- Mutating source files in `--mode in-place` (must remain strictly read-only on source media).
- Allowing incremental `organize` re-runs (without `--reclassify`) to overwrite human-validated or human-corrected decisions.

---

## 3. Data Model & SQLite Persistence

### `ReviewState` Enum (`src/types.rs`)
Add a `ReviewState` enum serialized as lowercase snake_case strings (`"none"`, `"human_validated"`, `"human_corrected"`):
- `ReviewState::None` (default): Unreviewed AI classification.
- `ReviewState::HumanValidated`: Human confirmed the AI's existing classification as correct.
- `ReviewState::HumanCorrected`: Human manually overrode the species or category.

Add `#[serde(default)] pub review_state: ReviewState` to `BundleDecision` (and `BundleDecisionHelper` for backward-compatible JSON deserialization of existing `bundle_json` blobs).

### Synchronization & Backward Compatibility (`src/db.rs`, `src/types.rs`)
- Add `review_state TEXT NOT NULL DEFAULT 'none'` to both `bundles` and `bundle_decisions` tables in `src/db.rs`, using the existing `has_column` + `ALTER TABLE ... ADD COLUMN` migration pattern.
- **Backward compatibility**: Any existing row with `is_user_override = 1` and `review_state = 'none'` is treated as `ReviewState::HumanCorrected` (migrated on schema upgrade and normalized on read).
- Keep `is_user_override: bool` synchronized as `true` whenever `review_state != ReviewState::None` (so existing override-protection invariants in `should_reclassify_bundle`, `engine.rs`, and `reconcile.rs` apply uniformly to both `HumanValidated` and `HumanCorrected`).

---

## 4. CLI & Organizer Behavior

### `avicull correct --validate` (`src/cli.rs`, `src/organizer/correct.rs`)
- Add `#[arg(long, default_value_t = false)] pub validate: bool` to `CorrectArgs`.
- **When `--validate` is passed**:
  - `--species` and `--category` are optional/ignored; the bundle's existing `assigned_species_slug` and `category` in SQLite are preserved.
  - `routing_tier` is promoted to `RoutingTier::ConfirmedSpecies` (unless the bundle is `NoBirdDetected` / `NoSubjectDetected`, which stays `NoBirdDetected`).
  - `review_state` is set to `ReviewState::HumanValidated`, `is_user_override = true`, and `final_confidence = 1.0`.
- **When `--validate` is NOT passed (manual override)**:
  - `review_state` is set to `ReviewState::HumanCorrected`, `is_user_override = true`, `final_confidence = 1.0`, and `routing_tier` is `ConfirmedSpecies` (unless overridden to `NoBirdDetected` / `NoSubjectDetected`).
- In both cases, `avicull correct` executes the active mode's filesystem update (`in-place-rename` or `hierarchy`) and updates SQLite.

### `in-place-rename` (`src/organizer/inplace.rs`)
- `format_inplace_filename` omits `Needs_Review_` whenever `routing_tier != RoutingTier::NeedsReview`.
- Because `HumanValidated` and `HumanCorrected` promote `routing_tier` to `ConfirmedSpecies`, `plan_inplace_renames` (and `avicull correct` in `in-place-rename` mode) naturally produces filenames without `Needs_Review_`.
- When a file on disk already contains `Needs_Review_` in its name (from an earlier run) and its decision is now `ConfirmedSpecies`, `in-place-rename` / `correct` renames the primary file, companion images, and `.xmp` sidecars atomically to drop `Needs_Review_`, journaling the rename in SQLite for `avicull clean` rollback.

### `hierarchy` & `reconcile` (`src/organizer/reconcile.rs`)
- In `hierarchy` mode, `ConfirmedSpecies` items route to `<output>/<Species>/` instead of `<output>/_Needs_Review/<Species>/`.
- During `reconcile`, if a user manually drops `Needs_Review_` from an in-place filename or moves a file from `_Needs_Review/<Species>/` into `<Species>/`:
  - If species/category did not change (tier promotion only), set `review_state = ReviewState::HumanValidated` and `is_user_override = true`.
  - If species or category changed, set `review_state = ReviewState::HumanCorrected` and `is_user_override = true`.

### Re-runs & `--reclassify` (`src/organizer/mod.rs`, `src/organizer/engine.rs`)
- Normal `avicull organize` re-runs: `should_reclassify_bundle` returns `false` for `is_user_override == true`, locking both `HumanValidated` and `HumanCorrected` against AI overwrites.
- Explicit `--reclassify`: forces re-evaluation across all bundles as today.

---

## 5. `catalog.html` UI & Workflow (`src/catalog/mod.rs`, `src/catalog/template.rs`)

### Catalog Data & Stats
- `CatalogItem` includes `review_state` (`"none" | "human_validated" | "human_corrected"`).
- `CatalogStats` includes `human_validated_count` and `human_corrected_count`.

### Badges
- `NeedsReview`: amber `Needs Review` badge.
- `ConfirmedSpecies` + `none`: green `Confirmed` badge.
- `ConfirmedSpecies` + `human_validated`: green `Confirmed` badge + blue `✓ Human-Validated` badge.
- `ConfirmedSpecies` + `human_corrected`: green `Confirmed` badge + purple `✎ Human-Corrected` badge.

### Filter Pills
Add two dedicated filter pills to the catalog filter bar alongside `All`, `Confirmed`, `Needs Review`, and `No Subject`:
- `Human-Validated ({human_validated_count})`
- `Human-Corrected ({human_corrected_count})`

### Validation & Correction Actions
- **Card Quick-Button**: Every `NeedsReview` card displays a `✓ Validate` button on the card footer (stopping click propagation so it doesn't open the detail modal).
- **Detail Modal**: `NeedsReview` items include a `✓ Validate` button alongside the species/category override controls.
- **Multi-Select Bulk Bar**: Includes a `✓ Mark Validated` action for selected items.

### Immediate In-Browser Feedback & Command Generation
- Clicking `✓ Validate` (card, modal, or bulk) or applying a species/category override in `catalog.html` immediately updates the item(s) in the in-memory `CATALOG_DATA`:
  - `routing_tier` -> `"ConfirmedSpecies"`
  - `review_state` -> `"human_validated"` or `"human_corrected"`
  - Card badges, stats, and filter pill counts update immediately (and items leave the `Needs Review` filter view if active).
- The action simultaneously appends the corresponding `avicull correct --validate --file "..."` (or `avicull correct --category ... --species ... --file "..."`) command to the copyable/downloadable command output so the user can persist the changes to SQLite, rename/move files, and regenerate `catalog.html`.
- What's left to the builder: exact CSS styling tokens matching the existing `template.rs` theme, whether pending (not-yet-run) in-browser changes show a subtle `pending` tooltip/dot, and whether `avicull correct` auto-rerenders `catalog.html` when `catalog.html` already exists (matching existing `correct` behavior).
