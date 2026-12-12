//! # Rust ↔ Python Protocol & Import-Linter Contract Tests
//!
//! Validates cross-language serialization contracts between Rust (`src/organizer/engine.rs`,
//! `src/types.rs`) and Python (`scripts/infer.py`), as well as `pyproject.toml` architectural
//! contract coverage for all scripts under `scripts/`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Strips `pub`, `pub(crate)`, `pub(super)`, or `pub(in ...)` visibility prefix from a struct field line.
fn strip_visibility_prefix(trimmed: &str) -> &str {
    if let Some(after_pub) = trimmed.strip_prefix("pub") {
        let rest = after_pub.trim_start();
        if let Some(after_paren) = rest.strip_prefix('(') {
            if let Some(close_idx) = after_paren.find(')') {
                return after_paren[close_idx + 1..].trim_start();
            }
        } else if after_pub.starts_with(char::is_whitespace) {
            return rest;
        }
    }
    trimmed
}

/// Finds the byte offset of an exact `struct <struct_name>` declaration (avoiding prefix matches).
fn find_exact_struct_decl(source: &str, struct_name: &str) -> usize {
    let needle = format!("struct {struct_name}");
    let mut search_from = 0usize;
    while let Some(rel) = source[search_from..].find(&needle) {
        let abs = search_from + rel;
        let prev_ok = abs == 0
            || source[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_ascii_alphanumeric() && c != '_');
        let after = &source[abs + needle.len()..];
        let next_ok = after
            .chars()
            .next()
            .is_some_and(|c| c.is_whitespace() || matches!(c, '{' | '<' | '('));
        if prev_ok && next_ok {
            return abs;
        }
        search_from = abs + needle.len();
    }
    panic!("struct {struct_name} not found")
}

/// Extracts field names from a Rust struct definition (`struct Name { ... }`) in source text.
///
/// # Arguments
/// * `source` - Full Rust source file text.
/// * `struct_name` - Exact name of the struct to inspect.
///
/// # Returns
/// A sorted set of field names declared inside the struct body.
fn extract_rust_struct_fields(source: &str, struct_name: &str) -> BTreeSet<String> {
    let start = find_exact_struct_decl(source, struct_name);
    let body_start = source[start..]
        .find('{')
        .map(|off| start + off + 1)
        .unwrap_or_else(|| panic!("opening brace for struct {struct_name} not found"));

    let mut depth = 1usize;
    let mut body_end = body_start;
    for (idx, ch) in source[body_start..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    body_end = body_start + idx;
                    break;
                }
            }
            _ => {}
        }
    }

    let mut fields = BTreeSet::new();
    for line in source[body_start..body_end].lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with('#')
            || !trimmed.contains(':')
        {
            continue;
        }
        let without_vis = strip_visibility_prefix(trimmed);
        if let Some((field_name, _)) = without_vis.split_once(':') {
            let ident = field_name.trim();
            if !ident.is_empty() && ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                fields.insert(ident.to_string());
            }
        }
    }
    fields
}

#[test]
fn test_rust_python_batch_task_protocol_alignment() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let engine_rs = fs::read_to_string(manifest_dir.join("src/organizer/engine.rs"))
        .expect("read src/organizer/engine.rs");
    let infer_py =
        fs::read_to_string(manifest_dir.join("scripts/infer.py")).expect("read scripts/infer.py");

    let batch_fields = extract_rust_struct_fields(&engine_rs, "BatchTask");
    assert!(
        !batch_fields.is_empty(),
        "BatchTask must expose serialized fields"
    );

    for field in &batch_fields {
        let expected_get = format!("task.get(\"{field}\"");
        assert!(
            infer_py.contains(&expected_get),
            "Rust BatchTask field `{field}` is not read via `{expected_get}` in scripts/infer.py"
        );
    }
}

