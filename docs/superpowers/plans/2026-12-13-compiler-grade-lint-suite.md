# Compiler-Grade Lint Suite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the Rust-source-text half of `tests/test_suite`'s architecture guardrails with compiler-grade checks: dylint lints (`avicull_hir`, `avicull_mir`, `avicull_ast`), a `cargo-public-api` baseline, and a frozen dependency graph — each wired into `scripts/verify.sh` and PR CI.

**Architecture:** A separate dylint workspace at `avicull_lints/` holds three `cdylib` lint crates, one per tier (per-item HIR rules, whole-crate MIR reachability, source-span chain rules). Lints run over the **lib target only** (`--lib`), guarded by a `crate_name == "avicull"` scope check, so `tests/` never needs `#[allow]`. Replaced guardrail tests are deleted in the same task as their replacement.

**Tech Stack:** Rust (dylint 6.6.0, `rustc_private`, `clippy_utils`, `dylint_linting`, `dylint_testing`), `cargo-public-api` 0.53.0, Python 3.10+ (`uv`, ruff, mypy, pytest), bash (`verify.sh`).

**Spec:** `docs/superpowers/specs/2026-12-13-compiler-grade-lint-suite-design.md`


> **Status: implemented; this plan is a historical record.** The commands below were the intent at
> authoring time and several were corrected during execution (notably the `cargo public-api` flags,
> the `cargo dylint` invocation form, and the `dylint`/`rustdoc` install lines). Where this document
> disagrees with [`ci/lint/README.md`](../../ci/lint/README.md), the README is normative.
## Global Constraints

- **`--lib` only.** No dylint invocation may pass `--all-targets`; tests, examples and benches are out of scope.
- **Scope guard.** Every lint returns early unless `cx.tcx.hir().crate_name(...) == "avicull"` or `cfg!(dylint_lib = "<this-crate>")` (UI fixtures).
- **Module identity from def paths, never span files:** use `cx.tcx.def_path_str(id)` / `LocalDefId` module path for "which module is this item in".
- **No deviation marker** for `walkdir_chain`; it fails every time.
- **No `#[allow(<lint>)]`** on existing `src/` for the first green run.
- **No runtime behavior change.** The only new public item is `#[must_use] pub fn has_user_override(&self) -> bool` on `BundleDecision`, returning exactly `self.is_user_override`.
- **`src/` edit allowlist:** `types.rs` (accessor + `DEFAULT_OUTPUT_DIR` reuse), `db/bundles.rs:172` (call the accessor), literal replacements with `types::DEFAULT_OUTPUT_DIR`.
- **Toolchain floor:** `cargo-public-api 0.53.0` needs rustc ≥ 1.91; the repo is on 1.100.0. Lint crates need a nightly with `rustc-dev`, pinned in `avicull_lints/rust-toolchain.toml`.
- **Repo rules:** `Cargo.toml` denies `unsafe_code`, `pedantic`, `unwrap_used`, `panic`, `todo`, `redundant_clone`, `cognitive_complexity`; Python runs via `uv run` and must stay ruff/mypy clean with ≥95% coverage; no personal paths; no procedural AI meta-comments.
- **Test registration:** any new Rust integration test must be registered in `tests/test_suite/main.rs`.
- **Python script style:** stdlib only, `from __future__ import annotations`, typed signatures, `uv run pytest`/`ruff`/`mypy` clean.

## Review Focus

- **A dylint fires inside a dependency.** `--lib` compiles every dependency, so a `bundle_id` field or a `WalkDir::new` in `walkdir` itself would fail the gate for a reason unrelated to `src/`. Covered by Task 1's scope self-test and Task 2's `walkdir_chain` `ui/` fixture.
- **An intentional sentinel literal is flagged.** `scanner.rs` legitimately owns `@eaDir`; `path_parser.rs` owns `.avicull`. Covered by Task 6's allow-table test plus the full-tree run.
- **`has_user_override` diverges from `is_human_reviewed`.** The two mean different things; substituting one for the other at a SQL boundary would pass the lint and change behavior silently. Covered by Task 5's accessor test.
- **Stale UI snapshot hides a dead lint.** A lint that stops firing passes its UI test if the snapshot is regenerated blindly. Covered by Task 2's deliberately-dead-rule check (snapshot regenerated → test must still fail on an unfired scenario).
- **Public-API baseline drift on a routine refactor.** Every `pub` item rename that only touches `tests/test_suite` consumers fails the gate until the baseline is refreshed. Covered by Task 8's regeneration step and by refreshing the baseline in the same PR as any Task 3–7 change that alters the public surface.

---

### Task 1: Lint workspace, toolchain pin, and scope self-test

**Files:**
- Create: `avicull_lints/Cargo.toml`, `avicull_lints/rust-toolchain.toml`, `avicull_lints/.cargo/config.toml`, `avicull_lints/.gitignore`
- Create: `avicull_lints/avicull_hir/Cargo.toml`, `avicull_lints/avicull_hir/src/lib.rs`, `avicull_lints/avicull_hir/src/scope.rs`, `avicull_lints/avicull_hir/README.md`, `avicull_lints/avicull_hir/ui/main.rs`, `avicull_lints/avicull_hir/ui/main.stderr`
- Create: `ci/lint/README.md`
- Modify: `.gitignore`
- No `src/` changes.

**Interfaces:**
- Produces: `avicull_lints/avicull_hir::scope::in_scope(cx: &LateContext) -> bool` — true when the crate is `avicull` or a `cfg(dylint_lib = "avicull_hir")` fixture. Every later HIR lint calls it first.
- Produces: `register_lints!` in `avicull_hir/src/lib.rs` — Task 5 adds lint structs to this list.
- Produces: the `dylint_library` link shape (crate-type `cdylib`, `dylint_linting` dependency, workspace-excluded target) that Tasks 2–4 copy verbatim.

