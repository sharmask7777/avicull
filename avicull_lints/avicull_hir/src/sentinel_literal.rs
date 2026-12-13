//! `sentinel_literal`: directory sentinel names are spelled once, as consts
//! in the modules that own them, and referenced everywhere else.
//!
//! The traversal and output-directory names (`birds_hierarchy`,
//! `avicull_catalog_files`, `.avicull`, `@eaDir`, `*.photoslibrary`) are
//! contracts between modules: the scanner skips them, the organizer writes
//! into them, and the catalog renders around them. Spelling one as a literal
//! at a use site duplicates the contract, so a rename has to find every
//! copy. The literals therefore belong with their owners in the allowed
//! modules, and every other module references the const instead.

use rustc_ast::ast::LitKind;
use rustc_hir::{HirId, Lit};
use rustc_lint::{LateContext, LateLintPass, LintStore};
use rustc_session::{declare_lint, impl_lint_pass};

use crate::scope;

/// The top-level modules allowed to spell a sentinel as a literal.
///
/// `types` owns the directory-name consts, and it is the only place a sentinel
/// is defined rather than referenced: `scanner`'s skip predicate and
/// `location`'s noise-token list now reference those consts, so neither needs
/// an allowance. Attribution is by top-level module, matching
/// `is_user_reviewed_contract`: the first segment of the owner's definition
/// path.
pub const ALLOWED_MODULES: &[&str] = &["types"];

/// Directory sentinel names matched by exact equality.
const SENTINELS: &[&str] = &[
    "birds_hierarchy",
    "avicull_catalog_files",
    ".avicull",
    "@eaDir",
];

/// Suffix matched by `ends_with`: a library bundle name is per-trip data,
/// so the sentinel is the suffix rather than any one literal.
const PHOTOS_LIBRARY_SUFFIX: &str = ".photoslibrary";

declare_lint! {
    /// ### What it does
    /// Requires that a sentinel directory name is spelled as a string
    /// literal only inside the sentinel module. The exact
    /// sentinels are `birds_hierarchy`, `avicull_catalog_files`, `.avicull`
    /// and `@eaDir`; any literal ending in `.photoslibrary` is also a
    /// sentinel. Everywhere else the sentinel must be referenced through a
    /// const owned by `types`.
    ///
    /// Only `LitKind::Str` literals are matched, comparing the whole value:
    /// a const reference is not a literal and stays silent, and a longer
    /// string that merely contains a sentinel as a substring stays silent.
    ///
    /// ### Why is this bad?
    /// These names are contracts between the scanner, the organizer, and
    /// the catalog. A literal at a use site is a second copy of the
    /// contract, so renaming or extending a sentinel has to find every
    /// spelling; a missed copy quietly stops skipping, writing, or
    /// rendering the directory the rest of the crate moved.
    ///
    /// ### Example
    /// ```ignore
    /// // src/organizer/engine.rs
    /// path.join("avicull_catalog_files") // use the const from `types`
    /// ```
    ///
    /// ### Known problems
    /// Only a single `LitKind::Str` whose whole value is a sentinel is
    /// reported: a value assembled from fragments, or spelled as a byte
    /// string, is not. Pattern literals go through the same `check_lit`
    /// path as expressions.
    pub SENTINEL_LITERAL,
    Deny,
    "sentinel literal spelled outside the sentinel module"
}

pub fn register(store: &mut LintStore) {
    store.register_lints(&[SENTINEL_LITERAL]);
    store.register_late_lint_pass(Box::new(|_| Box::new(SentinelLiteral)));
}

#[derive(Default)]
pub struct SentinelLiteral;

impl_lint_pass!(SentinelLiteral => [SENTINEL_LITERAL]);

impl<'tcx> LateLintPass<'tcx> for SentinelLiteral {
    fn check_lit(
        &mut self,
        cx: &LateContext<'tcx>,
        hir_id: HirId,
        lit: Lit,
        _is_negated_pat: bool,
    ) {
        if !scope::in_scope(cx) {
            return;
        }
        let LitKind::Str(value, _) = lit.node else {
            return;
        };
        let value = value.as_str();
        if !is_sentinel(value) || is_in_allowed_module(cx, hir_id) {
            return;
        }

        clippy_utils::diagnostics::span_lint_and_then(
            cx,
            SENTINEL_LITERAL,
            lit.span,
            // Built from the table so the diagnostic cannot drift from the
            // modules the rule actually allows.
            format!(
                "sentinel `{value}` must come from the `{}` module",
                ALLOWED_MODULES.join("` or `")
            ),
            |diag| {
                diag.help(
                    "define the sentinel once as a const in the sentinel module \
                     and reference that const",
                );
            },
        );
    }
}

/// Returns `true` when the item that owns the literal is defined in an
/// sentinel module.
///
/// The module is derived from the owner's definition path, never from the
/// span's file: a local item's definition path starts with its top-level
/// module, so the first segment is the module.
fn is_in_allowed_module(cx: &LateContext<'_>, hir_id: HirId) -> bool {
    let owner = cx.tcx.hir_enclosing_body_owner(hir_id);
    cx.tcx
        .def_path_str(owner)
        .split("::")
        .next()
        .is_some_and(is_allowed_module)
}

/// Returns `true` when `module` may spell sentinel literals.
fn is_allowed_module(module: &str) -> bool {
    ALLOWED_MODULES.contains(&module)
}

/// Returns `true` when `value` is a sentinel: an exact directory sentinel,
/// or any name ending in `.photoslibrary`.
fn is_sentinel(value: &str) -> bool {
    SENTINELS.contains(&value) || value.ends_with(PHOTOS_LIBRARY_SUFFIX)
}

#[cfg(test)]
mod tests {
    use super::{ALLOWED_MODULES, is_allowed_module, is_sentinel};

    #[test]
    fn only_the_sentinel_module_may_spell_a_sentinel() {
        assert_eq!(ALLOWED_MODULES, &["types"]);
        for module in ["scanner", "location", "organizer"] {
            assert!(
                !is_allowed_module(module),
                "`{module}` must not spell a sentinel literal"
            );
        }
        assert!(
            !is_allowed_module("organizer"),
            "a module with no row in the table must not be allowed"
        );
    }

    #[test]
    fn only_exact_sentinels_and_photoslibrary_names_are_sentinels() {
        for value in [
            "birds_hierarchy",
            "avicull_catalog_files",
            ".avicull",
            "@eaDir",
        ] {
            assert!(is_sentinel(value), "`{value}` must be a sentinel");
        }
        assert!(is_sentinel("vacation.photoslibrary"));
        assert!(!is_sentinel("my_birds_hierarchy_backup"));
        assert!(!is_sentinel("photoslibrary"));
        assert!(!is_sentinel("catalog.html"));
    }
}
