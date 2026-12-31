//! Thin macOS OS-integration helpers using `/usr/bin/open`.

// Narrowly scoped exception: macOS Finder/default-app/URL opening via `/usr/bin/open`.
#![allow(clippy::disallowed_methods)]

use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};

const OPEN_BIN: &str = "/usr/bin/open";

fn run_open(args: &[&std::ffi::OsStr], action: &str) -> Result<()> {
    let output = Command::new(OPEN_BIN)
        .args(args)
        .output()
        .with_context(|| format!("failed to invoke {OPEN_BIN} to {action}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "{OPEN_BIN} failed to {action} ({}): {}",
            output.status,
            stderr.trim()
        );
    }
    Ok(())
}

/// Opens `path` in the user's default macOS application.
///
/// # Errors
/// Returns an error if `/usr/bin/open` cannot be invoked or exits non-zero.
pub fn open_path_in_default_app(path: &Path) -> Result<()> {
    run_open(
        &[std::ffi::OsStr::new("--"), path.as_os_str()],
        &format!("open {}", path.display()),
    )
}

/// Reveals `path` in Finder using `/usr/bin/open -R`.
///
/// # Errors
/// Returns an error if `/usr/bin/open -R` cannot be invoked or exits non-zero.
pub fn reveal_in_finder(path: &Path) -> Result<()> {
    run_open(
        &[
            std::ffi::OsStr::new("-R"),
            std::ffi::OsStr::new("--"),
            path.as_os_str(),
        ],
        &format!("reveal {} in Finder", path.display()),
    )
}

/// Opens an `http://` or `https://` URL in the user's default browser.
///
/// # Errors
/// Returns an error if the URL scheme is not `http://`/`https://` or `/usr/bin/open` fails.
pub fn open_url(url: &str) -> Result<()> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        bail!("refusing to open non-http(s) URL: {url}");
    }
    run_open(&[std::ffi::OsStr::new(url)], &format!("open URL {url}"))
}
