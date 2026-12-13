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
pub fn reachable(
    cx: &LateContext<'_>,
    roots: impl Iterator<Item = LocalDefId> + Clone,
) -> FxHashSet<LocalDefId> {
    let mut visited: FxHashSet<LocalDefId> = FxHashSet::default();
    let mut worklist: Vec<LocalDefId> = Vec::new();

    for root in roots {
        if visited.insert(root) {
            worklist.push(root);
        }
    }

    while let Some(def_id) = worklist.pop() {
        for callee in callees_of(cx, def_id) {
            if visited.insert(callee) {
                worklist.push(callee);
            }
        }
    }

    visited
}

/// Returns the local items that `def_id`'s MIR body calls directly.
///
/// Only `Call` terminators are followed. A call through a function pointer
/// has no callee `DefId` in the MIR — the operand carries a `fn(..)` type
/// instead of a `FnDef` — so such a call contributes no edge. That is a
/// property of the lowered MIR, not a gap in the traversal: the callee of an
/// indirect call is not statically known, and the rule that uses this
/// traversal is about statically known dependencies.
fn callees_of(cx: &LateContext<'_>, def_id: LocalDefId) -> Vec<LocalDefId> {
    // An item without a body has nothing to walk. It is still a dependency
    // of its caller, so it is reported as a reached node; it just does not
    // lead anywhere else.
    if !cx.tcx.is_mir_available(def_id.to_def_id()) {
        return Vec::new();
    }
    let body = cx.tcx.mir_drops_elaborated_and_const_checked(def_id);
    if body.is_stolen() {
        // The body was consumed by an earlier pass. Reading it would abort
        // the compiler, and an aborted compiler is worse than a missed edge.
        return Vec::new();
    }
    let body = body.borrow();
    let mut callees = Vec::new();
    for block in body.basic_blocks.iter() {
        let Some(terminator) = &block.terminator else {
            continue;
        };
        let TerminatorKind::Call { func, .. } = &terminator.kind else {
            continue;
        };
        let Some((callee, _)) = func.const_fn_def() else {
            continue;
        };
        let Some(local) = callee.as_local() else {
            continue;
        };
        callees.push(local);
    }
    callees
}
