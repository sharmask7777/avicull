//! Scenarios exercised by `types_is_pure_leaf` and
//! `subsystem_dependency_deny`.
//!
//! The fixture holds both directions of the `types` rule in one crate: a
//! `types` module that reaches a `scanner` module (which must fire) and a
//! `scanner` module that reaches a `types` module (which must stay silent,
//! because the rule is about what `types` depends on, not the other way
//! round).
//!
//! It also holds a const initializer, because a const item's MIR is stolen
//! by the const-evaluation machinery before the lint runs. The rule has to
//! read such a body through `mir_for_ctfe` to see the edge inside it.
//!
//! The two const-reading cases live in different modules on purpose. The
//! callee of `passes_const_operand` is a `types` function, and the constant
//! it is handed comes from `scanner`, so the only edge into `scanner` is the
//! constant itself. Were the callee in `scanner`, the direct call edge
//! would fire on its own and the constant edge would never be exercised.
//!
//! The `assume` case is in the same shape: the intrinsic's operand names a
//! `scanner` constant and nothing else in the body reaches `scanner`, so the
//! intrinsic operand is the only edge.
//!
//! The `subsystem_dependency_deny` cases sit at the end of the file:
//!
//! * `storage::x` calls `catalog::y`, which is a `storage` → `catalog` edge and
//!   must fire.
//! * `scanner::z` calls `storage::x`, which is allowed — `scanner` forbids
//!   `catalog`, never `storage`. That call *reaches* `catalog` through
//!   `storage::x`, so this case also pins the rule to direct edges: a
//!   transitive traversal would report it.
//! * `root_calls_catalog` makes the same call `storage::x` makes, from a
//!   crate-root item, which belongs to no module and must stay silent.
//! * `storage::nested::w` makes that call again from a nested module, which
//!   maps to its top-level module, so it must fire once as a `storage` →
//!   `catalog` edge rather than as a `nested` one.

#![feature(core_intrinsics)]
#![allow(internal_features)]

mod types {
    /// Must fire: `types` calls `scanner` directly.
    pub fn calls_scanner() {
        crate::scanner::scan();
    }

    /// Must fire: the dependency is transitive. `types` calls a `types`
    /// helper, and that helper calls `scanner`.
    pub fn calls_helper() {
        helper();
    }

    /// Must not fire: `types` reaching `types` is allowed. The helper this
    /// calls does not reach a forbidden module.
    pub fn calls_types() {
        crate::types::pure_helper();
    }

    /// Must not fire: leaving the crate is not a dependency on one of this
    /// crate's modules.
    pub fn calls_std() {
        let _ = std::cmp::Ordering::Less;
    }

    /// Must fire: the dependency hides inside a const initializer. A const
    /// item's MIR is stolen before the lint runs, so the rule only sees the
    /// edge if it reads the const body through `mir_for_ctfe`.
    pub fn reads_const() -> u32 {
        crate::types::SCANNER_COUNT
    }

    /// Must fire: the dependency hides inside a const *operand*. The call
    /// argument names a `scanner` constant, and that constant's initializer
    /// is part of what `types` drags in. The callee is a `types` function, so
    /// the constant is the only edge into `scanner`.
    pub fn passes_const_operand() -> u32 {
        crate::types::passes(crate::scanner::SCANNER_COUNT)
    }

    /// Must fire: the dependency is a plain-value read of a `scanner`
    /// constant. The body never calls into `scanner`; the constant's
    /// initializer is what `types` drags in.
    pub fn reads_scanner_const() -> u32 {
        crate::scanner::SCANNER_COUNT
    }

    /// Must not fire: reading a `types` constant as a plain value is a
    /// `types` → `types` dependency, which is the legal direction.
    pub fn reads_types_const() -> u32 {
        crate::types::TYPES_COUNT
    }

    /// Must fire: the dependency hides inside an *intrinsic* operand. The
    /// `assume` intrinsic's operand names a `scanner` constant, and that
    /// constant's initializer is part of what `types` drags in. The body
    /// calls nothing in `scanner`, so the intrinsic operand is the only edge.
    pub fn assumes_scanner_const() {
        unsafe { core::intrinsics::assume(crate::scanner::SCANNER_FLAG) };
    }

    /// Must fire: `helper` reaches `scanner` on its own.
    fn helper() {
        crate::scanner::scan();
    }

    /// Must not fire: `pure_helper` reaches nothing but `types`.
    fn pure_helper() {}

    /// Must fire: the const initializer calls `scanner`.
    pub const SCANNER_COUNT: u32 = crate::scanner::count();

    /// Must not fire: the const initializer stays inside `types`.
    pub const TYPES_COUNT: u32 = 1;

    /// Must not fire: the callee is a `types` function, so the call itself
    /// is a `types` → `types` edge.
    pub fn passes(value: u32) -> u32 {
        value
    }
}

mod scanner {
    /// Must not fire: `scanner` reaching `types` is the legal direction.
    pub fn scan() {
        crate::types::calls_types();
    }

    /// Must fire when reached through the const initializer.
    pub const fn count() -> u32 {
        1
    }

    /// Must fire when reached through the const operand or a plain-value read.
    pub const SCANNER_COUNT: u32 = crate::scanner::count();

    /// Must fire when reached through an intrinsic operand.
    pub const SCANNER_FLAG: bool = true;

    /// Must not fire: `scanner` forbids `catalog`, never `storage`. The call
    /// reaches `catalog` only through `storage::x`, and a direct edge is not
    /// an indirect one, so a rule over direct edges stays silent here.
    pub fn z() {
        crate::storage::x();
    }
}

fn main() {
    types::calls_scanner();
    types::calls_helper();
    types::calls_types();
    types::calls_std();
    let _ = types::reads_const();
    let _ = types::passes_const_operand();
    let _ = types::reads_scanner_const();
    let _ = types::reads_types_const();
    types::assumes_scanner_const();
    scanner::scan();
    scanner::z();
    storage::x();
    storage::nested::w();
    root_calls_catalog();
}

/// Must not fire: a crate-root item belongs to no module, so no row of the
/// dependency table can describe it. The call into `catalog` is the same one
/// `storage::x` makes, which isolates the attribution from the edge.
fn root_calls_catalog() {
    crate::catalog::y();
}

mod storage {
    /// Must fire: `storage` must not depend on `catalog`.
    pub fn x() {
        crate::catalog::y();
    }

    /// A nested module belongs to its top-level module, so the call below is
    /// a `storage` → `catalog` edge and not a `nested` → `catalog` one.
    pub mod nested {
        /// Must fire exactly once, as a `storage` → `catalog` violation.
        pub fn w() {
            crate::catalog::y();
        }
    }
}

mod catalog {
    /// The callee of the offending edge. `catalog` has no row of its own in
    /// the dependency table, so nothing this function does is reported.
    pub fn y() {}
}
