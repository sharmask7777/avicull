# avicull MIR lints

Dylint library that hosts avicull's **compiler-grade** lint tier: the rules
that reason about the lowered MIR of the `avicull` library crate and replace
the hand-written source-text guardrails under `tests/`.

This directory is a **separate Cargo workspace**. It is not a member of the
repository's root workspace, because it needs a pinned nightly with `rustc-dev`
while the application builds on stable.

## Toolchain

`rust-toolchain.toml` pins `nightly-2026-08-10` (rustc 1.99.0-nightly) with
the `rustc-dev` and `llvm-tools` components. That date is the newest nightly
whose compiler still matches the `clippy_utils` revision dylint 6.6.0 tracks
(`76e7e12d`, `clippy_utils` 0.1.99). Do not bump it in isolation.

The channel is selected by `rust-toolchain.toml` alone. `dylint_testing` reads
`env!("RUSTUP_TOOLCHAIN")` at compile time to locate its driver, so an exported
`RUSTUP_TOOLCHAIN` from a different channel overrides the file and breaks the
harness; `.cargo/config.toml` documents why it cannot pin the variable itself.

## Setup

```bash
rustup toolchain install nightly-2026-08-10 --component rustc-dev,llvm-tools
cargo install cargo-dylint dylint-link --version 6.6.0
```

Per-task workflow, from the repository root:

```bash
cargo dylint list --path avicull_lints/avicull_mir
cargo dylint --path avicull_lints/avicull_mir -- --lib
```

`--lib` is deliberate: lints only inspect the library crate, never test
targets. The `--path` flag points at this crate's directory so `cargo-dylint`
discovers the library; the checked crate is the repository root.

## Lints

### `types_is_pure_leaf` (`Deny`)

Requires that nothing in the `types` module reaches another module of this
crate.

`src/types.rs` holds the crate's shared vocabulary: `AssetBundle`,
`BundleDecision`, the catalog file layout, the sentinel directory names. Every
other subsystem reads those types, so `types` sits at the bottom of the
dependency graph. A `types` item that calls back into `scanner`, `catalog`,
`cli` or any other subsystem turns that vocabulary into a client of the
machinery it describes.

The rule is a **reachability** rule, not an import rule:

* The check is transitive. A `types` item that calls a `types` helper which
  in turn calls `scanner` still depends on `scanner`, so the dependency
  cannot be hidden by splitting the call across two items.
* Only edges that stay inside the crate count. Calling into `std`, `serde` or
  any other crate is not a dependency on one of this crate's modules.
* The direction matters. `scanner` calling `types` is the legal direction and
  never fires; only what `types` reaches is reported.

### Module identity

A module is identified by the item's **definition path**, never by the span's
file. `cx.tcx.def_path_str(def_id)` of a local item is the path *within* the
crate — the crate's own name is not part of it — so the module path is the
definition path without the item's own name, and its first segment names the
top-level module:

| Definition path | Module |
|---|---|
| `types::AssetBundle` | `types` |
| `types::leaf::read` | `types` (a future `src/types/` split) |
| `scanner::probe::stat` | `scanner` |
| `db::types::lookup` | `db`, not `types` |

The comparison is on the module *name*, so `cli_runtime` is not `cli` and
`helpers` is not `help`.

### Which MIR the traversal reads

The traversal walks `cx.tcx.mir_drops_elaborated_and_const_checked(def_id)`.

`mir_built` is **not** usable from a lint on this nightly: by the time a
`LateLintPass` runs, the drop-elaboration pass has already stolen the body,
and reading it aborts the compiler. `mir_drops_elaborated_and_const_checked`
is the query that still holds the body at lint time, and it holds the same
`Call` terminators, so the edges the rule needs are all there.

An item without a body — a required trait method — is a *node* but not a
*hop*: it is reached, and it is reported as a dependency, but there is no
body of its own to walk on to. That matters, because a `types` item that
calls `storage::StorageBackend::kind` depends on `storage` even though the
method has no body of its own.

A call through a function pointer contributes no edge: the lowered MIR stores
a `fn(..)` type in the operand instead of a `FnDef`, so the callee is not
statically known.

## Tests

```bash
cd avicull_lints && cargo test -p avicull_mir
```

UI fixtures live in `avicull_mir/ui/` and are compared against their
`.stderr` file. `ui/main.rs` holds both directions of the rule: a `types`
module that reaches a `scanner` module (which fires) and a `scanner` module
that reaches a `types` module (which stays silent).

Refresh the expected output after an intentional message change.
`dylint_testing` has no `--bless` flag (the libtest harness rejects extra
arguments and `dylint_testing` hard-codes `bless: false`), so copy the
harness-generated snapshot over the fixture's `.stderr` and review the diff:

```bash
cd avicull_lints
cargo test -p avicull_mir 2>&1 | tail -40
cp "$TMPDIR"/main.stage-id.stderr avicull_mir/ui/main.stderr
cargo test -p avicull_mir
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
