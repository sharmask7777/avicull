//! # Integration Test: Test Storage Backend
//!
//! Storage backend locality, retries, and preview extraction.

use avicull::storage::cloud::MacOSCloudStorageBackend;
use avicull::storage::network::NetworkShareBackend;
use avicull::storage::{detect_storage_backend, FileLocality, StorageBackend, StorageKind};
use std::path::Path;

#[test]
fn test_local_volume_detection() {
    let temp = tempfile::tempdir().unwrap();
    let backend = detect_storage_backend(temp.path());
    assert_eq!(backend.kind(), StorageKind::LocalVolume);

    let file = temp.path().join("test.jpg");
    std::fs::write(&file, b"test image payload").unwrap();
    let locality = backend.inspect_locality(&file).unwrap();
    assert!(!locality.is_dataless);
    assert!(locality.pre_existing_local);
    assert_eq!(locality.file_size_bytes, 18);
}

#[test]
fn test_local_volume_materialize_and_evict() {
    let temp = tempfile::tempdir().unwrap();
    let backend = detect_storage_backend(temp.path());

    let file = temp.path().join("test.jpg");
    std::fs::write(&file, b"hello").unwrap();

    let materialized = backend.materialize(&file).unwrap();
    assert_eq!(materialized, file);

    // Eviction on LocalVolume is a safe no-op
    assert!(backend.evict(&file).is_ok());
    assert!(file.exists());
}

#[test]
fn test_local_volume_rename_asset() {
    let temp = tempfile::tempdir().unwrap();
    let backend = detect_storage_backend(temp.path());

    let src = temp.path().join("source.jpg");
    let dst = temp.path().join("dest.jpg");
    std::fs::write(&src, b"data").unwrap();

    backend.rename_asset(&src, &dst).unwrap();
    assert!(!src.exists());
    assert!(dst.exists());
}

#[test]
fn test_cloud_storage_path_detection() {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/Users/test".to_string());
    let cloud_path = format!("{}/Library/CloudStorage/OneDrive-Personal/Photos", home);
    let backend = detect_storage_backend(Path::new(&cloud_path));
    assert_eq!(backend.kind(), StorageKind::MacOSCloudStorage);
}

#[test]
fn test_selective_eviction_skips_preexisting_local_files() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("local.jpg");
    std::fs::write(&file, b"local data").unwrap();

    let backend = MacOSCloudStorageBackend::new();
    let locality = FileLocality {
        is_dataless: false,
        pre_existing_local: true,
        file_size_bytes: 10,
    };
    // Calling evict_if_downloaded on a file marked pre_existing_local must be a no-op
    assert!(backend.evict_if_downloaded(&file, &locality).is_ok());
    assert!(file.exists());
}

#[test]
fn test_network_share_staging_materialize_and_evict() {
    let temp = tempfile::tempdir().unwrap();
    let remote_file = temp.path().join("remote_image.cr2");
    std::fs::write(&remote_file, b"raw payload on remote share").unwrap();

    let backend = NetworkShareBackend::new();
    let locality = backend.inspect_locality(&remote_file).unwrap();

    // Materialize streams the file into staging area on local SSD
    let staged_path = backend.materialize(&remote_file).unwrap();
    assert!(staged_path.exists());
    assert_ne!(staged_path, remote_file);
    assert_eq!(
        std::fs::read(&staged_path).unwrap(),
        b"raw payload on remote share"
    );

    // Eviction on network share cleans up the staged file
    let download_locality = FileLocality {
        is_dataless: true,
        pre_existing_local: false,
        file_size_bytes: locality.file_size_bytes,
    };
    assert!(backend
        .evict_if_downloaded(&remote_file, &download_locality)
        .is_ok());
    assert!(!staged_path.exists());
    assert!(remote_file.exists());
}

