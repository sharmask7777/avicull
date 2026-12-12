//! # macOS CloudStorage Backend
//!
//! Implements [`StorageBackend`] for macOS FileProvider-backed cloud folders
//! (iCloud Drive, OneDrive, Dropbox, Google Drive), supporting on-demand
//! hydration and safe `brctl evict` eviction for iCloud Drive paths.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::local::LocalVolumeBackend;
use super::{retry_io_twice, FileLocality, StorageBackend, StorageKind};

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
