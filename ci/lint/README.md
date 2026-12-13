# `ci/lint` — compiler-grade lint suite

Shared reference for the dylint-based lint suite that replaces the
hand-written source-text guardrails in `tests/`. Lint code lives in
`avicull_lints/` (a separate Cargo workspace); this directory holds the
artifacts CI compares against.

## Pinned nightly: `nightly-2026-08-10`

`avicull_lints/rust-toolchain.toml` pins `nightly-2026-08-10`
(rustc 1.99.0-nightly, 2026-08-09) with `rustc-dev` and `llvm-tools`.

The plan originally used `nightly-2026-12-01`. That nightly ships `rustc-dev`
for `aarch64-apple-darwin`, so it installs, but the lint library cannot build
against it: dylint 6.6.0 tracks `clippy_utils` revision `76e7e12d`
(`clippy_utils` 0.1.99), which predates the compiler changes that landed
between 2026-08-27 and 2026-11:

| Nightly | Failure |
|---|---|
| 2026-12-01 / 2026-12-08 / 2026-12-12 | `clippy_utils` 0.1.99 and 0.1.102 both fail (`ConstExt`, `GenericArgsRef`, `box_patterns`, `TestBinder*` variants) |
| 2026-11-01 / 2026-11-12 | `clippy_utils` 0.1.102 fails on `CallerBoundsIterator`, `ParentlessSpan`, `PlaceExprKind`; 0.1.99 fails on `box_patterns` removal |
| 2026-09-23 / 2026-10-01 (1.100/1.101) | `clippy_utils` 0.1.100 fails: `hir::MutTy` removal, `ConstExt`/`StabilityLevel` re-exports |
| **2026-08-10 (1.99)** | builds; `cargo dylint list` prints `avicull_hir`; UI test passes |

`clippy_utils` 0.1.102 (crates.io, 2026-11-12) is compiled against a newer
compiler than any nightly released so far and does not build on
2026-11-12…2026-12-12. Downgrading further than 2026-08-10 was not necessary,
so this is the newest workable nightly, not merely a fallback.

Two guardrails keep the pin honest:

- `clippy_utils` is pinned by git revision
  (`rev = "76e7e12df56cef14c5a15106c4462afc9a878d2e"`) because the crates.io
  mirror lags the tagged release; `clippy_utils = "0.1.99"` would resolve to a
  newer, incompatible crate.
- `filetime` is pinned to `0.2.29` in `avicull_lints/Cargo.lock`; `0.2.30`
  uses `fs::set_times`, which is unstable on this nightly.

Bumping the nightly means re-checking the `clippy_utils` revision in
`avicull_lints/Cargo.toml` and re-running both commands in *Verification*.
The nightly string is also written literally in two files that must move
together: `avicull_lints/rust-toolchain.toml` and the `RUSTUP_TOOLCHAIN`
entry in `avicull_lints/.cargo/config.toml`. TOML cannot reference the other
file, so bumping only one builds against the wrong compiler without failing
loudly.

## Tooling install

```bash
rustup toolchain install nightly-2026-08-10 --component rustc-dev,llvm-tools
cargo install cargo-dylint dylint-link --version 6.6.0
```

Both crates are pinned to `6.6.0`; `dylint-link` must be on `PATH` when lint
libraries are linked.

## Environment

- `RUSTUP_TOOLCHAIN=nightly-2026-08-10` is set in
  `avicull_lints/.cargo/config.toml`. `rustup` does not export the selected
  channel to child processes, and `dylint_testing` bakes
  `env!("RUSTUP_TOOLCHAIN")` at compile time to find the driver. Without it,
  `cargo test -p avicull_hir` fails to locate the driver or rebuilds one for
  `stable`.
- `DYLINT_LIBRARIES_DIR` (default `<target dir>/dylint/libraries`) is an
  absolute path where dylint builds lint libraries, one subdirectory per
  `<package>-<hash>`. Point it at a shared location (for example
  `$HOME/.dylint/libraries`) to reuse compiled `.dylib`s across checkouts and
  CI jobs on the same toolchain.
- Lints run with `--lib` only. Test targets are never linted.

## Verification

From the repository root:

```bash
cargo dylint list --manifest-path avicull_lints/Cargo.toml --path avicull_lints/avicull_hir
cargo dylint --manifest-path avicull_lints/Cargo.toml --path avicull_lints/avicull_hir --lib
cd avicull_lints && cargo test -p avicull_hir
```

## Snapshot refresh

UI fixtures in `avicull_lints/avicull_hir/ui/` are compared byte-for-byte
against their `.stderr` files. There is no `--bless` flag: the libtest
harness rejects extra arguments and `dylint_testing` hard-codes
`bless: false`. When a test fails, the harness prints the actual `stderr` below
`---- [ui] ui/<fixture>.rs stdout ----` and the compiler writes the extended
view to `avicull_lints/target/debug/build/avicull_hir-*/out/ui/<fixture>.stderr`.
Copy that file over the committed `.stderr` and review the diff:

```bash
cd avicull_lints
cargo test -p avicull_hir 2>&1 | tail -40
cp target/debug/build/avicull_hir-*/out/ui/main.stderr avicull_hir/ui/main.stderr
cargo test -p avicull_hir
```

The copy step makes every diagnostic change explicit in the diff. The current
fixture (`ui/main.rs`) has no lint registered yet, so its expected stderr is
empty; Task 5 replaces it with lint scenarios.

## Public API baseline

`ci/lint/public-api/lib.public-api.txt` is the `cargo public-api` rendering of
the `avicull` library surface, added by a later task. The baseline is
regenerated deliberately, never as a side effect of a refactor:

```bash
cargo public-api --simplified --omit blanket-impls --color never \
  > ci/lint/public-api/lib.public-api.txt
```

CI diffs the regenerated output against the committed baseline; an intentional
API change must update the file in the same commit.
