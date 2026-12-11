//! # Shared Integration Test Harness
//!
//! Centralizes common fixture setup, model directory scaffolding, CLI argument builders,
//! domain fixture constructors, directory copy utilities, HTML payload extraction, and
//! Node.js inline script execution helpers for all modules under `tests/test_suite/`.

use avicull::catalog::CatalogItem;
use avicull::cli::{OrganizeAllArgs, OrganizeArgs, ReclassifyMode, SharedOrganizeOptions};
use avicull::types::{AssetBundle, AssetCategory, OrganizationMode, ReviewState, RoutingTier};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::tempdir;

/// Recursively copies the committed `tests/fixtures/models` fixture tree into `dest/models_copy`.
///
/// # Arguments
/// * `dest` - Temporary host directory under which `models_copy` is created.
///
/// # Returns
/// Path to the isolated `models_copy` directory inside `dest`.
///
/// # Panics
/// Panics if reading `tests/fixtures/models` or copying any fixture entry fails.
pub fn copy_models_fixture_to_temp(dest: &Path) -> PathBuf {
    let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/models");
    let dst = dest.join("models_copy");
    copy_dir_all(&src_root, &dst).expect("copy models fixture to temp");
    dst
}

/// Creates a minimal mock models directory at `dest/models` containing empty placeholder artifacts.
///
/// # Arguments
/// * `dest` - Temporary host directory under which `models` is created.
///
/// # Returns
/// Path to the created `models` directory inside `dest`.
///
/// # Panics
/// Panics if creating the directory or any placeholder file fails.
pub fn setup_fixture_models_dir(dest: &Path) -> PathBuf {
    let models_dir = dest.join("models");
    fs::create_dir_all(&models_dir).expect("create mock models dir");
    for filename in [
        "detector.onnx",
        "classifier.onnx",
        "species_map.json",
        "species_meta.json",
        "spatial_priors.bin",
        "gazetteer.bin",
    ] {
        File::create(models_dir.join(filename)).expect("create mock model file");
    }
    models_dir
}

/// Constructs deterministic [`OrganizeArgs`] defaults for integration tests.
///
/// Sets `models_dir` to `None` when `models_dir` is empty, otherwise `Some(models_dir)`.
///
/// # Arguments
/// * `input` - Source archive directory path.
/// * `output` - Optional destination hierarchy root.
/// * `models_dir` - Optional path to models directory (empty `PathBuf` maps to `None`).
///
/// # Returns
/// A populated [`OrganizeArgs`] configured with `--no-prompt`, `InPlace`, `Fast` reclassify,
/// and single-threaded execution.
pub fn make_test_organize_args(
    input: PathBuf,
    output: Option<PathBuf>,
    models_dir: PathBuf,
) -> OrganizeArgs {
    OrganizeArgs {
        input,
        output,
        dry_run: false,
        force: false,
        reclassify: false,
        view_only: false,
        burst_window_ms: 3000,
        confidence_mode: "burst-consensus".to_string(),
        mode: OrganizationMode::InPlace,
        geo_prior_weight: 1.0,
        location: None,
        max_cache_size: "5GB".to_string(),
        shared: SharedOrganizeOptions {
            reclassify_mode: ReclassifyMode::Fast,
            min_confidence: 0.65,
            min_detect: 0.25,
            locations_file: None,
            default_lat: None,
            default_lon: None,
            models_dir: (!models_dir.as_os_str().is_empty()).then_some(models_dir),
            threads: Some(1),
            no_prompt: true,
            verbose: false,
            update_region_cache: false,
        },
    }
}

