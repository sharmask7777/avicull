# avicull HIR lints

Dylint library that hosts avicull's compiler-grade lint suite. Every lint here
inspects the type-checked HIR of the `avicull` library crate, replacing the
hand-written source-text guardrails under `tests/`.

This directory is a **separate Cargo workspace**. It is not a member of the
repository's root workspace, because it needs a pinned nightly with `rustc-dev`
while the application builds on stable.

## Toolchain

`rust-toolchain.toml` pins `nightly-2026-08-10` (rustc 1.99.0-nightly) with the
`rustc-dev` and `llvm-tools` components. That date is the newest nightly whose
compiler still matches the `clippy_utils` revision dylint 6.6.0 tracks
(`76e7e12d`, `clippy_utils` 0.1.99). Newer nightlies renamed `rustc_middle::ty`
types (`GenericArgsRef` → `GenericArgs`), removed `ConstExt` and the
`box_patterns` feature — `clippy_utils` 0.1.99 no longer compiles against them.
Every later task uses this toolchain; do not bump it in isolation.

`clippy_utils` is pinned by git revision rather than by version:
publishing the mirror lags the tagged Rust release, so `clippy_utils = "0.1.99"`
would resolve to a newer crate. The same applies to `filetime`, which is
pinned to `0.2.29` in `Cargo.lock` because `0.2.30` uses `fs::set_times`
before that API stabilised.

`.cargo/config.toml` pins `RUSTUP_TOOLCHAIN` to the same nightly. `rustup`
does not export the selected channel to child processes, and the
`dylint_testing` harness reads `env!("RUSTUP_TOOLCHAIN")` at compile time to
locate the driver.

## Setup

```bash
rustup toolchain install nightly-2026-08-10 --component rustc-dev,llvm-tools
cargo install cargo-dylint dylint-link --version 6.6.0
```

`cargo-dylint`/`dylint-link` must be installed with that exact version. The
driver is rebuilt for the pinned nightly on demand and cached under
`~/.cache/dylint`.

Per-task workflow, from the repository root:

```bash
cargo dylint list --manifest-path avicull_lints/Cargo.toml --path avicull_lints/avicull_hir
cargo dylint --manifest-path avicull_lints/Cargo.toml --path avicull_lints/avicull_hir --lib
```

`--lib` is deliberate: lints only inspect the library crate, never test
targets.

## Tests

```bash
cd avicull_lints && cargo test -p avicull_hir
```

UI fixtures live in `avicull_hir/ui/`. Each fixture is compiled with
`cfg(dylint_lib = "avicull_hir")` and compared against its `.stderr` file.

Refresh expected output after an intentional message change: `dylint_testing`
has no `--bless` flag, so copy the harness-generated snapshot from
`target/debug/build/avicull_hir-*/out/ui/` over the fixture's `.stderr` and
review the diff. See `ci/lint/README.md` for the full recipe.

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
