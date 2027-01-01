//! UI-only preference persistence stored strictly at
//! `~/Library/Application Support/avicull/gui_state.json`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
/// Debounce window coalescing rapid preference toggles on the background writer.
const PREFS_DEBOUNCE: Duration = Duration::from_millis(75);
/// Maximum time a flush waits for the background writer to acknowledge.
const PREFS_FLUSH_TIMEOUT: Duration = Duration::from_secs(5);

enum PrefsSaveCommand {
    Save(GuiPrefs),
    Flush(mpsc::Sender<()>),
}

/// Debounced background preference writer that keeps disk I/O off the UI thread.
pub struct PrefsWriter {
    tx: Option<mpsc::Sender<PrefsSaveCommand>>,
    path: PathBuf,
}

impl PrefsWriter {
    /// Spawns a background writer for the canonical macOS preferences path.
    ///
    /// Returns `None` when `$HOME` is unset or empty.
    #[must_use]
    pub fn spawn_default() -> Option<Self> {
        let path = GuiPrefs::default_path().ok()?;
        Some(Self::spawn(path))
    }

    /// Spawns a background writer targeting `path`.
    ///
    /// If the writer thread cannot be spawned, saves fall back to synchronous `save_to` calls
    /// instead of silently dropping persistence.
    #[must_use]
    pub fn spawn(path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let worker_path = path.clone();
        let spawned = thread::Builder::new()
            .name("avicull-prefs".to_string())
            .spawn(move || prefs_writer_loop(&worker_path, &rx))
            .is_ok();
        Self {
            tx: spawned.then_some(tx),
            path,
        }
    }

    /// Saves the latest preferences snapshot on the background writer (or synchronously as a
    /// fallback if the background thread could not be spawned).
    pub fn request_save(&self, prefs: &GuiPrefs) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(PrefsSaveCommand::Save(prefs.clone()));
        } else {
            let _ = prefs.save_to(&self.path);
        }
    }

    /// Test-only writer that defers disk persistence until an explicit flush arrives.
    ///
    /// This makes quit-time flush ordering deterministic: the prefs file stays absent
    /// until `flush_timeout` is actually invoked with a usable budget.
    #[cfg(test)]
    pub(crate) fn spawn_flush_only_for_test(path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let worker_path = path.clone();
        let spawned = thread::Builder::new()
            .name("avicull-prefs-test".to_string())
            .spawn(move || {
                let mut latest: Option<GuiPrefs> = None;
                while let Ok(command) = rx.recv() {
                    match command {
                        PrefsSaveCommand::Save(prefs) => latest = Some(prefs),
                        PrefsSaveCommand::Flush(reply) => {
                            if let Some(prefs) = latest.take() {
                                let _ = prefs.save_to(&worker_path);
                            }
                            let _ = reply.send(());
                        }
                    }
                }
            })
            .is_ok();
        Self {
            tx: spawned.then_some(tx),
            path,
        }
    }

    /// Blocks up to [`PREFS_FLUSH_TIMEOUT`] for previously queued saves to finish.
    pub fn flush(&self) {
        self.flush_timeout(PREFS_FLUSH_TIMEOUT);
    }

    /// Blocks up to `timeout` for previously queued saves to finish (off the UI thread).
    pub fn flush_timeout(&self, timeout: Duration) {
        if timeout.is_zero() {
            return;
        }
        let Some(tx) = &self.tx else {
            return;
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        if tx.send(PrefsSaveCommand::Flush(reply_tx)).is_ok() {
            let _ = reply_rx.recv_timeout(timeout);
        }
    }
}

fn prefs_writer_loop(path: &Path, rx: &mpsc::Receiver<PrefsSaveCommand>) {
    while let Ok(first) = rx.recv() {
        let mut latest = None;
        let mut flushes = Vec::new();
        match first {
            PrefsSaveCommand::Save(prefs) => latest = Some(prefs),
            PrefsSaveCommand::Flush(tx) => flushes.push(tx),
        }
        if latest.is_some() {
            thread::sleep(PREFS_DEBOUNCE);
            loop {
                match rx.try_recv() {
                    Ok(PrefsSaveCommand::Save(prefs)) => latest = Some(prefs),
                    Ok(PrefsSaveCommand::Flush(tx)) => flushes.push(tx),
                    Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
                }
            }
        }
        if let Some(prefs) = latest {
            let _ = prefs.save_to(path);
        }
        for tx in flushes {
            let _ = tx.send(());
        }
    }
}

