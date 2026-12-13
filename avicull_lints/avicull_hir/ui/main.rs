//! Scenarios exercised by `is_user_reviewed_contract` and
//! `sentinel_literal`.
//!
//! The fixture holds both sides of each rule in one crate: reads of the raw
//! `BundleDecision::is_user_override` field outside the `types` module, which
//! must fire, and every case that must stay silent — the field read inside
//! `types`, a direct assignment to it, and an assignment reached through a
//! `&mut` borrow.
//!
//! The write cases sit outside `types` on purpose: were they only inside
//! `types`, the module exemption alone would explain their silence and the
//! read/write distinction would be untested.
//!
//! A type with the same shape but no relation to the fixture's `types` module
//! guards the attribution: the rule names the type, not the field spelling.

mod types {
    /// Must not fire: `types` owns the sentinel const.
    pub const DEFAULT_OUTPUT_DIR: &str = "birds_hierarchy";

    /// The fixture's stand-in for `avicull::types::BundleDecision`.
    pub struct BundleDecision {
        pub is_user_override: bool,
        pub review_state: u8,
    }

    impl BundleDecision {
        /// Must not fire: the accessor is defined in `types`.
        pub fn has_user_override(&self) -> bool {
            self.is_user_override
        }

        /// Must not fire: `types` owns the field, and this is a write.
        pub fn set_override(&mut self) {
            self.is_user_override = true;
        }
    }

    /// Must not fire: `types` is an allowed module for sentinel literals.
    pub fn library_dir() -> &'static str {
        "vacation.photoslibrary"
    }
}

mod scanner {
    /// Must not fire: `scanner` is an allowed module for sentinel literals.
    pub fn hierarchy_dir() -> &'static str {
        "birds_hierarchy"
    }

    /// Must not fire: `scanner` is an allowed module for sentinel literals.
    pub fn library_dir() -> &'static str {
        "vacation.photoslibrary"
    }
}

mod location {
    /// Must not fire: `location` is an allowed module for sentinel literals.
    pub fn hierarchy_dir() -> &'static str {
        "birds_hierarchy"
    }

    /// Must not fire: `location` is an allowed module for sentinel literals.
    pub fn library_dir() -> &'static str {
        "vacation.photoslibrary"
    }
}

mod organizer {
    /// Must fire: a sentinel literal outside the allowed modules.
    pub fn hierarchy_dir() -> &'static str {
        "birds_hierarchy"
    }

    /// Must fire: a `.photoslibrary` suffix outside the allowed modules.
    pub fn library_dir() -> &'static str {
        "vacation.photoslibrary"
    }

    /// Must not fire: referencing the const owned by `types` is not a literal.
    pub fn default_dir() -> &'static str {
        crate::types::DEFAULT_OUTPUT_DIR
    }

    /// Must not fire: the sentinel is only a substring of this literal.
    pub fn backup_name() -> &'static str {
        "my_birds_hierarchy_backup"
    }
}

use crate::types::BundleDecision;

/// Must fire: a raw read outside `types`, the shape of the SQLite persistence
/// path that should call `has_user_override()` instead.
fn persist(d: &BundleDecision) -> i32 {
    i32::from(d.is_user_override)
}

/// Must not fire: the accessor is the sanctioned way to read the flag.
fn decision(d: &BundleDecision) -> bool {
    d.has_user_override()
}

/// Must not fire: the field is the left-hand side of an assignment, so this is
/// a write and not a read.
fn reset(d: &mut BundleDecision) {
    d.is_user_override = false;
}

/// Must not fire: the assignment reaches the field through a `&mut` borrow, so
/// this is a write too. The `*&mut` spelling is the only way to put a `&mut`
/// borrow on the left-hand side of an assignment, which is the shape the rule
/// has to exempt.
#[allow(clippy::deref_addrof)]
fn borrow_then_write(d: &mut BundleDecision) {
    *&mut d.is_user_override = true;
}

/// Must not fire: the field belongs to another type with the same field name.
struct OtherDecision {
    is_user_override: bool,
}

fn unrelated(other: &OtherDecision) -> bool {
    other.is_user_override
}

fn main() {
    let mut d = BundleDecision {
        is_user_override: false,
        review_state: 0,
    };
    let _ = types::BundleDecision::has_user_override(&d);
    types::BundleDecision::set_override(&mut d);
    let _ = persist(&d);
    let _ = decision(&d);
    reset(&mut d);
    borrow_then_write(&mut d);
    let _ = d.review_state;
    let _ = unrelated(&OtherDecision {
        is_user_override: false,
    });
    let _ = types::DEFAULT_OUTPUT_DIR;
    let _ = types::library_dir();
    let _ = scanner::hierarchy_dir();
    let _ = scanner::library_dir();
    let _ = location::hierarchy_dir();
    let _ = location::library_dir();
    let _ = organizer::hierarchy_dir();
    let _ = organizer::library_dir();
    let _ = organizer::default_dir();
    let _ = organizer::backup_name();
}
