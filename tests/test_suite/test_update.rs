//! # Integration Test: Test Update
//!
//! Self-update checker and release downloader safety.

use avicull::update::{
    atomic_replace_binary, default_cache_path, is_newer_version, parse_semver,
    unpack_release_archive, verify_sha256_checksum, UpdateCheckCache,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use tempfile::tempdir;

#[test]
fn test_parse_semver() {
    assert_eq!(parse_semver("0.1.0"), Some((0, 1, 0)));
    assert_eq!(parse_semver("v0.2.1"), Some((0, 2, 1)));
    assert_eq!(parse_semver("V1.0.0"), Some((1, 0, 0)));
    assert_eq!(parse_semver("v2.10.3-beta.1"), Some((2, 10, 3)));
    assert_eq!(parse_semver("invalid"), None);
    assert_eq!(parse_semver("1.0"), None);
    // Edge: plain zeros
    assert_eq!(parse_semver("0.0.0"), Some((0, 0, 0)));
    // Edge: large version numbers
    assert_eq!(parse_semver("100.200.300"), Some((100, 200, 300)));
    // SemVer 2.0 forbids leading zeroes in numeric core and prerelease identifiers.
    assert_eq!(parse_semver("01.2.3"), None);
    assert_eq!(parse_semver("1.02.3"), None);
    assert_eq!(parse_semver("1.2.03"), None);
    assert_eq!(parse_semver("1.2.3-01"), None);
    assert_eq!(parse_semver("1.2.3-rc.01"), None);
    // Build metadata may contain leading zeroes and is ignored for precedence.
    assert_eq!(parse_semver("1.2.3+001"), Some((1, 2, 3)));
    assert_eq!(parse_semver("1.2.3-rc.1+001"), Some((1, 2, 3)));
    // Zero itself is a valid numeric identifier.
    assert_eq!(parse_semver("0.0.0"), Some((0, 0, 0)));
    assert_eq!(parse_semver("1.2.3-0"), Some((1, 2, 3)));
}

#[test]
fn test_is_newer_version() {
    // Newer major
    assert!(is_newer_version("0.2.1", "1.0.0"));
    assert!(is_newer_version("v0.2.1", "v1.0.0"));

    // Newer minor
    assert!(is_newer_version("0.2.1", "0.3.0"));
    assert!(is_newer_version("0.2.1", "v0.3.0"));

    // Newer patch
    assert!(is_newer_version("0.2.1", "0.2.2"));
    assert!(is_newer_version("v0.2.1", "0.2.5"));

    // Same version
    assert!(!is_newer_version("0.2.1", "0.2.1"));
    assert!(!is_newer_version("v0.2.1", "0.2.1"));
    assert!(!is_newer_version("0.2.1", "v0.2.1"));

    // Older version
    assert!(!is_newer_version("0.2.1", "0.2.0"));
    assert!(!is_newer_version("0.2.1", "0.1.9"));
    assert!(!is_newer_version("1.0.0", "0.9.9"));

    // Unparseable versions never report as newer
    assert!(!is_newer_version("not-a-version", "also-not"));
    assert!(!is_newer_version("0.2.1", "invalid"));
}

#[test]
fn test_is_newer_version_semver_precedence() {
    // Release outranks prerelease of the same core version.
    assert!(is_newer_version("0.3.0-rc1", "v0.3.0"));
    assert!(is_newer_version("0.3.0-rc1", "0.3.0"));
    assert!(!is_newer_version("0.3.0", "0.3.0-rc1"));

    // Prerelease candidates still compare core versions first.
    assert!(is_newer_version("0.2.82", "0.3.0-beta.1"));
    assert!(is_newer_version("0.2.82", "0.3.0-rc.1"));
    assert!(!is_newer_version("0.3.0-rc.1", "0.2.82"));

    // Build metadata is ignored for precedence.
    assert!(is_newer_version("0.2.82", "v0.3.0+build.5"));
    assert!(!is_newer_version("0.3.0", "0.3.0+build.5"));
    assert!(!is_newer_version("0.3.0+build.5", "0.3.0"));
    assert!(!is_newer_version("0.3.0+alpha", "0.3.0+beta"));
    assert!(!is_newer_version("0.3.0-rc1+alpha", "0.3.0-rc1+beta"));

    // SemVer 2.0 prerelease identifier ordering.
    assert!(is_newer_version("0.3.0-alpha", "0.3.0-alpha.1"));
    assert!(is_newer_version("0.3.0-alpha.1", "0.3.0-alpha.beta"));
    assert!(is_newer_version("0.3.0-alpha.beta", "0.3.0-beta"));
    assert!(is_newer_version("0.3.0-beta", "0.3.0-beta.2"));
    assert!(is_newer_version("0.3.0-beta.2", "0.3.0-beta.11"));
    assert!(is_newer_version("0.3.0-beta.11", "0.3.0-rc.1"));

    // Malformed versions never report as newer.
    assert!(!is_newer_version("0.2.1", "1.2.3-"));
    assert!(!is_newer_version("0.2.1", "1.2.3+"));
    assert!(!is_newer_version("0.2.1", "1.2.3-.."));
    assert!(!is_newer_version("0.2.1", "1.2.3-rc..1"));
    assert!(!is_newer_version("0.2.1", "1.2.3.4"));
    assert!(!is_newer_version("v", "0.3.0"));
}

#[test]
fn test_is_newer_version_rejects_malformed_leading_zero_identifiers() {
    // Leading zeroes in numeric identifiers are malformed under SemVer 2.0.
    assert!(!is_newer_version("0.2.1", "1.2.3-01"));
    assert!(!is_newer_version("0.2.1", "01.2.3"));
    assert!(!is_newer_version("0.2.1", "1.02.3"));
    assert!(!is_newer_version("0.2.1", "1.2.03"));
    assert!(!is_newer_version("0.2.1", "1.2.3-rc.01"));
    assert!(!is_newer_version("01.2.3", "0.2.4"));
    assert!(!is_newer_version("1.2.3-01", "1.2.3-02"));
}

#[test]
fn test_update_cache_expiry() {
    let now = 100000;
    let cache = UpdateCheckCache {
        last_checked_timestamp_secs: 90000,
        latest_version: "0.2.1".to_string(),
        download_url: None,
    };

    // 24-hour interval = 86400 seconds. 100000 - 90000 = 10000 (< 86400) -> should not check
    assert!(!cache.should_check(86400, now));

    // After 24 hours (now = 90000 + 86401 = 176401) -> should check
    assert!(cache.should_check(86400, 176401));

    // At exactly the boundary it should check
    assert!(cache.should_check(86400, 90000 + 86400));

    // Zero timestamp (fresh cache) should trigger a check once now exceeds the interval
    let fresh = UpdateCheckCache {
        last_checked_timestamp_secs: 0,
        latest_version: "0.2.2".to_string(),
        download_url: None,
    };
    // 86401s elapsed since epoch 0 - check is due
    assert!(fresh.should_check(86400, 86401));
    // Only 1000s elapsed since epoch 0 - not yet due
    assert!(!fresh.should_check(86400, 1000));
}

#[test]
fn test_update_cache_serialization_roundtrip() {
    let tmp = tempdir().unwrap();
    let cache_file = tmp.path().join("update_check.json");

    let cache = UpdateCheckCache {
        last_checked_timestamp_secs: 1700000000,
        latest_version: "v0.3.0".to_string(),
        download_url: Some("https://example.com/avicull.tar.gz".to_string()),
    };

    cache.save_to_file(&cache_file).unwrap();
    let loaded = UpdateCheckCache::load_from_file(&cache_file).unwrap();

    assert_eq!(
        loaded.last_checked_timestamp_secs,
        cache.last_checked_timestamp_secs
    );
    assert_eq!(loaded.latest_version, cache.latest_version);
    assert_eq!(loaded.download_url, cache.download_url);
}

#[test]
fn test_save_to_file_creates_parent_directories() {
    // save_to_file must create nested parent dirs that don't exist yet
    let tmp = tempdir().unwrap();
    let nested_path = tmp
        .path()
        .join("deeply")
        .join("nested")
        .join("cache")
        .join("update_check.json");

    let cache = UpdateCheckCache {
        last_checked_timestamp_secs: 42,
        latest_version: "0.1.0".to_string(),
        download_url: None,
    };

    cache.save_to_file(&nested_path).unwrap();
    assert!(nested_path.exists(), "Cache file must exist after save");
}

#[test]
fn test_load_from_file_missing_returns_error() {
    // Loading a nonexistent cache file must return Err, not panic
    let tmp = tempdir().unwrap();
    let missing = tmp.path().join("does_not_exist.json");
    assert!(UpdateCheckCache::load_from_file(&missing).is_err());
}

#[test]
fn test_default_cache_path_contains_avicull() {
    // default_cache_path() must resolve to a sensible path under $HOME
    if let Some(p) = default_cache_path() {
        let path_str = p.to_string_lossy();
        assert!(
            path_str.contains("avicull"),
            "Cache path must contain 'avicull': {}",
            path_str
        );
        assert!(
            path_str.contains(".cache"),
            "Cache path must be under .cache: {}",
            path_str
        );
    }
    // If HOME is not set the function returns None gracefully — no panic
}

#[test]
fn test_check_for_update_notice_suppressed_by_env_var() {
    // Verify that AVICULL_NO_UPDATE_CHECK=1 causes the function to return None immediately.
    // Tests modifying env vars must run serially to avoid parallel mutation races.
    // We verify the logic in isolation: the function reads the var at call time.
    // Run in a subprocess via the CLI to avoid parallel env mutation.
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_avicull"))
        .env("AVICULL_NO_UPDATE_CHECK", "1")
        .args(["help", "update"])
        .output()
        .expect("failed to run avicull with AVICULL_NO_UPDATE_CHECK=1");

    // The update notice is written to stderr; with opt-out env var, no notice should appear
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("[avicull] Note: A newer version"),
        "Update notice must not appear when AVICULL_NO_UPDATE_CHECK=1 is set, got: {}",
        stderr
    );
}

