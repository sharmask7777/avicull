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

/// Strips `//` line comments, `/* ... */` block comments (preserving newlines),
/// regular `"..."` string contents, and `r#*"..."#*` raw string contents from Rust source.
fn strip_comments_and_strings(source: &str) -> String {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0usize;
    let mut block_comment_depth = 0usize;

    while i < len {
        if block_comment_depth > 0 {
            if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                block_comment_depth += 1;
                i += 2;
            } else if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                block_comment_depth -= 1;
                i += 2;
            } else {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }

        // Line comment `// ...`
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Block comment `/* ... */`
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            block_comment_depth = 1;
            i += 2;
            continue;
        }

        // Raw string literal `r"..."`, `r#"..."#`, etc.
        if bytes[i] == b'r' {
            let prev_is_ident =
                i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if !prev_is_ident {
                let mut hashes = 0usize;
                let mut j = i + 1;
                while j < len && bytes[j] == b'#' {
                    hashes += 1;
                    j += 1;
                }
                if j < len && bytes[j] == b'"' {
                    out.push('"');
                    out.push('"');
                    i = j + 1;
                    while i < len {
                        if bytes[i] == b'\n' {
                            out.push('\n');
                        }
                        if bytes[i] == b'"'
                            && i + hashes < len
                            && bytes[i + 1..=i + hashes].iter().all(|&b| b == b'#')
                        {
                            i += 1 + hashes;
                            break;
                        }
                        i += 1;
                    }
                    continue;
                }
            }
        }

        // Regular double-quoted string `"..."`
        if bytes[i] == b'"' {
            out.push('"');
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push('"');
            continue;
        }

        // Advance one UTF-8 char safely
        let ch = source[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Inserts the leading Rust module identifier from a `foo::Bar` or `foo;` fragment into `out`.
fn insert_leading_ident(raw: &str, out: &mut BTreeSet<String>) {
    let ident = raw
        .split("::")
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches(';');
    if !ident.is_empty() && ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        out.insert(ident.to_string());
    }
}

/// Strips `use crate::`, `pub use crate::`, `pub(crate) use crate::`, or `pub(super) use crate::`.
fn strip_use_crate_prefix(trimmed: &str) -> Option<&str> {
    let after_vis = if let Some(after_pub) = trimmed.strip_prefix("pub") {
        let rest = after_pub.trim_start();
        if let Some(after_paren) = rest.strip_prefix('(') {
            let close = after_paren.find(')')?;
            after_paren[close + 1..].trim_start()
        } else if after_pub.starts_with(char::is_whitespace) {
            rest
        } else {
            return None;
        }
    } else {
        trimmed
    };
    after_vis.strip_prefix("use crate::")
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
                        insert_leading_ident(&current, out);
                    }
                    depth += 1;
                    current.push(ch);
                }
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        insert_leading_ident(&current, out);
                        break;
                    }
                    current.push(ch);
                }
                ',' if depth == 1 => {
                    insert_leading_ident(&current, out);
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
    let cleaned_source = strip_comments_and_strings(content);

    for raw_line in cleaned_source.lines() {
        let trimmed = raw_line.trim();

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
                if let Some(rest) = strip_use_crate_prefix(stmt.trim_start()) {
                    extract_modules_after_crate(rest, &mut imports);
                }
            }
            continue;
        }

        if strip_use_crate_prefix(trimmed).is_some() && !trimmed.contains(';') {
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

    let raw_types = fs::read_to_string(&types_path).expect("read src/types.rs");
    let stripped_types = strip_comments_and_strings(&raw_types);
    assert!(
        !stripped_types.contains("clap"),
        "Architecture contract violated: src/types.rs must not import or derive from `clap`"
    );
}

