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
//! Those tests compared *imports*, which is what a direct call out of a module
//! is: an item that calls into another module names it. The table therefore
//! belongs to a rule over direct edges, not over transitive reachability, and
//! it grants nothing the four tests did not require. The direction matters:
//! `types` is not in any forbidden list, because every subsystem is supposed
//! to depend on it.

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
    use super::forbidden_for;

    #[test]
    fn storage_forbids_presentation_orchestration_and_cli() {
        assert_eq!(
            forbidden_for("storage"),
            Some(["catalog", "organizer", "cli"].as_slice())
        );
    }

    #[test]
    fn organizer_forbids_only_the_cli() {
        assert_eq!(forbidden_for("organizer"), Some(["cli"].as_slice()));
    }

    #[test]
    fn every_subsystem_forbids_orchestration_presentation_and_cli() {
        for module in [
            "burst",
            "classifier",
            "dataset",
            "db",
            "detector",
            "geo",
            "location",
            "manifest",
            "scanner",
            "types",
            "update",
        ] {
            assert_eq!(
                forbidden_for(module),
                Some(["organizer", "catalog", "cli"].as_slice()),
                "`{module}` must forbid the orchestration layer, the presentation layer and the cli"
            );
        }
    }

    #[test]
    fn a_module_the_table_places_nowhere_forbids_nothing() {
        assert_eq!(forbidden_for("catalog"), None);
        assert_eq!(forbidden_for("cli"), None);
        assert_eq!(forbidden_for("helpers"), None);
    }

    #[test]
    fn no_module_forbids_depending_on_types() {
        for (caller, forbidden) in super::DENY {
            assert!(
                !forbidden.contains(&"types"),
                "`{caller}` must be allowed to depend on `types`, which every subsystem reads"
            );
        }
    }
}