/// Constructs deterministic [`OrganizeAllArgs`] defaults for batch integration tests.
///
/// # Arguments
/// * `input` - Root directory containing trip subdirectories.
/// * `output` - Optional destination hierarchy root.
///
/// # Returns
/// A populated [`OrganizeAllArgs`] configured with `--no-prompt`, `InPlace`, `Fast` reclassify,
/// and single-threaded execution.
pub fn make_test_organize_all_args(input: PathBuf, output: Option<PathBuf>) -> OrganizeAllArgs {
    OrganizeAllArgs {
        input,
        output,
        no_parent_catalog: false,
        mode: OrganizationMode::InPlace,
        force: false,
        view_only: false,
        shared: SharedOrganizeOptions {
            reclassify_mode: ReclassifyMode::Fast,
            min_confidence: 0.65,
            min_detect: 0.25,
            locations_file: None,
            default_lat: None,
            default_lon: None,
            models_dir: None,
            threads: Some(1),
            no_prompt: true,
            verbose: false,
            update_region_cache: false,
        },
    }
}

/// Constructs a minimal [`AssetBundle`] fixture for unit and integration tests.
///
/// # Arguments
/// * `id` - Unique bundle identifier and default `original_stem`.
/// * `primary` - Path to the primary image asset.
///
/// # Returns
/// An [`AssetBundle`] initialized with empty companion/sidecar lists and default metadata.
pub fn make_test_bundle(id: &str, primary: PathBuf) -> AssetBundle {
    let trip_folder_name = primary
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("TestTrip")
        .to_string();
    let original_stem = primary
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(id)
        .to_string();
    AssetBundle {
        bundle_id: id.to_string(),
        source_inode: 1,
        trip_folder_name,
        original_stem,
        primary_image: primary,
        companion_images: Vec::new(),
        sidecar_files: Vec::new(),
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    }
}

/// Constructs a minimal [`CatalogItem`] fixture for HTML catalog and cache tests.
///
/// # Arguments
/// * `id` - Unique bundle identifier.
/// * `species` - Assigned species common name.
///
/// # Returns
/// A [`CatalogItem`] with `ConfirmedSpecies` routing tier and default metadata.
pub fn make_test_catalog_item(id: &str, species: &str) -> CatalogItem {
    let stem = format!("IMG_{id}");
    let path = PathBuf::from(format!("{stem}.CR2"));
    CatalogItem {
        bundle_id: id.to_string(),
        original_stem: stem,
        current_path: path.clone(),
        primary_image: path,
        companion_images: Vec::new(),
        sidecar_files: Vec::new(),
        relative_preview_path: None,
        is_local: Some(false),
        assigned_species: species.to_string(),
        scientific_name: None,
        routing_tier: RoutingTier::ConfirmedSpecies,
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: None,
        location_source: None,
        subdirectory: None,
        top_predictions: Vec::new(),
        category: AssetCategory::Bird,
        review_state: ReviewState::None,
    }
}