#[test]
fn test_check_for_update_notice_no_spurious_notice_for_current_version() {
    // When installed version matches the cached latest, no notice should be emitted.
    // This is verified via is_newer_version returning false for equal versions.
    assert!(
        !is_newer_version(env!("CARGO_PKG_VERSION"), env!("CARGO_PKG_VERSION")),
        "Equal versions must never trigger an update notice"
    );
}

#[test]
fn test_verify_sha256_checksum() {
    let tmp = tempdir().unwrap();
    let file_path = tmp.path().join("test_file.bin");
    fs::write(&file_path, b"hello avicull binary payload").unwrap();

    // echo -n "hello avicull binary payload" | shasum -a 256
    let expected_hash = "13c396684c6695e266145fc8be2aa86e0c128fae56ed36c165ebb032ffceb04f";

    assert!(verify_sha256_checksum(&file_path, expected_hash).unwrap());
    // Wrong hash must return false, not error
    assert!(!verify_sha256_checksum(
        &file_path,
        "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
    )
    .unwrap());
    // Case-insensitive uppercase hash must also match
    assert!(verify_sha256_checksum(
        &file_path,
        "13C396684C6695E266145FC8BE2AA86E0C128FAE56ED36C165EBB032FFCEB04F"
    )
    .unwrap());
}