#[test]
fn test_rust_python_infer_result_item_protocol_alignment() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let engine_rs = fs::read_to_string(manifest_dir.join("src/organizer/engine.rs"))
        .expect("read src/organizer/engine.rs");
    let types_rs =
        fs::read_to_string(manifest_dir.join("src/types.rs")).expect("read src/types.rs");
    let infer_py =
        fs::read_to_string(manifest_dir.join("scripts/infer.py")).expect("read scripts/infer.py");

    let result_fields = extract_rust_struct_fields(&engine_rs, "InferResultItem");
    assert!(
        !result_fields.is_empty(),
        "InferResultItem must expose deserialized fields"
    );

    for field in &result_fields {
        let key_colon = format!("\"{field}\":");
        let key_assign = format!("res[\"{field}\"]");
        assert!(
            infer_py.contains(&key_colon) || infer_py.contains(&key_assign),
            "Rust InferResultItem field `{field}` is not produced by scripts/infer.py (`{key_colon}` or `{key_assign}`)"
        );
    }

    let species_pred_fields = extract_rust_struct_fields(&types_rs, "SpeciesPrediction");
    assert!(
        !species_pred_fields.is_empty(),
        "SpeciesPrediction must expose fields"
    );
    for field in &species_pred_fields {
        let key_colon = format!("\"{field}\":");
        assert!(
            infer_py.contains(&key_colon),
            "Rust SpeciesPrediction field `{field}` is not emitted in InferencePrediction.to_dict() in scripts/infer.py"
        );
    }
}

#[test]
fn test_pyproject_importlinter_covers_all_python_scripts() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let pyproject_raw =
        fs::read_to_string(manifest_dir.join("pyproject.toml")).expect("read pyproject.toml");
    let parsed: toml::Value = toml::from_str(&pyproject_raw).expect("parse pyproject.toml");

    // Collect every Python module in scripts/ (excluding __init__.py)
    let scripts_dir = manifest_dir.join("scripts");
    let mut script_modules = BTreeSet::new();
    for entry in fs::read_dir(&scripts_dir).expect("read scripts/") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|s| s.to_str()) == Some("py") {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .expect("script file stem");
            if stem != "__init__" {
                script_modules.insert(format!("scripts.{stem}"));
            }
        }
    }

    let contracts = parsed
        .get("tool")
        .and_then(|t| t.get("importlinter"))
        .and_then(|il| il.get("contracts"))
        .and_then(|c| c.as_array())
        .expect("[tool.importlinter.contracts] array must exist in pyproject.toml");

    let forbidden_contract = contracts
        .iter()
        .find(|c| c.get("type").and_then(|t| t.as_str()) == Some("forbidden"))
        .expect("import-linter must define a `forbidden` contract");
    let independence_contract = contracts
        .iter()
        .find(|c| c.get("type").and_then(|t| t.as_str()) == Some("independence"))
        .expect("import-linter must define an `independence` contract");

    let forbidden_sources: BTreeSet<String> = forbidden_contract
        .get("source_modules")
        .and_then(|v| v.as_array())
        .expect("forbidden contract source_modules")
        .iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();

    let independence_modules: BTreeSet<String> = independence_contract
        .get("modules")
        .and_then(|v| v.as_array())
        .expect("independence contract modules")
        .iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();

    for module in &script_modules {
        assert!(
            independence_modules.contains(module),
            "pyproject.toml [tool.importlinter] independence contract is missing `{module}`"
        );
        if module != "scripts.infer" {
            assert!(
                forbidden_sources.contains(module),
                "pyproject.toml [tool.importlinter] forbidden contract source_modules is missing `{module}`"
            );
        }
    }

    // Ensure [tool.coverage.run].omit does not contain stale non-existent files
    if let Some(omit) = parsed
        .get("tool")
        .and_then(|t| t.get("coverage"))
        .and_then(|c| c.get("run"))
        .and_then(|r| r.get("omit"))
        .and_then(|o| o.as_array())
    {
        for entry in omit {
            if let Some(rel) = entry.as_str() {
                let candidate = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
                assert!(
                    candidate.exists(),
                    "pyproject.toml [tool.coverage.run].omit references non-existent file `{rel}`"
                );
            }
        }
    }
}

#[test]
fn test_rust_python_asset_category_alignment() {
    let shared_src = include_str!("../../scripts/_shared.py");
    for variant in [
        "Bird",
        "Mammalia",
        "Insecta",
        "Reptilia",
        "Amphibia",
        "Scenery",
        "Architecture",
        "Portrait",
        "Abstract",
        "No_Subject_Detected",
    ] {
        assert!(
            shared_src.contains(variant),
            "scripts/_shared.py AssetCategory must define `{variant}`"
        );
    }
}
