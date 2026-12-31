# `AGENTS.md` — Agent Instructions for `avicull`

Operational guide for AI coding agents working in `avicull` (local-first Rust + Python photo organizer for macOS Apple Silicon). Keep changes minimal, safe, and strictly verified.

## 1. Canonical Reference Map

Read the relevant source-of-truth document before designing, editing, or reviewing:

| Document | Scope |
|---|---|
| [`CONCEPTS.md`](CONCEPTS.md) | Shared domain vocabulary (`AssetBundle`, `CatalogFilesDirectory`, `DecoupledViewProjection`, etc.) — consult before naming or refactoring types |
| [`CODING_STANDARDS.md`](CODING_STANDARDS.md) | Mandatory Rust, Python, ML inference, build, and UI defect-prevention rules |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Dev setup, 9-stage testing strategy, CI checks, taxonomy/gazetteer updates, and release process |
| [`REVIEW.md`](REVIEW.md) | Code review severity definitions, evidence requirements, and explicit exclusions |
| [`docs/README.md`](docs/README.md) | Index of designs, specs, plans, SDD ledgers, UI brainstorms, and [`docs/solutions/`](docs/solutions/) (check before debugging known issues) |
| [`ci/lint/README.md`](ci/lint/README.md) | Normative reference for the compiler-grade lint suite (`avicull_lints/`): pinned nightly, public-API baseline, module graph, and snapshot refresh |
| [`avicull_gui/README.md`](avicull_gui/README.md) | Pure-UI GPUI desktop app workspace (`avicull_gui/`): dependency/Clippy boundaries, shortcuts, and macOS bundling |
| [`skills/avian-model-updater/SKILL.md`](skills/avian-model-updater/SKILL.md) | Workflow for upgrading neural backbones, detectors, taxonomies, and spatial priors |

## 2. Non-Negotiable Tripwires

- **Default `--mode in-place` is read-only**: Never move, rename, modify, or unlink source photos/sidecars in `--input`; write only to `<input>/avicull_catalog_files/` (`.avicull/` compat) and `<input>/catalog.html`.
- **Opt-in `--mode in-place-rename` & `--mode hierarchy`**: Rename primary+sidecar pairs atomically with SQLite journaling (`avicull clean` rollback); in `hierarchy`, use zero-byte `std::fs::hard_link` (`dst_meta.ino() == src_ino`) supporting parent/child coexistence.
- **Traversal & Dataless Guards**: Always skip `birds_hierarchy`, `avicull_catalog_files`, `.avicull`, `*.photoslibrary`, `@eaDir`, and `.*`; never eagerly open Darwin `SF_DATALESS` (`0x40000000`) files during pre-scans.
- **Decoupled View & Performance Modes**: Keep `render-catalog` / `organize-all --view-only` pure SQLite->HTML with zero image I/O, honoring `DualThumbnailStrategy` (`CONCEPTS.md`), depth-8 directory-only NAS probes, incremental bundle caching, and `--reclassify-mode fast` as default.
- **Human-Review & UI Z-Index Contracts**: Human-review checks in `src/organizer/` must use `BundleDecision::is_human_reviewed()` (enforced by the `is_user_reviewed_contract` dylint lint in `avicull_lints/avicull_hir/`). UI modal/overlay changes in `src/catalog/template/markup.rs` + `src/catalog/template/styles.css` must keep `.modal-backdrop` `z-index` above `.selection-bar` and `.inspector-drawer`, and regenerate static fixtures (`cargo run --example generate_fixture_catalog`) + snapshots before running `./scripts/verify.sh`.
- **Compiler-Grade Lints Own `src/` Shape**: Each rule has exactly one owner — a `src/`-shape rule lives in a dylint lint under `avicull_lints/` (`avicull_hir`, `avicull_mir`, `avicull_ast`), a behavioural rule lives in a Rust test, and a Python/TypeScript rule lives in its own tooling. Do not re-add `str::contains` (or other source-text) guards in `tests/` for a rule a dylint owns; text-based guards remain only where no compiler-grade rule can express the invariant: `test_unsafe_code_allow_attribute_strictly_scoped`, `test_guardrail_catalog_command_builders_stay_modular_and_refresh_catalog`, `test_guardrail_source_code_view_rendering_never_imports_image_scanners`, and `test_types_module_does_not_use_clap` (an external-crate derive is invisible to a same-crate MIR rule). Do not delete those for being text-based. Run the lint for the crate you are touching, e.g. `cargo dylint --path avicull_lints/avicull_mir -- --lib --bins` (see [`ci/lint/README.md`](ci/lint/README.md)).
- **Pure-UI GPUI Desktop Workspace (`avicull_gui/`)**: `avicull_gui/` is a separate Cargo workspace that must stay strictly pure-UI over the shared `avicull` library. Never add functional/archive/I/O crates (`rusqlite`, `walkdir`, `blake3`, `nom-exif`, `kamadak-exif`, `rayon`, `opendal`, `dav-server`, `webp`, `toml`, `clap`, `tokio`) or bypass disallowed filesystem/subprocess/SQLite APIs — enforced by `scripts/assert_gui_ui_only.py`, `avicull_gui/clippy.toml`, and the `avicull-gui` job in `.github/workflows/pr_checks.yml`. Parent-rollup edits write through child-first with rollback and undo across both CLI and GUI.
- **Clean & Generic Code**: No hardcoded personal paths, trip names, or regional heuristics; no procedural AI meta-comments (`// Step 1: ...`).

