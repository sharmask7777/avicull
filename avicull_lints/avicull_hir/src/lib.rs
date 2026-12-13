//! Compiler-driven HIR lints for the `avicull` library crate.

#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_ast;
extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;

use rustc_lint::LintStore;

mod is_user_reviewed_contract;
mod scope;
mod sentinel_literal;

dylint_linting::dylint_library!();

#[unsafe(no_mangle)]
pub fn register_lints(_session: &rustc_session::Session, lint_store: &mut LintStore) {
    is_user_reviewed_contract::register(lint_store);
    sentinel_literal::register(lint_store);
}

#[cfg(test)]
#[test]
fn ui() {
    dylint_testing::ui_test_example(env!("CARGO_PKG_NAME"), "main");
}