- [ ] **Step 1: Create the workspace skeleton**

`avicull_lints/Cargo.toml`:

```toml
[workspace]
resolver = "3"
members = ["avicull_hir"]

[workspace.dependencies]
dylint_internal = "6.6.0"
dylint_linting = "6.6.0"
dylint_testing = "6.6.0"
clippy_utils = "0.1.0"

[workspace.lints.rust]
unexpected_cfgs = { level = "warn", check-cfg = ["cfg(dylint_lib, values(any()))"] }
```

`avicull_lints/.gitignore`:
```
target/
```

`avicull_lints/.cargo/config.toml`:
```toml
[build]
target-dir = "target"
rustflags = []
```

`avicull_lints/rust-toolchain.toml`:
```toml
[toolchain]
channel = "nightly-2026-12-01"
components = ["rustc-dev", "llvm-tools"]
```

- [ ] **Step 2: Verify the toolchain resolves**

Run: `cd avicull_lints && rustup toolchain install $(sed -n 's/channel = "\(.*\)"/\1/p' rust-toolchain.toml) --component rustc-dev,llvm-tools && cargo --version`
Expected: a nightly version string printed, no `rustc-dev` missing error.
If the pinned date has no `rustc-dev`, move to the nearest earlier nightly that has it and record the new date in `ci/lint/README.md`.

- [ ] **Step 3: Add the lint crate with only the scope helper**

`avicull_lints/avicull_hir/Cargo.toml`:

```toml
[package]
name = "avicull_hir"
version = "0.0.1"
edition = "2024"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
clippy_utils = { workspace = true }
dylint_internal = { workspace = true }
dylint_linting = { workspace = true }

[dev-dependencies]
dylint_testing = { workspace = true }

[lints]
workspace = true

[package.metadata.rust-analyzer]
rustc_private = true
```

`avicull_lints/avicull_hir/src/scope.rs`:

```rust
//! Decides whether a lint should inspect the current crate or item.
//!
//! The lint runs once per crate in the compilation graph, including every
//! dependency, and once per UI fixture. Only the `avicull` library crate and
//! the crate's own fixtures are in scope.

use rustc_lint::LateContext;

/// Returns `true` when the crate being linted is `avicull` or this crate's UI fixture.
pub fn in_scope<'tcx>(cx: &LateContext<'tcx>) -> bool {
    let crate_name = cx.tcx.crate_name(rustc_hir::def_id::CRATE_DEF_ID.owner_id.to_def_id().krate);
    crate_name.as_str() == "avicull" || cfg!(dylint_lib = "avicull_hir")
}
```
(The `crate_name` call resolves through `rustc_hir`'s re-export of `CRATE_DEF_ID`; if the nightly's `LateContext` exposes `cx.tcx.crate_name(LOCAL_CRATE)` instead, use that — the assertion is `ui/` fixtures keep firing under `cfg!(dylint_lib)`.)

- [ ] **Step 4: Write the failing scope test**

`avicull_lints/avicull_hir/ui/main.rs`:

```rust
//! Scenarios exercised by the scope smoke test. A fixture compiled with
//! `cfg(dylint_lib = "avicull_hir")` must be considered in scope; the
//! harness itself proves the crate-name path works on `avicull`.

fn main() {
    // No lint is registered yet; this fixture exists to prove the workspace
    // and harness build. Task 5 replaces it with lint scenarios.
    println!("scope fixture");
}
```

`avicull_lints/avicull_hir/ui/main.stderr`:

```
```

`avicull_lints/avicull_hir/src/lib.rs`:

```rust
#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_span;

use rustc_lint::LintStore;

mod scope;

dylint_linting::register_lints!();

#[cfg(test)]
#[test]
fn ui() {
    dylint_testing::ui_test(env!("CARGO_PKG_NAME"), "ui");
}
```

- [ ] **Step 5: Run the UI test to verify the skeleton builds**

Run: `cd avicull_lints && cargo test -p avicull_hir 2>&1 | tail -20`
Expected: compiles and passes with an empty `main.stderr`. If the harness wants a scenario marker, copy it from dylint 6.6's `examples/restriction/const_path_join/ui/main.rs` at this step and record it in `ci/lint/README.md`.

- [ ] **Step 6: Verify dylint loads the crate against the real lib**

Run: `cd "$(git rev-parse --show-toplevel)" && cargo install cargo-dylint dylint-link --version 6.6.0 && cargo dylint list --manifest-path avicull_lints/Cargo.toml --path avicull_lints/avicull_hir`
Expected: `avicull_hir` printed by `cargo dylint list`.
Then: `cd avicull_lints && cargo build -p avicull_hir --release` → builds one `.dylib` under `target/release`.

- [ ] **Step 7: Write `ci/lint/README.md`**

Content: the pinned nightly date and why; `cargo install cargo-dylint dylint-link --version 6.6.0`; `DYLINT_LIBRARIES_DIR` for shared cdylib caches; the snapshot-refresh command discovered in Step 5; and how to refresh `ci/lint/public-api/lib.public-api.txt` (filled in by Task 8).

- [ ] **Step 8: Register `target-dir` in `.gitignore`**

Append to `.gitignore`:
```
/avicull_lints/target
```

- [ ] **Step 9: Commit**

```bash
git add avicull_lints ci/lint .gitignore
git commit -m "feat(lints): add dylint workspace, toolchain pin, and hir crate skeleton"
```

---

### Task 2: `walkdir_chain` (AST span rule)