## 3. Workflow & Verification Commands

- **TDD Iron Law**: Never write production code without a failing test first. Register all Rust integration tests in `tests/test_suite/main.rs` (never standalone `tests/test_*.rs` root files unless isolated process env is required).
- **Inner-Loop Tests**:
  ```bash
  cargo test --test test_suite -- <test_name>
  cargo dylint --path avicull_lints/avicull_mir -- --lib --bins
  uv run pytest <test_file>
  ```
- **Compiler-Grade Lints**: Pick the `avicull_lints/` crate whose behaviour you are touching (`avicull_hir`, `avicull_mir`, `avicull_ast`) for the `cargo dylint` line above; run its UI fixtures from inside the lint workspace with `cd avicull_lints && cargo test -p <crate>` (from the repo root that form compiles against stable and fails). See [`ci/lint/README.md`](ci/lint/README.md) for the pinned nightly, snapshot refresh, and `DYLINT_LIBRARIES_DIR`.
- **Language & Asset Rules**: Follow `CODING_STANDARDS.md` and `CONTRIBUTING.md` (`Cargo.toml` denies `unsafe_code`, `pedantic`, `unwrap_used`, `panic`, `todo`, `redundant_clone`, `cognitive_complexity`; Python via `uv run` with `ruff`, `mypy scripts/`, `lint-imports`, `pytest --cov-fail-under=95`; taxonomy/gazetteer via `uv run python scripts/build_gazetteer.py` & `uv run pytest tests/test_build_gazetteer.py`).
- **Pre-Commit / Pre-Push Gates**:
  ```bash
  ./scripts/verify.sh          # 9-stage Rust, Python, cargo-deny, Playwright, and rustdoc gate (stage 3a: compiler-grade lints)
  ./.githooks/pre-push         # Full gate including llvm-cov thresholds (lines 84.1%, regions 78.6%, functions 79.8%) and real/mock binary E2E
  python3 scripts/assert_gui_ui_only.py && (cd avicull_gui && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test)  # `avicull-gui` CI job
  ```

## 4. Pre-Completion Review & Compounding

- **Concurrent Review Crew**: Before concluding any feature, refactor, or optimization, dispatch `correctness-safety-reviewer`, `rust-readability-reviewer`, and `spec-conformance-reviewer` as concurrent review subagents (governed by [`REVIEW.md`](REVIEW.md)) and remediate all findings.
- **Compounding**: Offer once at completion to invoke `ce-compound` only when non-obvious, durable project reasoning emerged that is absent from code, tests, or docs.

## 5. Refactor & Archive Validation Playbook

