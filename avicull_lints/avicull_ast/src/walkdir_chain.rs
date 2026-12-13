//! `walkdir_chain`: a `WalkDir` chain that never calls `.filter_entry`.
//!
//! The rule is structural, not textual. The lint anchors on the resolved
//! `walkdir::WalkDir::new` call and then walks *upward* through the HIR,
//! following the receiver of every enclosing method call, until it either
//! finds a `.filter_entry` (the walk installs a pruning hook) or runs out of
//! parents (the walk installs none). Multi-line chains, `let` bindings, and
//! inline `for` heads are all covered by the same traversal, because the
//! traversal follows the type-checked expression tree rather than the source
//! text.

use clippy_utils::diagnostics::span_lint_and_then;
use rustc_hir::def::Res;
use rustc_hir::{Expr, ExprKind, Node, PathSegment};
use rustc_lint::{LateContext, LateLintPass, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};

use crate::scope;

/// Resolved definition path of the constructor the lint guards against.
const WALKDIR_NEW: &str = "walkdir::WalkDir::new";

/// Name of the only `WalkDir` method that installs a pruning hook.
const PRUNING_METHOD: &str = "filter_entry";

/// Resolved definition path of the `filter_entry` method a `WalkDir` chain
/// installs its pruning hook on. `walkdir` exposes it on the iterator a
/// `WalkDir` yields, so a chain reaches it through `.into_iter()`.
const PRUNING_METHOD_PATH: &str = "walkdir::IntoIter::filter_entry";

declare_lint! {
    /// ### What it does
    /// Requires every `walkdir::WalkDir::new` chain to call `.filter_entry`.
    ///
    /// The rule proves only that a pruning hook is *installed*. Which
    /// directories that hook prunes is the predicate's own responsibility:
    /// the predicate decides what to exclude, and its behaviour is covered by
    /// `scanner::should_skip_dir`'s tests. A chain that calls
    /// `.filter_entry` satisfies this lint even if its predicate keeps every
    /// directory.
    ///
    /// ### Why is this bad?
    /// `filter_entry` is the only pruning hook a `WalkDir` offers. A walk that
    /// installs none cannot exclude any directory, so it re-reads the tool's
    /// own previews and hierarchy hardlinks as if they were source photos, or
    /// recurses into a nested archive. The hook has to appear on the chain
    /// that is actually consumed.
    ///
    /// ### Example
    /// ```ignore
    /// for entry in WalkDir::new(root).into_iter().filter_map(Result::ok) {}
    /// ```
    /// Use instead:
    /// ```ignore
    /// for entry in WalkDir::new(root)
    ///     .into_iter()
    ///     .filter_entry(|e| !should_skip_dir(&e.file_name().to_string_lossy()))
    ///     .filter_map(Result::ok)
    /// {}
    /// ```
    pub WALKDIR_CHAIN,
    Deny,
    "`WalkDir` chains that install no pruning hook instead of calling `filter_entry`"
}

pub fn register(store: &mut LintStore) {
    store.register_lints(&[&WALKDIR_CHAIN]);
    store.register_late_lint_pass(Box::new(|_| Box::new(WalkdirChain)));
}

#[derive(Default)]
pub struct WalkdirChain;

impl_lint_pass!(WalkdirChain => [WALKDIR_CHAIN]);

impl<'tcx> LateLintPass<'tcx> for WalkdirChain {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        if !scope::in_scope(cx) || !is_walkdir_new(cx, expr) {
            return;
        }
        if chain_is_pruned(cx, expr) {
            return;
        }
        span_lint_and_then(
            cx,
            &WALKDIR_CHAIN,
            expr.span.source_callsite(),
            "`WalkDir` chain must call `.filter_entry`",
            |diag| {
                diag.help(
                    "install a pruning hook with `.filter_entry(...)`; \
                     which directories it excludes is up to the predicate",
                );
            },
        );
    }
}

/// Resolves `WalkDir::new` through its `DefId`, so a local `fn new`, a
/// re-export, or a same-named inherent constructor never matches.
fn is_walkdir_new(cx: &LateContext<'_>, expr: &Expr<'_>) -> bool {
    let ExprKind::Call(callee, _) = expr.kind else {
        return false;
    };
    let ExprKind::Path(qpath) = callee.kind else {
        return false;
    };
    matches!(
        cx.qpath_res(&qpath, callee.hir_id),
        Res::Def(_, def_id) if cx.tcx.def_path_str(def_id) == WALKDIR_NEW
    )
}

/// Reports whether the chain that consumes `expr` installs a pruning hook
/// through `.filter_entry`.
///
/// The walk starts at the `WalkDir::new` call and climbs through the HIR
/// parents. A parent belongs to the same chain only when the expression the
/// climb arrived from is that parent's receiver — the receiver of a method
/// call, or the callee of a plain call. That keeps the traversal inside one
/// chain and stops it at, say, a `let` binding or a `for` head. If a climbed
/// node is a method call resolving to the `walkdir` `filter_entry` method,
/// the chain prunes and the walk returns `true`.
fn chain_is_pruned(cx: &LateContext<'_>, expr: &Expr<'_>) -> bool {
    let mut current = expr.hir_id;
    loop {
        let Node::Expr(parent) = cx.tcx.parent_hir_node(current) else {
            return false;
        };
        match parent.kind {
            ExprKind::MethodCall(segment, receiver, _, _) => {
                if receiver.hir_id != current {
                    return false;
                }
                if is_pruning_method(cx, segment, receiver) {
                    return true;
                }
            }
            ExprKind::Call(callee, _) => {
                if callee.hir_id != current {
                    return false;
                }
            }
            _ => return false,
        }
        current = parent.hir_id;
    }
}

/// Returns `true` when the method call resolves to the `walkdir`
/// `filter_entry` method.
///
/// A method call's `PathSegment` carries no resolved `DefId`: name resolution
/// leaves a method name unresolved (`Res::Err`) and the binding is settled
/// later, during type checking. The method is therefore resolved here from
/// the receiver's type, and the *resolved* definition path is compared. A
/// local `filter_entry` method, or a same-named method on an unrelated type,
/// never satisfies the rule.
fn is_pruning_method(cx: &LateContext<'_>, segment: &PathSegment<'_>, receiver: &Expr<'_>) -> bool {
    if segment.ident.name.as_str() != PRUNING_METHOD {
        return false;
    }
    let Some(receiver_ty) = cx.typeck_results().expr_ty_opt(receiver) else {
        return false;
    };
    let Some(item) = clippy_utils::ty::get_adt_inherent_method(cx, receiver_ty, segment.ident.name)
    else {
        return false;
    };
    let def_id = item.def_id;
    cx.tcx.def_path_str(def_id) == PRUNING_METHOD_PATH
}
