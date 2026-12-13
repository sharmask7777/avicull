# Compiler-Grade Lint Suite — design

**Date:** 2026-12-13
**Status:** approved (approach C)
**Related:** commits `01971f2` (modularization + strict guardrails) and `b3aa45c` (validation playbook + parity harness)

> **Status: superseded in places.** This design was approved before the tooling was exercised.
> Three mechanisms it describes were never built (`fs_mutation_requires_allowlist`, a
> `workspace.metadata.dylint` library table, and a stage-3a guard on the dylint target), and the
> `cargo public-api` / `cargo dylint` invocations differ from what shipped. The gate that actually
> exists is described normatively in [`ci/lint/README.md`](../../ci/lint/README.md); the per-rule
> limits are in each crate's `README.md`.

## Intent

Commits `01971f2` and `b3aa45c` encode a large set of architectural rules —
source immutability, traversal boundaries, the `is_human_reviewed()` contract,
single-source sentinels, public-API stability. Today most of those rules are
enforced by three test modules that parse source text with `str::contains` and
hand-written string strippers (`test_architecture_contracts.rs`,
`test_static_architecture_guardrails.rs`).

Those checks are correct where they run, but they are a linter without a
grammar: they miss anything they do not literally match (e.g.
`src/db/bundles.rs:172` reads `is_user_override`, outside the one directory the
contract scans), they false-positive inside string literals (hence a 250-line
TypeScript-aware stripper), and every new rule costs Rust test code rather than
data.

This change replaces the Rust-source-text half of those guardrails with
compiler-grade checks: dylint (the rustc driver) for semantic rules, a
byte-matched span rule for a chain-shape rule rustc cannot express, and
`cargo-public-api` for API stability. The generic-tier linters (ruff, clippy,
`tsc`, `cargo-deny`, llvm-cov) are already in place and stay untouched.

## Goals

- A new `avicull_lints` dylint workspace with one lint crate per tier:
  - `avicull_hir` — per-item rules over resolved calls and field accesses.
  - `avicull_mir` — whole-crate reachability rules.
  - `avicull_ast` — source-span shape rules that HIR deliberately loses.
- Each lint ships with dylint UI tests (`.stderr` snapshots) pinning both the
  failing and the passing case, so a rule that stops firing fails its own test.
- A committed public-API baseline (`ci/lint/public-api/lib.public-api.txt`)
  replacing the `git show main:src/db.rs` parity scanner.
- Every rule runs in `scripts/verify.sh` (new stage 3a) and in the PR
  `lint-and-format` job. A rule that fires blocks the merge.
- Each replaced check is deleted from `tests/` in the same task that adds its
  replacement, so each rule has exactly one owner.

## Non-Goals

- No rules for Python or TypeScript. `import-linter`, ruff, mypy, `tsc` and the
  `app.js` byte-diff already cover those tiers; `ast-grep`/`eslint` are
  approaches A/B and stay out.
- No runtime behavior change. `src/` edits are limited to allowlisted
  refactors: `const DEFAULT_OUTPUT_DIR` extraction at the existing
  `types.rs:1026` definition, replacement of `"birds_hierarchy"` literals with
  it, one new `#[must_use] pub fn has_user_override(&self) -> bool` on
  `BundleDecision`, and the call-site reading it.
- No `cargo-semver-checks`. The baseline pins the **public** surface
  (`cargo public-api -ss`); `cargo-public-api` 0.53.0 has no
  `--document-private-items`, and private items are not API.
- No new CI job. The lints ride the existing `lint-and-format` job.
- No `--all-targets`: lints run over the lib target only, so `tests/`,
  `examples/` and `benches/` never need `#[allow]`.
- No `dylint` `#[cfg(dylint_lib)]` split. The tier split is at the crate level
  (`avicull_hir` vs `avicull_mir` vs `avicull_ast`), which is what dylint's
  per-crate model supports and what keeps build units small.

## Anti-Goals

- A lint that can only be satisfied by suppressing it at the call site.
  (`walkdir_chain` takes no deviation marker and fails every time; a forced
  deviation is a design change to the lint, reviewed like code.)
