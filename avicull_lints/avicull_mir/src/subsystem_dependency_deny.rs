//! `subsystem_dependency_deny`: a subsystem must not call into the layers
//! above it.
//!
//! The crate is layered. `types` is the shared vocabulary, the subsystems
//! (`scanner`, `storage`, `db`, `classifier`, …) build on it, `organizer`
//! drives them, `catalog` presents them and `cli` runs the lot. A call from a
//! lower layer into a higher one turns the dependency graph into a cycle, and
//! a cycle between two modules cannot be broken without untangling them both.
//!
//! The rule is an **edge** rule, not a reachability rule. It reads the direct
//! callees of every item and reports the call that crosses a forbidden layer
//! boundary, naming both ends. An indirect path is not reported: `scanner`
//! calling `storage` which calls `catalog` is a `storage` → `catalog`
//! violation, not a `scanner` → `catalog` one, because the fix belongs at the
//! edge that is actually illegal. The retired source-text tests compared
//! *imports* — the first segment of every `use crate::…` in a module — and a
//! call is a strict subset of them: a `storage` item that imported `catalog`
//! only for a type in a signature or a field violated the old test and is not
//! an edge here.

use rustc_hir::def_id::LocalDefId;
use rustc_lint::{LateContext, LateLintPass, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};

use crate::{deny, modules, reachability, scope};

declare_lint! {
    /// ### What it does
    /// Requires that a subsystem item never calls into a layer the subsystem
    /// sits below: `organizer`, `catalog` or `cli` for the subsystems,
    /// `catalog`, `organizer` or `cli` for `storage`, and `cli` for
    /// `organizer`.
    ///
    /// The check is on the **direct** call edges of the crate's MIR, so the
    /// diagnostic names the caller and the callee rather than a transitive
    /// path. An edge that leaves the crate — `std`, `serde`, a third-party
    /// dependency — is not an edge between two of this crate's modules and is
    /// not reported.
    ///
    /// ### Why is this bad?
    /// The modules are layered: `types` is the shared vocabulary, the
    /// subsystems build on it, `organizer` drives the subsystems, `catalog`
    /// presents their output and `cli` runs the whole program. A call from a
    /// lower layer into a higher one creates a cycle, and a cycle between two
    /// modules cannot be broken by moving a single function: both ends have to
    /// be untangled first.
    ///
    /// ### Example
    /// ```ignore
    /// // src/storage/mod.rs
    /// pub fn load(path: &Path) -> Result<Bundle> {
    ///     catalog::render(path) // `storage` must not depend on `catalog`
    /// }
    /// ```
    pub SUBSYSTEM_DEPENDENCY_DENY,
    Deny,
    "a module must not call into the layers the subsystem table forbids"
}

declare_lint! {
    /// ### What it does
    /// Fails the build when the `subsystem_dependency_deny` verdict could not be
    /// completed because the rule could not read some MIR bodies.
    ///
    /// ### Why is this bad?
    /// An architecture guardrail that cannot read a body silently drops every
    /// edge through that body, so a clean verdict then means "no forbidden
    /// edge was *found*" rather than "no forbidden edge exists". This lint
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
    /// error: `subsystem_dependency_deny` could not read 1 MIR body; its verdict is incomplete
    /// ```
    pub SUBSYSTEM_DEPENDENCY_DENY_INCOMPLETE,
    Deny,
    "`subsystem_dependency_deny` could not read some MIR bodies, so its verdict is incomplete"
}

pub fn register(store: &mut LintStore) {
    store.register_lints(&[
        SUBSYSTEM_DEPENDENCY_DENY,
        SUBSYSTEM_DEPENDENCY_DENY_INCOMPLETE,
    ]);
    store.register_late_lint_pass(Box::new(|_| Box::new(SubsystemDependencyDeny)));
}

#[derive(Default)]
pub struct SubsystemDependencyDeny;

impl_lint_pass!(SubsystemDependencyDeny => [
    SUBSYSTEM_DEPENDENCY_DENY,
    SUBSYSTEM_DEPENDENCY_DENY_INCOMPLETE
]);

/// One forbidden call edge: an item of the caller module calls into the
/// callee module.
struct Violation {
    caller_id: LocalDefId,
    caller_module: &'static str,
    callee_id: LocalDefId,
    callee_module: &'static str,
}

impl<'tcx> LateLintPass<'tcx> for SubsystemDependencyDeny {
    fn check_crate(&mut self, cx: &LateContext<'tcx>) {
        if !scope::in_scope(cx) {
            return;
        }

        let mut violations: Vec<Violation> = Vec::new();
        let mut unreadable: usize = 0;

        for caller_id in reachability::items_with_bodies(cx) {
            // Only a module with a row in the table can commit a violation,
            // and an item outside every known module — a crate-root item,
            // say — belongs to no layer at all.
            let Some(caller_module) = modules::module_of(cx, caller_id) else {
                continue;
            };
            let Some(forbidden) = deny::forbidden_for(caller_module) else {
                continue;
            };
            // A body that could not be read has unknown edges. Counting it
            // keeps the clean verdict honest instead of letting it mean "no
            // edge was found among the bodies that could be read".
            let Some(callees) = reachability::direct_callees(cx, caller_id) else {
                unreadable += 1;
                continue;
            };

            // One entry per offending module, so an item that calls three
            // functions of `catalog` is reported once. The first callee of
            // the module names the edge in the diagnostic.
            let mut offending: Vec<(LocalDefId, &'static str)> = Vec::new();
            for callee_id in callees {
                let Some(callee_module) = modules::module_of(cx, callee_id) else {
                    continue;
                };
                if !forbidden.contains(&callee_module) {
                    continue;
                }
                if offending
                    .iter()
                    .any(|(_, reported)| *reported == callee_module)
                {
                    continue;
                }
                offending.push((callee_id, callee_module));
            }
            offending.sort_unstable_by_key(|(_, callee_module)| *callee_module);

            for (callee_id, callee_module) in offending {
                violations.push(Violation {
                    caller_id,
                    caller_module,
                    callee_id,
                    callee_module,
                });
            }
        }

        // Reading the crate visits the items in definition order, but the
        // order a reader meets them in is source order.
        violations.sort_by_key(|violation| cx.tcx.def_span(violation.caller_id).lo());

        for violation in violations {
            let caller_path = cx.tcx.def_path_str(violation.caller_id);
            let callee_path = cx.tcx.def_path_str(violation.callee_id);
            clippy_utils::diagnostics::span_lint_and_then(
                cx,
                SUBSYSTEM_DEPENDENCY_DENY,
                cx.tcx.def_span(violation.caller_id),
                format!(
                    "`{}` must not depend on `{}`",
                    violation.caller_module, violation.callee_module
                ),
                |diag| {
                    diag.help(format!(
                        "`{caller_path}` calls `{callee_path}`; move the `{}` dependency \
                         out of `{}`",
                        violation.callee_module, violation.caller_module
                    ));
                },
            );
        }

        if let Some(message) = incomplete_message(unreadable) {
            clippy_utils::diagnostics::span_lint_and_then(
                cx,
                SUBSYSTEM_DEPENDENCY_DENY_INCOMPLETE,
                rustc_span::DUMMY_SP,
                message,
                |diag| {
                    diag.help(
                        "the rule could not read every caller body, so it cannot rule out \
                         a forbidden edge through the unread ones",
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
    let bodies: &'static str = if unreadable == 1 { "body" } else { "bodies" };
    Some(format!(
        "`subsystem_dependency_deny` could not read {unreadable} MIR {bodies}; \
         its verdict is incomplete"
    ))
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
