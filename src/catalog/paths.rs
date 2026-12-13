//! Path resolution helpers for catalog roots, manifest databases, and relative asset paths.

use crate::types::{
    OrganizationMode, CATALOG_FILES_DIR, DEFAULT_OUTPUT_DIR, LEGACY_CATALOG_FILES_DIR,
};
use std::path::{Path, PathBuf};

/// * `db_path` - Path to manifest.sqlite database file.
///
/// # Returns
/// Operating root directory as a [`PathBuf`].
#[must_use]
pub fn resolve_operating_root(db_path: &Path) -> PathBuf {
    if let Some(parent) = db_path.parent() {
        if parent
            .file_name()
            .is_some_and(|name| name == CATALOG_FILES_DIR || name == LEGACY_CATALOG_FILES_DIR)
        {
            return parent
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        }
        if !parent.as_os_str().is_empty() {
            return parent.to_path_buf();
        }
    }
    PathBuf::from(".")
}

/// Resolves the SQLite manifest database path with mode-aware directory precedence.
///
/// Prioritizes explicit `--db` or `--output` flags when provided. Otherwise, checks both
/// in-place and hierarchy databases, prioritizing `avicull_catalog_files` while preserving
/// fallback discovery of legacy `.avicull`.
///
/// # Arguments
/// * `db_arg` - Optional explicit `--db` argument.
/// * `output_arg` - Optional `--output` argument.
/// * `input_arg` - Optional `--input` argument.
/// * `mode_arg` - Optional explicit organization mode.
///
/// # Returns
/// Resolved path to the manifest database.
#[must_use]
pub fn resolve_manifest_db_path(
    db_arg: Option<&Path>,
    output_arg: Option<&Path>,
    input_arg: Option<&Path>,
    mode_arg: Option<OrganizationMode>,
) -> PathBuf {
    if let Some(db_p) = db_arg {
        return db_p.to_path_buf();
    }
    if let Some(out) = output_arg {
        let unhidden = out.join(CATALOG_FILES_DIR).join("manifest.sqlite");
        let legacy = out.join(LEGACY_CATALOG_FILES_DIR).join("manifest.sqlite");
        if unhidden.exists() {
            return unhidden;
        }
        if legacy.exists() {
            return legacy;
        }
        return unhidden;
    }

    let (hier_unhidden, hier_legacy, inplace_unhidden, inplace_legacy) =
        if let Some(inp) = input_arg {
            (
                inp.join(DEFAULT_OUTPUT_DIR)
                    .join(CATALOG_FILES_DIR)
                    .join("manifest.sqlite"),
                inp.join(DEFAULT_OUTPUT_DIR)
                    .join(LEGACY_CATALOG_FILES_DIR)
                    .join("manifest.sqlite"),
                inp.join(CATALOG_FILES_DIR).join("manifest.sqlite"),
                inp.join(LEGACY_CATALOG_FILES_DIR).join("manifest.sqlite"),
            )
        } else {
            (
                PathBuf::from(DEFAULT_OUTPUT_DIR)
                    .join(CATALOG_FILES_DIR)
                    .join("manifest.sqlite"),
                PathBuf::from(DEFAULT_OUTPUT_DIR)
                    .join(LEGACY_CATALOG_FILES_DIR)
                    .join("manifest.sqlite"),
                PathBuf::from(CATALOG_FILES_DIR).join("manifest.sqlite"),
                PathBuf::from(LEGACY_CATALOG_FILES_DIR).join("manifest.sqlite"),
            )
        };

    match mode_arg {
        Some(OrganizationMode::HierarchicalHardlinkHierarchy) => {
            if hier_unhidden.exists() {
                hier_unhidden
            } else if hier_legacy.exists() {
                hier_legacy
            } else if inplace_unhidden.exists() {
                inplace_unhidden
            } else if inplace_legacy.exists() {
                inplace_legacy
            } else {
                hier_unhidden
            }
        }
        Some(OrganizationMode::InPlace | OrganizationMode::InPlaceRename) | None => {
            if inplace_unhidden.exists() {
                inplace_unhidden
            } else if inplace_legacy.exists() {
                inplace_legacy
            } else if hier_unhidden.exists() {
                hier_unhidden
            } else if hier_legacy.exists() {
                hier_legacy
            } else {
                inplace_unhidden
            }
        }
    }
}

/// Curated non-avian taxon entry for catalog dynamic autocomplete.
pub(super) fn to_relative_string(path: &Path, root: &Path) -> String {
    if path.is_relative() {
        return path.to_string_lossy().to_string();
    }
    if let Ok(rel) = path.strip_prefix(root) {
        return rel.to_string_lossy().to_string();
    }
    let can_path = path.canonicalize().or_else(|_| {
        let parent = path
            .parent()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no parent"))?;
        let can_parent = parent.canonicalize()?;
        let fname = path
            .file_name()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no file name"))?;
        Ok::<PathBuf, std::io::Error>(can_parent.join(fname))
    });
    if let Ok(cp) = can_path {
        if let Ok(rel) = cp.strip_prefix(root) {
            return rel.to_string_lossy().to_string();
        }
        if let Ok(can_root) = root.canonicalize() {
            if let Ok(rel) = cp.strip_prefix(&can_root) {
                return rel.to_string_lossy().to_string();
            }
        }
    }
    path.to_string_lossy().to_string()
}
