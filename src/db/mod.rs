//! # Manifest Database & Atomic SQLite Operations
//!
//! Organizes state persistence across avicull runs:
//! - **Schema Versioning**: Embedded SQL migrations for bundle classifications, hardlink journals, and directory locations.
//! - **Two-Phase Journaling**: Hard link creations and in-place file renames are logged with status `"planned"`
//!   before executing disk writes, guaranteeing atomic crash recovery.
//! - **Sub-Second Delta Re-runs**: In-memory [`ExistingBundleMap`] caches previously processed bundles by
//!   APFS inode, relative path, and portable `(trip_folder, original_stem)` keys, bypassing neural inference
//!   on subsequent runs.

use crate::types::{AssetBundle, AvicullError, BundleDecision, OrganizationMode};
use anyhow::Result;
use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

mod bundles;
mod embeddings;
mod locations;
mod operations;
mod rollup;
mod schema;
mod search;

pub use embeddings::{
    deserialize_embedding_512, insert_bundle_decision, migrate_bundle_decisions, migrate_db,
    query_decisions, serialize_embedding_512, QueriedDecision,
};

#[derive(Debug, Clone, PartialEq)]

pub struct HardlinkOperation {
    pub op_id: Option<i64>,
    pub run_id: String,
    pub bundle_id: String,
    pub source_path: PathBuf,
    pub dest_path: PathBuf,
    pub source_inode: u64,
    pub status: String, // "planned", "linked", "unlinked", "renamed", "reverted"
    pub operation_type: String, // "hardlink", "in_place_rename"
    pub executed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingFailure {
    pub bundle_id: String,
    pub run_id: String,
    pub primary_path: PathBuf,
    pub error_message: String,
    pub status: String,
    pub failed_at: String,
}

/// Record of synchronization state between a parent manifest and a child trip manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildSyncRecord {
    /// Relative path key of the child directory (e.g. `"2024_05_Kaziranga"`).
    pub child_rel_path: String,
    /// Path to the child manifest database file.
    pub manifest_path: String,
    /// Latest run identifier of the child trip at synchronization time.
    pub child_last_run_id: String,
    /// ISO 8601 timestamp of when the child manifest was imported.
    pub imported_at: String,
    /// Number of asset bundles imported from the child manifest.
    pub bundle_count: usize,
    /// Content fingerprint from `child_state_fingerprint` at sync time.
    /// Retained under the legacy column/field name for schema and public-API compatibility.
    pub deep_mtime_secs: i64,
}

/// Summary metadata and row counts for a recorded run in `manifest.sqlite`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSummary {
    /// Unique run identifier.
    pub run_id: String,
    /// ISO 8601 start timestamp.
    pub started_at: String,
    /// Optional ISO 8601 completion timestamp.
    pub completed_at: Option<String>,
    /// Organization mode parsed from `config_json`, if present.
    pub mode: Option<OrganizationMode>,
    /// Whether the run was executed in dry-run mode.
    pub dry_run: bool,
    /// Number of rows in `bundles` referencing this `run_id`.
    pub bundle_count: usize,
    /// Number of rows in `hardlink_operations` referencing this `run_id`.
    pub op_count: usize,
}

pub struct ManifestDb {
    conn: Arc<Mutex<Connection>>,
}

/// Cache map for existing bundles indexed by bundle_id, source_inode, relative_path, and portable key.
#[derive(Debug, Clone, Default)]
pub struct ExistingBundleMap {
    pub by_id: std::collections::HashMap<String, (BundleDecision, AssetBundle)>,
    pub by_inode: std::collections::HashMap<u64, (BundleDecision, AssetBundle)>,
    pub by_relative_path: std::collections::HashMap<PathBuf, (BundleDecision, AssetBundle)>,
    pub by_portable_key: std::collections::HashMap<(String, String), (BundleDecision, AssetBundle)>,
}

impl ExistingBundleMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
            && self.by_inode.is_empty()
            && self.by_relative_path.is_empty()
            && self.by_portable_key.is_empty()
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.by_id.contains_key(key)
    }

    pub fn get(&self, key: &str) -> Option<&(BundleDecision, AssetBundle)> {
        self.by_id.get(key)
    }

    pub fn get_by_portable_key(
        &self,
        trip_folder_name: &str,
        original_stem: &str,
    ) -> Option<&(BundleDecision, AssetBundle)> {
        self.by_portable_key
            .get(&(trip_folder_name.to_string(), original_stem.to_string()))
    }

    pub fn get_by_relative_path(
        &self,
        relative_path: &Path,
    ) -> Option<&(BundleDecision, AssetBundle)> {
        self.by_relative_path.get(relative_path)
    }

    pub fn get_by_bundle(&self, bundle: &AssetBundle) -> Option<&(BundleDecision, AssetBundle)> {
        self.by_id
            .get(&bundle.bundle_id)
            .or_else(|| {
                if bundle.source_inode != 0 {
                    self.by_inode.get(&bundle.source_inode)
                } else {
                    None
                }
            })
            .or_else(|| {
                bundle
                    .relative_path
                    .as_ref()
                    .and_then(|rel| self.by_relative_path.get(rel))
            })
            .or_else(|| {
                self.by_portable_key.get(&(
                    bundle.trip_folder_name.clone(),
                    bundle.original_stem.clone(),
                ))
            })
            .or_else(|| {
                self.by_portable_key
                    .iter()
                    .find_map(|((trip, stem), entry)| {
                        if *trip == bundle.trip_folder_name
                            && (bundle.original_stem == *stem
                                || bundle.original_stem.starts_with(&format!("{stem}_")))
                        {
                            Some(entry)
                        } else {
                            None
                        }
                    })
            })
    }

    /// Removes a bundle from all map indices.
    pub fn remove(&mut self, bundle_id: &str) -> Option<(BundleDecision, AssetBundle)> {
        if let Some(removed) = self.by_id.remove(bundle_id) {
            let inode = removed.1.source_inode;
            let rel_path = removed.1.relative_path.clone();
            let key = (
                removed.1.trip_folder_name.clone(),
                removed.1.original_stem.clone(),
            );
            if inode != 0 {
                self.by_inode.remove(&inode);
            }
            if let Some(rel) = rel_path {
                self.by_relative_path.remove(&rel);
            }
            self.by_portable_key.remove(&key);
            Some(removed)
        } else {
            None
        }
    }

    /// Updates the decision for a bundle across all map indices.
    pub fn update_decision(&mut self, bundle_id: &str, new_decision: BundleDecision) {
        if let Some(entry) = self.by_id.get_mut(bundle_id) {
            entry.0 = new_decision.clone();
            let inode = entry.1.source_inode;
            let rel_path = entry.1.relative_path.clone();
            let key = (
                entry.1.trip_folder_name.clone(),
                entry.1.original_stem.clone(),
            );

            if inode != 0 {
                if let Some(inode_entry) = self.by_inode.get_mut(&inode) {
                    inode_entry.0 = new_decision.clone();
                }
            }
            if let Some(rel) = rel_path {
                if let Some(rel_entry) = self.by_relative_path.get_mut(&rel) {
                    rel_entry.0 = new_decision.clone();
                }
            }
            if let Some(key_entry) = self.by_portable_key.get_mut(&key) {
                key_entry.0 = new_decision;
            }
        }
    }
}

