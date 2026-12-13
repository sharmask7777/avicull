#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_session;

use rustc_lint::LintStore;

mod scope;

dylint_linting::dylint_library!();

// Lints are registered into `_lint_store` here via `LintStore::register_lints`
// or `impl_late_lint!`; the body stays empty until the first lint exists.
#[unsafe(no_mangle)]
pub fn register_lints(_session: &rustc_session::Session, _lint_store: &mut LintStore) {}

#[cfg(test)]
#[test]
fn ui() {
    dylint_testing::ui_test(env!("CARGO_PKG_NAME"), "ui");
}
