//! Intra-crate MIR reachability.
//!
//! The traversal answers one question: starting from a set of root items,
//! which other items of the same crate can the compiler's own control flow
//! reach? It walks the lowered MIR of every visited body and follows the
//! callees of `Call` terminators whose target is a local definition.
//!
//! Two properties make the traversal useful for architecture rules:
//!
//! * It is **transitive**. A `types` item that calls a `types` helper that
//!   calls into `scanner` still reaches `scanner`, so a rule about "what
//!   does this module depend on" cannot be defeated by splitting the call
//!   across two items.
//! * It is **same-crate only**. A callee that resolves to another crate
//!   (`core`, `std`, a third-party dependency) is not a local `DefId` and is
//!   therefore not an edge; the rule that uses this traversal only cares
//!   about the crate's own subsystems.
//!
//! A body can be **unreadable** at lint time: an earlier compiler pass may
//! already have stolen it, and reading a stolen body aborts the compiler.
//! A const or static initializer is stolen by the const-evaluation
//! machinery, and its copy is still readable through `mir_for_ctfe`; any
//! other stolen body is gone for good. An unreadable body is reported
//! rather than silently treated as "calls nothing", because a rule that
//! degrades to a no-op without a signal is worse than a rule that says it
//! could not decide.

use rustc_data_structures::fx::FxHashSet;
use rustc_hir::def_id::LocalDefId;
use rustc_lint::LateContext;
use rustc_middle::mir::TerminatorKind;

/// Returns every item of the local crate that is reachable from `roots`.
///
/// The returned set contains the roots themselves, so a caller can treat it
/// as the closed set of nodes the roots can see. An item without a body — a
/// required trait method, for instance — is a *node* but not a *hop*: it is
/// reached, and it is reported as a dependency, but there is no body of its
/// own to walk on to. Recursion terminates because a body is visited at most
/// once: the visited set doubles as the worklist's membership test.
///
/// Unreadable bodies contribute no edges. Use [`reachable_reporting`] when
/// the number of such bodies matters: this function drops that count.
pub fn reachable(
    cx: &LateContext<'_>,
    roots: impl Iterator<Item = LocalDefId> + Clone,
) -> FxHashSet<LocalDefId> {
    reachable_reporting(cx, roots).0
}

/// Returns the reachable items together with the number of unreadable bodies.
///
/// The second element counts the bodies the traversal could not read: a body
/// whose MIR had already been stolen by an earlier compiler pass. Each such
/// body silently removes every edge that went through it, so a rule built on
/// [`reachable`] alone cannot tell "this module depends on nothing" from
/// "this module depends on nothing *that could be inspected*". A caller that
/// wants a trustworthy verdict must surface the count.
pub fn reachable_reporting(
    cx: &LateContext<'_>,
    roots: impl Iterator<Item = LocalDefId> + Clone,
) -> (FxHashSet<LocalDefId>, usize) {
    let mut visited: FxHashSet<LocalDefId> = FxHashSet::default();
    let mut worklist: Vec<LocalDefId> = Vec::new();
    let mut unreadable: usize = 0;

    for root in roots {
        if visited.insert(root) {
            worklist.push(root);
        }
    }

    while let Some(def_id) = worklist.pop() {
        let Some(callees) = direct_callees(cx, def_id) else {
            unreadable += 1;
            continue;
        };
        for callee in callees {
            if visited.insert(callee) {
                worklist.push(callee);
            }
        }
    }

    (visited, unreadable)
}

