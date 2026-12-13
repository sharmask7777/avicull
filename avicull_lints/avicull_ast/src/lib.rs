//! Compiler-driven AST lint replacing the source-text walkdir guardrails.
//!
//! The library scans the type-checked HIR of the `avicull` crate for
//! `WalkDir` chains that never call `.filter_entry`, which is what lets a
//! walk descend into `avicull_catalog_files/`, `.avicull/`, or
//! `birds_hierarchy/`.

#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_session;

use rustc_lint::LintStore;

mod scope;
mod walkdir_chain;

dylint_linting::dylint_library!();

#[unsafe(no_mangle)]
pub fn register_lints(_session: &rustc_session::Session, lint_store: &mut LintStore) {
    walkdir_chain::register(lint_store);
}

// The fixtures are compiled as example targets so the harness forwards this
// package's dependency edges (`--extern walkdir=…`) to them; a bare `ui/`
// source directory is compiled with no dependencies at all.
#[cfg(test)]
#[test]
fn ui() {
    dylint_testing::ui_test_examples(env!("CARGO_PKG_NAME"));
}