- A rule that needs `#[allow(<lint>)]` on existing code for the first green
  run. Either the code changes, or the rule's scope is wrong.
- Duplicated enforcement. After this lands, `src/`-text matching for any rule
  the lints own must not remain in `tests/`. The two named exceptions
  (`test_unsafe_code_allow_attribute_strictly_scoped`,
  `test_guardrail_catalog_command_builders_stay_modular_and_refresh_catalog`)
  have no compiler-grade equivalent in this design.
- A gate that depends on `main` existing locally (the old parity scanner's
  failure mode on shallow exports and detached HEAD); the baseline file does
  not.

## Constraints

- **Toolchain.** dylint `6.6.0` (latest stable, verified 2026-12-13) drives
  `rustc_driver` and requires a nightly `rustc-dev`. The lint workspace carries
  the pin in `avicull_lints/rust-toolchain.toml`; the host project stays on
  stable 1.100.0.
- **Workspace isolation.** The lint workspace is a separate `[workspace]` under
  `avicull_lints/` with its own `target/` and `.cargo/config.toml`, so the
  root crate's `[lints]`, `split-debuginfo` flags, and `deny(unsafe_code)` do
  not leak into lint crates (which open `#![feature(rustc_private)]`).
- **`cargo-public-api 0.53.0`** pulls `guppy 0.19.1`, which requires
  **rustc ≥ 1.91**. Toolchain is 1.100.0 on macOS `macos-15` and locally.
- **Repo conventions.** `AGENTS.md` §2 ("No hardcoded personal paths") and
  `CODING_STANDARDS.md` "Zero Agent Meta-Artifacts" apply to lint code, lint
  docs and lint fixtures.

## Approaches considered

| Approach | Trade-off | Verdict |
|---|---|---|
| Grep-level config only (ruff/eslint/clippy tightenings) | Cheap; misses every project invariant the guardrail tests exist for | Dropped |
| Single structural engine (`ast-grep` rule pack) | One grammar-based scanner for all languages; no type resolution, so `BundleDecision::is_user_override()` vs a same-named field stays ambiguous | Dropped |
| **C. dylint (`hir` + `mir` + span) + `cargo-public-api`** | Real type/def-path resolution and whole-crate MIR reachability; costs a nightly toolchain, per-crate lint compile, and `.stderr` snapshot churn | **Chosen** |

### Recon findings that shaped C

1. **`walkdir_must_filter` is not expressible in HIR.** Suppressions are
   context-sensitive: `src/update.rs:294` produces a `PathBuf`, not a
   `DirEntry`, because update temp dirs contain no catalog children. A HIR lint
   sees the resolved def-id of `WalkDir::new` but not its position in a builder
   chain. It becomes a byte-matched span rule (`avicull_ast`).
2. **`types_is_pure_leaf` needs MIR all-edges reachability.** `types.rs` is a
   suffix module of its parent crate: a HIR path match on `types` misses it.
   MIR reachability from the crate root, filtered to same-crate nodes, gives
   the accurate answer for free.
3. **`SF_DATALESS`, `unsafe`, and catalog XSS are already single-source or
   already gated** (`types.rs:26` defined once, re-exported at `geo.rs:35`; one
   `unsafe` block; `tsc` strict + `verify.sh` 7a for `app.ts`). No new rule.
4. **`is_user_override` is only reachable via HIR typing.**
   `src/db/bundles.rs:172` (`i32::from(dec.is_user_override)`) and
   `src/types.rs:948` are real field reads; 25 further textual hits are SQL
   string literals. A HIR place-expression check over the adjusted base type separates
them exactly (the pinned nightly has no `check_field`/field-`DefId` API).
5. **Some old checks are not source-text matchers at all.**
   `test_guardrail_reclassify_mode_default_is_fast` compares two enum values
   and stays. The `catalog::template` "no `image::open`" check *is* a text
   matcher but folds into `fs_mutation_requires_allowlist` without cost.
