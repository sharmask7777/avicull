//! Embedded script and regional checklist asset resolution.
//!
//! Resolves `scripts/infer.py`, `scripts/build_taxonomy_embeddings.py`, and
//! `data/regional_checklists.json` from local workspace paths or extracts them
//! atomically into the persistent cache directory.

use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The embedded Python inference script (`scripts/infer.py`) compiled into the binary payload.
pub const EMBEDDED_INFERENCE_SCRIPT: &str = include_str!("../../scripts/infer.py");

/// The embedded pure shared Python utilities (`scripts/_shared.py`) compiled into the binary payload.
pub const EMBEDDED_SHARED_SCRIPT: &str = include_str!("../../scripts/_shared.py");

/// The embedded Python taxonomy and embedding builder script (`scripts/build_taxonomy_embeddings.py`)
/// compiled into the binary payload.
pub const EMBEDDED_BUILD_TAXONOMY_SCRIPT: &str =
    include_str!("../../scripts/build_taxonomy_embeddings.py");

/// The embedded eBird regional checklist JSON mapping compiled into the binary payload.
pub const EMBEDDED_REGIONAL_CHECKLISTS_JSON: &str =
    include_str!("../../data/regional_checklists.json");

fn script_cache_dir() -> PathBuf {
    let custom = std::env::var("AVICULL_CACHE_DIR").ok();
    let home = std::env::var("HOME").ok();
    resolve_script_cache_dir_from(custom.as_deref(), home.as_deref())
}

/// Computes the persistent script cache directory from optional `AVICULL_CACHE_DIR` and `HOME` values,
/// ignoring empty strings and falling back to the system temporary directory.
///
/// # Arguments
/// * `custom_cache_dir` - Optional value of `AVICULL_CACHE_DIR`.
/// * `home_dir` - Optional value of `HOME`.
///
/// # Returns
/// The target directory path where embedded helper scripts are cached.
#[must_use]
pub fn resolve_script_cache_dir_from(
    custom_cache_dir: Option<&str>,
    home_dir: Option<&str>,
) -> PathBuf {
    if let Some(custom) = custom_cache_dir.filter(|v| !v.is_empty()) {
        PathBuf::from(custom).join("scripts")
    } else if let Some(home) = home_dir.filter(|v| !v.is_empty()) {
        PathBuf::from(home).join(".cache/avicull/scripts")
    } else {
        std::env::temp_dir().join("avicull/scripts")
    }
}

fn resolve_embedded_script(script_name: &str, embedded_payload: &str) -> Result<PathBuf> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let cache_dir = script_cache_dir();
    resolve_embedded_script_in(
        script_name,
        embedded_payload,
        &cwd,
        exe_dir.as_deref(),
        &cache_dir,
    )
}

/// Resolves or extracts an embedded script into `cache_dir` if not found in `cwd` or `exe_dir`.
///
/// # Arguments
/// * `script_name` - Filename of the script (e.g. `"infer.py"`).
/// * `embedded_payload` - Embedded script contents.
/// * `cwd` - Current working directory.
/// * `exe_dir` - Optional directory containing the running executable.
/// * `cache_dir` - Persistent cache directory.
///
/// # Returns
/// The resolved path to the script.
///
fn extract_if_stale(target_path: &Path, embedded_payload: &str, executable: bool) -> Result<()> {
    let needs_extraction = match std::fs::read(target_path) {
        Ok(existing) => blake3::hash(&existing) != blake3::hash(embedded_payload.as_bytes()),
        Err(_) => true,
    };

    if needs_extraction {
        use std::io::Write;
        if let Some(parent) = target_path.parent() {
            std::fs::create_dir_all(parent)?;
            let mut temp_file = tempfile::NamedTempFile::new_in(parent)?;
            temp_file.write_all(embedded_payload.as_bytes())?;
            temp_file.as_file().sync_all()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = if executable { 0o755 } else { 0o644 };
                let _ = std::fs::set_permissions(
                    temp_file.path(),
                    std::fs::Permissions::from_mode(mode),
                );
            }
            temp_file.persist(target_path).map_err(|e| e.error)?;
        }
    }
    Ok(())
}

/// # Errors
/// Returns an error if directory creation or atomic file extraction fails.
pub fn resolve_embedded_script_in(
    script_name: &str,
    embedded_payload: &str,
    cwd: &Path,
    exe_dir: Option<&Path>,
    cache_dir: &Path,
) -> Result<PathBuf> {
    let cwd_script = cwd.join("scripts").join(script_name);
    if cwd_script.is_file() {
        return Ok(cwd_script);
    }

    if let Some(exe_d) = exe_dir {
        let exe_script = exe_d.join("scripts").join(script_name);
        if exe_script.is_file() {
            return Ok(exe_script);
        }
    }

    let target_path = cache_dir.join(script_name);
    extract_if_stale(&target_path, embedded_payload, true)?;
    if matches!(script_name, "infer.py" | "build_taxonomy_embeddings.py") {
        extract_if_stale(&cache_dir.join("_shared.py"), EMBEDDED_SHARED_SCRIPT, true)?;
    }
    if script_name == "build_taxonomy_embeddings.py" {
        extract_if_stale(
            &cache_dir.join("curated_multi_taxa.json"),
            crate::types::CURATED_MULTI_TAXA_JSON,
            false,
        )?;
    }

    Ok(target_path)
}

