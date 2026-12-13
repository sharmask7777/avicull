//! Scenarios exercised by `types_is_pure_leaf`.
//!
//! The fixture holds both directions of the rule in one crate: a `types`
//! module that reaches a `scanner` module (which must fire) and a `scanner`
//! module that reaches a `types` module (which must stay silent, because the
//! rule is about what `types` depends on, not the other way round).
//!
//! It also holds a const initializer, because a const item's MIR is stolen
//! by the const-evaluation machinery before the lint runs. The rule has to
//! read such a body through `mir_for_ctfe` to see the edge inside it.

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
    /// is part of what `types` drags in.
    pub fn passes_const_operand() -> u32 {
        crate::scanner::takes_const(crate::scanner::SCANNER_COUNT)
    }

    /// Must fire: `helper` reaches `scanner` on its own.
    fn helper() {
        crate::scanner::scan();
    }

    /// Must not fire: `pure_helper` reaches nothing but `types`.
    fn pure_helper() {}

    /// Must fire: the const initializer calls `scanner`.
    pub const SCANNER_COUNT: u32 = crate::scanner::count();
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

    /// Must fire when reached through the const operand.
    pub const SCANNER_COUNT: u32 = crate::scanner::count();

    /// Must fire when reached through the const operand.
    pub fn takes_const(value: u32) -> u32 {
        value
    }
}

fn main() {
    types::calls_scanner();
    types::calls_helper();
    types::calls_types();
    types::calls_std();
    let _ = types::reads_const();
    let _ = types::passes_const_operand();
    scanner::scan();
}