6. **`--lib` still compiles dependencies.** Because dylint compiles the lib
   with its own nightly into `target/dylint/`, every dependency (opendal,
   tokio, rusqlite, image) is rebuilt once in a cold cache, and every
   dependency's bodies are visible to `check_*`. Both facts force the scope
   guards in §2 and the cache key in §4 — neither is optional.

## Design

### 1. Workspace layout

```
avicull_lints/
├── .cargo/config.toml            # explicit; never inherits repo flags
├── Cargo.toml                    # [workspace] members = ["avicull_hir", "avicull_mir", "avicull_ast"]
├── rust-toolchain.toml           # nightly + ["rustc-dev", "llvm-tools"]
├── avicull_hir/
│   ├── Cargo.toml                # crate-type = ["cdylib"]
│   ├── .dylint.toml              # sentinel_literal allow table
│   ├── README.md                 # each lint: what / why / example / known problems
│   ├── src/lib.rs                # register_lints! { fs_mutation_requires_allowlist, is_user_reviewed_contract, sentinel_literal }
│   ├── src/fs_mutation_requires_allowlist.rs
│   ├── src/is_user_reviewed_contract.rs
│   ├── src/sentinel_literal.rs
│   ├── src/scope.rs              # crate_name guard + cfg(test) ancestor check, shared
│   └── ui/                       # ui/main.rs + ui/main.stderr (+ main.fixed)
├── avicull_mir/
│   ├── Cargo.toml
│   ├── src/lib.rs                # register_lints! { types_is_pure_leaf, subsystem_dependency_deny }
│   ├── src/deny.rs               # const DENY: &[(&str, &[&str])] caller→forbidden callees
│   ├── src/reachability.rs       # shared same-crate MIR walk
│   ├── src/types_is_pure_leaf.rs
│   ├── src/subsystem_dependency_deny.rs
│   ├── src/scope.rs
│   └── ui/
└── avicull_ast/
    ├── Cargo.toml
    ├── src/lib.rs                # register_lints! { walkdir_chain }
    ├── src/walkdir_chain.rs
    ├── src/scope.rs
    └── ui/
```

`ci/lint/` holds what is not a lint crate:

```
ci/lint/README.md                        # toolchain pin, install, snapshot refresh, API baseline
ci/lint/public-api/lib.public-api.txt    # committed API surface (lib target only)
scripts/assert_crate_module_edges.py     # 3-import FRG module-graph assertion (see §6)
```

`.gitignore` gains `/avicull_lints/target` (the existing `/target` only
covers the repo-root directory).

### 2. Lint scope: library sources only, and what that buys

Every HIR/MIR/AST lint runs with **`--lib`**, not `--all-targets`. The root
crate has exactly one target worth checking (`src/`); `tests/`, `examples/` and
`benches/` are excluded by construction, so no test file ever needs
`#[allow(...)]` and the anti-goal holds. `scripts/verify.sh` stage 3a *fails*
if a target other than `lib` reaches dylint (guarded by a `grep` on the
invocation, so the choice cannot silently drift).

**Self-targeted and third-party code.** Because `--lib` still compiles every
dependency, each lint must carry two scope guards:

1. `cx.tcx.hir().crate_name(...) == "avicull"` — third-party dependency
   crates are visited but skipped, so a `bundle_id` field in `serde` never
   fires. UI fixtures are the exception (`cfg!(dylint_lib = …)`), see §5.
2. Module membership is decided by `def_path_str` / `LocalDefId` module path,
   **never by the span file**. A lint firing inside `dylint_library`'s
   interior re-export (`avicull::types::…`) attributes the span to the *root*
   file, so a span-file test would report `src/lib.rs` for a `types` rule.
   HIR rules therefore ask "is this item's module `types`?", which is
   independent of where the span lands.

This is the difference between "no allow needed" and "every test file needs
one", so it is a Task 1 acceptance test, not a later fix. The default
`.cargo/config.toml` in `avicull_lints/` also needs
`[build] rustflags = []` explicitly, so the root's inherited `split-debuginfo`
flag does not break the lint cdylib link on macOS.

### 3. Rules

Every rule below either replaces a named old check (deleted in the same task)
or is new; nothing is added "because it is possible".

