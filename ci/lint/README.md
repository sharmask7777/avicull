# `ci/lint` — compiler-grade lint suite

Shared reference for the dylint-based lint suite that replaces the
hand-written source-text guardrails in `tests/`. Lint code lives in
`avicull_lints/` (a separate Cargo workspace); this directory holds the
artifacts CI compares against.

## Pinned nightly: `nightly-2026-08-10`

`avicull_lints/rust-toolchain.toml` pins `nightly-2026-08-10`
(rustc 1.99.0-nightly, 2026-08-09) with `rustc-dev`, `llvm-tools`,
`rustfmt` and `clippy`.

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

Bumping the nightly means editing `avicull_lints/rust-toolchain.toml`
(the single channel pin), updating the `clippy_utils` revision in
`avicull_lints/Cargo.toml` if the new compiler moved `rustc_middle` types, and
re-running both commands in *Verification*.

## Tooling install

```bash
rustup toolchain install nightly-2026-08-10 --component rustc-dev,llvm-tools,rustfmt,clippy
cargo install cargo-dylint dylint-link --version 6.6.0
```

Both crates are pinned to `6.6.0`; `dylint-link` must be on `PATH` when lint
libraries are linked. `rustfmt` and `clippy` are included so the lint
workspace's own fmt/clippy stage works.

## Environment

- The channel comes from `avicull_lints/rust-toolchain.toml`. `dylint_testing`
  bakes `env!("RUSTUP_TOOLCHAIN")` at compile time to locate its driver, so a
  *different* rustup channel exported in the shell overrides the file and
  breaks the harness. Do not set `RUSTUP_TOOLCHAIN` in your shell while
  working here; `.cargo/config.toml` cannot pin it (`[env]` rejects the
  reserved name and `[build.env]` is not a Cargo key).
- `DYLINT_LIBRARIES_DIR` (default `<target dir>/dylint/libraries`) is an
  absolute path where dylint builds lint libraries, one subdirectory per
  `<package>-<hash>`. Point it at a shared location (for example
  `$HOME/.dylint/libraries`) to reuse compiled `.dylib`s across checkouts and
  CI jobs on the same toolchain.
- Lints run with `--lib --bins`: the library and the binary entry point
  are linted; test targets never are.

## Verification

From the repository root:

```bash
cargo dylint list --path avicull_lints/avicull_hir
cargo dylint list --path avicull_lints/avicull_ast
cargo dylint list --path avicull_lints/avicull_mir
cargo dylint --path avicull_lints/avicull_hir -- --lib --bins
cargo dylint --path avicull_lints/avicull_ast -- --lib --bins
cargo dylint --path avicull_lints/avicull_mir -- --lib --bins
cd avicull_lints && cargo test -p avicull_hir
cd avicull_lints && cargo test -p avicull_ast
cd avicull_lints && cargo test -p avicull_mir
```

`--path` points at the lint crate's directory so `cargo-dylint` discovers the
library; the crate that gets *checked* is the repository root, so no
`--manifest-path` is given. Passing `--manifest-path avicull_lints/Cargo.toml`
instead makes `cargo-dylint` check the lint workspace itself, not `src/`.

## Snapshot refresh

UI fixtures under `avicull_lints/*/ui/` are compared byte-for-byte against
their `.stderr` files. There is no `--bless` flag: the libtest harness
rejects extra arguments and `dylint_testing` hard-codes `bless: false`. When a
test fails, the harness prints the actual `stderr` below
`---- [ui] ui/<fixture>.rs stdout ----` and names the file it wrote:

```
The actual stderr differed from the expected stderr.
Actual stderr saved to /var/folders/.../main.stage-id.stderr
```

Copy that file over the committed `.stderr` and review the diff. All three
lint crates have UI fixtures, and each fixture produces its own saved file, so
refresh every `.stderr` under the crate whose fixture changed —
`main.stderr` and `for_head.stderr` for `avicull_ast`, `main.stderr` for
`avicull_hir` and for `avicull_mir`:

```bash
cd avicull_lints
cargo test -p avicull_hir 2>&1 | tail -40
cp "$TMPDIR"/main.stage-id.stderr avicull_hir/ui/main.stderr
cargo test -p avicull_hir

cargo test -p avicull_ast 2>&1 | tail -40
cp "$TMPDIR"/main.stage-id.stderr avicull_ast/ui/main.stderr
cp "$TMPDIR"/for_head.stage-id.stderr avicull_ast/ui/for_head.stderr
cargo test -p avicull_ast

cargo test -p avicull_mir 2>&1 | tail -40
cp "$TMPDIR"/main.stage-id.stderr avicull_mir/ui/main.stderr
cargo test -p avicull_mir
```

The copy step makes every diagnostic change explicit in the diff.

## Public API baseline

`ci/lint/public-api/lib.public-api.txt` is the `cargo public-api` rendering of
the `avicull` library (lib target) surface — one file, currently 5142 lines.
The `[[bin]]` target has no surface worth pinning and is not included. The
baseline gates the public API: a fresh regeneration must be byte-identical
to the committed file, and any diff fails the gate. Many items appear twice
— once under their declared path (`avicull::types::…`) and once under a
crate-root re-export (`avicull::…`) — and that duplication is deterministic
`cargo public-api` output: it is expected, so the baseline must not be
hand-edited to remove it.

Regenerate only on a deliberate API change, in the same commit as the change,
never to silence a diff:

```bash
RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss \
  > ci/lint/public-api/lib.public-api.txt
```

The gate regenerates to a temporary file and diffs against the committed
baseline (`cargo public-api diff` compares against a published crate version
or a git range, not a file, so it is not used here):

```bash
tmp="$(mktemp)"
RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss > "$tmp" \
  && diff -u ci/lint/public-api/lib.public-api.txt "$tmp"
```

A non-zero `diff` exit fails the gate. Notes on the flags:

- The nightly is pinned (`nightly-2026-12-12`, set per-invocation above, not
  exported) for rustdoc JSON stability: `cargo-public-api` consumes rustdoc
  JSON, whose format changes between nightlies, so the baseline is only
  reproducible with the pinned toolchain. Two consecutive runs on this
  nightly are byte-identical.
- `-ss` is intentional: it omits blanket impls and auto-trait impls, the two
  groups whose contents are decided by dependencies, so a dependency bump
  cannot churn an unchanged surface. Auto-derived impls (`Clone`, `Debug`) are
  kept, because the crate authors them: dropping a `#[derive(Clone)]` from a
  public type is a real API break that the baseline must catch.
- Function parameter names are not included, so renaming a parameter does
  not churn the baseline.

There is a single baseline file, so two API-changing PRs conflict by design:
whoever lands second regenerates and resolves the conflict explicitly. That
friction is the point — an API change is supposed to be a conscious decision.

## Declared dependency graph

`scripts/assert_crate_module_edges.py` pins the root crate's declared
*normal* dependencies (dev/build excluded; names only, no versions, so a
patch bump cannot fail it) against the `FROZEN` set in that script:

```bash
uv run python scripts/assert_crate_module_edges.py
```

It prints sorted additions/removals to stderr and exits 1 on any drift.
Adding or removing a dependency requires updating `FROZEN` in the same
commit. The lint crates under `avicull_lints/` are a separate workspace and
are out of scope.
