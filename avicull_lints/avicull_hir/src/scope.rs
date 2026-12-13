//! Decides whether a lint should inspect the current crate or item.
//!
//! The lint runs once per crate in the compilation graph, including every
//! dependency, and once per UI fixture. Only the `avicull` library crate and
//! the crate's own fixtures are in scope.

use rustc_hir::def_id::LOCAL_CRATE;
use rustc_lint::LateContext;

/// Returns `true` when the crate being linted is `avicull` or this crate's UI fixture.
// Lints are added by later tasks; remove this allow once the first lint calls `in_scope`.
#[allow(dead_code)]
pub fn in_scope(cx: &LateContext<'_>) -> bool {
    cx.tcx.crate_name(LOCAL_CRATE).as_str() == "avicull" || cfg!(dylint_lib = "avicull_hir")
}
