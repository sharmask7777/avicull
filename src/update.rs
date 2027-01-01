//! # Self-Update Engine, GitHub Releases & Checksum Verification
//!
//! Provides automated and on-demand binary upgrades:
//! - Queries GitHub Releases API for the latest prebuilt macOS Apple Silicon release (2-second timeout).
//! - Downloads binaries and verifies cryptographic SHA-256 checksums (`avicull-aarch64-apple-darwin.tar.gz.sha256`).
//! - Atomically swaps running binaries using temporary files and POSIX `rename`.

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const GITHUB_REPO: &str = "sharmask7777/avicull";
const DEFAULT_CHECK_INTERVAL_SECS: u64 = 86400; // 24 hours

#[derive(Debug, Clone, PartialEq, Eq)]
struct Semver<'a> {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<&'a str>,
}

impl Semver<'_> {
    fn precedence_cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| compare_prerelease(&self.prerelease, &other.prerelease))
    }
}

fn is_valid_semver_identifier(identifier: &str) -> bool {
    !identifier.is_empty()
        && identifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn parse_semver_numeric(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if part.len() > 1 && part.starts_with('0') {
        return None;
    }
    part.parse::<u64>().ok()
}

fn is_valid_prerelease_identifier(identifier: &str) -> bool {
    if !is_valid_semver_identifier(identifier) {
        return false;
    }
    let numeric = identifier.bytes().all(|byte| byte.is_ascii_digit());
    !(numeric && identifier.len() > 1 && identifier.starts_with('0'))
}

fn parse_semver_full(v: &str) -> Option<Semver<'_>> {
    let trimmed = v.trim();
    let without_prefix = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (precedence_part, build_metadata) = match without_prefix.split_once('+') {
        Some((left, right)) => (left, Some(right)),
        None => (without_prefix, None),
    };
    if let Some(build) = build_metadata {
        if !build.split('.').all(is_valid_semver_identifier) {
            return None;
        }
    }
    let (core, prerelease_part) = match precedence_part.split_once('-') {
        Some((left, right)) => (left, Some(right)),
        None => (precedence_part, None),
    };
    let mut core_parts = core.split('.');
    let major = parse_semver_numeric(core_parts.next()?)?;
    let minor = parse_semver_numeric(core_parts.next()?)?;
    let patch = parse_semver_numeric(core_parts.next()?)?;
    if core_parts.next().is_some() {
        return None;
    }
    let prerelease = match prerelease_part {
        Some(raw) => {
            let mut identifiers = Vec::new();
            for identifier in raw.split('.') {
                if !is_valid_prerelease_identifier(identifier) {
                    return None;
                }
                identifiers.push(identifier);
            }
            identifiers
        }
        None => Vec::new(),
    };
    Some(Semver {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn compare_numeric_identifiers(a: &str, b: &str) -> Ordering {
    let a_trimmed = a.trim_start_matches('0');
    let b_trimmed = b.trim_start_matches('0');
    let a_norm = if a_trimmed.is_empty() { "0" } else { a_trimmed };
    let b_norm = if b_trimmed.is_empty() { "0" } else { b_trimmed };
    a_norm
        .len()
        .cmp(&b_norm.len())
        .then_with(|| a_norm.cmp(b_norm))
}

fn compare_prerelease_identifier(a: &str, b: &str) -> Ordering {
    let a_numeric = a.bytes().all(|byte| byte.is_ascii_digit());
    let b_numeric = b.bytes().all(|byte| byte.is_ascii_digit());
    match (a_numeric, b_numeric) {
        (true, true) => compare_numeric_identifiers(a, b),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}

fn compare_prerelease(a: &[&str], b: &[&str]) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            for (left, right) in a.iter().zip(b.iter()) {
                let ordering = compare_prerelease_identifier(left, right);
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            a.len().cmp(&b.len())
        }
    }
}

/// Parses a semantic version string (e.g. "v0.2.1", "0.2.1", "V1.0.0-rc1") into (major, minor, patch).
pub fn parse_semver(v: &str) -> Option<(u64, u64, u64)> {
    parse_semver_full(v).map(|version| (version.major, version.minor, version.patch))
}

/// Returns true if candidate is strictly newer than current according to semver ordering.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver_full(current), parse_semver_full(candidate)) {
        (Some(cur), Some(can)) => can.precedence_cmp(&cur) == Ordering::Greater,
        _ => false,
    }
}

/// Cached result of the periodic update check stored in user's cache directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckCache {
    pub last_checked_timestamp_secs: u64,
    pub latest_version: String,
    pub download_url: Option<String>,
}