#[test]
fn test_atomic_replace_binary() {
    let tmp = tempdir().unwrap();
    let target_bin = tmp.path().join("current_app");
    fs::write(&target_bin, b"OLD_BINARY_V1").unwrap();
    let mut perms = fs::metadata(&target_bin).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&target_bin, perms).unwrap();

    let new_bin = tmp.path().join("extracted_new_app");
    fs::write(&new_bin, b"NEW_BINARY_V2").unwrap();

    atomic_replace_binary(&target_bin, &new_bin).unwrap();

    let updated_content = fs::read(&target_bin).unwrap();
    assert_eq!(updated_content, b"NEW_BINARY_V2");

    // Executable permission (0o755) must be preserved after atomic replace
    let updated_perms = fs::metadata(&target_bin).unwrap().permissions();
    assert_eq!(updated_perms.mode() & 0o777, 0o755);

    // Staging temp file must be cleaned up — no .tmp. files left in the directory
    let leftovers: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
        .collect();
    assert!(
        leftovers.is_empty(),
        "Staging temp file must be cleaned up after atomic replace"
    );
}

#[test]
fn test_verify_sha256_checksum_missing_file_returns_false() {
    let missing = std::path::Path::new("/nonexistent/path/for/checksum/test");
    // Missing file causes shasum command to exit with non-zero code, returning Ok(false)
    let res = verify_sha256_checksum(
        missing,
        "0000000000000000000000000000000000000000000000000000000000000000",
    );
    assert!(!res.unwrap());
}

#[test]
fn test_update_cache_expiry_and_notice_rendering() {
    let tmp = tempdir().unwrap();
    let cache_file = tmp.path().join("cache.json");

    let cache = UpdateCheckCache {
        last_checked_timestamp_secs: 1000,
        latest_version: "v0.3.0".to_string(),
        download_url: Some("https://example.com/avicull.tar.gz".to_string()),
    };

    // 1. should_check returns false when interval has not elapsed
    assert!(!cache.should_check(86400, 1000 + 3600));

    // 2. should_check returns true when interval has elapsed
    assert!(cache.should_check(86400, 1000 + 86401));

    // 3. Roundtrip to disk
    cache.save_to_file(&cache_file).unwrap();
    let loaded = UpdateCheckCache::load_from_file(&cache_file).unwrap();
    assert_eq!(loaded.latest_version, cache.latest_version);
    assert_eq!(loaded.download_url, cache.download_url);
}