/// Returns the local items that `def_id`'s MIR body calls directly.
///
/// This is the accessor the `subsystem_dependency_deny` rule consumes to
/// build caller→callee pairs. `None` means **"the body could not be read"**
/// — never "the body calls nothing local". The two are distinct verdicts:
/// `Some(vec![])` is a readable body that calls no local item, while `None`
/// is a body that was stolen by an earlier compiler pass and whose edges are
/// therefore unknown.
///
/// A call through a function pointer has no callee `DefId` in the MIR — the
/// operand carries a `fn(..)` type instead of a `FnDef` — so such a call
/// contributes no edge. That is a property of the lowered MIR, not a gap in
/// the traversal: the callee of an indirect call is not statically known, and
/// the rule that uses this traversal is about statically known dependencies.
pub fn direct_callees(cx: &LateContext<'_>, def_id: LocalDefId) -> Option<Vec<LocalDefId>> {
    // An item without a body has nothing to walk. It is still a dependency
    // of its caller, so it is reported as a reached node; it just does not
    // lead anywhere else. A body-less item is not an unreadable body: there
    // is nothing there to read.
    if !cx.tcx.is_mir_available(def_id.to_def_id()) {
        return Some(Vec::new());
    }
    let body = cx.tcx.mir_drops_elaborated_and_const_checked(def_id);
    if body.is_stolen() {
        // The body was consumed by an earlier pass. Reading it would abort
        // the compiler, and an aborted compiler is worse than a missed edge.
        // A const or static initializer is the one case where the body is
        // recoverable: `mir_for_ctfe` memoizes a readable copy of it.
        return const_init_callees(cx, def_id);
    }
    Some(callees_in(&body.borrow()))
}

/// Returns the local callees of a const or static initializer's body.
///
/// A `const` item and a `static` item have their MIR stolen by
/// `mir_for_ctfe`: the const-evaluation machinery takes the body out of
/// `mir_drops_elaborated_and_const_checked` and keeps its own copy, which
/// the `mir_for_ctfe` query memoizes and hands out as a plain `&Body`. The
/// copy carries the same `Call` terminators, so the edges are the same ones
/// the stolen body would have shown.
///
/// `None` means the body is not a const or static initializer, or it is a
/// *trivial* const with no MIR to speak of. `mir_for_ctfe` aborts the
/// compiler on a non-const item, so the const context is checked before the
/// query is touched.
fn const_init_callees(cx: &LateContext<'_>, def_id: LocalDefId) -> Option<Vec<LocalDefId>> {
    match cx.tcx.hir_body_const_context(def_id) {
        Some(rustc_hir::ConstContext::Const { .. } | rustc_hir::ConstContext::Static(_)) => {}
        _ => return None,
    }
    if cx.tcx.is_trivial_const(def_id) {
        return None;
    }
    Some(callees_in(cx.tcx.mir_for_ctfe(def_id)))
}

/// Returns the local items that a MIR body calls directly.
///
/// A `Call` terminator contributes two kinds of edge. The **callee** is the
/// obvious one: the function the body invokes. The **const operands** are
/// the less obvious one: a call argument that is an unevaluated constant
/// names a `const` or `static` item, and that item's own initializer is
/// part of what the caller drags in. A `types` item that passes
/// `scanner::SOME_CONST` to a function depends on `scanner` through that
/// constant, so the constant's `DefId` is followed as well. The constant's
/// initializer is a body of its own, and the traversal walks it like any
/// other reached node.
fn callees_in(body: &rustc_middle::mir::Body<'_>) -> Vec<LocalDefId> {
    let mut callees = Vec::new();
    for block in body.basic_blocks.iter() {
        let Some(terminator) = &block.terminator else {
            continue;
        };
        let TerminatorKind::Call { func, args, .. } = &terminator.kind else {
            continue;
        };
        if let Some((callee, _)) = func.const_fn_def()
            && let Some(local) = callee.as_local()
        {
            callees.push(local);
        }
        for arg in args.iter() {
            let rustc_middle::mir::Operand::Constant(const_operand) = &arg.node else {
                continue;
            };
            let rustc_middle::mir::Const::Unevaluated(unevaluated, _) = &const_operand.const_
            else {
                continue;
            };
            if let Some(local) = unevaluated.def.as_local() {
                callees.push(local);
            }
        }
    }
    callees
}
