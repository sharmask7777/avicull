//! # Network Share Storage Backend (SMB / NFS)
//!
//! Manages remote network mounts (e.g. Synology/QNAP NAS over SMB/NFS).
//!
//! Because random byte seeks across high-latency network shares degrade neural inference and EXIF extraction,
//! [`NetworkShareBackend`] transparently stages assets on-demand into a fast local SSD scratch directory
//! (`$TMPDIR/avicull_staging/`), caching staged copies for the duration of the organization pass.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::local::LocalVolumeBackend;
use super::{FileLocality, StorageBackend, StorageKind};

/// Network filesystem share (SMB / NFS).
///
/// Remote files are streamed on demand into a local staging directory
/// under `$TMPDIR/avicull_staging/` to allow fast random access without
/// saturating network round-trips.
#[derive(Debug)]
pub struct NetworkShareBackend {
    staging_dir: PathBuf,
    staged_map: Mutex<HashMap<PathBuf, PathBuf>>,
}

impl Default for NetworkShareBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkShareBackend {
    /// Creates a network share backend staging to `$TMPDIR/avicull_staging`.
    pub fn new() -> Self {
        let tmp = std::env::temp_dir();
        let staging_dir = tmp.join("avicull_staging");
        Self::with_staging_dir(staging_dir)
    }

    /// Creates a network share backend staging to a custom directory.
    pub fn with_staging_dir(staging_dir: PathBuf) -> Self {
        Self {
            staging_dir,
            staged_map: Mutex::new(HashMap::new()),
        }
    }

    fn staging_path_for(&self, remote_path: &Path) -> PathBuf {
        let hash = blake3::hash(remote_path.to_string_lossy().as_bytes());
        let hash_hex = &hash.to_hex()[..16];
        let file_name = remote_path
            .file_name()
            .map_or_else(|| "asset".into(), |s| s.to_string_lossy());

        self.staging_dir.join(format!("{hash_hex}_{file_name}"))
    }
}

impl StorageBackend for NetworkShareBackend {
    fn kind(&self) -> StorageKind {
        StorageKind::NetworkShare
    }

    fn inspect_locality(&self, path: &Path) -> std::io::Result<FileLocality> {
        LocalVolumeBackend.inspect_locality(path)
    }

    fn materialize(&self, path: &Path) -> std::io::Result<PathBuf> {
        {
            let map = self
                .staged_map
                .lock()
                .map_err(|_| std::io::Error::other("Staging lock poisoned"))?;
            if let Some(existing) = map.get(path) {
                if existing.exists() {
                    return Ok(existing.clone());
                }
            }
        }

        std::fs::create_dir_all(&self.staging_dir)?;
        let staged_path = self.staging_path_for(path);
        let tmp_path = staged_path.with_extension("tmp");

        super::retry_io_twice(|| {
            let mut remote_file = File::open(path)?;
            let mut dest_file = File::create(&tmp_path)?;
            std::io::copy(&mut remote_file, &mut dest_file)?;
            std::fs::rename(&tmp_path, &staged_path)?;
            Ok(())
        })?;

        let mut map = self
            .staged_map
            .lock()
            .map_err(|_| std::io::Error::other("Staging lock poisoned"))?;
        map.insert(path.to_path_buf(), staged_path.clone());
        Ok(staged_path)
    }

    fn evict(&self, path: &Path) -> std::io::Result<()> {
        let removed = {
            let mut map = self
                .staged_map
                .lock()
                .map_err(|_| std::io::Error::other("Staging lock poisoned"))?;
            map.remove(path)
        };

        if let Some(staged) = removed {
            if staged.exists() {
                let _ = std::fs::remove_file(staged);
            }
        }
        Ok(())
    }

    fn rename_asset(&self, src: &Path, dst: &Path) -> std::io::Result<()> {
        std::fs::rename(src, dst)
    }
}
