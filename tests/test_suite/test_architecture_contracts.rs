//! # Architectural Layering & Dependency Contract Tests
//!
//! Enforces clean unidirectional dependency flow across internal modules in `src/`:
//! - Foundational domain types (`src/types.rs`) must be pure leaves and NEVER depend on
//!   higher-level orchestration (`scanner`, `storage`, `organizer`, `catalog`, `db`).
//! - Storage backends (`src/storage/`) must NEVER depend on presentation (`src/catalog/`) or CLI.
//! - Scanners (`src/scanner.rs`, `src/scanner/`) must NEVER depend on presentation (`src/catalog/`).
//! - Machine learning classification (`src/classifier.rs`, `src/burst.rs`) must remain decoupled from presentation.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Strips `//` line comments and double-quoted string literal contents from a Rust source line.
fn strip_comments_and_strings(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.char_indices().peekable();
    let mut in_string = false;
    let mut escape = false;

    while let Some((_, ch)) = chars.next() {
        if in_string {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
                out.push('"');
            }
            continue;
        }
        if ch == '/' && chars.peek().is_some_and(|(_, next)| *next == '/') {
            break;
        }
        if ch == '"' {
            in_string = true;
            out.push('"');
            continue;
        }
        out.push(ch);
    }
    out
}

/// Extracts top-level crate submodule names from a `crate::...` path or brace group.
fn extract_modules_after_crate(after_crate: &str, out: &mut BTreeSet<String>) {
    let trimmed = after_crate.trim();
    if let Some(inner) = trimmed.strip_prefix('{') {
        let mut depth = 1usize;
        let mut current = String::new();
        for ch in inner.chars() {
            match ch {
                '{' => {
                    if depth == 1 {
                        let ident = current
                            .split("::")
                            .next()
                            .unwrap_or("")
                            .trim()
                            .trim_end_matches(';');
                        if !ident.is_empty()
                            && ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        {
                            out.insert(ident.to_string());
                        }
                    }
                    depth += 1;
                    current.push(ch);
                }
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let ident = current.split("::").next().unwrap_or("").trim();
                        if !ident.is_empty()
                            && ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        {
                            out.insert(ident.to_string());
                        }
                        break;
                    }
                    current.push(ch);
                }
                ',' if depth == 1 => {
                    let ident = current.split("::").next().unwrap_or("").trim();
                    if !ident.is_empty()
                        && ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        out.insert(ident.to_string());
                    }
                    current.clear();
                }
                _ => current.push(ch),
            }
        }
    } else {
        let ident: String = trimmed
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !ident.is_empty() {
            out.insert(ident);
        }
    }
}

fn parse_crate_imports_from_str(content: &str) -> Vec<String> {
    let mut imports = BTreeSet::new();
    let mut in_test_cfg = false;
    let mut pending_use: Option<String> = None;

    for raw_line in content.lines() {
        let line = strip_comments_and_strings(raw_line);
        let trimmed = line.trim();

        // Skip unit test submodules
        if trimmed.starts_with("#[cfg(test)]") {
            in_test_cfg = true;
            continue;
        }
        if in_test_cfg && trimmed.starts_with("mod tests") {
            break;
        }
        if trimmed.is_empty() {
            continue;
        }

        if let Some(ref mut buf) = pending_use {
            buf.push(' ');
            buf.push_str(trimmed);
            if trimmed.contains(';') {
                let stmt = buf.clone();
                pending_use = None;
                let after = stmt
                    .trim_start()
                    .strip_prefix("pub use crate::")
                    .or_else(|| stmt.trim_start().strip_prefix("use crate::"));
                if let Some(rest) = after {
                    extract_modules_after_crate(rest, &mut imports);
                }
            }
            continue;
        }

        if (trimmed.starts_with("use crate::") || trimmed.starts_with("pub use crate::"))
            && !trimmed.contains(';')
        {
            pending_use = Some(trimmed.to_string());
            continue;
        }

        // Scan any `crate::<mod>` occurrences (covers single-line `use` and inline `crate::<mod>::`)
        let mut rest = trimmed;
        while let Some(pos) = rest.find("crate::") {
            let after = &rest[pos + "crate::".len()..];
            extract_modules_after_crate(after, &mut imports);
            rest = after;
        }
    }
    imports.into_iter().collect()
}

fn parse_crate_imports(file_path: &Path) -> Vec<String> {
    let content = fs::read_to_string(file_path).unwrap_or_default();
    parse_crate_imports_from_str(&content)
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

    let forbidden = ["catalog", "organizer", "cli"];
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
        "detector.rs",
        "manifest.rs",
        "dataset.rs",
        "update.rs",
        "scanner.rs",
        "scanner/probe.rs",
        "location/mod.rs",
        "location/coord_parser.rs",
        "location/gazetteer.rs",
        "location/path_parser.rs",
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

#[test]
fn test_parse_crate_imports_handles_multiline_and_inline_paths() {
    let sample = r#"
        use crate::{
            catalog::CatalogItem,
            organizer::{run_organize, clean},
        };
        pub use crate::db::ManifestDb;

        fn helper() {
            let _ = crate::geo::lookup();
            // crate::should_be_ignored_in_comment::foo();
            let _msg = "crate::should_be_ignored_in_string::bar";
        }
    "#;
    let imports = parse_crate_imports_from_str(sample);
    assert_eq!(
        imports,
        vec![
            "catalog".to_string(),
            "db".to_string(),
            "geo".to_string(),
            "organizer".to_string(),
        ]
    );
}