**`#[cfg(test)]` policy.** `src/` contains `#[cfg(test)] mod tests` blocks in
at least `dataset.rs`, `reconcile.rs`, `correct.rs`. HIR rules do not fire
inside them (`in_external_macro`-style `cfgs` check: a node whose
`hir().attrs` include `cfg(test)` on an ancestor item is skipped), because
tests legitimately construct raw fields and read sentinels. `walkdir_chain`
is the exception: it fires everywhere, since a test that walks with
`WalkDir::new` is reading the real filesystem and needs the same guard.

| Lint | Tier | Behaviour | Replaces |
|---|---|---|---|
| `fs_mutation_requires_allowlist` | HIR | Calls resolving to `std::fs::{rename, remove_file, remove_dir, remove_dir_all, create_dir, create_dir_all, write, hard_link, copy, set_permissions}` are denied outside `src/{organizer,catalog,db,storage,dataset,types}/**`; `update.rs`, `cli_runtime.rs`, `classifier/`, `main.rs` denied outright. Deletion additionally denied under `organizer/engine.rs`. An `image::open` call under `catalog/template/` is denied (the view-rendering zero-image-I/O contract). `src/types.rs` is a *provider* (everyone calls `write_file_atomically`), hence in the allow set. | nothing (new: `src/` only) |
| `is_user_reviewed_contract` | HIR | `check_expr` on a `BundleDecision.is_user_override` place expression: a *read* outside `src/types.rs` fires; assignment (`lhs of =`, `&mut` receiver) passes. Suggestion for the boolean purpose is `BundleDecision::is_human_reviewed()`; for the SQL-persist purpose it is `has_user_override()` (see "The `is_user_override` field split" below). | `test_organizer_uses_is_human_reviewed_instead_of_raw_is_user_override` (`test_architecture_contracts.rs:483`), widened from `src/organizer/` to all of `src/` |
| `sentinel_literal` | HIR | `LitKind::Str` equal to `birds_hierarchy` or `avicull_catalog_files` outside `src/types.rs`; `@eaDir` or `*.photoslibrary` outside `src/scanner.rs`; `.avicull` outside `src/types.rs`/`src/location/path_parser.rs`. Const references never fire (they are not literals). | nothing (new: closes the 11 literal sites the recon found) |
| `types_is_pure_leaf` | MIR | From each reachable `LocalDefId` whose module path starts with `types` (covers both `src/types.rs` and a later `src/types/` split), no same-crate MIR edge reaches a `LocalDefId` under `src/{scanner,storage,organizer,catalog,db,geo,cli,classifier,detector,location,burst,manifest,dataset,update}`. | `test_types_module_is_pure_leaf` (`test_architecture_contracts.rs:247`) |
| `subsystem_dependency_deny` | MIR | Intra-crate call edges filtered by a **deny table** (`const DENY: &[(&str, &[&str])]` = caller module prefix → forbidden callee module prefixes), encoding: `storage` → nothing of `{catalog, organizer, cli}`; `classifier\|burst\|geo\|db\|scanner` → nothing of `catalog`; `organizer` → nothing of `cli`; `{types, db, geo, …, location}` → nothing of `{organizer, catalog, cli}`. The diagnostic names caller module, callee module, and the calling `fn`. | `test_storage_does_not_depend_on_catalog_or_cli`, `test_classification_and_burst_and_scanner_do_not_depend_on_catalog`, `test_organizer_does_not_depend_on_cli`, `test_subsystems_do_not_depend_on_orchestration_or_cli` (`test_architecture_contracts.rs:329,363,399,429`) |
| `walkdir_chain` | AST | `WalkDir::new` / `walkdir::WalkDir::new` chains whose receiver type is `DirEntry` must contain `.filter_entry(` in the same chain expression. Fails every time; **no deviation marker**. `src/update.rs:294` is exempt because it yields `PathBuf` (a type fact, not a file allowlist). The chain expression is located from the call's span by walking forward to the *depth-0 expression end*: the scan tracks `()`/`[]`/`{}` depth, stops at `;` or `,` at depth 0, and consumes exactly one balanced `{…}` block after a `for`/`if`/`while`/`match` head. Inline `for entry in WalkDir::new(..).filter_entry(..)` ends at its block; `let walker = …;` ends at the `;`. | the walkdir halves of `test_guardrail_directory_walkers_never_omit_catalog_dirs` (`test_static_architecture_guardrails.rs:27`) and `test_guardrail_reconcile_walker_skips_catalog_directories` (`:81`), plus `test_every_walkdir_in_src_filters_with_should_skip_dir` (`test_architecture_contracts.rs:552`); the `Instant` timing assertion in the first stays |
| `cargo public-api` diff | tool | Lib-target item surface diff against `ci/lint/public-api/lib.public-api.txt` | `test_guardrail_modularization_public_api_parity_with_main` (`test_static_architecture_guardrails.rs:666`) and its 143-line `pub_fn_names`/`git show` scanner |