impl UpdateCheckCache {
    /// Determines whether the cache interval has elapsed and a new check should be performed.
    pub fn should_check(&self, interval_secs: u64, current_timestamp_secs: u64) -> bool {
        current_timestamp_secs.saturating_sub(self.last_checked_timestamp_secs) >= interval_secs
    }

    /// Loads the update check cache from a JSON file.
    ///
    /// # Errors
    /// Returns an error if the network fetch, checksum verification, or atomic binary replacement fails.
    pub fn load_from_file(path: &Path) -> Result<Self> {
        let content = fs::read_to_string(path)
            .with_context(|| format!("Failed to read update cache from {}", path.display()))?;
        let cache: Self = serde_json::from_str(&content).with_context(|| {
            format!("Failed to parse update cache JSON from {}", path.display())
        })?;
        Ok(cache)
    }

    /// Persists the update check cache to a JSON file.
    ///
    /// # Errors
    /// Returns an error if the network fetch, checksum verification, or atomic binary replacement fails.
    pub fn save_to_file(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        fs::write(path, json)?;
        Ok(())
    }
}

/// Computes and verifies the SHA-256 checksum of a file on disk against an expected hexadecimal string.
///
/// # Errors
/// Returns an error if the network fetch, checksum verification, or atomic binary replacement fails.
pub fn verify_sha256_checksum(path: &Path, expected_hex: &str) -> Result<bool> {
    let output = std::process::Command::new("shasum")
        .arg("-a")
        .arg("256")
        .arg(path)
        .output()
        .context("Failed to execute shasum for checksum verification")?;

    if !output.status.success() {
        return Ok(false);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let calculated = stdout.split_whitespace().next().unwrap_or("");
    Ok(calculated.eq_ignore_ascii_case(expected_hex.trim()))
}

/// Atomically replaces a target executable binary with a staged new binary file.
///
/// # Errors
/// Returns an error if the network fetch, checksum verification, or atomic binary replacement fails.
pub fn atomic_replace_binary(target_bin: &Path, new_bin: &Path) -> Result<()> {
    let parent = target_bin.parent().unwrap_or_else(|| Path::new("."));
    let temp_dst = parent.join(format!(
        ".{}.tmp.{}",
        target_bin
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or("avicull"),
        std::process::id()
    ));

    fs::copy(new_bin, &temp_dst).with_context(|| {
        format!(
            "Failed to copy binary to temporary staging path {}",
            temp_dst.display()
        )
    })?;

    let mut perms = fs::metadata(&temp_dst)?.permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&temp_dst, perms)?;

    if let Err(e) = fs::rename(&temp_dst, target_bin) {
        let _ = fs::remove_file(&temp_dst);
        return Err(e).with_context(|| {
            format!(
                "Failed to atomically replace binary at {}",
                target_bin.display()
            )
        });
    }

    Ok(())
}

/// Metadata about a published GitHub release.
#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub tarball_url: String,
    pub sha256_url: String,
}

/// Structured result of a read-only update check against GitHub Releases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    /// Currently running package version string.
    pub current_version: String,
    /// Latest published release tag or version string from GitHub Releases.
    pub latest_version: String,
    /// Whether `latest_version` is strictly newer than `current_version` by semver ordering.
    pub update_available: bool,
    /// Optional download URL for the macOS Apple Silicon release tarball.
    pub download_url: Option<String>,
}

/// Evaluates whether a fetched [`ReleaseInfo`] is newer than `current_version` without side effects.
#[must_use]
pub fn evaluate_update_check(current_version: &str, release: &ReleaseInfo) -> UpdateCheckResult {
    UpdateCheckResult {
        current_version: current_version.to_string(),
        latest_version: release.tag_name.clone(),
        update_available: is_newer_version(current_version, &release.tag_name),
        download_url: Some(release.tarball_url.clone()),
    }
}

/// Checks GitHub Releases for a newer version without downloading or modifying any binary.
///
/// # Arguments
/// * `current_version` - Current semantic version string (e.g., `"0.2.82"` or `"v0.2.82"`).
///
/// # Returns
/// An [`UpdateCheckResult`] summarizing whether a newer release is available.
///
/// # Errors
/// Returns an error if querying the GitHub Releases API or parsing its JSON response fails.
pub fn check_latest_release_readonly(current_version: &str) -> Result<UpdateCheckResult> {
    let release = fetch_latest_release(GITHUB_REPO, 10)
        .context("Failed to retrieve latest release information from GitHub")?;
    Ok(evaluate_update_check(current_version, &release))
}

