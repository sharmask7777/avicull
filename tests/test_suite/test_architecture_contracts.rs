//! # Architectural Layering & Dependency Contract Tests
//!
//! Enforces clean unidirectional dependency flow across internal modules in `src/`:
//! - Foundational domain types (`src/types.rs`) must be pure leaves and NEVER depend on
//!   higher-level orchestration (`scanner`, `storage`, `organizer`, `catalog`, `db`).
//! - Storage backends (`src/storage/`) must NEVER depend on presentation (`src/catalog/`) or CLI.
//! - Scanners (`src/scanner.rs`, `src/scanner/`) must NEVER depend on presentation (`src/catalog/`).
//! - Machine learning classification (`src/classifier.rs`, `src/burst.rs`) must remain decoupled from presentation.

use std::fs;
use std::path::{Path, PathBuf};

fn parse_crate_imports(file_path: &Path) -> Vec<String> {
    let content = fs::read_to_string(file_path).unwrap_or_default();
    let mut imports = Vec::new();
    let mut in_test_cfg = false;

    for line in content.lines() {
        let trimmed = line.trim();

        // Skip unit test submodules
        if trimmed.starts_with("#[cfg(test)]") {
            in_test_cfg = true;
            continue;
        }
        if in_test_cfg && trimmed.starts_with("mod tests") {
            break;
        }

        // Handle `use crate::...` and `pub use crate::...`
        let search_prefix = if let Some(after) = trimmed.strip_prefix("pub use crate::") {
            Some(after)
        } else {
            trimmed.strip_prefix("use crate::")
        };

        if let Some(after_crate) = search_prefix {
            // Strip group delimiters like `{` or `}`
            let cleaned = after_crate.trim_start_matches('{');
            let tokens = cleaned.split([';', ' ']).next().unwrap_or("");
            for part in tokens.split(',') {
                let token = part
                    .split(':')
                    .next()
                    .unwrap_or("")
                    .trim_matches(|c: char| c.is_whitespace() || c == '{' || c == '}');
                if !token.is_empty() {
                    imports.push(token.to_string());
                }
            }
        }
    }
    imports
}

#[test]
fn test_types_module_is_pure_leaf() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let types_path = manifest_dir.join("src/types.rs");
    let imports = parse_crate_imports(&types_path);

    // types.rs must never import higher-level subsystem crates
    let forbidden = [
        "scanner",
        "storage",
        "organizer",
        "catalog",
        "db",
        "geo",
        "cli",
    ];
    for imp in &imports {
        assert!(
            !forbidden.contains(&imp.as_str()),
            "Architecture contract violated: src/types.rs must not depend on '{}'",
            imp
        );
    }
}

#[test]
fn test_storage_does_not_depend_on_catalog_or_cli() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let storage_dir = manifest_dir.join("src/storage");
    let storage_file = manifest_dir.join("src/storage.rs");

    let mut files = Vec::new();
    if storage_file.exists() {
        files.push(storage_file);
    }
    if storage_dir.exists() {
        if let Ok(entries) = fs::read_dir(storage_dir) {
            for entry in entries.flatten() {
                if entry.path().extension().and_then(|s| s.to_str()) == Some("rs") {
                    files.push(entry.path());
                }
            }
        }
    }

    let forbidden = ["catalog", "cli"];
    for f in files {
        let imports = parse_crate_imports(&f);
        for imp in &imports {
            assert!(
                !forbidden.contains(&imp.as_str()),
                "Architecture contract violated: {} must not depend on '{}'",
                f.display(),
                imp
            );
        }
    }
}

#[test]
fn test_classification_and_burst_and_scanner_do_not_depend_on_catalog() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let modules = [
        "classifier.rs",
        "burst.rs",
        "geo.rs",
        "db.rs",
        "scanner.rs",
        "scanner/probe.rs",
    ];
    for module_rel in &modules {
        let module_path = manifest_dir.join("src").join(module_rel);
        if module_path.exists() {
            let imports = parse_crate_imports(&module_path);
            assert!(
                !imports.iter().any(|i| i == "catalog"),
                "Architecture contract violated: src/{} must not depend on catalog",
                module_rel
            );
        }
    }
}

#[test]
fn test_organizer_does_not_depend_on_cli() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let organizer_dir = manifest_dir.join("src/organizer");
    let organizer_file = manifest_dir.join("src/organizer.rs");

    let mut files = Vec::new();
    if organizer_file.exists() {
        files.push(organizer_file);
    }
    if organizer_dir.exists() {
        if let Ok(entries) = fs::read_dir(organizer_dir) {
            for entry in entries.flatten() {
                if entry.path().extension().and_then(|s| s.to_str()) == Some("rs") {
                    files.push(entry.path());
                }
            }
        }
    }

    for f in files {
        let imports = parse_crate_imports(&f);
        assert!(
            !imports.iter().any(|i| i == "cli"),
            "Architecture contract violated: {} must not depend on cli (driving adapter)",
            f.display()
        );
    }
}

#[test]
fn test_subsystems_do_not_depend_on_orchestration_or_cli() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let subsystems = [
        "types.rs",
        "db.rs",
        "geo.rs",
        "classifier.rs",
        "burst.rs",
        "scanner.rs",
        "scanner/probe.rs",
        "location/mod.rs",
        "location/parser.rs",
        "location/resolver.rs",
    ];
    let forbidden = ["organizer", "catalog", "cli"];

    for sub in &subsystems {
        let path = manifest_dir.join("src").join(sub);
        if path.exists() {
            let imports = parse_crate_imports(&path);
            for imp in &imports {
                assert!(
                    !forbidden.contains(&imp.as_str()),
                    "Architecture contract violated: src/{} must not depend on '{}'",
                    sub,
                    imp
                );
            }
        }
    }
}

#[test]
fn test_organizer_uses_is_human_reviewed_instead_of_raw_is_user_override() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let organizer_dir = manifest_dir.join("src").join("organizer");
    let entries = std::fs::read_dir(&organizer_dir).expect("read src/organizer");

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let content = std::fs::read_to_string(&path).expect("read organizer file");
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            if let Some(pos) = trimmed.find(".is_user_override") {
                let after = trimmed[pos + ".is_user_override".len()..].trim_start();
                let is_assignment = after.starts_with('=') && !after.starts_with("==");
                assert!(
                    is_assignment,
                    "Architecture contract violated: {}:{} reads raw `.is_user_override` (`{}`). Use `BundleDecision::is_human_reviewed()` instead.",
                    path.display(),
                    idx + 1,
                    trimmed
                );
            }
        }
    }
}