#### Deletion map (exhaustive)

| Test | File:line | Owner |
|---|---|---|
| `test_types_module_is_pure_leaf` | `test_architecture_contracts.rs:247` | `types_is_pure_leaf` |
| `test_storage_does_not_depend_on_catalog_or_cli` | `:329` | `subsystem_dependency_deny` |
| `test_classification_and_burst_and_scanner_do_not_depend_on_catalog` | `:363` | `subsystem_dependency_deny` |
| `test_organizer_does_not_depend_on_cli` | `:399` | `subsystem_dependency_deny` |
| `test_subsystems_do_not_depend_on_orchestration_or_cli` | `:429` | `subsystem_dependency_deny` |
| `test_organizer_uses_is_human_reviewed_instead_of_raw_is_user_override` | `:483` | `is_user_reviewed_contract` |
| `test_parse_crate_imports_handles_multiline_and_inline_paths` + `parse_crate_imports*` helpers | `:515` | dead once the four tests above go |
| `test_every_walkdir_in_src_filters_with_should_skip_dir` | `:552` | `walkdir_chain` |
| `test_guardrail_directory_walkers_never_omit_catalog_dirs` (walkdir half; `Instant` half stays) | `test_static_architecture_guardrails.rs:27` | `walkdir_chain` |
| `test_guardrail_reconcile_walker_skips_catalog_directories` | `:81` | `walkdir_chain` |
| `test_guardrail_modularization_public_api_parity_with_main` + `pub_fn_names` | `:666` | `cargo public-api` diff |
| `test_guardrail_source_code_view_rendering_never_imports_image_scanners` | `:280` | `fs_mutation_requires_allowlist` (the `image::open` denial) |

#### Kept tests

`test_guardrail_reclassify_mode_default_is_fast` (enum value comparison),
`test_guardrail_sf_dataless_defined_in_single_source_file` (one-line
regression guard on an already-correct invariant),
`test_guardrail_catalog_ts_strict_no_any_and_js_parity` (TypeScript tier),
`test_guardrail_test_suite_hermetic_isolation`,
`test_guardrail_test_suite_module_doc_headers` (both scoped to `tests/`),
`test_guardrail_generic_architecture_no_personal_context_leaks` (prose/doc-text
rule: no grammar applies),
`test_guardrail_cargo_toml_strict_doc_lints`,
`test_guardrail_snapshot_harness_requires_update_flag`,
`test_guardrail_catalog_command_builders_stay_modular_and_refresh_catalog`
(spans string literals in `cli.rs` and `organizer/engine.rs`),
`test_unsafe_code_allow_attribute_strictly_scoped` (already one site; a lint
would cost a toolchain for a one-line guard). The last two are `src/` text
scanners and are named as the known exception to the "duplicated enforcement"
anti-goal.

### The `is_user_override` field split

The recon's "9 field hops in `db/` and `types.rs`" is not a single violation.
`dec.is_user_override` serves **two** purposes: the boolean "has a human
touched this" decision (a field read) and the SQLite persist path (a write to
column `is_user_override`, `db/bundles.rs:151,236,254,283,292,330,340`). A
field with both a private read-side accessor and a public write path cannot be
`pub` for one and private for the other.