#[test]
fn test_evict_and_rename_ordering() {
    let temp = tempfile::tempdir().unwrap();
    let src = temp.path().join("src.jpg");
    let dst = temp.path().join("dst.jpg");
    std::fs::write(&src, b"data to rename").unwrap();

    let backend = MacOSCloudStorageBackend::new();
    let locality = FileLocality {
        is_dataless: false,
        pre_existing_local: true,
        file_size_bytes: 14,
    };

    assert!(backend.evict_and_rename(&src, &dst, &locality).is_ok());
    assert!(!src.exists());
    assert!(dst.exists());
}

#[test]
fn test_extract_exif_metadata_skips_eager_read_on_dataless_files() {
    let temp = tempfile::tempdir().unwrap();
    let sample_file = temp.path().join("sample_image.jpg");
    std::fs::write(&sample_file, b"sample placeholder image payload").unwrap();

    // Verify is_dataless_file reports false for standard local disk files
    let is_dataless = avicull::geo::is_dataless_file(&sample_file);
    assert!(!is_dataless);

    // Call extract_exif_metadata and verify it returns timestamp fallback from modified()
    let (gps, timestamp) = avicull::geo::extract_exif_metadata(&sample_file);
    assert!(gps.is_none(), "Payload has no EXIF GPS data");
    assert!(
        timestamp.is_some(),
        "Modified mtime timestamp must be returned as fallback"
    );

    let meta = std::fs::symlink_metadata(&sample_file).unwrap();
    let expected_mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64);
    assert_eq!(timestamp, expected_mtime);
}

#[test]
fn test_cloud_backend_evict_uses_native_file_manager() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("evict_target.jpg");
    std::fs::write(&file, b"payload").unwrap();

    let backend = MacOSCloudStorageBackend::new();
    let res = backend.evict(&file);

    // On macOS, calling evict on a local APFS file outside of a ubiquitous container
    // invokes NSFileManager.evictUbiquitousItemAtURL:error: which fails cleanly
    // without dumping invalid CLI usage to stdout.
    #[cfg(target_os = "macos")]
    {
        assert!(
            res.is_err(),
            "Non-ubiquitous file eviction should return an error"
        );
        let err_msg = res.unwrap_err().to_string();
        assert!(
            err_msg.contains("NSFileManager evict returned false"),
            "Error message should reflect NSFileManager: {err_msg}"
        );
    }

    #[cfg(not(target_os = "macos"))]
    {
        assert!(res.is_ok());
    }
}

#[test]
fn test_network_backend_cache_hit_and_eviction() {
    let temp = tempfile::tempdir().unwrap();
    let backend = NetworkShareBackend::default();
    assert_eq!(backend.kind(), StorageKind::NetworkShare);

    let remote_file = temp.path().join("remote_sample.jpg");
    std::fs::write(&remote_file, b"remote image data").unwrap();

    // 1. First materialize copies to staging
    let staged1 = backend.materialize(&remote_file).unwrap();
    assert!(staged1.exists());

    // 2. Second materialize returns the existing staged path (cache hit)
    let staged2 = backend.materialize(&remote_file).unwrap();
    assert_eq!(staged1, staged2);

    // 3. Evict unlinks staged copy
    backend.evict(&remote_file).unwrap();
    assert!(!staged1.exists());

    // 4. Evicting again is idempotent
    assert!(backend.evict(&remote_file).is_ok());

    // 5. Materialize on nonexistent file fails
    let nonexistent = temp.path().join("does_not_exist.jpg");
    assert!(backend.materialize(&nonexistent).is_err());
}

#[test]
fn test_detect_storage_backend_nonexistent_and_relative_paths() {
    // Non-existent deeply nested path must not panic during parent walking
    let backend = detect_storage_backend(Path::new(
        "some/deeply/nested/nonexistent/directory/test.jpg",
    ));
    assert_eq!(backend.kind(), StorageKind::LocalVolume);

    // Empty path must not panic
    let backend_empty = detect_storage_backend(Path::new(""));
    assert_eq!(backend_empty.kind(), StorageKind::LocalVolume);

    // Root path must not panic
    let backend_root = detect_storage_backend(Path::new("/"));
    assert_eq!(backend_root.kind(), StorageKind::LocalVolume);
}
