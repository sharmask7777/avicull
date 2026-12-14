# avicull MIR lints

Dylint library that hosts avicull's **compiler-grade** lint tier: the rules
that reason about the lowered MIR of the `avicull` library crate and replace
the hand-written source-text guardrails under `tests/`.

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
cargo dylint list --path avicull_lints/avicull_mir
cargo dylint --path avicull_lints/avicull_mir -- --lib --bins
```

`--lib --bins` is deliberate: the library and the binary entry point are
linted; test targets never are. The `--path` flag points at this crate's
directory so `cargo-dylint` discovers the library; the checked crate is the
repository root.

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

### `types_is_pure_leaf_incomplete` (`Deny`)

Errors that the `types_is_pure_leaf` verdict is **incomplete**: the rule
could not read some MIR bodies, so it cannot rule out a dependency through
them. One error per crate, naming how many bodies were unread.

It is `Deny`, so a degraded MIR read fails the gate: a guardrail that
degrades silently is worse than one that fails, and this error keeps
"no dependency was found" distinct from "no dependency was *found among
the bodies that could be read*".

### `subsystem_dependency_deny` (`Deny`)

Requires that a subsystem item never calls into a layer it sits below.

The crate is layered: `types` is the shared vocabulary, the subsystems
(`scanner`, `storage`, `db`, `classifier`, `geo`, …) build on it, `organizer`
drives them, `catalog` presents them and `cli` runs the lot. A call from a
lower layer into a higher one creates a cycle, and a cycle between two
modules cannot be broken by moving a single function: both ends have to be
untangled first.

The rule is an **edge** rule, not a reachability rule:

* It reads the **direct** callees of every item and reports the call that
  crosses a forbidden boundary, naming both ends. `scanner` calling `storage`
  which calls `catalog` is a `storage` → `catalog` violation, not a
  `scanner` → `catalog` one; the fix belongs at the edge that is actually
  illegal. The rule compares **calls**, which are a strict subset of the
  imports the retired source scans compared: those scans took the first
  segment of every `use crate::…`, so a `storage` item that imported `catalog`
  for a type alone counted as a dependency. A type-position import produces
  no MIR edge and is not reported; see "MIR limitations".
* It only reports a boundary the table forbids. `types` is in no forbidden
  list, because every subsystem is supposed to depend on it.
* An item outside every known module — a crate-root `fn`, a `main` — belongs
  to no layer and is never reported, even when it calls a higher layer.

One error per offending `(item, callee module)` pair, anchored on the
calling item. The table lives in `deny.rs`:

| Caller | Must not call into |
|---|---|
| `burst`, `classifier`, `dataset`, `db`, `detector`, `geo`, `location`, `manifest`, `scanner`, `types`, `update` | `organizer`, `catalog`, `cli` |
| `storage` | `catalog`, `organizer`, `cli` |
| `organizer` | `cli` |

A module with no row (`catalog`, `cli`) is placed nowhere in the layer order,
so nothing it calls out of is reported.

The `types` row overlaps `types_is_pure_leaf` on purpose: `types` calling
`catalog` breaks both rules, so one such call produces two diagnostics. The
table keeps the row because the module pairs the retired tests asserted are a
subset of what the two rules together cover; dropping it would leave the
subsystem rule narrower than the tests it replaces. The overlap is not an
equivalence: both rules miss type-position dependencies, and
`types_is_pure_leaf` additionally forbids pairs the retired tests never
asserted (`types` reaching `burst`, `classifier`, and the rest).

### `subsystem_dependency_deny_incomplete` (`Deny`)

Errors that the `subsystem_dependency_deny` verdict is **incomplete**: the
rule could not read some caller bodies, so it cannot rule out a forbidden
edge through them. One error per crate, naming how many bodies were unread.
Only the bodies of modules that have a row in the table are counted: an
unreadable body in a module the rule does not check cannot change the
verdict. It is `Deny` for the same reason as
`types_is_pure_leaf_incomplete`: a guardrail that degrades silently is
worse than one that fails the gate.

### Module identity

A module is identified by the item's **definition path**, never by the span's
file. Both rules share the extraction and the name table in `src/modules.rs`,
so they cannot disagree about which module an item belongs to.
`cx.tcx.def_path_str(def_id)` of a local item is the path *within* the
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

### Which edges the traversal follows

A body contributes edges from three places.

**The call terminators** contribute two kinds of edge:

* **The callee.** The function the body invokes. A method call lowers to a
  direct call with the receiver as the first argument, so it shows up here
  too.
* **The const operands.** A call argument that is an unevaluated constant
  names a `const` or `static` item, and that item's initializer is part of
  what the caller drags in. A `types` item that passes `scanner::SOME_CONST`
  to a function depends on `scanner` through that constant, so the
  constant's `DefId` is followed as well.

**The `Assign` statements** contribute one kind of edge:

* **The plain-value const reads.** A body that reads a constant as a value
  — `_0 = const scanner::SCANNER_COUNT;` — never calls into `scanner` at
  all, and it still depends on `scanner`, because the constant's
  initializer is part of what the caller drags in. Every operand of every
  rvalue is inspected for an unevaluated constant naming a local item, so
  the read is followed whether it is an assignment, an arithmetic operand,
  an aggregate field or a cast. The rule fires on the *mention* of the
  constant, not on its value flowing anywhere; see "What is still not
  followed".

**The `Intrinsic` statements** contribute one kind of edge:

* **The intrinsic operands.** An intrinsic statement carries operands of its
  own: `assume` carries the single operand it asserts, and
  `copy_nonoverlapping` carries the source, the destination and the element
  count. The compiler's `LowerIntrinsics` pass produces these statements
  inside the same MIR the traversal reads, so an `assume` on a `scanner`
  constant is an operand path into `scanner` exactly like a call argument
  is.

`Assign` and `Intrinsic` are the only statement kinds that carry operands:
`FakeRead` and `SetDiscriminant` carry a `Place`, and a place names no
constant, so neither can hide a constant read.

The `Rvalue` variants are enumerated one by one rather than through a
wildcard, including the ones that carry no operand at all, so a variant
added to the compiler's own enum fails to compile this crate instead of
being silently skipped. `Rvalue::Repeat`'s count is the repeat *length*, a
`ty::Const` rather than a dependency, so it is not inspected.

The fixture covers all three const paths, and keeps the operands
and the callee in **different modules** so that neither edge can fire on
its own:

| Fixture case | Callee | Constant | Edge that fires |
|---|---|---|---|
| `passes_const_operand` | `types::passes` | `scanner::SCANNER_COUNT` | the const operand alone |
| `reads_scanner_const` | none | `scanner::SCANNER_COUNT` | the plain-value read alone |
| `assumes_scanner_const` | none | `scanner::SCANNER_FLAG` | the intrinsic operand alone |
| `reads_types_const` | none | `types::TYPES_COUNT` | none — `types` → `types` is legal |

### What is still not followed

The traversal follows a constant that the body *names* on an operand path.
It does not prove that the constant's *value* reaches anything, and a
constant that the body reaches some other way is still out of reach:

* **A constant that is mentioned but whose value never flows.** The rule
  fires when the constant is *mentioned on an operand path*, because its
  initializer still has to be evaluated — not because the value is used.
  `let _x = scanner::CONST;` names the constant and drops the value, and
  the rule still fires on it. The dependency is on the constant's
  *initializer*, not on its value reaching a use site.
* **A constant behind an associated const in a generic instantiation.** The
  operand names the *generic* associated const, and the `DefId` it carries
  is the trait's declaration, not the implementation's item in the
  implementing module. The implementor's module is not caught.
* **A constant read only inside a closure body.** A closure body is not a
  `definitions()` node, and it is invoked through an external
  `FnOnce::call_once`, so the traversal never enters it — the same blind
  spot as the calls it makes. `src/types.rs` has five
  `LazyLock::new(|| …)` initializers, so a `types` item that reads a
  foreign constant only inside a closure is not caught.
* **A constant reached through a promoted or a widened value.** The operand
  carries the promoted body rather than the original item's `DefId`, so
  there is no local `DefId` to follow.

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

### Bodies the traversal cannot read

A body can be **stolen** before the lint runs. `mir_drops_elaborated_and_const_checked`
hands out a `Steal<Body>`, and two compiler paths take the body out of it:

| Item | Who steals it | How the rule reads it |
|---|---|---|
| `const` item, `static` item | `mir_for_ctfe` (the const-evaluation machinery) | `cx.tcx.mir_for_ctfe(def_id)`, which memoizes a readable copy with the same `Call` terminators |
| anything else | `optimized_mir` | not recoverable — the body is gone |

`mir_for_ctfe` aborts the compiler on an item that is not a const, so the
rule checks `cx.tcx.hir_body_const_context(def_id)` and
`cx.tcx.is_trivial_const(def_id)` before touching the query. A const
initializer whose body hides a call into another module is therefore still
caught; `ui/main.rs` holds one such case.

A *trivial* const — one whose initializer is a literal — provably contains
no call and no constant read, so it yields an empty callee list rather
than an unreadable body. The two verdicts are distinct, and a trivial const
must not be counted as unreadable.

A body that is stolen *and* not recoverable is an **unreadable body**. The
rule counts them and reports the count through the
`types_is_pure_leaf_incomplete` error, because a verdict that silently
dropped the edges through such a body would read as "this module depends on
nothing" when it only means "nothing was found". On the current `src/` tree
the count is zero.

The `types_is_pure_leaf_incomplete` error is anchored on a dummy span, so
it renders as a single line with no source excerpt. The crate root's span
would drag the whole crate-level doc comment into the diagnostic, which
says nothing about the rule that fired. The diagnostic is therefore
**location-less**: it carries no file, line or column, so log tooling
cannot attribute it to a source position, and the count in the message is
the only actionable information it carries.

## MIR limitations

The rule reads the compiler's own lowered MIR, so a few kinds of dependency
are invisible to it. All four are properties of the lowered MIR, not gaps
in the traversal:

* **Type-position dependencies.** A `use crate::x::Y` that names a type only
  in a signature, a struct field, a return type or a `dyn`/generic bound
  lowers to no call and no const operand, so the rule never sees it. A
  `storage` item that takes a `catalog::CatalogItem` parameter can depend on
  `catalog` at the type level and stay clean here. The retired source scans
  **did** report this: they took the first segment of every `use crate::…`
  regardless of how the import was used, so the rule is narrower than they
  were at exactly this margin.
* **Function pointers.** A call through a `fn(..)` pointer has no callee
  `DefId`: the operand carries a `fn(..)` type rather than a `FnDef`, so the
  callee is not statically known.
* **`dyn Trait` objects.** A call through a trait object goes through
  `<T as Trait>::method`, whose `DefId` is the *trait's* method rather than
  the implementor's. The trait's module is caught; the implementor's module
  is not.
* **Closures.** A closure body inside `types` is not a `definitions()` node
  and is invoked through an external `FnOnce::call_once`, so the traversal
  never enters it. `src/types.rs` has five `LazyLock::new(|| …)`
  initializers, so "types is clean" does not cover what those five closures
  do today — neither the calls they make nor the constants they read.

## Tests

```bash
cd avicull_lints && cargo test -p avicull_mir
```

UI fixtures live in `avicull_mir/ui/` and are compared against their
`.stderr` file. `ui/main.rs` holds both directions of the rule: a `types`
module that reaches a `scanner` module (which fires) and a `scanner` module
that reaches a `types` module (which stays silent). It also holds a const
initializer whose body calls into `scanner`, which covers the
`mir_for_ctfe` fallback, a call whose argument is a `scanner` constant,
which covers the const-operand edge, a plain-value read of a `scanner`
constant, which covers the `Assign` edge, and an `assume` intrinsic whose
operand is a `scanner` constant, which covers the `Intrinsic` edge. The
const-operand case puts the callee in `types` and the constant in `scanner`
on purpose, so the constant is the only edge into `scanner`; without that
split, the direct call edge would fire on its own and the constant edge
would never be exercised. The intrinsic case has no call at all, so the
intrinsic operand is the only edge into `scanner`.

The same fixture drives `subsystem_dependency_deny`. `storage::x` calls
`catalog::y` and fires. `scanner::z` calls `storage::x`, which is allowed
(`scanner` forbids `catalog`, never `storage`) and which *reaches* `catalog`
transitively — so it also pins the rule to direct edges, because a
reachability rule would report it. `root_calls_catalog` makes the same call
`storage::x` makes as a crate-root item, which belongs to no module and stays
silent. `storage::nested::w` repeats `storage::x`'s call one module deeper, so
the fixture also pins nested modules to their top-level module: it fires once,
as a `storage` → `catalog` edge, not as a `nested` → `catalog` one.

The fixture needs `#![feature(core_intrinsics)]` for the `assume` case:
`core::intrinsics::assume` is an unstable intrinsic, and the
`LowerIntrinsics` pass that turns it into an `Intrinsic` statement is what
makes the operand visible to the traversal.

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