/// Resolves the file path to `scripts/infer.py`.
///
/// # Returns
/// The resolved path to `infer.py`.
///
/// # Errors
/// Returns an error if the script cannot be written or cache directory cannot be created.
pub fn resolve_inference_script() -> Result<PathBuf> {
    resolve_embedded_script("infer.py", EMBEDDED_INFERENCE_SCRIPT)
}

/// Resolves or extracts the inference script using explicit `cwd`, optional `exe_dir`, and `cache_dir`.
///
/// # Arguments
/// * `cwd` - The current working directory to check for `scripts/infer.py`.
/// * `exe_dir` - Optional directory containing the running executable to check for `scripts/infer.py`.
/// * `cache_dir` - Target persistent directory where embedded `infer.py` is extracted if not found locally.
///
/// # Returns
/// The resolved path to the inference script.
///
/// # Errors
/// Returns an error if directory creation or file extraction fails.
pub fn resolve_inference_script_in(
    cwd: &Path,
    exe_dir: Option<&Path>,
    cache_dir: &Path,
) -> Result<PathBuf> {
    resolve_embedded_script_in(
        "infer.py",
        EMBEDDED_INFERENCE_SCRIPT,
        cwd,
        exe_dir,
        cache_dir,
    )
}

/// Resolves the file path to `scripts/build_taxonomy_embeddings.py`.
///
/// # Returns
/// The resolved path to `build_taxonomy_embeddings.py`.
///
/// # Errors
/// Returns an error if the script cannot be written or cache directory cannot be created.
pub fn resolve_build_taxonomy_script() -> Result<PathBuf> {
    resolve_embedded_script(
        "build_taxonomy_embeddings.py",
        EMBEDDED_BUILD_TAXONOMY_SCRIPT,
    )
}

/// Resolves or extracts the taxonomy/embedding builder script using explicit `cwd`, optional `exe_dir`, and `cache_dir`.
///
/// # Arguments
/// * `cwd` - The current working directory to check for `scripts/build_taxonomy_embeddings.py`.
/// * `exe_dir` - Optional directory containing the running executable to check for `scripts/build_taxonomy_embeddings.py`.
/// * `cache_dir` - Target persistent directory where embedded `build_taxonomy_embeddings.py` is extracted if not found locally.
///
/// # Returns
/// The resolved path to the taxonomy/embedding builder script.
///
/// # Errors
/// Returns an error if directory creation or file extraction fails.
pub fn resolve_build_taxonomy_script_in(
    cwd: &Path,
    exe_dir: Option<&Path>,
    cache_dir: &Path,
) -> Result<PathBuf> {
    resolve_embedded_script_in(
        "build_taxonomy_embeddings.py",
        EMBEDDED_BUILD_TAXONOMY_SCRIPT,
        cwd,
        exe_dir,
        cache_dir,
    )
}

/// Ensures that `regional_checklists.json` is present in `models_dir`, extracting
/// [`EMBEDDED_REGIONAL_CHECKLISTS_JSON`] atomically if missing or empty.
///
/// # Arguments
/// * `models_dir` - Target directory where species embeddings and checklists reside.
///
/// # Returns
/// The path to `models_dir/regional_checklists.json`.
///
/// # Errors
/// Returns an error if directory creation or atomic file writing fails.
pub fn sync_regional_checklists(models_dir: &Path) -> Result<PathBuf> {
    let target_path = models_dir.join("regional_checklists.json");
    let needs_extraction = match std::fs::read(&target_path) {
        Ok(existing) => existing.is_empty(),
        Err(_) => true,
    };

    if needs_extraction {
        crate::types::write_file_atomically(
            &target_path,
            EMBEDDED_REGIONAL_CHECKLISTS_JSON.as_bytes(),
        )?;
    }

    Ok(target_path)
}

/// Deserializes the embedded `data/regional_checklists.json` into a mapping of region codes to taxon ID sets.
///
/// # Returns
/// A map from ISO 3166-2 region codes to sets of taxon IDs.
#[must_use]
pub fn load_embedded_regional_checklists() -> HashMap<String, HashSet<String>> {
    serde_json::from_str(EMBEDDED_REGIONAL_CHECKLISTS_JSON).unwrap_or_default()
}

/// Static, lazily initialized singleton of embedded regional checklists.
pub static EMBEDDED_REGIONAL_CHECKLISTS: LazyLock<HashMap<String, HashSet<String>>> =
    LazyLock::new(load_embedded_regional_checklists);
