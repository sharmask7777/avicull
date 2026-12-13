//! Attribution of an item to one of the crate's top-level modules.
//!
//! Both architecture rules compare module *names*: `types_is_pure_leaf` asks
//! whether `types` reaches a forbidden module, and `subsystem_dependency_deny`
//! asks whether a call crosses a forbidden edge. The extraction and the name
//! table therefore live here once, so the two rules cannot disagree about
//! which module an item belongs to.

use rustc_hir::def_id::LocalDefId;
use rustc_lint::LateContext;

/// Every top-level module the dependency tables reason about.
///
/// The table is the single source of truth for what a module is called, so a
/// name that is not in it is not a module either rule reasons about. The
/// comparison is on the name, not on a path prefix, so `cli_runtime` is not
/// `cli`.
pub const KNOWN_MODULES: &[&str] = &[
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
    "types",
    "update",
];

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
pub fn module_of(cx: &LateContext<'_>, def_id: LocalDefId) -> Option<&'static str> {
    let path = cx.tcx.def_path_str(def_id);
    let mut segments = path.split("::");
    // The definition path is `<module path>::<item>`, so the first segment
    // names the top-level module.
    let top_level = segments.next()?;
    // A single-segment path is a crate-root item: it has no module path at
    // all, so it belongs to no module and the rules do not reason about it.
    // The check is spelled out rather than folded into a `?` so that the
    // crate-root case is visible at the call site.
    #[allow(clippy::question_mark)]
    if segments.next().is_none() {
        return None;
    }
    known_module(top_level)
}

/// Returns the module name if the rules know it.
///
/// The comparison is on the name, not on a path prefix, so `cli_runtime` is
/// not `cli`.
pub fn known_module(name: &str) -> Option<&'static str> {
    KNOWN_MODULES.iter().copied().find(|module| *module == name)
}

#[cfg(test)]
mod tests {
    use super::known_module;

    #[test]
    fn a_known_module_is_its_own_name() {
        assert_eq!(known_module("storage"), Some("storage"));
        assert_eq!(known_module("types"), Some("types"));
    }

    #[test]
    fn an_unknown_name_is_not_a_module() {
        assert_eq!(known_module("cli_runtime"), None);
        assert_eq!(known_module("helpers"), None);
        assert_eq!(known_module(""), None);
    }

    /// Both rule tables are looked up through [`known_module`]: an item is
    /// only attributed to a module in [`super::KNOWN_MODULES`], and a callee
    /// whose module is unknown is dropped. A name that a rule table mentions
    /// but the module table does not would therefore disable that part of the
    /// rule silently.
    #[test]
    fn every_name_in_a_rule_table_is_a_known_module() {
        for forbidden in crate::types_is_pure_leaf::FORBIDDEN_MODULES {
            assert!(
                known_module(forbidden).is_some(),
                "`types_is_pure_leaf` forbids `{forbidden}`, which is not in `KNOWN_MODULES`, \
                 so no item would ever be attributed to it"
            );
        }
        for (caller, forbidden) in crate::deny::DENY {
            assert!(
                known_module(caller).is_some(),
                "`{caller}` has a `deny::DENY` row but is not in `KNOWN_MODULES`, so no item \
                 would ever be attributed to it"
            );
            for callee in *forbidden {
                assert!(
                    known_module(callee).is_some(),
                    "`{caller}` forbids `{callee}`, which is not in `KNOWN_MODULES`, so a call \
                     into that module would never be reported"
                );
            }
        }
    }
}