**Files:**
- Create: `avicull_lints/avicull_ast/Cargo.toml`, `avicull_lints/avicull_ast/src/lib.rs`, `avicull_lints/avicull_ast/src/walkdir_chain.rs`, `avicull_lints/avicull_ast/src/scope.rs`, `avicull_lints/avicull_ast/README.md`, `avicull_lints/avicull_ast/ui/main.rs`, `avicull_lints/avicull_ast/ui/main.stderr`
- Modify: `avicull_lints/Cargo.toml` (add member), `avicull_lints/Cargo.lock`
- Modify: `tests/test_suite/test_architecture_contracts.rs` (delete `test_every_walkdir_in_src_filters_with_should_skip_dir`, lines 551–569)
- Modify: `tests/test_suite/test_static_architecture_guardrails.rs` (delete `test_guardrail_reconcile_walker_skips_catalog_directories` at 81; strip the walkdir half of `test_guardrail_directory_walkers_never_omit_catalog_dirs`, keep its `Instant` assertions)

**Interfaces:**
- Consumes: `scope::in_scope` — copy Task 1's `scope.rs` into this crate (the guard has no crate-specific logic beyond the `cfg!` name).
- Produces: lint name `avicull_walkdir_chain`, message `` `WalkDir` chain must call `.filter_entry` ``.

- [ ] **Step 1: Write the failing UI fixture**

`avicull_lints/avicull_ast/ui/main.rs`:

```rust
fn main() {
    let root = std::path::Path::new(".");

    // Should fire: yields `DirEntry` and never filters.
    for entry in walkdir::WalkDir::new(root).into_iter().filter_map(Result::ok) {
        let _ = entry.path();
    }

    // Should not fire: filtered.
    for entry in walkdir::WalkDir::new(root)
        .filter_entry(|e| e.file_name() != "avicull_catalog_files")
        .into_iter()
        .filter_map(Result::ok)
    {
        let _ = entry.path();
    }

    // Should not fire: produces `PathBuf`, not `DirEntry`.
    for entry in walkdir::WalkDir::new(root).into_iter().filter_map(Result::ok) {
        let _ = entry.file_name();
    }
}
```

(mirrors the `PathBuf`-yielding `src/update.rs:294` shape)

`avicull_lints/avicull_ast/ui/main.stderr`: empty until Step 4 generates it.

- [ ] **Step 2: Run the UI test and confirm it fails because the lint does not exist**

Run: `cd avicull_lints && cargo test -p avicull_ast 2>&1 | tail -20`
Expected: FAIL — `avicull_walkdir_chain` unknown, or the fixture emits no diagnostics while `main.stderr` expects none (a green run with no lint is the failure to prove against).

- [ ] **Step 3: Implement `walkdir_chain` in `walkdir_chain.rs`**

Rules the implementation must satisfy, all pinned by the fixture:
- Detect `WalkDir::new` / `walkdir::WalkDir::new` by resolved `DefId` (`clippy_utils::paths` lookup for `WALKDIR_WALKDIR_NEW`; add the path string to `clippy_utils::paths` if missing).
- Compute the chain's textual extent from `span.source_callsite()` by walking `src` forward: track `()[]{}` depth, stop at `;` or `,` at depth 0, and skip one balanced `{…}` block when the preceding token is a `for`/`if`/`while`/`match` head.
- Fire when the extent contains no `.filter_entry` **and** the chain's element type is `walkdir::DirEntry` (via `cx.typeck_results().expr_ty` on the `.into_iter()` receiver, or on the `for` pattern binding).
- Emit `span_lint` on the `WalkDir::new` call span with the message `` `WalkDir` chain must call `.filter_entry` `` and a help note pointing at `crate::scanner::should_skip_dir`.

- [ ] **Step 4: Generate the snapshot and confirm only the unfiltered case fired**

Run: `cd avicull_lints && BLESS=1 cargo test -p avicull_ast && cargo test -p avicull_ast`
Expected: first run writes `ui/main.stderr` with exactly one warning, on the first `WalkDir::new`; second run passes with no `BLESS`.

- [ ] **Step 5: Prove the snapshot is not blind (deliberately dead rule)**

Temporarily make the lint a no-op (`if false { return; }` at the top of `check_crate`), run `cargo test -p avicull_ast`.
Expected: FAIL. Revert the no-op.

- [ ] **Step 6: Run the lint against the real crate**

Run: `cd "$(git rev-parse --show-toplevel)" && cargo dylint --manifest-path avicull_lints/Cargo.toml -p avicull_ast -- --lib`
Expected: **zero** warnings on the current tree (all six `WalkDir::new` sites filter; `update.rs` yields `PathBuf`). If any warning appears, fix the lint's type check, not `src/`.

- [ ] **Step 7: Delete the replaced tests**

- Remove `test_every_walkdir_in_src_filters_with_should_skip_dir` from `tests/test_suite/test_architecture_contracts.rs:551-569`.
- Remove `test_guardrail_reconcile_walker_skips_catalog_directories` from `tests/test_suite/test_static_architecture_guardrails.rs:81-117`.
- In `test_guardrail_directory_walkers_never_omit_catalog_dirs`, delete the source-text walkdir assertions and keep the `Instant` timing assertions.

- [ ] **Step 8: Run the Rust suite**

Run: `cargo test --test test_suite -- test_guardrail_directory_walkers test_guardrail_reconcile`
Expected: PASS (remaining tests only).

- [ ] **Step 9: Commit**

```bash
git add avicull_lints tests/test_suite
git commit -m "feat(lints): add walkdir_chain span rule and retire walkdir text checks"
```

---

### Task 3: `types_is_pure_leaf` (MIR reachability)

