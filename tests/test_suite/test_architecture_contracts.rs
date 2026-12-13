//! # Architectural Contract Tests
//!
//! Enforces the contracts that need source text rather than the dependency
//! graph:
//! - `src/types.rs` must not import or derive from `clap` — CLI concerns belong in
//!   `cli.rs`.
//! - The `SF_DATALESS` constant and its magic literal must be defined in exactly one file.
//! - `src/organizer/` must ask `BundleDecision::is_human_reviewed()` instead of reading
//!   `.is_user_override` directly.
//! - `#[allow(unsafe_code)]` must stay scoped to the audited macOS FFI.
//!
//! The layering contracts that are a statement about the dependency graph —
//! `types` as a pure leaf, and the ban on a subsystem depending on the
//! orchestration layer, the presentation layer or the CLI — are enforced over
//! MIR by `types_is_pure_leaf` and `subsystem_dependency_deny` in
//! `avicull_lints/avicull_mir`. Reading MIR catches the dependency wherever it
//! is written, so an import statement, a re-export or a path alias can no
//! longer hide it from the check.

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

#[test]
fn test_types_module_does_not_use_clap() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let types_path = manifest_dir.join("src/types.rs");
    let raw_types = fs::read_to_string(&types_path).expect("read src/types.rs");
    let stripped_types = strip_comments_and_strings(&raw_types);
    assert!(
        !stripped_types.contains("clap"),
        "Architecture contract violated: src/types.rs must not import or derive from `clap` — \
         CLI concerns belong in cli.rs"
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
