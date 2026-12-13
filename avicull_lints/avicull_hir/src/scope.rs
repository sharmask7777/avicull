//! Decides whether a lint should inspect the current crate or item.
//!
//! The lint runs once per crate in the compilation graph, including every
//! dependency, and once per UI fixture. Only the `avicull` library crate and
//! the crate's own fixtures are in scope.

use rustc_hir::def_id::LOCAL_CRATE;
use rustc_lint::LateContext;

/// The `cfg` dylint sets on every crate compiled by a UI fixture, e.g.
/// `dylint_lib = "avicull_hir"`.
const DYLINT_LIB_CFG: &str = "dylint_lib";

/// Returns `true` when the crate being linted is `avicull` or this crate's UI
/// fixture.
///
/// The fixture half is a runtime check over the crate's `cfg` set rather than
/// `cfg!(dylint_lib = "avicull_hir")`: the `cfg` belongs to the crate under
/// inspection, not to this library, so it never matches while the library is
/// built.
pub fn in_scope(cx: &LateContext<'_>) -> bool {
    cx.tcx.crate_name(LOCAL_CRATE).as_str() == "avicull" || is_fixture_crate(cx)
}

fn is_fixture_crate(cx: &LateContext<'_>) -> bool {
    cx.tcx.sess.config.iter().any(|(name, value)| {
        name.as_str() == DYLINT_LIB_CFG
            && value.is_some_and(|value| value.as_str() == env!("CARGO_PKG_NAME"))
    })
}