Resolution, and it stays behavior-preserving:

- Keep `pub is_user_override: bool` (serde needs it: the JSON contract is in
  `app.ts`/`catalog` payloads).
- Add `#[must_use] pub fn has_user_override(&self) -> bool` to `BundleDecision`
  (`types.rs`, next to `is_human_reviewed`), returning exactly
  `self.is_user_override`. It is the *only* read path sanctioned outside
  `types.rs`, and the lint's suggestion target.
- `db/bundles.rs:172` becomes `i32::from(dec.has_user_override())`.
  `has_user_override` is the field's own raw value, so task 5's diff is one
  line and `test_human_override_preservation` is untouched.
- The lint does not bless `has_user_override` by name only: it resolves the
  field `DefId`, and any *read* (not assignment, not `&mut`) outside
  `src/types.rs` fires; the fix is to call the accessor, so the accessor body
  is the only read left.

`is_human_reviewed()` keeps its narrower meaning (`is_user_override ||
review_state != None`); it is never substituted for the raw flag, because
`test_human_override_preservation` depends on the two being distinguishable at
the SQL layer.

### 3a. Implementation shape per tier

- **HIR** lints are `LateLintPass` impls; call resolution uses
  `clippy_utils::paths` / `dylint_internal::match_def_path` on the
  `type_dependent_def_id`, so `fs::rename` is matched whether imported by call
  or by `use` (`std::fs::rename(x)`, `use std::fs::rename`, and a bare
  `rename(x)` chain only if `rename` resolves to the same `DefId`), and a local
  `fn rename` never fires.
- **MIR** lints implement `CheckMirCrate` over **`mir_built ⊆ mir_drops_elaborated()`**
  (all bodies, closures included). Root set is
  `cx.tcx.hir_crate_items(()).definitions()` filtered to `DefKind::{Fn, AssocFn, Closure}`
  with a body; the "module" key for grouping is `cx.tcx.def_path_str(id)` with
  the trailing item name stripped, so `src/types.rs` (a file, not a directory)
  and any future `src/types/` both match by prefix. `reachability.rs` exposes
  `fn reachable(cx: &LateContext, roots: impl Iterator<Item=LocalDefId>) -> FxHashSet<LocalDefId>`.
- **`walkdir_chain`** uses `source_map.span_to_snippet` from the resolved
  `WalkDir::new` call span and scans to the enclosing expression's end with
  explicit depth tracking for `()`, `[]`, `{}`, stopping at `;` or `,` at depth
  0 and consuming exactly one balanced `{…}` block after `for`/`if`/`while`/
  `match` heads. The snippet, not the whole file, is the haystack. It then
  type-checks the chain's result: `DirEntry` propagates directly; `into_iter()` yields `DirEntry`.

### 4. Running it

`scripts/verify.sh` gains stage **3a** between stage 3 (clippy) and stage 4
(tests), and the stage banner becomes `[3a/9]…[8/9]`:

```
[3a/9] Running compiler-grade lints (dylint + modules + public API diff)…
```

- Library discovery is declarative: the **root** `Cargo.toml` gains

  ```toml
  [[workspace.metadata.dylint.libraries]]
  path = "avicull_lints/*"
  ```

  and `cargo dylint --all` builds each `avicull_lints/<crate>` from its `path`
  entry (cached under `target/dylint/libraries/<pkg>-<hash>`, shared through
  `DYLINT_LIBRARIES_DIR` if the developer sets it).
- `command -v cargo-dylint` missing → print install hint; fail if
  `AVICULL_REQUIRE_LINTS=1`, else skip (mirrors the `cargo-deny` precedent).
- Otherwise **two** commands, both `--lib`:
  - `cargo dylint --all -- --lib` (HIR + MIR + AST lints over `src/`).
  - `cargo +nightly test --manifest-path avicull_lints/Cargo.toml` (UI tests;
    `rust-toolchain.toml` in that directory already selects nightly +
    `rustc-dev`, so the `+nightly` is documentation, not a second pin). UI
    tests are `-j1`-safe and are gated on `AVICULL_REQUIRE_LINTS` the same way.
