//! `is_user_reviewed_contract`: the raw `BundleDecision::is_user_override`
//! field is a storage detail, not the reviewed predicate.
//!
//! `BundleDecision` exposes two ways to ask whether a human has touched a
//! decision, and they are different questions:
//!
//! * `is_human_reviewed()` is the decision-level predicate: a bundle the
//!   reviewer validated without overriding is reviewed too.
//! * `has_user_override()` is the raw stored column, for the persistence paths
//!   that write it verbatim.
//!
//! Reading the field directly collapses the first question into the second,
//! so a validated bundle silently becomes "not reviewed" and the caller
//! re-runs work the human already finished. The field is therefore readable
//! only where it is defined, in the `types` module, and everywhere else the
//! accessors are the way to ask.

use rustc_hir::{BorrowKind, Expr, ExprKind, HirId, Mutability, Node, UnOp};
use rustc_lint::{LateContext, LateLintPass, LintStore};
use rustc_middle::ty::TyKind;
use rustc_session::{declare_lint, impl_lint_pass};

use crate::scope;

/// The top-level module that owns the field, and the only one allowed to read
/// it. A nested module of the same name (`organizer::types`) is a different
/// module and gets no exemption.
const TYPES_MODULE: &str = "types";

/// The type that owns the field.
const DECISION_TYPE: &str = "BundleDecision";

/// The field whose reads the rule governs.
const FIELD_NAME: &str = "is_user_override";

declare_lint! {
    /// ### What it does
    /// Requires that `BundleDecision::is_user_override` is read only inside
    /// the `types` module. A read anywhere else must go through
    /// `BundleDecision::is_human_reviewed()` for a decision or
    /// `BundleDecision::has_user_override()` where the stored column itself is
    /// written.
    ///
    /// Writes are not reads and stay silent: assigning the field, or reaching
    /// it through a `&mut` borrow that is assigned to, records a value rather
    /// than asking a question.
    ///
    /// ### Why is this bad?
    /// `is_user_override` answers "did a human force this decision", while
    /// `is_human_reviewed()` answers "did a human touch this decision at all",
    /// which is also true for a bundle the reviewer merely validated. A read
    /// of the raw field answers the narrower question by accident, so a
    /// validated bundle is treated as untouched: its classification is redone,
    /// its provenance is overwritten, or its override precedence is ignored.
    ///
    /// ### Example
    /// ```ignore
    /// // src/db/bundles.rs
    /// fn force_column(dec: &BundleDecision) -> i32 {
    ///     i32::from(dec.is_user_override) // use `dec.has_user_override()`
    /// }
    /// ```
    ///
    /// ### Known problems
    /// A struct-pattern destructure
    /// (`let BundleDecision { is_user_override, .. } = d`) binds the field
    /// without naming it through a place expression, so it is not reported.
    /// A read behind a smart pointer (`Box`/`Arc`/`Rc`) is not peeled either.
    /// No such site exists in `src/` today, and the retired source-text scan
    /// had the same blind spots.
    pub IS_USER_REVIEWED_CONTRACT,
    Deny,
    "`BundleDecision::is_user_override` is read outside `types`"
}

pub fn register(store: &mut LintStore) {
    store.register_lints(&[IS_USER_REVIEWED_CONTRACT]);
    store.register_late_lint_pass(Box::new(|_| Box::new(IsUserReviewedContract)));
}

#[derive(Default)]
pub struct IsUserReviewedContract;

impl_lint_pass!(IsUserReviewedContract => [IS_USER_REVIEWED_CONTRACT]);

impl<'tcx> LateLintPass<'tcx> for IsUserReviewedContract {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        if !scope::in_scope(cx) {
            return;
        }
        let ExprKind::Field(base, ident) = expr.kind else {
            return;
        };
        if ident.name.as_str() != FIELD_NAME || !belongs_to_decision(cx, base) {
            return;
        }
        if is_write(cx, expr.hir_id) || is_defined_in_types(cx, expr.hir_id) {
            return;
        }

        clippy_utils::diagnostics::span_lint_and_then(
            cx,
            IS_USER_REVIEWED_CONTRACT,
            expr.span,
            "`BundleDecision::is_user_override` is read outside `types`; \
             use `is_human_reviewed()` or `has_user_override()`",
            |diag| {
                diag.help(
                    "`is_human_reviewed()` is the decision-level predicate; \
                     `has_user_override()` returns the raw flag for persistence paths",
                );
            },
        );
    }
}

/// Returns `true` when the field expression reads `BundleDecision`.
///
/// The owner is resolved through the base expression's adjusted type rather
/// than through the field's name, so a field of the same name on another type
/// is not this field, and an access through a reference still names the type
/// that defines it.
fn belongs_to_decision(cx: &LateContext<'_>, base: &Expr<'_>) -> bool {
    let adjusted = cx.typeck_results().expr_ty_adjusted(base).peel_refs();
    let TyKind::Adt(def, _) = adjusted.kind() else {
        return false;
    };
    def.did().is_local() && cx.tcx.item_name(def.did()).as_str() == DECISION_TYPE
}

/// Returns `true` when the field expression is a place being assigned to,
/// directly or through a `&mut` borrow.
///
/// The walk climbs the expression chain a place can sit in — `&mut` and `*` —
/// until it reaches the assignment, and stops at the first node that is
/// neither. That keeps `d.flag = true` and `*&mut d.flag = true` silent, while
/// a value read still reaches the check.
fn is_write(cx: &LateContext<'_>, field: HirId) -> bool {
    let mut place = field;
    loop {
        let Node::Expr(parent) = cx.tcx.parent_hir_node(place) else {
            return false;
        };
        match parent.kind {
            // `AssignOp` (`d.flag |= other`) consumes its left operand before
            // storing, so it is a read as well as a write; only plain
            // assignments are exempt.
            ExprKind::Assign(lhs, _, _) => {
                return lhs.hir_id == place;
            }
            ExprKind::AddrOf(BorrowKind::Ref, Mutability::Mut, inner)
            | ExprKind::Unary(UnOp::Deref, inner)
                if inner.hir_id == place =>
            {
                place = parent.hir_id;
            }
            _ => return false,
        }
    }
}

/// Returns `true` when the item that owns the read is defined in the `types`
/// module.
///
/// The module is derived from the owner's definition path, never from the
/// span's file: an item re-exported from the crate root keeps the definition
/// path of the module that declares it, while its span would name the root.
/// A local item's definition path starts with its top-level module, so the
/// first segment is the module.
fn is_defined_in_types(cx: &LateContext<'_>, hir_id: HirId) -> bool {
    let owner = cx.tcx.hir_enclosing_body_owner(hir_id);
    cx.tcx
        .def_path_str(owner)
        .split("::")
        .next()
        .is_some_and(|module| module == TYPES_MODULE)
}
