//! Compiler-driven MIR lint replacing the source-text import scan.

#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_data_structures;
extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;

use rustc_lint::LintStore;

mod deny;
mod modules;
pub mod reachability;
mod scope;
mod subsystem_dependency_deny;
mod types_is_pure_leaf;

dylint_linting::dylint_library!();

#[unsafe(no_mangle)]
pub fn register_lints(_session: &rustc_session::Session, lint_store: &mut LintStore) {
    types_is_pure_leaf::register(lint_store);
    subsystem_dependency_deny::register(lint_store);
}

#[cfg(test)]
#[test]
fn ui() {
    dylint_testing::ui_test(env!("CARGO_PKG_NAME"), "ui");
}