**Files:**
- Create: `avicull_lints/avicull_mir/Cargo.toml`, `avicull_lints/avicull_mir/src/lib.rs`, `avicull_lints/avicull_mir/src/reachability.rs`, `avicull_lints/avicull_mir/src/types_is_pure_leaf.rs`, `avicull_lints/avicull_mir/src/scope.rs`, `avicull_lints/avicull_mir/README.md`, `avicull_lints/avicull_mir/ui/main.rs`
- Modify: `avicull_lints/Cargo.toml` (add member)
- Modify: `tests/test_suite/test_architecture_contracts.rs` (delete `test_types_module_is_pure_leaf`, lines 246–276)

**Interfaces:**
- Consumes: `scope::in_scope` (Task 1 pattern).
- Produces: `reachability::reachable(cx: &LateContext<'_>, roots: impl Iterator<Item = LocalDefId>) -> FxHashSet<LocalDefId>` — Task 4 reuses it.
- Produces: lint `avicull_types_is_pure_leaf`; message `` `types` must not depend on `<module>` ``.

- [ ] **Step 1: Write the failing fixture**

`avicull_lints/avicull_mir/ui/main.rs`: a two-module fixture where `mod types { pub fn a() { crate::scanner::b(); } }` and `mod scanner { pub fn b() {} }`, with `fn main()` calling nothing. Expected: one warning naming `types` → `scanner`.

- [ ] **Step 2: Run and confirm failure**

Run: `cd avicull_lints && cargo test -p avicull_mir 2>&1 | tail -20`
Expected: FAIL, no diagnostic emitted.

- [ ] **Step 3: Implement `reachability.rs`**

Worklist over `cx.mir_built(def_id).borrow()`: push all `LocalDefId`s reachable through `TerminatorKind::Call` callees that are local, plus every `DefId` mentioned in `Call`'s `const` operands. Return the visited set. Signature as in Interfaces.

- [ ] **Step 4: Implement `types_is_pure_leaf.rs`**

`check_crate`: if not `in_scope`, return. Build `roots` = every `LocalDefId` whose `cx.tcx.def_path_str(id)` module prefix is `types`. Then `reachable(cx, roots)`; for each node whose module prefix is in the forbidden set, emit one warning per distinct `(caller_module, callee_module)` pair, sorted, on the caller's `def_span`.

- [ ] **Step 5: Generate the snapshot; confirm the fixture warning**

Run: `cd avicull_lints && BLESS=1 cargo test -p avicull_mir && cargo test -p avicull_mir`
Expected: `ui/main.stderr` has one warning naming `types` and `scanner`; second run passes.

- [ ] **Step 6: Run against the real crate**

Run: `cd "$(git rev-parse --show-toplevel)" && cargo dylint --manifest-path avicull_lints/Cargo.toml -p avicull_mir -- --lib 2>&1 | grep types_is_pure_leaf`
Expected: no `types_is_pure_leaf` output.
If `types` reaches `crate::cli` via `LazyLock` initializers, record the exact edge and extend the forbidden-module set only if the old test forbade it; otherwise fix `src/types.rs`.

- [ ] **Step 7: Delete the replaced test**

Remove `test_types_module_is_pure_leaf` (`test_architecture_contracts.rs:246-276`).

- [ ] **Step 8: Run the suite**

Run: `cargo test --test test_suite -- test_architecture_contracts`
Expected: PASS.

- [ ] **Step 9: Commit**

```bash
git add avicull_lints tests/test_suite
git commit -m "feat(lints): add types_is_pure_leaf MIR rule and retire the import scan"
```

---

### Task 4: `subsystem_dependency_deny` (MIR edges)

