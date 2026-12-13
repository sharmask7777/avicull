//! `types_is_pure_leaf`: the `types` module must not depend on the rest of
//! the crate.
//!
//! `src/types.rs` holds the crate's shared vocabulary: `AssetBundle`,
//! `BundleDecision`, the catalog file layout, the sentinel directory names.
//! Every other subsystem reads those types, so `types` is the bottom of the
//! dependency graph. A `types` item that calls into `scanner`, `catalog`,
//! `cli` or any other subsystem inverts that: the vocabulary starts
//! depending on the machinery it is supposed to describe, and the cycle that
//! creates cannot be expressed in the type system any more.
//!
//! The rule is a reachability rule, not an import rule. A `types` item that
//! calls a `types` helper which calls into `scanner` still depends on
//! `scanner`, so the traversal follows the callees transitively. Edges that
//! leave the crate — `std`, `serde`, `anyhow` — are not edges at all: the
//! rule is about this crate's own subsystems.

use rustc_hir::def_id::LocalDefId;
use rustc_lint::{LateContext, LateLintPass, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};

use crate::{reachability, scope};

/// The module that must stay a leaf of the crate's dependency graph.
const TYPES_MODULE: &str = "types";

/// The modules `types` must not reach.
///
/// The comparison is on the module's *name*, not on a path prefix, so
/// `cli_runtime` is not `cli` and `helpers` is not `help`.
const FORBIDDEN_MODULES: &[&str] = &[
    "burst",
    "catalog",
    "classifier",
    "cli",
    "dataset",
    "db",
    "detector",
    "geo",
    "location",
    "manifest",
    "organizer",
    "scanner",
    "storage",
    "update",
];

declare_lint! {
    /// ### What it does
    /// Requires that nothing in the `types` module reaches another module of
    /// this crate.
    ///
    /// The check is transitive: a `types` item that calls a `types` helper
    /// which in turn calls `scanner` still depends on `scanner`. Only edges
    /// that stay inside the crate count; calling into `std` or into a
    /// third-party crate is fine.
    ///
    /// ### Why is this bad?
    /// `types` is the crate's shared vocabulary. Every other subsystem reads
    /// it, so it sits at the bottom of the dependency graph. A `types` item
    /// that calls back into a subsystem turns that vocabulary into a client of
    /// the machinery it describes, and the resulting cycle cannot be broken
    /// by moving code around: the two halves of the cycle have to be
    /// untangled first, which is a larger change than the dependency itself.
    ///
    /// ### Example
    /// ```ignore
    /// // src/types.rs
    /// pub fn bundle_count(bundles: &[AssetBundle]) -> usize {
    ///     scanner::count(bundles) // `types` must not depend on `scanner`
    /// }
    /// ```
    pub TYPES_IS_PURE_LEAF,
    Deny,
    "`types` must not depend on other modules of this crate"
}

declare_lint! {
    /// ### What it does
    /// Warns that the `types_is_pure_leaf` verdict could not be completed
    /// because the rule could not read some MIR bodies.
    ///
    /// ### Why is this bad?
    /// An architecture guardrail that cannot read a body silently drops
    /// every edge through that body, so a clean verdict then means "no
    /// dependency was *found*" rather than "no dependency exists". This lint
    /// makes that difference visible: it names how many bodies could not be
    /// read.
    ///
    /// The diagnostic is intentionally **location-less**: it is anchored on a
    /// dummy span, so it carries no file, line or column and log tooling
    /// cannot attribute it to a source position. The count in the message is
    /// the only actionable information it carries.
    ///
    /// ### Example
    /// ```ignore
    /// warning: `types_is_pure_leaf` could not read 1 MIR body; its verdict is incomplete
    /// ```
    pub TYPES_IS_PURE_LEAF_INCOMPLETE,
    Warn,
    "`types_is_pure_leaf` could not read some MIR bodies, so its verdict is incomplete"
}

pub fn register(store: &mut LintStore) {
    store.register_lints(&[TYPES_IS_PURE_LEAF, TYPES_IS_PURE_LEAF_INCOMPLETE]);
    store.register_late_lint_pass(Box::new(|_| Box::new(TypesIsPureLeaf)));
}

#[derive(Default)]
pub struct TypesIsPureLeaf;

impl_lint_pass!(TypesIsPureLeaf => [TYPES_IS_PURE_LEAF, TYPES_IS_PURE_LEAF_INCOMPLETE]);