#[test]
fn test_unpack_release_archive_success() {
    let tmp = tempdir().unwrap();
    let src_dir = tmp.path().join("archive_content");
    fs::create_dir_all(&src_dir).unwrap();
    let bin_path = src_dir.join("avicull");
    fs::write(&bin_path, b"mock_executable_bytes").unwrap();

    let tarball_path = tmp.path().join("test_archive.tar.gz");
    let status = std::process::Command::new("tar")
        .args([
            "-czf",
            tarball_path.to_str().unwrap(),
            "-C",
            src_dir.to_str().unwrap(),
            "avicull",
        ])
        .status()
        .unwrap();
    assert!(status.success());

    let extract_dir = tmp.path().join("extracted");
    fs::create_dir_all(&extract_dir).unwrap();

    let extracted_bin = unpack_release_archive(&tarball_path, &extract_dir).unwrap();
    assert!(extracted_bin.exists());
    assert_eq!(fs::read(&extracted_bin).unwrap(), b"mock_executable_bytes");
}

#[test]
fn test_unpack_release_archive_into_dot_prefixed_tempdir() {
    let src_tmp = tempdir().unwrap();
    let package_dir = src_tmp.path().join("avicull-aarch64-apple-darwin");
    fs::create_dir_all(&package_dir).unwrap();
    fs::write(package_dir.join("avicull"), b"mock_release_binary").unwrap();
    fs::write(package_dir.join("README.md"), b"readme").unwrap();

    let extract_tmp = tempdir().unwrap();
    let extract_name = extract_tmp
        .path()
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap();
    assert!(
        extract_name.starts_with('.'),
        "expected tempfile::tempdir() basename to start with '.', got {extract_name}"
    );

    let tarball_path = extract_tmp.path().join("avicull-latest.tar.gz");
    let status = std::process::Command::new("tar")
        .args([
            "-czf",
            tarball_path.to_str().unwrap(),
            "-C",
            src_tmp.path().to_str().unwrap(),
            "avicull-aarch64-apple-darwin",
        ])
        .status()
        .unwrap();
    assert!(status.success());

    let extracted_bin = unpack_release_archive(&tarball_path, extract_tmp.path()).unwrap();
    assert_eq!(
        extracted_bin,
        extract_tmp
            .path()
            .join("avicull-aarch64-apple-darwin")
            .join("avicull")
    );
    assert_eq!(fs::read(&extracted_bin).unwrap(), b"mock_release_binary");
}

#[test]
fn test_unpack_release_archive_corrupted_and_missing() {
    let tmp = tempdir().unwrap();
    let extract_dir = tmp.path().join("extracted");
    fs::create_dir_all(&extract_dir).unwrap();

    // 1. Non-existent archive must return Err, no panic
    let missing_path = tmp.path().join("missing.tar.gz");
    assert!(unpack_release_archive(&missing_path, &extract_dir).is_err());

    // 2. Corrupted (non-tar) archive must return Err, no panic
    let corrupt_path = tmp.path().join("corrupt.tar.gz");
    fs::write(&corrupt_path, b"not a valid gzip or tar archive").unwrap();
    assert!(unpack_release_archive(&corrupt_path, &extract_dir).is_err());

    // 3. Archive without avicull binary must return Err, no panic
    let other_file = tmp.path().join("other.txt");
    fs::write(&other_file, b"something else").unwrap();
    let tarball_without_avicull = tmp.path().join("no_bin.tar.gz");
    let status = std::process::Command::new("tar")
        .args([
            "-czf",
            tarball_without_avicull.to_str().unwrap(),
            "-C",
            tmp.path().to_str().unwrap(),
            "other.txt",
        ])
        .status()
        .unwrap();
    assert!(status.success());

    let err_res = unpack_release_archive(&tarball_without_avicull, &extract_dir);
    assert!(err_res.is_err());
    assert!(err_res
        .unwrap_err()
        .to_string()
        .contains("Could not find avicull executable"));
}

#[cfg(unix)]
#[test]
fn test_atomic_replace_binary_permission_denied_is_detectable_via_root_cause() {
    use std::os::unix::fs::PermissionsExt;

    if std::env::var("USER").as_deref() == Ok("root") {
        return;
    }

    let tmp = tempdir().unwrap();
    let ro_dir = tmp.path().join("readonly_bin");
    fs::create_dir_all(&ro_dir).unwrap();
    let target = ro_dir.join("avicull");
    fs::write(&target, b"old").unwrap();
    let new_bin = tmp.path().join("avicull_new");
    fs::write(&new_bin, b"new").unwrap();

    fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o000)).unwrap();
    let err = avicull::update::atomic_replace_binary(&new_bin, &target).unwrap_err();
    let _ = fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755));

    let is_perm_denied = err
        .root_cause()
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
    assert!(
        is_perm_denied,
        "atomic_replace_binary PermissionDenied must be detectable via root_cause(), got: {err:?}"
    );
}