**Files:**
- Create: `avicull_lints/avicull_mir/src/subsystem_dependency_deny.rs`, `avicull_lints/avicull_mir/src/deny.rs`, `avicull_lints/avicull_mir/ui/main.rs` (extend Task 3's fixture with one allowed and one forbidden edge)
- Modify: `avicull_lints/avicull_mir/src/lib.rs` (register the lint)
- Modify: `tests/test_suite/test_architecture_contracts.rs` (delete four tests and their helpers)

**Interfaces:**
- Consumes: `reachability::reachable` (Task 3).
- Produces: `const DENY: &[(&str, &[&str])]` in `deny.rs` — caller module prefix → forbidden callee module prefixes.
- Produces: lint `avicull_subsystem_dependency_deny`; message `` `<caller>` must not depend on `<callee>` ``.

- [ ] **Step 1: Write `deny.rs` from the four deleted tests**

Encode exactly:
```rust
pub const DENY: &[(&str, &[&str])] = &[
    ("storage", &["catalog", "organizer", "cli"]),
    ("classifier", &["catalog"]),
    ("burst", &["catalog"]),
    ("geo", &["catalog"]),
    ("db", &["catalog"]),
    ("scanner", &["catalog"]),
    ("organizer", &["cli"]),
    ("types", &["organizer", "catalog", "cli"]),
    ("db", &["organizer", "catalog", "cli"]),
    ("geo", &["organizer", "catalog", "cli"]),
    ("manifest", &["organizer", "catalog", "cli"]),
    ("dataset", &["organizer", "catalog", "cli"]),
    ("update", &["organizer", "catalog", "cli"]),
    ("location", &["organizer", "catalog", "cli"]),
];
```
(Duplicate `db`/`geo` entries are merged at load time; the table mirrors `test_subsystems_do_not_depend_on_orchestration_or_cli`'s list exactly.)

- [ ] **Step 2: Write the failing fixture**

Extend `avicull_mir/ui/main.rs` with `mod storage { pub fn x() { crate::catalog::y(); } }`, `mod catalog { pub fn y() {} }`, and an allowed edge `mod scanner { pub fn z() { crate::storage::x(); } }`. Expected: exactly the `storage → catalog` edge fires.

- [ ] **Step 3: Run and confirm failure**

Run: `cd avicull_lints && cargo test -p avicull_mir 2>&1 | tail -20`
Expected: FAIL (no `storage → catalog` warning).

- [ ] **Step 4: Implement `subsystem_dependency_deny.rs`**

`check_crate`: if not `in_scope`, return. Roots = every `LocalDefId` with a body. `reachable` once. For every reachable caller, read its module prefix; for every `TerminatorKind::Call` callee in its body, read the callee's module prefix; if `DENY` contains `(caller_prefix, callee_prefix)` and the direct edge exists, emit one warning per distinct pair. The diagnostic names caller module, callee module and the calling `fn`.

- [ ] **Step 5: Generate snapshot, run twice**

Run: `cd avicull_lints && BLESS=1 cargo test -p avicull_mir && cargo test -p avicull_mir`
Expected: `main.stderr` updated to the combined warnings of Tasks 3 and 4; second run passes.

- [ ] **Step 6: Run against the real crate**

Run: `cd "$(git rev-parse --show-toplevel)" && cargo dylint --manifest-path avicull_lints/Cargo.toml -p avicull_mir -- --lib`
Expected: zero `avicull_subsystem_dependency_deny` warnings. Any hit is either a missing `DENY` row (add only if the old test required it) or a real violation to fix in `src/`.

- [ ] **Step 7: Delete the replaced tests**

Remove `test_storage_does_not_depend_on_catalog_or_cli` (329–360), `test_classification_and_burst_and_scanner_do_not_depend_on_catalog` (362–396), `test_organizer_does_not_depend_on_cli` (398–426), `test_subsystems_do_not_depend_on_orchestration_or_cli` (428–480), `test_parse_crate_imports_handles_multiline_and_inline_paths` (514–549), and the now-unused `parse_crate_imports*` / `strip_comments_and_strings` helpers.

- [ ] **Step 8: Run the suite**

Run: `cargo test --test test_suite -- test_architecture_contracts`
Expected: PASS.

- [ ] **Step 9: Commit**

```bash
git add avicull_lints tests/test_suite
git commit -m "feat(lints): add subsystem_dependency_deny MIR rule and retire module import scans"
```

---

### Task 5: `is_user_reviewed_contract` (HIR field rule) and the accessor

**Files:**
- Create: `avicull_lints/avicull_hir/src/is_user_reviewed_contract.rs`, `avicull_lints/avicull_hir/ui/main.rs` (replace Task 1's placeholder)
- Modify: `avicull_lints/avicull_hir/src/lib.rs` (`register_lints!`)
- Modify: `src/types.rs` (add `has_user_override`)
- Modify: `src/db/bundles.rs:172`
- Modify: `tests/test_suite/test_architecture_contracts.rs` (delete `test_organizer_uses_is_human_reviewed_instead_of_raw_is_user_override`, 482–512)

**Interfaces:**
- Produces: `impl BundleDecision { #[must_use] pub fn has_user_override(&self) -> bool }` in `src/types.rs`, returning `self.is_user_override`.
- Produces: lint `avicull_is_user_reviewed_contract`; message `` `BundleDecision::is_user_override` is read outside `types`; use `is_human_reviewed()` or `has_user_override()` ``.

- [ ] **Step 1: Write the failing accessor test**

Add to `tests/test_suite/test_types.rs` (registered already in `main.rs`):

```rust
#[test]
fn test_has_user_override_tracks_the_raw_field() {
    let mut decision = BundleDecision {
        is_user_override: false,
        review_state: ReviewState::None,
        ..default_decision()
    };
    assert!(!decision.has_user_override());
    decision.is_user_override = true;
    assert!(decision.has_user_override());
    decision.review_state = ReviewState::HumanConfirmed;
    assert!(decision.has_user_override());
    assert!(decision.is_human_reviewed());
}
```
(`..default_decision()` stands for whatever complete `BundleDecision` the file already builds in its other tests; copy that literal rather than inventing a helper.)

- [ ] **Step 2: Run it and confirm the missing method**

Run: `cargo test --test test_suite -- test_has_user_override_tracks_the_raw_field`
Expected: FAIL — `no method named has_user_override`.

- [ ] **Step 3: Implement the accessor in `src/types.rs`**

```rust
/// Returns the raw `is_user_override` flag, for persistence paths that store
/// the column verbatim. Prefer [`Self::is_human_reviewed`] for decisions.
#[must_use]
pub fn has_user_override(&self) -> bool {
    self.is_user_override
}
```

- [ ] **Step 4: Run the test**

Run: `cargo test --test test_suite -- test_has_user_override_tracks_the_raw_field`
Expected: PASS.

- [ ] **Step 5: Replace the field read in `src/db/bundles.rs`**

`i32::from(dec.is_user_override)` → `i32::from(dec.has_user_override())`.

- [ ] **Step 6: Write the failing lint fixture**

`avicull_hir/ui/main.rs`: a fixture `struct BundleDecision { pub is_user_override: bool, pub review_state: u8 }` in a `mod types`, a helper `fn reviewed(d: &BundleDecision) -> bool` inside that module, and outside it `fn reviewed_flag(d: &BundleDecision) -> bool { reviewed(d) }` — the allowed call — plus `fn persist(d: &BundleDecision) -> i32 { i32::from(d.is_user_override) }`, the same field read as `src/db/bundles.rs:172`. Expected: only `persist` fires.

- [ ] **Step 7: Run and confirm failure**

Run: `cd avicull_lints && cargo test -p avicull_hir 2>&1 | tail -20`
Expected: FAIL (no diagnostic).

- [ ] **Step 8: Implement `is_user_reviewed_contract.rs`**

`check_expr`: if not `in_scope`, return. Match a field expression whose name is `is_user_override` and whose base type is `BundleDecision`, then skip it when `is_write` (a place assigned directly or through `&mut`/`*`) says it is a write. The pinned nightly has no `check_field`/field-`DefId` API, so the match is name-plus-type based. Read the enclosing item's module (`cx.tcx.def_path_str`), and skip when it is `types`. Skip assignments (`cx.tcx.hir_node(parent).kind` is `ExprKind::Assign` with the field as lhs, or the parent is `ExprKind::AddrOf(Mutability::Mut)` inside such an assignment). Emit the warning with the fix suggestion text from Interfaces.

- [ ] **Step 9: Generate the snapshot and prove it is not blind**

Run: `cd avicull_lints && BLESS=1 cargo test -p avicull_hir && cargo test -p avicull_hir`. Then make the lint a no-op, run again (expected FAIL), revert.

- [ ] **Step 10: Run against the real crate**

Run: `cd "$(git rev-parse --show-toplevel)" && cargo dylint --manifest-path avicull_lints/Cargo.toml -p avicull_hir -- --lib`
Expected: zero warnings. If one appears on `src/organizer/engine.rs:1492` or `:1894`, confirm those are assignments (`dec.is_user_override = true`) and the lint's assignment detection is wrong — fix the lint.

- [ ] **Step 11: Delete the replaced test**

Remove `test_organizer_uses_is_human_reviewed_instead_of_raw_is_user_override` (`test_architecture_contracts.rs:482-512`).

- [ ] **Step 12: Run the suite**

Run: `cargo test --test test_suite -- test_architecture_contracts test_types test_human_override_preservation`
Expected: PASS.

- [ ] **Step 13: Commit**

```bash
git add avicull_lints src/types.rs src/db/bundles.rs tests/test_suite
git commit -m "feat(lints): add is_user_reviewed_contract rule; route SQL persistence through has_user_override"
```

---

### Task 6: `sentinel_literal` (HIR literal rule)

**Files:**
- Create: `avicull_lints/avicull_hir/src/sentinel_literal.rs`, `avicull_lints/avicull_hir/.dylint.toml`, extend `avicull_lints/avicull_hir/ui/main.rs`
- Modify: `avicull_lints/avicull_hir/src/lib.rs`, `avicull_lints/avicull_hir/README.md`
- No `src/` changes; `src/` must already satisfy the rule (verified in Step 6).

**Interfaces:**
- Produces: `[sentinel_literal] allow = ["types", "scanner", "location::path_parser"]` (module prefixes) in `avicull_hir/.dylint.toml`.
- Produces: lint `avicull_sentinel_literal`; message `` sentinel `<value>` must come from `types` ``.

- [ ] **Step 1: Write `.dylint.toml`**

```toml
[sentinel_literal]
allow = ["types", "scanner", "location::path_parser"]
```
(Module prefixes, not paths: see Global Constraints.)

- [ ] **Step 2: Write the failing fixture**

Extend `avicull_hir/ui/main.rs` with `fn name() -> &'static str { "birds_hierarchy" }` in a module `scanner`-shaped fixture and `fn ok() -> &'static str { crate::DEFAULT }` where `const DEFAULT: &str = "birds_hierarchy"` sits in a `types` module. Expected: the literal fires once; the const reference does not.

- [ ] **Step 3: Run and confirm failure**

Run: `cd avicull_lints && cargo test -p avicull_hir 2>&1 | tail -20`
Expected: FAIL.

- [ ] **Step 4: Implement `sentinel_literal.rs`**

`check_lit` on `LitKind::Str`: read the crate-level `.dylint.toml` allow table via `dylint_linting::config_or_default`; skip when the item's module prefix is allowed; fire on exact matches for `birds_hierarchy`, `avicull_catalog_files`, `.avicull`, `@eaDir`, and on `ends_with(".photoslibrary")` for any string literal.

- [ ] **Step 5: Generate the snapshot; prove it is not blind; run on the tree**

Run: `cd avicull_lints && BLESS=1 cargo test -p avicull_hir && cargo test -p avicull_hir`, then the no-op check, then
`cd "$(git rev-parse --show-toplevel)" && cargo dylint --manifest-path avicull_lints/Cargo.toml -p avicull_hir -- --lib`.
Expected: zero warnings. Any hit is a literal Task 7 must replace with a const — list them and carry them into Task 7 instead of adding an `#[allow]`.

- [ ] **Step 6: Commit**

```bash
git add avicull_lints
git commit -m "feat(lints): add sentinel_literal rule with a module allow table"
```

---

### Task 7: Normalize `src/` sentinel literals onto shared consts

**Files:**
- Modify: `src/types.rs` (promote the existing `DEFAULT_OUTPUT_DIR` const at the current line 1026 to a crate-level `pub const DEFAULT_OUTPUT_DIR: &str = "birds_hierarchy";` next to `CATALOG_FILES_DIR`)
- Modify: `src/{scanner,organizer/{batch,engine,mod,hardlinks},catalog/paths,cli_runtime,update}.rs` — replace the literals Task 6 listed with the const
- Test: `tests/test_suite/test_types.rs` (add one assertion)

**Interfaces:**
- Consumes: Task 6's warning list.
- Produces: `avicull::types::DEFAULT_OUTPUT_DIR` — the only place the string lives.

- [ ] **Step 1: Write the failing test**

Add to `tests/test_suite/test_types.rs`:

```rust
#[test]
fn test_default_output_dir_is_single_source() {
    assert_eq!(avicull::types::DEFAULT_OUTPUT_DIR, "birds_hierarchy");
}
```

- [ ] **Step 2: Run it and confirm failure**

Run: `cargo test --test test_suite -- test_default_output_dir_is_single_source`
Expected: FAIL — `DEFAULT_OUTPUT_DIR` not found at crate level (it is a nested assoc const today).

- [ ] **Step 3: Add the crate-level const and re-point the assoc const at it**

```rust
/// Default output directory name for organized hierarchy trees.
pub const DEFAULT_OUTPUT_DIR: &str = "birds_hierarchy";
```
and the existing assoc const becomes `pub const DEFAULT_OUTPUT_DIR: &'static str = crate::types::DEFAULT_OUTPUT_DIR;`.

- [ ] **Step 4: Replace the literals**

For each file in the Interfaces list, replace `"birds_hierarchy"` with `crate::types::DEFAULT_OUTPUT_DIR` (or `avicull::types::…` where already imported). This is the only `src/` behavior-neutral churn Task 7 performs.

- [ ] **Step 5: Run the test and the lint**

Run: `cargo test --test test_suite -- test_default_output_dir_is_single_source` → PASS.
Run: `cargo dylint --manifest-path avicull_lints/Cargo.toml -p avicull_hir -- --lib` → zero `avicull_sentinel_literal` warnings.

- [ ] **Step 6: Run the wider suite**

Run: `cargo test --test test_suite -- test_organizer test_inplace test_catalog`
Expected: PASS (naming output unchanged).

- [ ] **Step 7: Commit**

```bash
git add src tests/test_suite/test_types.rs
git commit -m "refactor(types): route hierarchy directory literals through DEFAULT_OUTPUT_DIR"
```

---

### Task 8: Public-API baseline and dependency-graph assertion

**Files:**
- Create: `ci/lint/public-api/lib.public-api.txt`, `scripts/assert_crate_module_edges.py`, `tests_python/test_assert_crate_module_edges.py`
- Modify: `ci/lint/README.md` (Task 1 placeholder → real refresh procedure)
- Modify: `tests/test_suite/test_static_architecture_guardrails.rs` (delete `test_guardrail_modularization_public_api_parity_with_main` at 665–727 and `pub_fn_names` at 729–754)

**Interfaces:**
- Produces: `scripts/assert_crate_module_edges.FROZEN: frozenset[str]` and `def main(argv: list[str]) -> int`.
- Produces: the committed baseline file `ci/lint/public-api/lib.public-api.txt`.

- [ ] **Step 1: Generate the baseline**

Run: `RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss > ci/lint/public-api/lib.public-api.txt`
Expected: a non-empty file whose first lines list `pub` items of `avicull`.

- [ ] **Step 2: Verify the diff gate is clean and then detects a change**

Run: `RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss > "$tmp" && diff -u ci/lint/public-api/lib.public-api.txt "$tmp" && echo CLEAN` → prints `CLEAN`.
Then temporarily rename a `pub fn` in `src/types.rs`, run the same command, confirm a non-zero exit and a diff hunk, and revert.

- [ ] **Step 3: Write the failing Python test**

`tests_python/test_assert_crate_module_edges.py`:

```python
def test_reports_added_dependency() -> None:
    result = _run(metadata=FakeMetadata(normal={"serde", "tokio", "image"}))
    assert result.exit_code == 1
    assert "tokio" in result.stderr

def test_reports_removed_dependency() -> None:
    ...

def test_matching_graph_passes() -> None:
    assert _run(metadata=FakeMetadata(normal=FROZEN)).exit_code == 0
```

- [ ] **Step 4: Run it and confirm it fails**

Run: `uv run pytest tests_python/test_assert_crate_module_edges.py`
Expected: FAIL — module not found.

- [ ] **Step 5: Implement the script**

Reads `cargo metadata --format-version 1 --no-deps` (one `subprocess` call, `check=True`), takes the package whose `source is None`, collects `dep["name"] for dep in pkg["dependencies"] if dep["kind"] == "normal"`, compares as a `frozenset` against `FROZEN`, prints sorted additions/removals to stderr and returns 1 when they differ, 0 otherwise.

- [ ] **Step 6: Run the tests**

Run: `uv run pytest tests_python/test_assert_crate_module_edges.py && uv run python scripts/assert_crate_module_edges.py`
Expected: PASS and exit 0 on the current tree.

- [ ] **Step 7: Delete the replaced test and its scanner**

Remove `test_guardrail_modularization_public_api_parity_with_main` and `pub_fn_names` from `test_static_architecture_guardrails.rs`.

- [ ] **Step 8: Document the refresh procedure in `ci/lint/README.md`**

Replace the placeholder with: regenerate on a deliberate API change, never to silence a diff; `--simplified` is intentionally off; one file, so two API-changing PRs conflict and that is expected.

- [ ] **Step 9: Commit**

```bash
git add ci/lint scripts/assert_crate_module_edges.py tests_python tests/test_suite/test_static_architecture_guardrails.rs
git commit -m "feat(lint): pin the public API surface and the declared dependency graph"
```

---

### Task 9: Wire stage 3a into verify.sh, pre-push, and PR CI

**Files:**
- Modify: `scripts/verify.sh` (new stage 3a; stage banners `3a/9`; lint-crate fmt/clippy when `avicull_lints/` exists)
- Modify: `.githooks/pre-push` (same stage, `AVICULL_REQUIRE_LINTS=1`)
- Modify: `.github/workflows/pr_checks.yml` (`lint-and-format`: install dylint + cargo-public-api; run the stage; `rust-cache` `key: dylint` on the new step's cache)

**Interfaces:**
- Consumes: all lint crates (Tasks 1–7), `ci/lint/public-api/lib.public-api.txt`, `scripts/assert_crate_module_edges.py` (Task 8).
- Produces: `AVICULL_REQUIRE_LINTS` contract — unset: a missing tool skips with a warning; `1`: a missing tool fails.

- [ ] **Step 1: Confirm the stage is missing**

Run: `AVICULL_REQUIRE_LINTS=1 ./scripts/verify.sh 2>&1 | grep -c "cargo dylint"` → `0` (stage missing).

- [ ] **Step 2: Add stage 3a between stage 3 and stage 4**

```bash
echo -e "${BOLD}[3a/9] Running compiler-grade lints (dylint, module graph, public API diff)…${NC}"
if command -v cargo-dylint >/dev/null 2>&1; then
    cargo dylint --manifest-path avicull_lints/Cargo.toml --all -- --lib || exit 1
    cargo +nightly test --manifest-path avicull_lints/Cargo.toml || exit 1
    RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss > "$tmp" || exit 1
    diff -u ci/lint/public-api/lib.public-api.txt "$tmp" || exit 1
    uv run python scripts/assert_crate_module_edges.py || exit 1
    echo -e "${GREEN}✓ Compiler-grade lints passed.${NC}\n"
elif [ -n "${AVICULL_REQUIRE_LINTS:-}" ]; then
    echo -e "${RED}✗ cargo-dylint is required (AVICULL_REQUIRE_LINTS set).${NC}\n"
    exit 1
else
    echo -e "${YELLOW}⚠ cargo-dylint missing; compiler-grade lints skipped.${NC}\n"
fi
```

Renumber the following stage banners from `x/8` to `x/9`.

- [ ] **Step 3: Make the `--lib` target structural**

Declare `DYLINT_TARGET="--lib"` once at the top of stage 3a and pass `"$DYLINT_TARGET"` to the `cargo dylint` invocation, so changing the target is a one-line, reviewable edit rather than a flag buried in a long command.

- [ ] **Step 4: Add lint-crate fmt and clippy to stages 1 and 3**

```bash
if [ -f avicull_lints/Cargo.toml ]; then
    cargo +nightly fmt --manifest-path avicull_lints/Cargo.toml --check || exit 1
    cargo +nightly clippy --manifest-path avicull_lints/Cargo.toml --workspace -- -D warnings || exit 1
fi
```

- [ ] **Step 5: Run the full gate**

Run: `AVICULL_REQUIRE_LINTS=1 ./scripts/verify.sh`
Expected: all stages green, including 3a.

- [ ] **Step 6: Mirror into pre-push**

Copy stage 3a verbatim into `.githooks/pre-push`, with `export AVICULL_REQUIRE_LINTS=1` at the top of the script.

- [ ] **Step 7: Add the CI steps**

In `lint-and-format`, after the clippy step:

```yaml
      - name: Install dylint and cargo-public-api
        uses: taiki-e/install-action@v2
        with:
          tool: dylint,cargo-public-api

      - name: Rust Cache (dylint)
        uses: Swatinem/rust-cache@v2
        with:
          key: dylint

      - name: Compiler-grade lints
        env:
          AVICULL_REQUIRE_LINTS: "1"
        run: |
          cargo dylint --manifest-path avicull_lints/Cargo.toml --all -- --lib
          cargo test --manifest-path avicull_lints/Cargo.toml
          RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss > /tmp/api.txt
          diff -u ci/lint/public-api/lib.public-api.txt /tmp/api.txt
          python3 scripts/assert_crate_module_edges.py
```

- [ ] **Step 8: Commit**

```bash
git add scripts/verify.sh .githooks/pre-push .github/workflows/pr_checks.yml
git commit -m "ci(lint): gate every build on dylint, the module graph, and the public API baseline"
```

---

### Task 10: Document the suite for maintainers

**Files:**
- Modify: `AGENTS.md` §2 (tripwires gain the lint invocation), §3 (verification commands), §5 (validation playbook row)
- Modify: `CONTRIBUTING.md` (local setup gains `cargo install cargo-dylint dylint-link --version 6.6.0`, `cargo-public-api`)
- Modify: `docs/README.md` (index the design and this plan)

**Interfaces:** none.

- [ ] **Step 1: Update `AGENTS.md` §3**

Add under "Inner-Loop Tests":
```bash
cargo dylint --manifest-path avicull_lints/Cargo.toml --all -- --lib
```

- [ ] **Step 2: Update `AGENTS.md` §2**

Add a tripwire: "Compiler-grade lints own `src/` shape. Do not re-add `str::contains` guards in `tests/` for a rule a dylint owns; see `avicull_lints/*/README.md`."

- [ ] **Step 3: Update `CONTRIBUTING.md`**

Add both tool installs and the `AVICULL_REQUIRE_LINTS` behaviour.

- [ ] **Step 4: Verify docs build / no broken links**

Run: `grep -n "avicull_lints" AGENTS.md CONTRIBUTING.md docs/README.md`
Expected: each file mentions it exactly once with a correct relative path.

- [ ] **Step 5: Commit**

```bash
git add AGENTS.md CONTRIBUTING.md docs/README.md
git commit -m "docs(lint): document the compiler-grade lint gates and their ownership"
```

---

## Self-review notes

- Spec §2 (scope/`--lib`) → Task 1 Steps 3/6 and Task 2–6's "run against the real crate".
- Spec §3 deletion map → Tasks 2/3/4/5/8, each deleting its test in the same task.
- Spec §4 (running) → Task 9.
- Spec §5 (UI harness) → Tasks 1–6, each with a generate-snapshot and a dead-rule check.
- Spec §6 (API baseline, module edges) → Task 8.
- Spec §7 (cost/caching) → Task 9 Step 7 (`key: dylint`).
- Review Focus items 1–5 are covered by Task 1 Step 6, Task 6 Step 5, Task 5 Step 1, Task 2 Step 5, and Task 8 Step 2 respectively.
