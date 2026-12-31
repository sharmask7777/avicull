---
title: "Empty Stray Child Manifests, Dotted-Stem Truncation, Needs_Review Re-Suffixing, and Stale Rollup Sync"
date: "2026-12-31"
category: "logic-errors"
module: "db,organizer"
problem_type: "logic_error"
component: "persistence_and_reconciliation"
severity: "high"
symptoms:
  - "Running organize-all --mode in-place-rename wiped all human-reviewed overrides in one trip subdirectory while leaving sibling trips untouched"
  - "Filenames grew repeated species/location suffixes across runs (up to 4x, approaching macOS's 255-byte limit)"
  - "In-place photos with internal dots in their stem (e.g. .birdproc-bsrgan_x2) were reset to _No_Subject_Detected with is_user_override = 0 on reconcile"
  - "Parent rollup catalog stayed stale after running avicull correct inside a child trip directory"
root_cause: "logic_error"
resolution_type: "code_fix"
tags:
  - "rollup"
  - "stray-manifest"
  - "in-place-rename"
  - "needs-review"
  - "dotted-stem"
  - "human-override"
---

# Empty Stray Child Manifests, Dotted-Stem Truncation, Needs_Review Re-Suffixing, and Stale Rollup Sync

## Problem

Four compounding invariants failed on real multi-trip `in-place-rename` archives:

1. **Empty stray child manifest wipe (`src/db/rollup.rs`)**: `import_child_manifest` ran `prune_child_records_on_conn` *before* checking `child_bundles.is_empty()`. An unused, empty `processed/avicull_catalog_files/manifest.sqlite` (0 bundles, 0 runs) wiped every bundle, `bundle_decisions` row (including `is_user_override = 1`), `hardlink_operations` row, `bundle_thumbnails` row, and `directory_locations` row for that folder, causing the next `organize-all` run to reclassify every photo from scratch.
2. **Stray manifest shadowing (`src/organizer/batch.rs`)**: Even after skipping import of an empty stray manifest, `run_parent_rollup` still inserted the empty handle into `child_contexts` (and fell back to `CatalogItem::from_bundle_and_decision` without ops when absent), shadowing surviving parent rename/hardlink operations during catalog assembly.
3. **Dotted stem truncation & `Needs_Review_` re-suffixing (`src/organizer/inplace.rs`)**:
   - `parse_inplace_filename` fell back to `filename.find('.')` when `decompose_filename` returned `None` (already-stripped extensionless stems), truncating names like `1X7A8356_raw-denoise.birdproc-bsrgan_x2` at `.birdproc-bsrgan_x2` so `reconcile_inplace_manual_renames` reset them to `_No_Subject_Detected`.
   - `is_already_inplace_named` checked `_{species_slug}` directly, which fails for `Needs_Review_<Category>_<Species>` because `<Category>` sits between `Needs_Review_` and `<Species>`.
4. **Stale parent rollup (`src/organizer/batch.rs`, `src/db/rollup.rs`)**: `run_parent_rollup` considered a child synced solely from `child_last_run_id` and `bundle_count`, so in-place `avicull correct` / `validate` edits inside a child manifest were silently ignored by the parent rollup unless `--force` was passed.

## Prevention & Fix

- Check `is_empty_stray_manifest()` (`0` bundles and `0` runs) *before* acquiring `BEGIN IMMEDIATE` or pruning in `import_child_manifest`, log a warning, and skip inserting into `child_contexts` in `run_parent_rollup`. Use `staging_db` (not bare `CatalogItem::from_bundle_and_decision`) when a child has no separate context.
- Retain `discover_child_manifests` behavior unchanged (existing tests assert discovery of newly created empty manifests).
- Compute a single-lock, length-prefixed `blake3` `child_state_fingerprint(&latest_run_id)` over `latest_run_id`, `bundles`, `bundle_decisions`, `directory_locations`, `skipped_directory_locations`, and `bundle_thumbnails` (with `COALESCE` on nullable columns) and store it in the legacy-named `ChildSyncRecord::deep_mtime_secs` column (preserving SQLite schema and `lib.public-api.txt`). Never collapse fingerprint errors to sentinel `0`.
- Remove the `filename.find('.')` fallback in `parse_inplace_filename` (extensionless stems preserve internal dots) and match `is_already_inplace_named` on underscore token boundaries with case-insensitive `Needs_Review_` / `NeedsReview_` prefix handling.

## Verification

Regression tests cover each invariant directly in `tests/test_suite/`:
- `test_subdirectory_manifest_inheritance.rs`: empty stray manifest preservation vs. real 0-bundle run sync
- `test_parent_rollup.rs`: stray-manifest op shadowing, child `correct`/`validate` resync with unchanged `run_id`, and legacy Unix-timestamp upgrade
- `test_inplace_rename.rs`: dotted extensionless stems (including `Needs_Review_`), `Needs_Review_<Category>_<Species>` idempotency, bare prefix rejection, and token-boundary matching