/// Recursively copies a directory tree from `src` to `dst`, preserving Unix symlinks.
///
/// # Arguments
/// * `src` - Source directory path.
/// * `dst` - Destination directory path (created if absent).
///
/// # Returns
/// `Ok(())` on complete copy.
///
/// # Errors
/// Returns any [`std::io::Error`] encountered while creating directories, reading entries,
/// reading symlink targets, or copying files.
pub fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_symlink() {
            let target = fs::read_link(entry.path())?;
            std::os::unix::fs::symlink(target, dst_path)?;
        } else if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst_path)?;
        } else {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

/// Extracts and parses the embedded `#catalog-data` JSON payload from generated catalog HTML.
///
/// # Arguments
/// * `html` - Full HTML catalog document content.
///
/// # Returns
/// Parsed [`serde_json::Value`] representing the catalog payload.
///
/// # Panics
/// Panics if the `<script id="catalog-data" type="application/json">` block is missing or
/// contains invalid JSON.
pub fn extract_catalog_payload(html: &str) -> serde_json::Value {
    let raw_json = extract_raw_catalog_json(html);
    serde_json::from_str(raw_json).expect("parse catalog-data JSON payload")
}

/// Extracts the raw JSON slice inside `<script id="catalog-data" type="application/json">`.
fn extract_raw_catalog_json(html: &str) -> &str {
    let marker = r#"<script id="catalog-data" type="application/json">"#;
    let start = html.find(marker).expect("catalog-data start tag missing");
    let after_start = &html[start + marker.len()..];
    let end = after_start
        .find("</script>")
        .expect("catalog-data closing script tag missing");
    after_start[..end].trim()
}

/// Executes the inline catalog `<script>` block from `html` followed by `test_snippet` under Node.js.
///
/// Provides a minimal caching DOM stub (`document.getElementById`, `createElement`,
/// `querySelectorAll`, `navigator.clipboard`, `Image`, `window`) so catalog scripts run
/// deterministically without a browser.
///
/// # Arguments
/// * `html` - Full generated catalog HTML document.
/// * `test_snippet` - JavaScript assertions/commands executed after catalog script initialization.
///
/// # Returns
/// Captured [`std::process::Output`] from the `node` process.
///
/// # Panics
/// Panics if the catalog JSON/script tags are missing or spawning `node` fails.
pub fn run_catalog_js_in_node(html: &str, test_snippet: &str) -> Output {
    let raw_json = extract_raw_catalog_json(html);
    let script_marker = "<script>\n  let CATALOG_DATA";
    let script_start = html
        .find(script_marker)
        .map(|idx| idx + "<script>".len())
        .unwrap_or_else(|| {
            let data_end = html
                .find(r#"<script id="catalog-data""#)
                .and_then(|s| {
                    html[s..]
                        .find("</script>")
                        .map(|e| s + e + "</script>".len())
                })
                .expect("catalog-data script block");
            let next_script = html[data_end..]
                .find("<script>")
                .expect("inline catalog <script> block");
            data_end + next_script + "<script>".len()
        });
    let script_end = html[script_start..]
        .find("</script>")
        .expect("closing </script> for inline catalog JS");
    let js_code = &html[script_start..script_start + script_end];

    let runner_js = format!(
        r#"
const __rawCatalogJson = {raw_json:?};
const __elCache = new Map();
function __makeStubEl(id) {{
  return {{
    id,
    textContent: id === 'catalog-data' ? __rawCatalogJson : '',
    innerHTML: '',
    value: '',
    checked: false,
    disabled: false,
    title: '',
    style: {{}},
    dataset: {{}},
    children: [],
    classList: {{
      _set: new Set(),
      add(c) {{ this._set.add(c); }},
      remove(c) {{ this._set.delete(c); }},
      toggle(c, force) {{
        if (force === undefined) {{
          if (this._set.has(c)) this._set.delete(c); else this._set.add(c);
        }} else if (force) {{
          this._set.add(c);
        }} else {{
          this._set.delete(c);
        }}
      }},
      contains(c) {{ return this._set.has(c); }}
    }},
    addEventListener() {{}},
    appendChild(child) {{ this.children.push(child); return child; }},
    focus() {{}},
    select() {{}}
  }};
}}
globalThis.__copiedClipboard = [];
const document = {{
  getElementById(id) {{
    if (!__elCache.has(id)) {{
      __elCache.set(id, __makeStubEl(id));
    }}
    return __elCache.get(id);
  }},
  createElement(tag) {{
    return __makeStubEl(tag);
  }},
  querySelector() {{ return null; }},
  querySelectorAll() {{ return []; }},
  addEventListener() {{}},
  body: __makeStubEl('body')
}};
const navigator = {{
  clipboard: {{
    writeText: async (text) => {{
      globalThis.__copiedClipboard.push(text);
      return Promise.resolve();
    }}
  }}
}};
class MockImage {{ constructor() {{}} }}
globalThis.Image = MockImage;
const window = globalThis;

{js_code}

{test_snippet}
"#,
    );

    let dir = tempdir().expect("create temp dir for node runner");
    let runner_path = dir.path().join("catalog_test_runner.js");
    fs::write(&runner_path, runner_js).expect("write node runner script");
    Command::new("node")
        .arg(&runner_path)
        .output()
        .expect("execute node runner")
}
