# avicull HIR lints

Dylint library that hosts avicull's compiler-grade lint suite. Every lint here
inspects the type-checked HIR of the `avicull` library crate, replacing the
hand-written source-text guardrails under `tests/`.

This directory is a **separate Cargo workspace**. It is not a member of the
repository's root workspace, because it needs a pinned nightly with `rustc-dev`
while the application builds on stable.

## Toolchain

`rust-toolchain.toml` pins `nightly-2026-08-10` (rustc 1.99.0-nightly) with the
`rustc-dev`, `llvm-tools`, `rustfmt` and `clippy` components. That date is
the newest nightly whose compiler still matches the `clippy_utils` revision
dylint 6.6.0 tracks (`76e7e12d`, `clippy_utils` 0.1.99). Newer nightlies
renamed `rustc_middle::ty`
types (`GenericArgsRef` → `GenericArgs`), removed `ConstExt` and the
`box_patterns` feature — `clippy_utils` 0.1.99 no longer compiles against them.
Every later task uses this toolchain; do not bump it in isolation.

`clippy_utils` is pinned by git revision and `filetime` to `0.2.29`; see
[`ci/lint/README.md`](../../ci/lint/README.md) § *Pinned nightly* for why.

The channel is selected by `rust-toolchain.toml` alone. `dylint_testing` reads
`env!("RUSTUP_TOOLCHAIN")` at compile time to locate its driver, so an exported
`RUSTUP_TOOLCHAIN` from a different channel overrides the file and breaks the
harness; `.cargo/config.toml` documents why it cannot pin the variable itself.

## Setup

```bash
rustup toolchain install nightly-2026-08-10 --component rustc-dev,llvm-tools,rustfmt,clippy
cargo install cargo-dylint dylint-link --version 6.6.0
```

`cargo-dylint`/`dylint-link` must be installed with that exact version. The
driver is rebuilt for the pinned nightly on demand and cached under
`~/.cache/dylint`.

Per-task workflow, from the repository root:

```bash
cargo dylint list --path avicull_lints/avicull_hir
cargo dylint --path avicull_lints/avicull_hir -- --lib --bins
```

`--path` names the lint crate; the crate that gets *checked* is the repository
root, so no `--manifest-path` is passed. `--lib --bins` is deliberate: the
library and the binary entry point are linted, never test targets. See
[`ci/lint/README.md`](../../ci/lint/README.md) for the normative commands and
the snapshot-refresh recipe.

## Lints

### `sentinel_literal` (`Deny`)

Requires that a sentinel directory name is spelled as a string literal only
inside `types` — the allow table in `src/sentinel_literal.rs`. The exact
sentinels are `birds_hierarchy`, `avicull_catalog_files`, `.avicull`, and
`@eaDir`; any literal ending in `.photoslibrary` is also a sentinel. Elsewhere
the name must be referenced through a const owned by `types`. Only whole
`LitKind::Str` values match, so const references and longer strings containing
a sentinel as a substring stay silent.

### `is_user_reviewed_contract` (`Deny`)

Requires that `BundleDecision::is_user_override` is read only inside
`types`; everywhere else goes through `is_human_reviewed()` or
`has_user_override()`.

## Tests

```bash
cd avicull_lints && cargo test -p avicull_hir
```

UI fixtures live in `avicull_hir/ui/`. Each fixture is compiled with
`cfg(dylint_lib = "avicull_hir")` and compared against its `.stderr` file.

Refresh expected output after an intentional message change: `dylint_testing`
has no `--bless` flag, so copy the harness-generated snapshot — the file the
harness names in its `Actual stderr saved to <path>` message, saved beside a
temp copy as `<name>.stage-id.stderr` — over the fixture's `.stderr` and
review the diff. See [`ci/lint/README.md`](../../ci/lint/README.md) §
*Snapshot refresh* for the full recipe.

## Shared library cache

When several lints or checkouts build the same library, point
`DYLINT_LIBRARIES_DIR` at a shared directory so compiled `.dylib`s are reused
instead of rebuilt per head:

```bash
export DYLINT_LIBRARIES_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/avicull-dylint"
```

Each library lands in `<directory>/<package name>-<hash>/release`; the hash
covers the package version and toolchain, so changing the pinned nightly or a
lint's version starts a fresh entry.