- Then regenerate the surface to a temp file and `diff -u` it against `ci/lint/public-api/lib.public-api.txt`: `RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss > "$tmp" && diff -u ci/lint/public-api/lib.public-api.txt "$tmp"`. A **lib-only** baseline: the `[[bin]]` target (`src/main.rs`) has no pub surface worth pinning, and there is exactly one baseline file. `-ss` omits blanket and auto-trait impls (dependency-decided) while keeping auto-derived impls (crate-authored).
- Then `uv run python scripts/assert_crate_module_edges.py`.

**Formatting and linting of the lint crates themselves.**
`avicull_lints/` is a separate `[workspace]`, so the root `cargo fmt --check`
and `cargo clippy` do not see it. Stage 1 and stage 3 therefore add, when
`avicull_lints/Cargo.toml` exists:

```bash
cargo +nightly fmt --manifest-path avicull_lints/Cargo.toml --check
cargo +nightly clippy --manifest-path avicull_lints/Cargo.toml --workspace -- -D warnings
```

`.githooks/pre-push` gets stage 3a verbatim with `AVICULL_REQUIRE_LINTS=1`
exported. `.github/workflows/pr_checks.yml` `lint-and-format` gets two steps:
`taiki-e/install-action@v2` with `tool: dylint,cargo-public-api`, then the same
commands with `AVICULL_REQUIRE_LINTS: "1"`.

### 5. UI test harness

Each crate's `lib.rs` ends with dylint's standard UI entry point:

```rust
#[cfg(test)]
#[test]
fn ui() {
    dylint_testing::ui_test(env!("CARGO_PKG_NAME"), "ui");
}
```

Per crate, one `ui/main.rs` holds the failing **and** the passing scenario, and
its `main.stderr` (plus `main.fixed` when the lint carries a
machine-applicable suggestion) is generated once and committed — the shape
dylint's own `const_path_join` uses. **`ui/main.rs` carries the harness marker
the UI test needs**: `ui_test` treats each scenario in `main.rs` as a test
only when the file's leading comments mark it (exact marker resolved in Task 1
by copying dylint's `const_path_join/ui/main.rs` shape). The fixture crate is
named `ui`, not `avicull`, so §2's `crate_name` guard must let fixtures
through: each lint's `scope.rs` returns "in scope" when
`cfg!(dylint_lib = "<crate>")` *or* the crate is `avicull`, and returns early
only for the other two cases. That branch is asserted by the UI test itself —
a fixture that stops being linted fails its own snapshot.

Refreshing a snapshot after an intentional message change uses the same command
as the UI test with `BLESS=1`; `ci/lint/README.md` (Task 1) records it so no
later task guesses.

### 6. Public API baseline and module-edge assertion

**API baseline.** `RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss`
over the lib target writes `ci/lint/public-api/lib.public-api.txt` on a clean
`main` checkout, and a fresh regeneration `diff -u`d against it fails on any
added, removed, or re-signed item. The
workflow is **regenerate-and-commit** for a deliberate API change (that is the
review gate: a reviewer sees the baseline hunk) and **never regenerate** to
silence an unexpected diff. Because the file is one file, two PRs that both
change the API conflict in it; that is intended, not a defect. `--simplified`
is **not** used: it would drop `pub` items that `tests/test_suite` consumes
through the interior path, which is the surface this baseline exists to pin.

**Module edges.** `scripts/assert_crate_module_edges.py` reads `cargo metadata
--format-version 1 --no-deps`, takes the root package, and asserts its
**declared normal dependencies** (`kind == "normal"`, name set only — versions
are not pinned, so a patch bump does not fail the gate) equal `FROZEN` — the
recorded module graph, a `frozenset[str]` declared in the script. `dev-` and
`build-dependencies` are reported but not asserted. It exits 1 listing
additions and removals. The lint crates' dependencies are **out of scope**:
they are a separate workspace, not part of the shipped graph. It lives under
`scripts/` so ruff, mypy and the 95% coverage gate apply; its test is
`tests_python/test_assert_crate_module_edges.py`.

### 7. Cost and caching