impl<'tcx> LateLintPass<'tcx> for TypesIsPureLeaf {
    fn check_crate(&mut self, cx: &LateContext<'tcx>) {
        if !scope::in_scope(cx) {
            return;
        }

        let roots: Vec<LocalDefId> = items_with_bodies(cx)
            .filter(|def_id| module_of(cx, *def_id) == Some(TYPES_MODULE))
            .collect();
        if roots.is_empty() {
            return;
        }

        // One entry per offending `types` item, so the diagnostic points at
        // the item that pulls the dependency in rather than at the module as
        // a whole. An item that reaches two forbidden modules is reported
        // once per module. The entries are sorted by source position so the
        // diagnostics come out in the order a reader meets them.
        let mut violations: Vec<(LocalDefId, Vec<&'static str>)> = Vec::new();
        let mut unreadable: usize = 0;
        for root in &roots {
            let (reached, root_unreadable) =
                reachability::reachable_reporting(cx, std::iter::once(*root));
            unreadable += root_unreadable;
            let mut forbidden: Vec<&'static str> = reached
                .iter()
                .filter_map(|def_id| module_of(cx, *def_id))
                .filter(|module| FORBIDDEN_MODULES.contains(module))
                .collect();
            forbidden.sort_unstable();
            forbidden.dedup();
            if !forbidden.is_empty() {
                violations.push((*root, forbidden));
            }
        }
        violations.sort_by_key(|(root, _)| cx.tcx.def_span(*root).lo());

        for (root, forbidden) in violations {
            let span = cx.tcx.def_span(root);
            for module in forbidden {
                clippy_utils::diagnostics::span_lint_and_then(
                    cx,
                    TYPES_IS_PURE_LEAF,
                    span,
                    format!("`types` must not depend on `{module}`"),
                    |diag| {
                        diag.help(
                            "`types` is the crate's shared vocabulary and must stay a leaf; \
                             move the dependency out of `types`",
                        );
                    },
                );
            }
        }

        if let Some(message) = incomplete_message(unreadable) {
            clippy_utils::diagnostics::span_lint_and_then(
                cx,
                TYPES_IS_PURE_LEAF_INCOMPLETE,
                rustc_span::DUMMY_SP,
                message,
                |diag| {
                    diag.help(
                        "the rule could not read every MIR body, so it cannot rule out \
                         a dependency through the unread ones",
                    );
                },
            );
        }
    }
}

/// Returns the incomplete-verdict message for a number of unreadable bodies.
///
/// The decision is a pure function of the count so it can be unit-tested
/// without a compiler to run it in: zero unreadable bodies means the verdict
/// is complete and there is nothing to report, and any positive count means
/// the verdict must be announced as incomplete.
fn incomplete_message(unreadable: usize) -> Option<String> {
    if unreadable == 0 {
        return None;
    }
    let bodies = if unreadable == 1 {
        "body".to_string()
    } else {
        "bodies".to_string()
    };
    Some(format!(
        "`types_is_pure_leaf` could not read {unreadable} MIR {bodies}; \
         its verdict is incomplete"
    ))
}

/// Returns the items of the crate that own a body.
fn items_with_bodies(cx: &LateContext<'_>) -> impl Iterator<Item = LocalDefId> {
    cx.tcx
        .hir_crate_items(())
        .definitions()
        .filter(|def_id| cx.tcx.is_mir_available(def_id.to_def_id()))
}

/// Returns the name of the top-level module the item belongs to.
///
/// The module is derived from the item's *definition path*, never from the
/// span's file: an item is attributed to the module that defines it, so a
/// re-export does not move it, and `src/types.rs` — a file module — is named
/// `types` exactly like a future `src/types/` directory would be.
///
/// A definition path of a local item reads `<module path>::<item>`, because
/// the crate's own name is not part of it. The module path is the definition
/// path without the item's own name, so its first segment names the
/// top-level module: `src/types.rs` yields `types` and so does
/// `src/types/leaf.rs`, while a nested module such as `src/db/types.rs`
/// yields `db`, because the comparison is on the top-level module and not on
/// any path suffix.
fn module_of(cx: &LateContext<'_>, def_id: LocalDefId) -> Option<&'static str> {
    let path = cx.tcx.def_path_str(def_id);
    let mut segments = path.split("::");
    // The definition path is `<module path>::<item>`, so the first segment
    // names the top-level module.
    let top_level = segments.next()?;
    // A single-segment path is a crate-root item: it has no module path at
    // all, so it belongs to no module and the rule does not reason about it.
    // The check is spelled out rather than folded into a `?` so that the
    // crate-root case is visible at the call site.
    #[allow(clippy::question_mark)]
    if segments.next().is_none() {
        return None;
    }
    known_module(top_level)
}

/// Returns the module name if the rule knows it.
///
/// The table is the single source of truth for what a module is called, so a
/// name that is not in it is not a module the rule reasons about. The
/// comparison is on the name, not on a path prefix, so `cli_runtime` is not
/// `cli`.
fn known_module(name: &str) -> Option<&'static str> {
    if name == TYPES_MODULE {
        return Some(TYPES_MODULE);
    }
    FORBIDDEN_MODULES
        .iter()
        .copied()
        .find(|module| *module == name)
}

#[cfg(test)]
mod tests {
    use super::incomplete_message;

    #[test]
    fn no_unreadable_bodies_produces_no_warning() {
        assert_eq!(incomplete_message(0), None);
    }

    #[test]
    fn one_unreadable_body_names_the_count() {
        let message = incomplete_message(1).expect("a positive count must warn");
        assert!(
            message.contains('1'),
            "the message must name the count, got: {message}"
        );
        assert!(
            message.contains("body"),
            "the message must name the bodies it could not read, got: {message}"
        );
    }

    #[test]
    fn several_unreadable_bodies_name_the_count() {
        let message = incomplete_message(7).expect("a positive count must warn");
        assert!(
            message.contains('7'),
            "the message must name the count, got: {message}"
        );
        assert!(
            message.contains("bodies"),
            "the message must use the plural for several bodies, got: {message}"
        );
    }
}
