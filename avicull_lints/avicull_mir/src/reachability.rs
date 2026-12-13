//! Intra-crate MIR reachability.
//!
//! The traversal answers one question: starting from a set of root items,
//! which other items of the same crate can the compiler's own control flow
//! reach? It walks the lowered MIR of every visited body and follows the
//! callees of `Call` terminators whose target is a local definition, as
//! well as the local constants that the body names as operands — in a call
//! argument, in an assignment, or in an intrinsic statement.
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
use rustc_middle::mir::{
    Const, NonDivergingIntrinsic, Operand, Rvalue, StatementKind, TerminatorKind,
};

/// Returns every item of the local crate that owns a MIR body.
///
/// This is the root set a whole-crate rule starts from. The filter is
/// `is_mir_available`, so an item without a body of its own — a required
/// trait method, for instance — is not offered as a caller: there is nothing
/// to read and nothing to walk.
pub fn items_with_bodies(cx: &LateContext<'_>) -> impl Iterator<Item = LocalDefId> {
    cx.tcx
        .hir_crate_items(())
        .definitions()
        .filter(|def_id| cx.tcx.is_mir_available(def_id.to_def_id()))
}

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
    let body = body.borrow();
    Some(callees_in(&body))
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
/// `None` means the body is not a const or static initializer, so there is
/// nothing this accessor can read. A *trivial* const is a const whose
/// initializer is a literal: it provably contains no call and no constant
/// read, so it yields an empty callee list rather than an unreadable body.
/// The two verdicts are distinct — an empty list is a readable body that
/// reaches nothing, while `None` is a body whose edges are unknown — and a
/// trivial const must not be reported as unreadable.
fn const_init_callees(cx: &LateContext<'_>, def_id: LocalDefId) -> Option<Vec<LocalDefId>> {
    match cx.tcx.hir_body_const_context(def_id) {
        Some(rustc_hir::ConstContext::Const { .. } | rustc_hir::ConstContext::Static(_)) => {}
        _ => return None,
    }
    if cx.tcx.is_trivial_const(def_id) {
        return Some(Vec::new());
    }
    Some(callees_in(cx.tcx.mir_for_ctfe(def_id)))
}

/// Returns the local items that a MIR body calls directly.
///
/// A body has three kinds of dependency edges, and all three are followed.
///
/// The **call edges** come from the `Call` terminators: the callee is the
/// obvious one — the function the body invokes — and the **const operands**
/// are the less obvious one. A call argument that is an unevaluated constant
/// names a `const` or `static` item, and that item's own initializer is part
/// of what the caller drags in. A `types` item that passes `scanner::SOME_CONST`
/// to a function depends on `scanner` through that constant, so the
/// constant's `DefId` is followed as well.
///
/// The **value edges** come from the `Assign` statements: a body that reads a
/// constant as a plain value — `_0 = const scanner::SCANNER_COUNT;` — never
/// calls into `scanner` at all, and it still depends on `scanner`, because
/// the constant's initializer is part of what the caller drags in.
///
/// The **intrinsic edges** come from the `Intrinsic` statements, which carry
/// operands of their own: `assume` takes one operand and
/// `copy_nonoverlapping` takes three. Those statements are produced by the
/// compiler's `LowerIntrinsics` pass, which runs inside the same MIR the
/// traversal reads, so an `assume` on a `scanner` constant is an operand path
/// into `scanner` exactly like a call argument is.
///
/// `Assign` and `Intrinsic` are the only statement kinds that carry
/// operands: `FakeRead` and `SetDiscriminant` carry a `Place`, and a place
/// names no constant.
fn callees_in<'tcx>(body: &rustc_middle::mir::Body<'tcx>) -> Vec<LocalDefId> {
    let mut callees = Vec::new();
    for block in body.basic_blocks.iter() {
        for statement in block.statements.iter() {
            match &statement.kind {
                StatementKind::Assign(assign) => {
                    let (_, rvalue) = &**assign;
                    for operand in rvalue_operands(rvalue) {
                        push_const_operand(&mut callees, operand);
                    }
                }
                StatementKind::Intrinsic(intrinsic) => {
                    for operand in intrinsic_operands(intrinsic) {
                        push_const_operand(&mut callees, operand);
                    }
                }
                _ => {}
            }
        }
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
            push_const_operand(&mut callees, &arg.node);
        }
    }
    callees
}

/// Returns the operands an intrinsic statement reads.
///
/// `assume` carries the single operand it asserts, and `copy_nonoverlapping`
/// carries the source, the destination and the element count. Both are
/// operands that can name a constant, so both are inspected.
fn intrinsic_operands<'a, 'tcx>(
    intrinsic: &'a NonDivergingIntrinsic<'tcx>,
) -> Vec<&'a Operand<'tcx>> {
    match intrinsic {
        NonDivergingIntrinsic::Assume(operand) => vec![operand],
        NonDivergingIntrinsic::CopyNonOverlapping(copy) => {
            vec![&copy.src, &copy.dst, &copy.count]
        }
    }
}

/// Returns the operands an rvalue reads.
///
/// Every `Rvalue` variant is listed, including the ones that carry no
/// operand, so that a variant added to the compiler's own enum fails to
/// compile here instead of being silently skipped.
///
/// `Rvalue::Repeat`'s second field is the repeat *count*, a `ty::Const`
/// length rather than a dependency: it says how many copies of the operand
/// to make, not which item to depend on, so it is not inspected.
fn rvalue_operands<'a, 'tcx>(rvalue: &'a Rvalue<'tcx>) -> Vec<&'a Operand<'tcx>> {
    match rvalue {
        Rvalue::Use(operand, _) => vec![operand],
        Rvalue::Repeat(operand, _) => vec![operand],
        Rvalue::Cast(_, operand, _) => vec![operand],
        Rvalue::BinaryOp(_, operands) => vec![&operands.0, &operands.1],
        Rvalue::UnaryOp(_, operand) => vec![operand],
        Rvalue::Aggregate(_, operands) => operands.iter().collect(),
        Rvalue::WrapUnsafeBinder(operand, _) => vec![operand],
        Rvalue::Ref(_, _, _) => Vec::new(),
        Rvalue::ThreadLocalRef(_) => Vec::new(),
        Rvalue::RawPtr(_, _) => Vec::new(),
        Rvalue::Discriminant(_) => Vec::new(),
        Rvalue::CopyForDeref(_) => Vec::new(),
        Rvalue::Reborrow(_, _, _) => Vec::new(),
    }
}

/// Adds the local item an operand names, if it names one at all.
///
/// An operand is a dependency only when it is an *unevaluated* constant that
/// names a local item: the constant's initializer is a body of its own, and
/// the traversal walks it like any other reached node. An evaluated constant
/// names a value, not an item, and a constant from another crate is not a
/// dependency on one of this crate's modules.
fn push_const_operand(callees: &mut Vec<LocalDefId>, operand: &Operand<'_>) {
    let Operand::Constant(const_operand) = operand else {
        return;
    };
    let Const::Unevaluated(unevaluated, _) = &const_operand.const_ else {
        return;
    };
    if let Some(local) = unevaluated.def.as_local() {
        callees.push(local);
    }
}