/// Fetches the latest published release information from the GitHub Releases API.
///
/// # Errors
/// Returns an error if the network fetch, checksum verification, or atomic binary replacement fails.
pub fn fetch_latest_release(repo: &str, timeout_secs: u32) -> Result<ReleaseInfo> {
    let api_url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let output = std::process::Command::new("curl")
        .args([
            "-sL",
            "--max-time",
            &timeout_secs.to_string(),
            "-H",
            "User-Agent: avicull",
            "-H",
            "Accept: application/vnd.github.v3+json",
            &api_url,
        ])
        .output()
        .context("Failed to query GitHub releases API via curl")?;

    if !output.status.success() {
        return Err(anyhow!(
            "GitHub releases API returned error exit code: {}",
            output.status
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let json: serde_json::Value = serde_json::from_str(&stdout)
        .with_context(|| format!("Failed to parse GitHub releases response: {stdout}"))?;

    let tag_name = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("tag_name not found in release response"))?
        .to_string();

    let tarball_url = format!(
        "https://github.com/{repo}/releases/latest/download/avicull-aarch64-apple-darwin.tar.gz"
    );
    let sha256_url = format!(
        "https://github.com/{repo}/releases/latest/download/avicull-aarch64-apple-darwin.tar.gz.sha256"
    );

    Ok(ReleaseInfo {
        tag_name,
        tarball_url,
        sha256_url,
    })
}

/// Resolves the default path to the update check cache file.
pub fn default_cache_path() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".cache/avicull/update_check.json"))
}

/// Checks for newer releases and returns a user-facing notice string if a new version is available.
/// Runs quickly with a short timeout and cached results so standard CLI execution is never degraded.
pub fn check_for_update_notice(current_version: &str) -> Option<String> {
    if std::env::var("AVICULL_NO_UPDATE_CHECK").is_ok() {
        return None;
    }

    let cache_path = default_cache_path()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();

    let mut cache =
        UpdateCheckCache::load_from_file(&cache_path).unwrap_or_else(|_| UpdateCheckCache {
            last_checked_timestamp_secs: 0,
            latest_version: current_version.to_string(),
            download_url: None,
        });

    if cache.should_check(DEFAULT_CHECK_INTERVAL_SECS, now) {
        // Fast 1.5-second timeout to avoid perceptible latency on offline or slow connections.
        // Always update the timestamp even on network failure so offline users do not incur
        // a repeated 2-second curl timeout on every CLI invocation until connectivity returns.
        cache.last_checked_timestamp_secs = now;
        if let Ok(rel) = fetch_latest_release(GITHUB_REPO, 2) {
            cache.latest_version = rel.tag_name;
            cache.download_url = Some(rel.tarball_url);
        }
        let _ = cache.save_to_file(&cache_path);
    }

    if is_newer_version(current_version, &cache.latest_version) {
        Some(format!(
            "[avicull] Note: A newer version of avicull is available (v{} -> {}). Run 'avicull update' to upgrade.",
            current_version.trim_start_matches('v'),
            cache.latest_version
        ))
    } else {
        None
    }
}

/// Unpacks a downloaded release tarball into a destination directory and locates the extracted `avicull` binary.
///
/// # Arguments
/// * `tarball_path` - Filesystem path to the `.tar.gz` archive.
/// * `target_dir` - Directory path where the archive contents should be extracted.
///
/// # Returns
/// A [`Result`] containing the [`PathBuf`] pointing to the extracted `avicull` binary executable.
///
/// # Errors
/// Returns an [`Err`] if:
/// - Either `tarball_path` or `target_dir` cannot be converted to valid UTF-8 strings.
/// - The `tar` subprocess fails to execute or exits with a non-zero status code.
/// - The extracted archive does not contain an `avicull` binary executable.
pub fn unpack_release_archive(tarball_path: &Path, target_dir: &Path) -> Result<PathBuf> {
    let tarball_str = tarball_path
        .to_str()
        .ok_or_else(|| anyhow!("Invalid UTF-8 in path"))?;
    let target_dir_str = target_dir
        .to_str()
        .ok_or_else(|| anyhow!("Invalid UTF-8 in path"))?;

    let unpack_status = std::process::Command::new("tar")
        .args(["-xzf", tarball_str, "-C", target_dir_str])
        .status()
        .context("Failed to execute tar command to unpack archive")?;

    if !unpack_status.success() {
        return Err(anyhow!("Failed to extract release archive"));
    }

    // Locate the newly unpacked binary in the target directory.
    // Always descend into the root itself: `tempfile::tempdir()` creates dot-prefixed
    // directories (`.tmpXXXXXX`), which `should_skip_dir` would otherwise prune at depth 0.
    let mut candidate_bin = None;
    for entry in walkdir::WalkDir::new(target_dir)
        .into_iter()
        .filter_entry(|e| {
            e.depth() == 0
                || !e.file_type().is_dir()
                || !crate::scanner::should_skip_dir(&e.file_name().to_string_lossy())
        })
        .flatten()
    {
        if entry.file_type().is_file() && entry.file_name() == "avicull" {
            candidate_bin = Some(entry.into_path());
            break;
        }
    }

    candidate_bin
        .ok_or_else(|| anyhow!("Could not find avicull executable inside extracted archive"))
}

