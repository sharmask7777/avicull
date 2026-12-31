//! # macOS CloudStorage Backend
//!
//! Implements [`StorageBackend`] for macOS FileProvider-backed cloud folders
//! (iCloud Drive, OneDrive, Dropbox, Google Drive), supporting on-demand
//! hydration and safe `brctl evict` eviction for iCloud Drive paths.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Result;

use crate::types::{emit_progress, CancelToken, ProgressSink};

use super::local::LocalVolumeBackend;
use super::{retry_io_twice, FileLocality, StorageBackend, StorageKind};

/// Summary statistics from an explicit cloud-placeholder hydration pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HydrationStats {
    /// Number of files successfully read/hydrated.
    pub hydrated: usize,
    /// Number of files that were absent or skipped.
    pub skipped: usize,
    /// Number of files that failed to open or read.
    pub failed: usize,
    /// Whether hydration terminated early due to cooperative cancellation.
    pub cancelled: bool,
}

/// Explicitly hydrates files by opening and reading a small prefix, honoring cooperative cancellation.
///
/// This is the explicit opt-in hydration path for cloud-backed placeholders (e.g. macOS
/// FileProvider `SF_DATALESS` files). Checks `cancel` before each file read so cancellation
/// stops immediately without opening further files.
///
/// # Arguments
/// * `paths` - File paths to materialize.
/// * `progress` - Optional progress sink receiving per-file updates.
/// * `cancel` - Optional cancellation token checked before each file.
///
/// # Returns
/// [`HydrationStats`] counting hydrated, skipped, and failed paths plus cancellation state.
///
/// # Errors
/// Per-file I/O errors are recorded in [`HydrationStats::failed`]; this function currently returns `Ok(stats)`.
pub fn hydrate_dataless_files(
    paths: &[PathBuf],
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<HydrationStats> {
    let mut stats = HydrationStats::default();
    let backend = MacOSCloudStorageBackend::new();
    let total = paths.len();

    if cancel.is_some_and(CancelToken::is_cancelled) {
        stats.cancelled = true;
        emit_progress(
            progress,
            "hydrate",
            0,
            Some(total),
            "Hydration cancelled",
            false,
        );
        return Ok(stats);
    }

    for (idx, path) in paths.iter().enumerate() {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            stats.cancelled = true;
            emit_progress(
                progress,
                "hydrate",
                idx,
                Some(total),
                "Hydration cancelled",
                false,
            );
            break;
        }

        if !path.exists() {
            stats.skipped += 1;
            emit_progress(
                progress,
                "hydrate",
                idx + 1,
                Some(total),
                format!("Skipped missing file: {}", path.display()),
                true,
            );
            continue;
        }

        match backend.materialize(path) {
            Ok(_) => {
                stats.hydrated += 1;
                emit_progress(
                    progress,
                    "hydrate",
                    idx + 1,
                    Some(total),
                    format!("Hydrated {}", path.display()),
                    false,
                );
            }
            Err(err) => {
                stats.failed += 1;
                emit_progress(
                    progress,
                    "hydrate",
                    idx + 1,
                    Some(total),
                    format!("Failed to hydrate {}: {err}", path.display()),
                    true,
                );
            }
        }
    }

    Ok(stats)
}

/// macOS CloudStorage provider (OneDrive, Dropbox, Google Drive, iCloud via FileProvider).
#[derive(Debug, Default, Clone, Copy)]
pub struct MacOSCloudStorageBackend;

impl MacOSCloudStorageBackend {
    /// Creates a new [`MacOSCloudStorageBackend`] instance.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl StorageBackend for MacOSCloudStorageBackend {
    fn kind(&self) -> StorageKind {
        StorageKind::MacOSCloudStorage
    }

    fn inspect_locality(&self, path: &Path) -> std::io::Result<FileLocality> {
        LocalVolumeBackend.inspect_locality(path)
    }

    fn materialize(&self, path: &Path) -> std::io::Result<PathBuf> {
        retry_io_twice(|| {
            File::open(path).and_then(|mut f| {
                let mut buf = [0u8; 4096];
                let _ = f.read(&mut buf)?;
                Ok(path.to_path_buf())
            })
        })
    }

    fn evict(&self, path: &Path) -> std::io::Result<()> {
        // Safe eviction only: `brctl evict` for iCloud Drive paths. The
        // previous raw ObjC `NSFileManager.evictUbiquitousItemAtURL` FFI
        // (unsafe, transmute-based) was removed per PR review — it must
        // never be used in this crate (`unsafe_code = "deny"`). Other cloud
        // providers evict via their own CLIs/sync clients; a no-op Ok keeps
        // the StorageBackend contract (eviction is best-effort).
        let path_str = path.to_string_lossy();
        if cfg!(target_os = "macos")
            && path_str.contains("/Library/Mobile Documents/com~apple~CloudDocs")
        {
            let status = Command::new("brctl")
                .arg("evict")
                .arg(path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            return match status {
                Ok(s) if s.success() => Ok(()),
                Ok(s) => Err(std::io::Error::other(format!(
                    "brctl evict failed with exit status: {s}"
                ))),
                Err(e) => Err(e),
            };
        }
        Ok(())
    }

    fn rename_asset(&self, src: &Path, dst: &Path) -> std::io::Result<()> {
        std::fs::rename(src, dst)
    }
}
