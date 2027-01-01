# Contributing to `avicull`

Thank you for your interest in contributing to `avicull`!

`avicull` is a high-performance, zero-byte avian photo culling and hierarchy organization tool tailored for macOS Apple Silicon. To maintain its strict safety guarantees, zero-byte APFS hardlink invariants, and exceptional code quality, we follow a rigorous engineering workflow.

Please read this guide before submitting issues, pull requests, or code contributions.

---

## 1. Architectural Invariants (Non-Negotiable)

Every contributor and AI agent must adhere strictly to these core invariants:

1. **Source Immutability**:
   The input photo archive (`--input`) is strictly read-only. Never move, rename, delete, or modify any file in `--input` during hierarchy generation.
2. **Zero-Byte Output Tree via APFS Hard Links**:
   The generated `birds_hierarchy/` must reference original files using POSIX hard links (`std::fs::hard_link`), asserting `dst_meta.ino() == src_ino`. 0 additional disk bytes must be consumed for image payloads.
3. **Traverse Exclusions**:
   Directory scans must skip `birds_hierarchy`, `avicull_catalog_files`, `.avicull`, `*.photoslibrary`, `@eaDir`, and hidden directories (`.*`).
4. **Parent & Child Multi-Level Coexistence**:
   Trip subdirectory hierarchies and parent output directories must coexist simultaneously without collision.
5. **Dataless File Protection**:
   Files marked with Darwin `SF_DATALESS` (`0x40000000`) in macOS FileProvider / iCloud Drive must never be opened eagerly during pre-scans.
6. **Two-Level Taxonomic & Category Nomenclature**:
   In-place filenames strictly follow `<OriginalStem>_<Category>_<Subject>[_<YYYYMMDD>][_<Location_Slug>].<ext>`. Categories are strictly singular (`Bird`, `Mammalia`, `Insecta`, `Reptilia`, `Amphibia`, `Scenery`, `Architecture`, `Portrait`, `Abstract`, `No_Subject_Detected`). Hierarchy paths follow `<output>/<Category>/<SubjectSlug>/`.
7. **Generic Code & Zero Context Leaks**:
   Never hardcode specific trip names, photographer personal directories, or ad-hoc regional heuristics. All spatial and regional behavior must be data-driven (e.g. via eBird regional checklists and embedded gazetteers).
8. **No Agent Meta-Artifacts**:
   Never check in procedural AI planning comments (e.g. `// Step 1: ...`, `// Phase X`). All code comments must instruct the human reader on domain logic, invariants, and algorithms.
9. **Lint Ownership**:
   Each rule has exactly one owner: a `src/`-shape rule lives in a dylint lint under `avicull_lints/` (`avicull_hir`, `avicull_mir`, `avicull_ast`), a behavioural rule lives in a Rust test, and a Python/TypeScript rule lives in its own tooling. Do not re-add `str::contains` source-text guards in `tests/` for a rule a dylint owns; text-based guards remain only where no compiler-grade rule can express the invariant: `test_unsafe_code_allow_attribute_strictly_scoped`, `test_guardrail_catalog_command_builders_stay_modular_and_refresh_catalog`, `test_guardrail_source_code_view_rendering_never_imports_image_scanners`, and `test_types_module_does_not_use_clap` (an external-crate derive is invisible to a same-crate MIR rule). Do not delete those for being text-based. See [`ci/lint/README.md`](ci/lint/README.md).

---

## 2. Development Setup

### Prerequisites

- **macOS** on Apple Silicon (M1/M2/M3/M4 recommended) with APFS filesystem.
- **Rust Toolchain**: Rust 1.80+ (verified up to latest stable `1.99.1` via `rustup update`).
- **LLVM Tools & Coverage**:
  ```bash
  rustup component add llvm-tools
  brew install cargo-llvm-cov
  ```
- **Supply-Chain Security & License Auditing**:
  ```bash
  brew install cargo-deny
  # or: cargo install --locked cargo-deny
  ```