#[test]
fn test_sf_dataless_defined_in_single_source_file() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let src_dir = manifest_dir.join("src");
    let mut files_with_const = Vec::new();
    let mut files_with_magic = Vec::new();

    fn visit_rs(dir: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    visit_rs(&p, out);
                } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
                    out.push(p);
                }
            }
        }
    }

    let mut rs_files = Vec::new();
    visit_rs(&src_dir, &mut rs_files);
    for path in rs_files {
        let raw = fs::read_to_string(&path).expect("read src file");
        let stripped = strip_comments_and_strings(&raw);
        let rel = path
            .strip_prefix(&manifest_dir)
            .unwrap_or(&path)
            .display()
            .to_string();
        if stripped.contains("const SF_DATALESS") {
            files_with_const.push(rel.clone());
        }
        if stripped.contains("0x4000_0000") || stripped.contains("0x40000000") {
            files_with_magic.push(rel);
        }
    }

    assert_eq!(
        files_with_const,
        vec!["src/types.rs".to_string()],
        "SF_DATALESS constant must be defined in exactly 1 file (src/types.rs), found: {files_with_const:?}"
    );
    assert_eq!(
        files_with_magic,
        vec!["src/types.rs".to_string()],
        "0x4000_0000 magic literal must appear in exactly 1 file (src/types.rs), found: {files_with_magic:?}"
    );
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
        "classifier/mod.rs",
        "classifier/assets.rs",
        "classifier/inat_client.rs",
        "classifier/models.rs",
        "classifier/posterior.rs",
        "classifier/region_cache.rs",
        "burst.rs",
        "geo.rs",
        "db/mod.rs",
        "db/schema.rs",
        "db/bundles.rs",
        "db/operations.rs",
        "db/locations.rs",
        "db/search.rs",
        "db/rollup.rs",
        "db/embeddings.rs",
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
        "db/mod.rs",
        "db/schema.rs",
        "db/bundles.rs",
        "db/operations.rs",
        "db/locations.rs",
        "db/search.rs",
        "db/rollup.rs",
        "db/embeddings.rs",
        "geo.rs",
        "classifier/mod.rs",
        "classifier/assets.rs",
        "classifier/inat_client.rs",
        "classifier/models.rs",
        "classifier/posterior.rs",
        "classifier/region_cache.rs",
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
        assert!(
            path.exists(),
            "Expected subsystem source file {} to exist",
            path.display()
        );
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
    let sample = r###"
        use crate::{
            catalog::CatalogItem,
            organizer::{run_organize, clean},
        };
        pub(crate) use crate::{
            types::AssetBundle,
            db::ManifestDb,
        };
        /*
            crate::should_be_ignored_in_block_comment::foo();
        */

        fn helper() {
            let _ = crate::geo::lookup();
            // crate::should_be_ignored_in_comment::foo();
            let _msg = "crate::should_be_ignored_in_string::bar";
            let _raw = r##"
                crate::should_be_ignored_in_raw_string::baz
            "##;
        }
    "###;
    let imports = parse_crate_imports_from_str(sample);
    assert_eq!(
        imports,
        vec![
            "catalog".to_string(),
            "db".to_string(),
            "geo".to_string(),
            "organizer".to_string(),
            "types".to_string(),
        ]
    );
}

#[test]
fn test_every_walkdir_in_src_filters_with_should_skip_dir() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut violations = Vec::new();
    for entry in walkdir::WalkDir::new(&root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "rs"))
    {
        let content = fs::read_to_string(entry.path()).unwrap();
        if content.contains("WalkDir::new(") && !content.contains("should_skip_dir") {
            violations.push(entry.path().display().to_string());
        }
    }
    assert!(
        violations.is_empty(),
        "every WalkDir::new in src/ must filter with should_skip_dir; violations: {violations:?}"
    );
}

#[test]
fn test_unsafe_code_allow_attribute_strictly_scoped() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut violations = Vec::new();
    for entry in walkdir::WalkDir::new(&root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "rs"))
    {
        let content = fs::read_to_string(entry.path()).unwrap();
        if content.contains("#![allow(unsafe_code)]") {
            violations.push(format!(
                "{} uses crate/module-wide #![allow(unsafe_code)]",
                entry.path().display()
            ));
        }
        if content.contains("#[allow(unsafe_code)]") {
            let rel = entry
                .path()
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .to_string();
            if rel != "storage/cloud.rs" && rel != "storage/mod.rs" {
                violations.push(format!("{rel} uses #[allow(unsafe_code)]"));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "unsafe_code allow attributes must be strictly scoped to audited macOS FFI in storage/cloud.rs; violations: {violations:?}"
    );
}