Large refactors can pass every unit test and still diverge from the SQLite manifest they render from (PR #103: `NoBirdDetected` rows were rewritten to `category='Bird'` by a slug-based migration). Validate in layers; stop at the first layer that fails.

| Layer | Command | What it proves |
|---|---|---|
| Artifact sync | `./scripts/verify.sh` stage 7a | Committed `app.js` is byte-identical to a fresh `tsc` compile of `app.ts`. |
| Static contracts | `cargo test --test test_suite -- test_guardrail_` | Tier↔category↔payload invariants (`test_catalog_db_parity.rs`), including `NoBirdDetected` + bird-slug demotions. |
| Compiler-grade lints | `./scripts/verify.sh` stage 3a | Dylint rules in `avicull_lints/` hold, the public-API baseline (`ci/lint/public-api/lib.public-api.txt`) is unchanged, and the frozen dependency graph (`scripts/assert_crate_module_edges.py`) has no drift. See [`ci/lint/README.md`](ci/lint/README.md). |
| Fixture parity | `./scripts/verify.sh` stage 7b | Rendered `catalog-data` matches `manifest.sqlite` per bundle on deterministic fixtures. |
| Archive parity | `uv run python scripts/validate_archive_parity.py --input <archive>` | Same check on a real archive (read-only). See `--help` for `--shadow-db`, `--json`, `--conf-tolerance`, and exit codes (0 pass / 1 input error / 2 parity failure). |
| Shadow classification | see recipe below | A fresh reclassification reproduces the manifest for machine-derived rows. |
| Visual snapshots | Playwright (stage 7) | Layout/UI did not drift; `maxDiffPixels` absorbs cross-machine rasterization only. |
| Pre-push coverage/E2E | `./.githooks/pre-push` | llvm-cov thresholds, gazetteer integrity, and real/mock binary E2E on top of the above. |

### Shadow classification recipe

Never point `reclassify` at the archive manifest itself:

```bash
TRIP="/path/to/archive"
TREE="$(mktemp -d)"
mkdir -p "$TREE/avicull_catalog_files"
cp "$TRIP/avicull_catalog_files/manifest.sqlite" "$TREE/avicull_catalog_files/manifest.sqlite"
# Clear recorded hardlinks so the shadow run cannot unlink the real hierarchy.
sqlite3 "$TREE/avicull_catalog_files/manifest.sqlite" "DELETE FROM hardlink_operations;"
AVICULL_NO_UPDATE_CHECK=1 ./target/debug/avicull reclassify \
  --input "$TRIP" --output "$TREE" --mode hierarchy \
  --reclassify-mode fast --no-prompt           # forced re-runs ML; forced-all also overwrites humans
uv run python scripts/validate_archive_parity.py --input "$TRIP" --shadow-db "$TREE/avicull_catalog_files/manifest.sqlite"
```

**Gotchas:**
- `reclassify` resolves its manifest via `resolve_reclassify_paths` (preserving explicit `--db` overrides, or defaulting to `<output>/avicull_catalog_files/manifest.sqlite` in hierarchy mode). Still stage a copied manifest as shown above so shadow runs never mutate the real archive.
- Run from a cwd where the manifest's `primary_image` paths resolve (some fixtures store bare filenames). Otherwise the run aborts with `Failed to stat source file`.
- **Hierarchy archives:** `reclassify` syncs disk state and unlinks files recorded in the copied manifest's `hardlink_operations` table (absolute `dest_path`s into the real archive). The recipe clears that table first; do not remove the `DELETE` unless the shadow runs inside a full archive copy on the same volume.
- `fast` preserves human-reviewed decisions 1:1; only machine rows are regression candidates.
- `forced` re-runs ML inference while preserving human decisions; `forced-all` overwrites them too. Human overrides then legitimately differ, and float32/thread jitter in confidence is normal (≤ 0.001).
- Rows without a stored 512-d embedding cannot be re-scored by `fast`; treat them as machine-row changes only after confirming the embedding was absent in the source manifest.

### Interpretation rules

- **Split by `is_user_override`.** Human corrections are expected to diverge from a fresh model pass; never count them as drift.
- **Species:** compare slugs modulo taxonomy canonicalization (lowercase, apostrophes dropped, any punctuation/whitespace run collapsed to one space), e.g. `Stellers_Eider` ≡ `Steller's Eider`. A `NoBirdDetected` bundle may render the `_No_Bird_Detected`/`_No_Subject_Detected` sentinel while the manifest keeps the model top-1 slug for provenance — both are correct.
- **Category/tier:** tier is authoritative (`resolve_category_for_decision`). The harness compares the tier-derived category (`NoBirdDetected` ⇒ `No_Subject_Detected`), so pre-migration manifests pass while a renderer that emits the stale stored category fails. The Rust guardrail reloads the manifest after rendering to assert the reconciled value.
- **Confidence:** `fast` re-applies the current geographic prior and burst smoothing, so allow ≤ 0.02 absolute delta; species/category/tier must be exact. `forced-all` adds float/thread jitter ≤ 0.001.
- **Aggregates lie.** Always compare per `bundle_id`; equal totals can hide swapped assignments.