- **Compiler-Grade Lints** (stage 3a of `./scripts/verify.sh`; the separate `avicull_lints/` workspace builds on the nightly pinned in `avicull_lints/rust-toolchain.toml`, with its components — see [`ci/lint/README.md`](ci/lint/README.md) for the pin and why it exists):
  ```bash
  cargo install cargo-dylint dylint-link --version 6.6.0
  cargo install cargo-public-api --version 0.53.0
  ```
- **Node.js & Playwright** (for visual catalog tests):
  ```bash
  cd tests/e2e && npm install
  npx playwright install chromium
  ```
- **Python 3.10+, Pytest & `uv`** (for gazetteer and inference checks):
  ```bash
  brew install uv
  pip install pytest
  ```

### Git Hooks Installation

Install the pre-push verification hook to automatically validate all checks prior to pushing:

```bash
git config core.hooksPath .githooks
chmod +x .githooks/pre-push
```

---

## 3. Engineering Workflow & TDD

We follow strict **Test-Driven Development (TDD)**:

1. **Write a Failing Test First (RED)**:
   Add unit or integration tests reproducing the bug or defining the new capability.
   Integration tests should be added to `tests/test_suite/test_<feature>.rs` and registered in `tests/test_suite/main.rs`.
   Run `cargo test --test test_suite -- <test_name>` and verify failure.

2. **Implement Minimal Code (GREEN)**:
   Write only enough code to pass the test.
3. **Refactor & Document (REFACTOR)**:
   Format code, satisfy strict linter rules, audit dependencies, write comprehensive Rustdoc comments, and verify:
   ```bash
   cargo fmt
   cargo clippy --all-targets --all-features -- -D warnings
   cargo deny check
   RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
   ```

   **Strict Linter & Safety Standards (`Cargo.toml`)**:
   - `unsafe_code = "deny"`: Zero `unsafe` blocks allowed.
   - `pedantic = { level = "deny", priority = -1 }`: Strict idiomatic Rust enforced.
   - `unwrap_used = "deny"`, `panic = "deny"`, `todo = "deny"`: No unhandled unwrap or panic calls in production code. Use idiomatic error handling via `Result` and `thiserror`.
   - `redundant_clone = "deny"`: Eliminates unnecessary allocations and clones.

---

## 4. Verification & Testing Tiers

### Fast Verification Pipeline (`scripts/verify.sh`)
For rapid local checks during development, run the canonical 9-stage verification script:
```bash
./scripts/verify.sh
```
This executes:
1. `cargo fmt --check`
2. `cargo check --all-targets`
3. `cargo clippy --all-targets --all-features -- -D warnings` (including `clippy::cognitive_complexity`)
3a. Compiler-grade lints (`cargo dylint --path avicull_lints/<crate> -- --lib --bins` for each crate in `avicull_lints/`, UI fixture tests inside `avicull_lints/`, the public-API diff against `ci/lint/public-api/lib.public-api.txt`, and the frozen dependency graph via `scripts/assert_crate_module_edges.py`)
4. `cargo test --lib --test test_suite --test test_mock_directory_structure_e2e`
5. Python verification suite (`./scripts/verify_python.sh`: ruff check, ruff format --check, mypy, pytest with $\ge 95\%$ coverage gate)
6. `cargo deny check`
7. Playwright E2E UI smoke test (`npm --prefix tests/e2e test -- bird_catalog.spec.ts --project=chromium`)
8. `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`

Stage 3a is skipped with a warning when `cargo-dylint` is not installed, unless `AVICULL_REQUIRE_LINTS` is set — `.githooks/pre-push` exports `1` and PR CI sets it in the `lint-and-format` job, so a missing tool fails there instead of silently passing. [`ci/lint/README.md`](ci/lint/README.md) is the normative reference for the pinned nightly, the public-API baseline, snapshot refresh, and `DYLINT_LIBRARIES_DIR`.

### Full Pre-Push Verification Suite (`.githooks/pre-push`)
Before pushing code or submitting a Pull Request, all verification tiers must pass:

| Step | Verification Gate | Command |
|---|---|---|
| **Preflight** | Dependency Supply Chain & Licenses | `cargo deny check` |
| **1** | Formatting | `cargo fmt --check` |
| **2** | Clippy Linter | `cargo clippy --all-targets --all-features -- -D warnings` |
| **3** | Unit & Integration Tests (Coverage) | `AVICULL_NO_UPDATE_CHECK=1 cargo llvm-cov --ignore-filename-regex 'src/main\.rs' --fail-under-lines 84.1 --fail-under-regions 78.6 --fail-under-functions 79.8 --lib --test test_suite --test test_mock_directory_structure_e2e` |
| **3a** | Compiler-grade lints | Stage 3a of `./scripts/verify.sh`: `cargo dylint --path avicull_lints/<crate> -- --lib --bins`, UI fixture tests, public-API diff, module graph (`AVICULL_REQUIRE_LINTS=1` is exported by this hook) |
| **4** | Python Verification & Coverage Gate | `./scripts/verify_python.sh` (ruff, mypy, pytest $\ge 95\%$ coverage) |
| **5** | Mock Directory Structure E2E | `cargo test --test test_mock_directory_structure_e2e` |
| **6** | Release Binary E2E (if present) | Tested automatically if binary exists in `dist/` or `target/release/` |
| **7** | Python Gazetteer Integrity | `pytest tests/test_build_gazetteer.py` |
| **8** | Rust Documentation Verification | `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` |

You can run the full suite in one command:
```bash
./.githooks/pre-push
```

---

## 5. Python Engineering Standards

All Python scripts and tools (under `scripts/`, `tests/`, and `tests_python/`) follow strict architectural invariants:
- **Pure Functions & Immutability**: All records and domain models use `@dataclass(frozen=True)` or `NamedTuple`. Functions are pure and free of side-effects.
- **Code Coverage Gate**: Minimum $\ge 95\%$ line coverage across `scripts/` enforced via `pytest-cov` (`--cov-fail-under=95`).
- **Static Analysis & Linting**: Zero errors under `ruff check .`, `ruff format --check .`, and `mypy scripts/`.
- **Reproducible Isolation**: Invoked via `uv run` for consistent local and CI runs.

---

## 6. Documentation Guidelines

- **Module Headers (`//!`)**: Every source file in `src/` must begin with a `//!` header explaining module purpose, invariants, and algorithms.
- **Public Items (`///`)**: Every `pub` function, struct, enum, and trait must be documented with `# Arguments`, `# Returns`, `# Errors`, and `# Invariants` where applicable.
- **Mathematical Formats**: Render equations using LaTeX syntax (`$...$` inline, `$$...$$` block).
- **Intra-Doc Links**: Use markdown links with backticks (e.g. `[`AssetBundle`]`, `[`ConfidenceMode`]`).
- **HTML Tags**: Escape any angle-bracketed templates or HTML tags in code blocks or backticks to prevent rustdoc syntax warnings.

---

## 7. Pull Request Checklist

When submitting a pull request:

- [ ] Branch created from latest `main` (e.g. `feat/my-feature` or `fix/my-fix`).
- [ ] Tests added for new functionality or bug fixes.
- [ ] Code formatted with `cargo fmt`.
- [ ] No clippy warnings (`cargo clippy --all-targets --all-features -- -D warnings`).
- [ ] Compiler-grade lints pass (`cargo dylint --path avicull_lints/<crate> -- --lib --bins` for the crate touched; see [`ci/lint/README.md`](ci/lint/README.md)).
- [ ] Dependency audit passes (`cargo deny check`).
- [ ] Rustdoc passes without warnings (`RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`).
- [ ] Local `./.githooks/pre-push` passes all 9 stages.
- [ ] Code coverage remains above the blocking gates (Rust lines $\ge 84.1\%$, regions $\ge 78.6\%$, functions $\ge 79.8\%$; Python $\ge 95\%$). Raise the thresholds whenever a change improves coverage.
- [ ] Clear PR title and description outlining the changes and test evidence.

---

## 8. Updating Models, Taxonomies & Regional Checklists