/// Persisted UI layout and session preferences for `avicull_gui`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiPrefs {
    /// Recently opened archive root paths (UI convenience only).
    pub recent_archives: Vec<PathBuf>,
    /// Whether the left sidebar is expanded.
    pub left_sidebar_open: bool,
    /// Whether the right inspector drawer is expanded.
    pub right_inspector_open: bool,
    /// Width of the left sidebar in logical pixels.
    pub left_width: f32,
    /// Width of the right inspector drawer in logical pixels.
    pub right_width: f32,
    /// Grid thumbnail target edge length in logical pixels.
    pub thumb_size: f32,
    /// Whether species edits propagate across the photo's burst by default.
    pub propagate_burst: bool,
    /// Last recorded window `(width, height)` in logical pixels.
    pub window_size: Option<(f32, f32)>,
}

impl Default for GuiPrefs {
    fn default() -> Self {
        Self {
            recent_archives: Vec::new(),
            left_sidebar_open: true,
            right_inspector_open: true,
            left_width: 240.0,
            right_width: 300.0,
            thumb_size: 180.0,
            propagate_burst: false,
            window_size: None,
        }
    }
}

impl GuiPrefs {
    /// Returns the canonical macOS Application Support path for `gui_state.json`.
    ///
    /// # Errors
    /// Returns an error if `$HOME` is unset or empty.
    pub fn default_path() -> Result<PathBuf> {
        let home = std::env::var_os("HOME").context("HOME environment variable is not set")?;
        if home.is_empty() {
            anyhow::bail!("HOME environment variable is empty");
        }
        Ok(PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("avicull")
            .join("gui_state.json"))
    }

    /// Loads preferences from `~/Library/Application Support/avicull/gui_state.json`.
    ///
    /// Missing, unreadable, or corrupt files safely fall back to [`GuiPrefs::default`].
    #[must_use]
    pub fn load() -> Self {
        Self::default_path()
            .ok()
            .map_or_else(Self::default, |path| Self::load_from(&path))
    }

    /// Loads preferences from an explicit path, falling back to [`GuiPrefs::default`]
    /// if the file is missing, unreadable, or contains invalid JSON.
    #[must_use]
    pub fn load_from(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    /// Atomically saves preferences to `~/Library/Application Support/avicull/gui_state.json`.
    ///
    /// # Errors
    /// Returns an error if `$HOME` cannot be resolved or the atomic write fails.
    pub fn save(&self) -> Result<()> {
        let path = Self::default_path()?;
        self.save_to(&path)
    }

    /// Atomically writes serialized JSON to `path` via a sibling temporary file and rename.
    ///
    /// # Errors
    /// Returns an error if directory creation, serialization, temp-file write, sync, or rename fails.
    // Narrowly scoped exception: atomic temp-write + rename strictly for GUI prefs JSON
    // (~/Library/Application Support/avicull/gui_state.json), never archive files.
    #[allow(clippy::disallowed_methods)]
    pub fn save_to(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_vec_pretty(self).context("failed to serialize GUI prefs")?;
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create prefs dir {}", parent.display()))?;

        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("gui_state.json");
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

        let write_result = (|| -> Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)
                .with_context(|| format!("failed to create temp prefs {}", tmp_path.display()))?;
            file.write_all(&json)
                .with_context(|| format!("failed to write temp prefs {}", tmp_path.display()))?;
            file.sync_all()
                .with_context(|| format!("failed to sync temp prefs {}", tmp_path.display()))?;
            drop(file);
            std::fs::rename(&tmp_path, path).with_context(|| {
                format!(
                    "failed to atomically replace prefs {} from {}",
                    path.display(),
                    tmp_path.display()
                )
            })?;
            Ok(())
        })();

        if write_result.is_err() {
            let _ = std::fs::remove_file(&tmp_path);
        }
        write_result
    }
}
