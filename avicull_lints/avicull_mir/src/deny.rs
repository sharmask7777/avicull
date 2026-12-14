//! The subsystem dependency table.
//!
//! Each row says which top-level modules the caller module must never call
//! into. The rows are the exact union of what the retired source-text tests
//! asserted by scanning `use crate::…` statements in `src/`:
//!
//! * `test_storage_does_not_depend_on_catalog_or_cli` — `storage` must not
//!   depend on `catalog`, `organizer` or `cli`.
//! * `test_organizer_does_not_depend_on_cli` — `organizer` must not depend on
//!   the driving adapter.
//! * `test_classification_and_burst_and_scanner_do_not_depend_on_catalog` and
//!   `test_subsystems_do_not_depend_on_orchestration_or_cli` — the
//!   subsystems must not depend on the orchestration layer, the presentation
//!   layer or the CLI.
//!
//! Those tests compared *imports*: their parser took the first segment of
//! every `use crate::…` in the module. The rule compares *calls*, which are a
//! strict subset of those imports — an item that calls into another module
//! names it — so a `storage` item that imports `catalog` only for a type
//! (`use crate::catalog::CatalogItem;` in a signature, a struct field or a
//! return type) was a hard failure under the retired scan and produces no
//! edge here. The table therefore belongs to a rule over direct edges, not
//! over transitive reachability. The direction matters: `types` is not in any
//! forbidden list, because every subsystem is supposed to depend on it.

/// The forbidden set shared by every subsystem row: the orchestration layer,
/// the presentation layer and the CLI.
const ORCHESTRATION: &[&str] = &["organizer", "catalog", "cli"];

/// Maps a caller module to the modules it must never call into.
///
/// A module with no row is a module the table places nowhere in the layer
/// order, so no call out of it is reported.
pub const DENY: &[(&str, &[&str])] = &[
    ("burst", ORCHESTRATION),
    ("classifier", ORCHESTRATION),
    ("dataset", ORCHESTRATION),
    ("db", ORCHESTRATION),
    ("detector", ORCHESTRATION),
    ("geo", ORCHESTRATION),
    ("location", ORCHESTRATION),
    ("manifest", ORCHESTRATION),
    ("organizer", &["cli"]),
    ("scanner", ORCHESTRATION),
    ("storage", &["catalog", "organizer", "cli"]),
    ("types", ORCHESTRATION),
    ("update", ORCHESTRATION),
];

/// Returns the modules that `caller` must not call into.
///
/// `None` means the table has no row for the module: it is not a module the
/// rule reasons about, so nothing it calls out of is reported.
pub fn forbidden_for(caller: &str) -> Option<&'static [&'static str]> {
    DENY.iter()
        .find(|(module, _)| *module == caller)
        .map(|(_, forbidden)| *forbidden)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{DENY, forbidden_for};

    /// The rows that are not the shared orchestration triple: `organizer`
    /// forbids only the CLI, and `storage` spells the triple out. The
    /// comparison is set-based, so `storage`'s row would pass the triple loop
    /// anyway; it is excluded only because it is written out by hand.
    const EXCEPTIONS: [&str; 2] = ["organizer", "storage"];

    fn as_set(modules: &[&'static str]) -> BTreeSet<&'static str> {
        modules.iter().copied().collect()
    }

    fn orchestration() -> BTreeSet<&'static str> {
        BTreeSet::from(["organizer", "catalog", "cli"])
    }

    #[test]
    fn the_table_holds_exactly_one_row_per_retired_scan_module() {
        assert_eq!(
            DENY.len(),
            13,
            "the table must hold one row per module the retired scans covered, got {:?}",
            DENY.iter().map(|(caller, _)| *caller).collect::<Vec<_>>()
        );
        let callers: BTreeSet<&str> = DENY.iter().map(|(caller, _)| *caller).collect();
        assert_eq!(
            callers.len(),
            DENY.len(),
            "two rows for the same caller would make one of them unreachable"
        );
    }

    #[test]
    fn every_row_but_storage_and_organizer_forbids_the_orchestration_triple() {
        for (caller, forbidden) in DENY {
            if EXCEPTIONS.contains(caller) {
                continue;
            }
            assert_eq!(
                as_set(forbidden),
                orchestration(),
                "`{caller}` must forbid exactly the orchestration layer, the presentation \
                 layer and the cli"
            );
        }
    }

    #[test]
    fn storage_forbids_presentation_orchestration_and_cli() {
        let storage = forbidden_for("storage").expect("`storage` must have a row");
        assert_eq!(as_set(storage), orchestration());
    }

    #[test]
    fn organizer_forbids_only_the_cli() {
        let organizer = forbidden_for("organizer").expect("`organizer` must have a row");
        assert_eq!(as_set(organizer), BTreeSet::from(["cli"]));
    }

    #[test]
    fn a_module_the_table_places_nowhere_forbids_nothing() {
        assert_eq!(forbidden_for("catalog"), None);
        assert_eq!(forbidden_for("cli"), None);
        assert_eq!(forbidden_for("helpers"), None);
    }

    #[test]
    fn no_module_forbids_depending_on_types() {
        for (caller, forbidden) in DENY {
            assert!(
                !forbidden.contains(&"types"),
                "`{caller}` must be allowed to depend on `types`, which every subsystem reads"
            );
        }
    }
}