impl ManifestDb {
    /// Opens or creates the SQLite manifest database and initializes schemas.
    ///
    /// # Arguments
    /// * `db_path` - Path to the SQLite manifest file.
    ///
    /// # Returns
    /// A [`ManifestDb`] handle wrapping the initialized connection.
    ///
    /// # Errors
    /// Returns [`AvicullError`] if directory creation, SQLite opening, or schema initialization fails.
    pub fn open_or_create(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let conn = Connection::open(db_path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        schema::init_schema(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Opens an existing SQLite manifest database (or creates it if missing).
    ///
    /// # Arguments
    /// * `db_path` - Path to the SQLite manifest file.
    ///
    /// # Returns
    /// A [`ManifestDb`] handle.
    ///
    /// # Errors
    /// Returns [`AvicullError`] if opening or schema initialization fails.
    pub fn open(db_path: &Path) -> Result<Self> {
        Self::open_or_create(db_path)
    }

    /// Opens an existing SQLite manifest database in read-only mode without creating directories
    /// or running schema migrations.
    pub(crate) fn open_read_only(db_path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Returns a reference to the underlying connection mutex for testing or diagnostics.
    #[doc(hidden)]
    pub fn raw_conn(&self) -> &Arc<Mutex<Connection>> {
        &self.conn
    }

    /// Flushes WAL journal frames to the primary database file via a truncating checkpoint.
    ///
    /// # Errors
    /// Returns error if SQLite checkpoint execution fails.
    pub fn checkpoint(&self) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// Returns the filesystem path of the primary (`main`) SQLite database file, if file-backed.
    pub(crate) fn database_file_path(&self) -> Option<PathBuf> {
        let conn = self.lock_conn().ok()?;
        let mut stmt = conn.prepare("PRAGMA database_list;").ok()?;
        let mut rows = stmt.query([]).ok()?;
        while let Some(row) = rows.next().ok()? {
            let name: String = row.get(1).ok()?;
            if name == "main" {
                let file: String = row.get(2).ok()?;
                if !file.is_empty() {
                    return Some(PathBuf::from(file));
                }
            }
        }
        None
    }

    /// Acquires a lock on the database connection, mapping mutex poison errors to [`AvicullError::DatabaseError`].
    ///
    /// # Errors
    /// Returns [`AvicullError::DatabaseError`] if the connection mutex was poisoned by a previous thread panic.
    fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>, AvicullError> {
        self.conn.lock().map_err(|e| {
            AvicullError::DatabaseError(format!("Database connection mutex poisoned: {e}"))
        })
    }
}

/// Escapes SQL `LIKE` wildcard characters (`%`, `_`, and `\`) using `\` as the escape character.
///
/// Must be paired with `ESCAPE '\'` in SQL `LIKE` clauses.
pub(crate) fn escape_like_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Converts a [`RoutingTier`] into its canonical SQLite string representation.
pub(crate) fn routing_tier_to_db_str(tier: crate::types::RoutingTier) -> &'static str {
    match tier {
        crate::types::RoutingTier::ConfirmedSpecies => "ConfirmedSpecies",
        crate::types::RoutingTier::NeedsReview => "NeedsReview",
        crate::types::RoutingTier::NoBirdDetected => "NoBirdDetected",
    }
}

/// Parses a [`RoutingTier`] from its SQLite string representation.
pub(crate) fn routing_tier_from_db_str(s: &str) -> crate::types::RoutingTier {
    match s {
        "ConfirmedSpecies" => crate::types::RoutingTier::ConfirmedSpecies,
        "NeedsReview" => crate::types::RoutingTier::NeedsReview,
        _ => crate::types::RoutingTier::NoBirdDetected,
    }
}

/// Checks whether `table` has a column named `col` via `PRAGMA table_info`.
pub(crate) fn has_column(conn: &Connection, table: &str, col: &str) -> Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == col {
            return Ok(true);
        }
    }
    Ok(false)
}