/// Executes a self-update by downloading, checksum-verifying, and atomically installing the latest release.
///
/// # Errors
/// Returns an error if the network fetch, checksum verification, or atomic binary replacement fails.
pub fn perform_self_update(check_only: bool) -> Result<()> {
    let current_version = env!("CARGO_PKG_VERSION");
    println!("[avicull] Checking for updates against GitHub Releases ({GITHUB_REPO})...");

    let release = fetch_latest_release(GITHUB_REPO, 10)
        .context("Failed to retrieve latest release information from GitHub")?;

    let is_newer = is_newer_version(current_version, &release.tag_name);

    if !is_newer {
        println!(
            "[avicull] ✓ avicull is already up to date (current: v{}, latest: {}).",
            current_version, release.tag_name
        );
        return Ok(());
    }

    println!(
        "[avicull] Newer release found: v{} -> {}",
        current_version, release.tag_name
    );

    if check_only {
        println!("[avicull] Check mode enabled: skipping binary download and installation.");
        return Ok(());
    }

    let current_exe = std::env::current_exe()
        .context("Failed to determine path to currently running avicull binary")?;

    println!(
        "[avicull] Downloading {} and checksum...",
        release.tarball_url
    );
    let tmp = tempfile::tempdir().context("Failed to create temporary directory for update")?;
    let tarball_path = tmp.path().join("avicull-latest.tar.gz");
    let sha256_path = tmp.path().join("avicull-latest.tar.gz.sha256");

    let tarball_path_str = tarball_path
        .to_str()
        .ok_or_else(|| anyhow!("Invalid UTF-8 in path"))?;
    let sha256_path_str = sha256_path
        .to_str()
        .ok_or_else(|| anyhow!("Invalid UTF-8 in path"))?;

    let curl_tar = std::process::Command::new("curl")
        .args([
            "-sL",
            "--max-time",
            "60",
            "-o",
            tarball_path_str,
            &release.tarball_url,
        ])
        .output()
        .context("Failed to download release tarball")?;

    if !curl_tar.status.success() {
        return Err(anyhow!("Failed to download binary tarball from GitHub"));
    }

    let curl_sha = std::process::Command::new("curl")
        .args([
            "-sL",
            "--max-time",
            "30",
            "-o",
            sha256_path_str,
            &release.sha256_url,
        ])
        .output()
        .context("Failed to download release checksum")?;

    if !curl_sha.status.success() {
        return Err(anyhow!("Failed to download sha256 checksum from GitHub"));
    }

    let sha_content =
        fs::read_to_string(&sha256_path).context("Failed to read downloaded checksum file")?;
    let expected_hash = sha_content
        .split_whitespace()
        .next()
        .ok_or_else(|| anyhow!("Malformed sha256 file format"))?;

    println!("[avicull] Verifying SHA-256 checksum ({expected_hash})...");
    if !verify_sha256_checksum(&tarball_path, expected_hash)? {
        return Err(anyhow!(
            "Checksum mismatch! The downloaded binary archive may be corrupted or tampered with."
        ));
    }
    println!("[avicull] ✓ Checksum verified successfully.");

    println!("[avicull] Unpacking archive...");
    let new_binary = unpack_release_archive(&tarball_path, tmp.path())?;

    println!(
        "[avicull] Installing new binary to {}...",
        current_exe.display()
    );

    match atomic_replace_binary(&current_exe, &new_binary) {
        Ok(()) => {
            println!(
                "[avicull] ✓ Successfully updated avicull from v{} to {}!",
                current_version, release.tag_name
            );

            // Update local cache file with the new version
            if let Some(cache_path) = default_cache_path() {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                let cache = UpdateCheckCache {
                    last_checked_timestamp_secs: now,
                    latest_version: release.tag_name.clone(),
                    download_url: Some(release.tarball_url),
                };
                let _ = cache.save_to_file(&cache_path);
            }
            Ok(())
        }
        Err(e) => {
            if let Some(io_err) = e.root_cause().downcast_ref::<std::io::Error>() {
                if io_err.kind() == std::io::ErrorKind::PermissionDenied {
                    eprintln!(
                        "\n[avicull] Error: Permission denied writing to {}.",
                        current_exe.display()
                    );
                    eprintln!(
                        "[avicull] Please re-run the update command with administrative privileges:"
                    );
                    eprintln!("    sudo avicull update\n");
                    return Err(anyhow!(
                        "Permission denied updating binary in protected directory"
                    ));
                }
            }
            Err(e)
        }
    }
}
