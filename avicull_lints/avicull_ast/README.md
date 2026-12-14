# avicull AST lints

Dylint library that hosts avicull's **source-span** lint tier. Every lint here
inspects the type-checked HIR and reports at a span, replacing the
hand-written source-text guardrails under `tests/`.

This directory is a **separate Cargo workspace**. It is not a member of the
repository's root workspace, because it needs a pinned nightly with `rustc-dev`
while the application builds on stable.

## Toolchain

`rust-toolchain.toml` pins `nightly-2026-08-10` (rustc 1.99.0-nightly) with
the `rustc-dev`, `llvm-tools`, `rustfmt` and `clippy` components. That date
is the newest nightly whose compiler still matches the `clippy_utils`
revision dylint 6.6.0 tracks (`76e7e12d`, `clippy_utils` 0.1.99). Do not
bump it in isolation.

The channel is selected by `rust-toolchain.toml` alone. `dylint_testing` reads
`env!("RUSTUP_TOOLCHAIN")` at compile time to locate its driver, so an exported
`RUSTUP_TOOLCHAIN` from a different channel overrides the file and breaks the
harness; `.cargo/config.toml` documents why it cannot pin the variable itself.

## Setup

```bash
rustup toolchain install nightly-2026-08-10 --component rustc-dev,llvm-tools,rustfmt,clippy
cargo install cargo-dylint dylint-link --version 6.6.0
```

Per-task workflow, from the repository root:

```bash
cargo dylint list --path avicull_lints/avicull_ast
cargo dylint --path avicull_lints/avicull_ast -- --lib --bins
```

`--lib --bins` is deliberate: the library and the binary entry point are
linted; test targets never are. The `--path` flag points at this crate's
directory so `cargo-dylint` discovers the library; the checked crate is the
repository root.

## Lints

### `walkdir_chain` (`Deny`)

Rejects a `walkdir::WalkDir::new` chain that never calls `.filter_entry`.

`filter_entry` is the only pruning hook a `WalkDir` offers. A chain that
installs none cannot exclude any directory, so the walk re-reads the tool's
own previews and hierarchy hardlinks as if they were source photos, or
recurses into a nested archive.

What the lint proves is narrow: a `WalkDir` chain **installs a pruning
hook**. Which directories that hook prunes is the predicate's own
responsibility — a chain whose predicate keeps every directory still
satisfies this lint. The behaviour of the predicate is covered separately by
`scanner::should_skip_dir`'s own tests.

The rule is structural rather than textual. The lint anchors on the resolved
`walkdir::WalkDir::new` call and then walks **upward** through the HIR,
following the receiver of every enclosing method call. The climb stops at the
first parent that is not a method call on the expression it arrived from, so
the traversal stays inside a single chain. If a climbed node is a method call
resolving to `walkdir::IntoIter::filter_entry`, the chain prunes and the lint
stays silent. The comparison is on the resolved `DefId`, so a local
`filter_entry` method never satisfies the rule.

Because the traversal follows the type-checked expression tree, multi-line
chains, `let` bindings, and inline `for` heads are all covered by the same
rule; no source-text scanning is involved.

The lint is `Deny` and always fires when it fires — there is no `#[allow]`
escape hatch in the crate.

## Tests

```bash
cd avicull_lints && cargo test -p avicull_ast
```

The UI fixtures live in `avicull_ast/ui/` and are compiled as **example
targets**, because the fixtures need the `walkdir` crate as a dependency and a
bare `ui/` source directory is compiled with no dependencies at all. Each
fixture is compiled with `cfg(dylint_lib = "avicull_ast")` and compared against
its `.stderr` file.

| Fixture | Shape |
|---|---|
| `ui/main.rs` | the `WalkDir::new` chain is bound with `let` and consumed later |
| `ui/for_head.rs` | the `WalkDir::new` chain is consumed by an inline `for` head |

Refresh the expected output after an intentional message change. `dylint_testing`
has no `--bless` flag (the libtest harness rejects extra arguments and
`dylint_testing` hard-codes `bless: false`), so copy the harness-generated
snapshot over the fixture's `.stderr` and review the diff:

```bash
cd avicull_lints
cargo test -p avicull_ast 2>&1 | tail -40
cp "$TMPDIR"/main.stage-id.stderr avicull_ast/ui/main.stderr
cp "$TMPDIR"/for_head.stage-id.stderr avicull_ast/ui/for_head.stderr
cargo test -p avicull_ast
```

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