- **Model Upgrades**: Follow [`skills/avian-model-updater/SKILL.md`](skills/avian-model-updater/SKILL.md).
- **Taxonomy Updates**: `models/taxonomy.json` keys every taxon by its immutable eBird 6-letter `taxon_id` (e.g., `paisto1`, `brakit1`). Run `uv run python scripts/build_taxonomy.py` to ingest updated eBird checklists while preserving historical `taxon_id` keys.
- **Regional Checklists & Gazetteer**: `scripts/build_gazetteer.py` compiles `data/gazetteer.json` and `data/regional_checklists.json` using `INATURALIST_PLACE_IDS` and validates all taxon IDs against `models/taxonomy.json`:
  ```bash
  uv run python scripts/build_gazetteer.py
  uv run pytest tests/test_build_gazetteer.py
  ```
  `.github/workflows/update_gazetteer.yml` runs this monthly on the 1st and opens a PR if upstream checklists change.

---

## 9. Continuous Integration & Creating a Release

### `avicull_gui` Desktop App Workspace
The pure-UI GPUI desktop shell lives in its own standalone Cargo workspace (`avicull_gui/`). See [`avicull_gui/README.md`](avicull_gui/README.md) for architecture boundaries and shortcuts.
```bash
# Enforce pure-UI dependency boundary across all dependency kinds/provenance
python3 scripts/assert_gui_ui_only.py

# Format, Clippy (enforces avicull_gui/clippy.toml + crate lint floor), and #[gpui::test] suite
(cd avicull_gui && cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked)

# Build and package target/Avicull.app (Info.plist lint + codesign verify; optional notarization)
./scripts/bundle_gui_app.sh
```

### Continuous Integration Sanity Checks
Every PR targeting `main` is gated by [`.github/workflows/pr_checks.yml`](.github/workflows/pr_checks.yml) on macOS Apple Silicon (`macos-15`) jobs: `lint-and-format` (`cargo fmt --check`, `cargo check --all-targets`, `cargo clippy --all-targets --all-features -- -D warnings`, stage 3a compiler-grade lints with `AVICULL_REQUIRE_LINTS=1`, `cargo deny check`, and rustdoc), `test-rust` (`cargo llvm-cov nextest --ignore-filename-regex 'src/main\.rs' --fail-under-lines 84.1 --fail-under-regions 78.6 --fail-under-functions 79.8 --lib --test test_suite --test test_mock_directory_structure_e2e --test-threads=2`), `python-and-gazetteer` (`./scripts/verify_python.sh`), `playwright-e2e` (Playwright suite + fixture archive parity), `build-sanity` (`cargo build --release --locked`), and `avicull-gui` (`scripts/assert_gui_ui_only.py`, `avicull_gui` fmt/clippy `--locked`/tests `--locked`, debug bundle plist/codesign smoke, and deterministic fixture plus GUI-edited HTML parity).

### Automated Releases on Merge to `main` (Recommended)
[`.github/workflows/release_on_merge.yml`](.github/workflows/release_on_merge.yml) automatically extracts `version` from `Cargo.toml`, auto-increments the patch version if tag `v${VERSION}` exists, refreshes `Cargo.lock` and `avicull_gui/Cargo.lock` (via `cargo update --manifest-path avicull_gui/Cargo.toml -p avicull`), builds on `macos-15`, packages `avicull-v${VERSION}-aarch64-apple-darwin.tar.gz` with its `.sha256`, and publishes a GitHub Release.

### Manual Release Process
1. Run `./.githooks/pre-push`.
2. Bump `version` in `Cargo.toml`, run `cargo update --manifest-path avicull_gui/Cargo.toml -p avicull`, and run `cargo build --release --locked`.
3. Package and tag:
   ```bash
   VERSION="X.Y.Z"
   DIST_NAME="avicull-v${VERSION}-aarch64-apple-darwin"
   mkdir -p "dist/${DIST_NAME}"
   cp target/release/avicull LICENSE README.md "dist/${DIST_NAME}/"
   tar -czf "dist/${DIST_NAME}.tar.gz" -C dist "${DIST_NAME}"
   shasum -a 256 "dist/${DIST_NAME}.tar.gz" > "dist/${DIST_NAME}.tar.gz.sha256"
   git tag -a "v${VERSION}" -m "Release v${VERSION}" && git push origin "v${VERSION}"
   gh release create "v${VERSION}" "dist/${DIST_NAME}.tar.gz" "dist/${DIST_NAME}.tar.gz.sha256"
   ```