dylint compiles `avicull` and its full dependency tree with its own nightly
into a separate target dir, so stage 3a's first run after a toolchain change
is a cold nightly build of the whole graph. That is accepted, and paid once per
cache generation:

- Local: `avicull_lints/.cargo/config.toml` sets
  `target-dir = "target/dylint"` (repo-relative), so the nightly tree is not
  mixed with the stable one and survives `cargo clean` of the root target only
  by intent, not accident.
- CI: the `lint-and-format` job's `Swatinem/rust-cache@v2` step gets
  `key: dylint` so the nightly graph caches separately from the stable graph
  the test jobs use.
- `DYLINT_LIBRARIES_DIR` is documented for developers who want the compiled
  lint cdylibs shared across checkouts.
- No stage reordering: 3a stays between clippy and tests, so a lint failure
  still fails before the slow test suite runs.

### 8. Rollout order and deletion

Rollout is: workspace + toolchain (Task 1) → span rule (Task 2, no `src/`
edits) → MIR rules (Tasks 3–4) → HIR rules (Tasks 5–7) → API baseline
(Task 8) → CI wiring (Task 9) → docs (Task 10). Every deletion is paired with
its replacement's green run in the same task, so no intermediate state loses
enforcement. Task 7 also performs the `src/` normalization (extract
`DEFAULT_OUTPUT_DIR` to the existing `types.rs:1026` const definition) that
`sentinel_literal` needs to be green with zero `#[allow]`s.

### 8. Roadmap split

The suite is built in **two sequenced sub-projects**, each independently
shippable and gated:

1. **MIR + API surface.** `avicull_mir` (`types_is_pure_leaf`,
   `subsystem_dependency_deny`), the `cargo-public-api` baseline, and
   `scripts/assert_crate_module_edges.py`. This is the half that retires the
   most brittle test code (four hand-rolled import-graph tests plus a 143-line
   `git show` scanner) and needs no HIR typing decisions. The
   `is_user_override` contract lands here too, because its accessor
   (`has_user_override`) is a real behavior-preserving `src/` change that
   should be reviewed on its own.
2. **HIR + AST rules.** `avicull_ast::walkdir_chain`,
   `avicull_hir::{fs_mutation_requires_allowlist, sentinel_literal}`,
   `src/` const normalization for `DEFAULT_OUTPUT_DIR`, and the guardrail test
   deletions they own.

Task numbering in the plan follows this split: Tasks 1–2 bootstrap the
workspace and the AST rule; Tasks 3–5 are the MIR/API sub-project (Task 5
adds `has_user_override` and the `is_user_override` contract); Tasks 6–7 the
HIR rules and `src/` normalization; Tasks 8–10 the gate, CI and docs.
Committing after each task means either half can be released on its own:
Tasks 1–5 already delete five guardrail tests and add a usable `--lib` gate,
and Tasks 6–10 add the remaining rules and wiring.

## Consequences

- The three static test modules shrink by roughly 700 lines of matcher code and
  their bespoke string strippers.
- The gate gains a nightly toolchain, `dylint` and `cargo-public-api`;
  `ci/lint/README.md` documents install and pin.
- New rules are data (HIR/MIR/AST impl + `.stderr` snapshot), not test
  scaffolding, so adding a rule no longer costs `test_suite` compile time.
- `.stderr` snapshots are machine-portable because dylint's UI harness
  substitutes `$DIR`, as the rustc UI suite does.

## What is left to the builder

- The exact nightly date in `rust-toolchain.toml`; Task 1 fixes the shape and
  the verification (`dylint --version` prints `6.6.0`; the lint workspace
  builds from a cold `target/`).
- Whether a second `WalkDir` binding style exists (six call sites, all
  `WalkDir::new` inline today).
- The `subsystem_dependency_deny` deny table's exact callee lists, once
  the first MIR run prints every current edge; the visited-set walk needs no
  further memoisation at 60 files.
- Whether `dylint`'s UI harness marker is `// ui_test: lint` at `6.6.0` — Task
  1 resolves it by copying dylint's `const_path_join` fixture shape verbatim.
