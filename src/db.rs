//! # Manifest Database & Atomic SQLite Operations
//!
//! Organizes state persistence across avicull runs:
//! - **Schema Versioning**: Embedded SQL migrations for bundle classifications, hardlink journals, and directory locations.
//! - **Two-Phase Journaling**: Hard link creations and in-place file renames are logged with status `"planned"`
//!   before executing disk writes, guaranteeing atomic crash recovery.
//! - **Sub-Second Delta Re-runs**: In-memory [`ExistingBundleMap`] caches previously processed bundles by
//!   APFS inode, relative path, and portable `(trip_folder, original_stem)` keys, bypassing neural inference
//!   on subsequent runs.

use crate::types::{
    AssetBundle, AssetCategory, AvicullError, BundleDecision, Classification, OrganizationMode,
    RoutingTier, SpeciesPrediction,
};
use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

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
    /// Deep modification time (maximum mtime among directory nodes) at sync time.
    pub deep_mtime_secs: i64,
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
    pub fn open_or_create(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open SQLite db at {}", db_path.display()))?;

        // Configure resilient busy timeouts for concurrent / network operations
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));

        // Inquire existing journal mode: if already configured to a rollback mode (DELETE/TRUNCATE),
        // keep it to avoid re-enabling WAL on network/NFS mounts that cannot support POSIX shared memory.
        let current_journal: String = conn
            .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
            .unwrap_or_else(|_| "wal".to_string());
        if current_journal.to_lowercase() != "delete"
            && current_journal.to_lowercase() != "truncate"
        {
            // Attempt to enable WAL mode; if WAL mode fails (e.g. SQLITE_CANTOPEN / code 14 on NFS),
            // gracefully fall back to standard DELETE rollback journal mode.
            if conn.execute_batch("PRAGMA journal_mode = WAL;").is_err() {
                let _ = conn.execute_batch("PRAGMA journal_mode = DELETE;");
            }
        }

        // Initialize SQLite tables
        conn.execute_batch(
            r#"
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS runs (
                run_id TEXT PRIMARY KEY,
                started_at TEXT NOT NULL,
                completed_at TEXT,
                input_root TEXT NOT NULL,
                output_root TEXT NOT NULL,
                dry_run INTEGER NOT NULL,
                config_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS bundles (
                bundle_id TEXT PRIMARY KEY,
                run_id TEXT NOT NULL,
                source_inode INTEGER NOT NULL,
                trip_folder TEXT NOT NULL,
                original_stem TEXT NOT NULL,
                capture_timestamp_ms INTEGER,
                lat REAL,
                lon REAL,
                location_source TEXT,
                burst_id TEXT,
                detection_conf REAL,
                bbox_json TEXT,
                assigned_species_slug TEXT NOT NULL,
                frame_conf REAL NOT NULL,
                final_conf REAL NOT NULL,
                routing_tier TEXT NOT NULL,
                top5_predictions_json TEXT NOT NULL,
                bundle_json TEXT NOT NULL,
                is_user_override INTEGER NOT NULL DEFAULT 0,
                review_state TEXT NOT NULL DEFAULT 'none',
                relative_path TEXT,
                was_dataless INTEGER DEFAULT 0,
                category TEXT NOT NULL DEFAULT 'No_Subject_Detected',
                visual_embedding BLOB,
                FOREIGN KEY(run_id) REFERENCES runs(run_id)
            );

            CREATE TABLE IF NOT EXISTS hardlink_operations (
                op_id INTEGER PRIMARY KEY AUTOINCREMENT,
                run_id TEXT NOT NULL,
                bundle_id TEXT,
                source_path TEXT NOT NULL,
                dest_path TEXT NOT NULL,
                source_inode INTEGER NOT NULL,
                status TEXT NOT NULL,
                operation_type TEXT NOT NULL DEFAULT 'hardlink',
                executed_at TEXT,
                FOREIGN KEY(bundle_id) REFERENCES bundles(bundle_id)
            );

            CREATE TABLE IF NOT EXISTS pending_failures (
                bundle_id TEXT PRIMARY KEY,
                run_id TEXT NOT NULL,
                primary_path TEXT NOT NULL,
                error_message TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending_download_failed',
                failed_at TEXT NOT NULL,
                FOREIGN KEY(run_id) REFERENCES runs(run_id)
            );

            CREATE TABLE IF NOT EXISTS directory_locations (
                path_key TEXT PRIMARY KEY,
                resolved_name TEXT NOT NULL,
                region_code TEXT NOT NULL,
                latitude REAL NOT NULL,
                longitude REAL NOT NULL,
                source TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS bundle_locations (
                bundle_id TEXT PRIMARY KEY,
                resolved_name TEXT NOT NULL,
                region_code TEXT NOT NULL,
                latitude REAL NOT NULL,
                longitude REAL NOT NULL,
                source TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS bundle_thumbnails (
                bundle_id TEXT PRIMARY KEY,
                data_uri TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS skipped_directory_locations (
                path_key TEXT PRIMARY KEY,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS directory_sync_state (
                path_key TEXT PRIMARY KEY,
                max_mtime_secs INTEGER NOT NULL,
                total_entry_count INTEGER NOT NULL,
                dir_node_count INTEGER NOT NULL,
                last_scanned_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS parent_child_sync (
                child_rel_path TEXT PRIMARY KEY,
                manifest_path TEXT NOT NULL,
                child_last_run_id TEXT NOT NULL,
                imported_at TEXT NOT NULL,
                bundle_count INTEGER NOT NULL,
                deep_mtime_secs INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_bundles_run ON bundles(run_id);
            CREATE INDEX IF NOT EXISTS idx_bundles_portable ON bundles(trip_folder, original_stem);
            CREATE INDEX IF NOT EXISTS idx_ops_run ON hardlink_operations(run_id);
            CREATE INDEX IF NOT EXISTS idx_pending_run ON pending_failures(run_id);
            CREATE INDEX IF NOT EXISTS idx_dir_loc_region ON directory_locations(region_code);
            CREATE INDEX IF NOT EXISTS idx_bundle_loc_region ON bundle_locations(region_code);
            CREATE INDEX IF NOT EXISTS idx_bundle_thumbnails_time ON bundle_thumbnails(updated_at);
            "#,
        )?;

        // Ensure operation_type column exists if table was created in an earlier schema version
        let has_op_type: bool = {
            let mut stmt = conn.prepare("PRAGMA table_info(hardlink_operations)")?;
            let mut rows = stmt.query([])?;
            let mut found = false;
            while let Some(row) = rows.next()? {
                let col_name: String = row.get(1)?;
                if col_name == "operation_type" {
                    found = true;
                    break;
                }
            }
            found
        };

        if !has_op_type {
            let _ = conn.execute(
                "ALTER TABLE hardlink_operations ADD COLUMN operation_type TEXT NOT NULL DEFAULT 'hardlink'",
                [],
            );
        }

        // Ensure bundles table contains portable relative path, user override, and was_dataless columns
        let (has_override_col, has_relpath_col, has_dataless_col): (bool, bool, bool) = {
            let mut stmt = conn.prepare("PRAGMA table_info(bundles)")?;
            let mut rows = stmt.query([])?;
            let mut has_override = false;
            let mut has_relpath = false;
            let mut has_dataless = false;
            while let Some(row) = rows.next()? {
                let col_name: String = row.get(1)?;
                if col_name == "is_user_override" {
                    has_override = true;
                } else if col_name == "relative_path" {
                    has_relpath = true;
                } else if col_name == "was_dataless" {
                    has_dataless = true;
                }
            }
            (has_override, has_relpath, has_dataless)
        };

        if !has_override_col {
            let _ = conn.execute(
                "ALTER TABLE bundles ADD COLUMN is_user_override INTEGER NOT NULL DEFAULT 0",
                [],
            );
        }
        if !has_relpath_col {
            let _ = conn.execute("ALTER TABLE bundles ADD COLUMN relative_path TEXT", []);
        }
        if !has_dataless_col {
            let _ = conn.execute(
                "ALTER TABLE bundles ADD COLUMN was_dataless INTEGER DEFAULT 0",
                [],
            );
        }

        migrate_bundle_decisions(&conn)?;
        backfill_unlinked_hardlink_operations(&conn)?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Opens or creates the SQLite manifest database.
    pub fn open(db_path: &Path) -> Result<Self> {
        Self::open_or_create(db_path)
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

    /// Acquires a lock on the database connection, mapping mutex poison errors to [`AvicullError::DatabaseError`].
    ///
    /// # Errors
    /// Returns [`AvicullError::DatabaseError`] if the connection mutex was poisoned by a previous thread panic.
    fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>, AvicullError> {
        self.conn.lock().map_err(|e| {
            AvicullError::DatabaseError(format!("Database connection mutex poisoned: {e}"))
        })
    }

    /// Records a new run session.
    pub fn record_run(
        &self,
        run_id: &str,
        input_root: impl AsRef<Path>,
        output_root: impl AsRef<Path>,
        dry_run: bool,
        config_json: &str,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let started_at = Utc::now().to_rfc3339();

        conn.execute(
            "INSERT OR REPLACE INTO runs (run_id, started_at, input_root, output_root, dry_run, config_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                run_id,
                started_at,
                input_root.as_ref().to_string_lossy().to_string(),
                output_root.as_ref().to_string_lossy().to_string(),
                i32::from(dry_run),
                config_json,
            ],
        )?;

        Ok(())
    }

    /// Records a single bundle classification decision and metadata.
    pub fn record_bundle(
        &self,
        run_id: &str,
        bundle: &AssetBundle,
        decision: &BundleDecision,
    ) -> Result<()> {
        self.record_bundles(
            run_id,
            std::slice::from_ref(decision),
            std::slice::from_ref(bundle),
        )
    }

    /// Marks a run session as completed.
    pub fn complete_run(&self, run_id: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        let completed_at = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE runs SET completed_at = ?1 WHERE run_id = ?2",
            params![completed_at, run_id],
        )?;
        Ok(())
    }

    /// Records bundle classification decisions and metadata.
    pub fn record_bundles(
        &self,
        run_id: &str,
        decisions: &[BundleDecision],
        source_bundles: &[AssetBundle],
    ) -> Result<()> {
        let was_dataless_flags = vec![false; decisions.len()];
        self.record_bundles_with_locality(run_id, decisions, source_bundles, &was_dataless_flags)
    }

    /// Records bundle classification decisions, metadata, and dataless status flags.
    pub fn record_bundles_with_locality(
        &self,
        run_id: &str,
        decisions: &[BundleDecision],
        source_bundles: &[AssetBundle],
        was_dataless_flags: &[bool],
    ) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let bundle_meta_map: std::collections::HashMap<_, _> =
            source_bundles.iter().map(|b| (&b.bundle_id, b)).collect();

        for (idx, dec) in decisions.iter().enumerate() {
            if let Some(bundle) = bundle_meta_map.get(&dec.bundle_id) {
                let bbox_json = serde_json::to_string(&dec.bbox_xyxy_norm).unwrap_or_default();
                let top5_json = serde_json::to_string(&dec.top_predictions).unwrap_or_default();
                let bundle_json = serde_json::to_string(bundle).unwrap_or_default();

                let (lat, lon, loc_source) = match bundle.gps_coords {
                    Some(c) => (
                        Some(c.latitude),
                        Some(c.longitude),
                        Some(format!("{:?}", c.source)),
                    ),
                    None => (None, None, None),
                };

                let routing_tier_str = match dec.routing_tier {
                    RoutingTier::ConfirmedSpecies => "ConfirmedSpecies",
                    RoutingTier::NeedsReview => "NeedsReview",
                    RoutingTier::NoBirdDetected => "NoBirdDetected",
                };

                let was_dataless_val =
                    i32::from(was_dataless_flags.get(idx).copied().unwrap_or(false));

                let category = if dec.routing_tier == RoutingTier::NoBirdDetected {
                    AssetCategory::NoSubjectDetected
                } else if dec.category() != &AssetCategory::NoSubjectDetected {
                    dec.category().clone()
                } else if let Some(top) = dec.top_predictions.first() {
                    top.category()
                } else {
                    AssetCategory::NoSubjectDetected
                };

                tx.execute(
                    "INSERT OR REPLACE INTO bundles (
                        bundle_id, run_id, source_inode, trip_folder, original_stem,
                        capture_timestamp_ms, lat, lon, location_source, burst_id,
                        detection_conf, bbox_json, assigned_species_slug, frame_conf,
                        final_conf, routing_tier, top5_predictions_json, bundle_json,
                        is_user_override, review_state, relative_path, was_dataless, category
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
                    params![
                        dec.bundle_id,
                        run_id,
                        bundle.source_inode as i64,
                        bundle.trip_folder_name,
                        bundle.original_stem,
                        bundle.capture_timestamp_ms,
                        lat,
                        lon,
                        loc_source,
                        dec.burst_id,
                        dec.detection_confidence,
                        bbox_json,
                        dec.assigned_species_slug(),
                        dec.frame_confidence,
                        dec.final_confidence,
                        routing_tier_str,
                        top5_json,
                        bundle_json,
                        i32::from(dec.is_user_override),
                        dec.review_state.as_str(),
                        bundle.relative_path.as_ref().map(|p| p.to_string_lossy().to_string()),
                        was_dataless_val,
                        category.as_str(),
                    ],
                )?;
            }
        }

        tx.commit()?;
        Ok(())
    }

    /// Updates the routing tier of a specific bundle in the database.
    pub fn update_bundle_routing_tier(&self, bundle_id: &str, tier: RoutingTier) -> Result<()> {
        let conn = self.lock_conn()?;
        let tier_str = match tier {
            RoutingTier::ConfirmedSpecies => "ConfirmedSpecies",
            RoutingTier::NeedsReview => "NeedsReview",
            RoutingTier::NoBirdDetected => "NoBirdDetected",
        };
        conn.execute(
            "UPDATE bundles SET routing_tier = ?1 WHERE bundle_id = ?2",
            params![tier_str, bundle_id],
        )?;
        Ok(())
    }

    /// Updates a bundle's classification and taxonomic category as a manual user override.
    ///
    /// # Arguments
    /// * `bundle_id` - Identifier of the bundle being updated.
    /// * `category` - Singular taxonomic or genre category (e.g. `"Bird"`, `"Mammalia"`).
    /// * `new_species_slug` - Sanitized subject directory slug.
    /// * `routing_tier` - Destination sorting tier ([`RoutingTier`]).
    /// * `final_conf` - Final confidence score (typically 1.0 for manual overrides).
    /// * `review_state` - Explicit human review state ([`crate::types::ReviewState`]).
    ///
    /// # Errors
    /// Returns an error if SQLite update statements fail.
    pub fn update_bundle_override_with_category(
        &self,
        bundle_id: &str,
        category: &str,
        new_species_slug: &str,
        routing_tier: RoutingTier,
        final_conf: f32,
        review_state: crate::types::ReviewState,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let tier_str = match routing_tier {
            RoutingTier::ConfirmedSpecies => "ConfirmedSpecies",
            RoutingTier::NeedsReview => "NeedsReview",
            RoutingTier::NoBirdDetected => "NoBirdDetected",
        };
        let review_state_str = review_state.as_str();
        conn.execute(
            "UPDATE bundles
             SET category = ?1,
                 assigned_species_slug = ?2,
                 routing_tier = ?3,
                 final_conf = ?4,
                 is_user_override = 1,
                 review_state = ?6
             WHERE bundle_id = ?5",
            params![
                category,
                new_species_slug,
                tier_str,
                final_conf,
                bundle_id,
                review_state_str
            ],
        )?;
        let _ = conn.execute(
            "UPDATE bundle_decisions
             SET category = ?1,
                 assigned_species_slug = ?2,
                 routing_tier = ?3,
                 final_conf = ?4,
                 is_user_override = 1,
                 review_state = ?6
             WHERE bundle_id = ?5",
            params![
                category,
                new_species_slug,
                tier_str,
                final_conf,
                bundle_id,
                review_state_str
            ],
        );
        Ok(())
    }

    /// Marks a bundle as human-validated without changing its species or category.
    ///
    /// # Errors
    /// Returns an error if SQLite update statements fail.
    pub fn validate_bundle(&self, bundle_id: &str, routing_tier: RoutingTier) -> Result<()> {
        let conn = self.lock_conn()?;
        let tier_str = match routing_tier {
            RoutingTier::ConfirmedSpecies => "ConfirmedSpecies",
            RoutingTier::NeedsReview => "NeedsReview",
            RoutingTier::NoBirdDetected => "NoBirdDetected",
        };
        conn.execute(
            "UPDATE bundles
             SET routing_tier = ?1,
                 final_conf = 1.0,
                 is_user_override = 1,
                 review_state = 'human_validated'
             WHERE bundle_id = ?2",
            params![tier_str, bundle_id],
        )?;
        let _ = conn.execute(
            "UPDATE bundle_decisions
             SET routing_tier = ?1,
                 final_conf = 1.0,
                 is_user_override = 1,
                 review_state = 'human_validated'
             WHERE bundle_id = ?2",
            params![tier_str, bundle_id],
        );
        Ok(())
    }

    /// Cleanses a bundle's classification when a botanical or bogus fallback is purged, resetting `is_user_override = 0`.
    ///
    /// # Arguments
    /// * `bundle_id` - Identifier of the bundle being updated.
    /// * `category` - Canonical category string representation.
    /// * `new_species_slug` - Sanitized species or neutral sentinel slug.
    /// * `routing_tier` - Destination sorting tier ([`RoutingTier`]).
    /// * `final_conf` - Final confidence score.
    ///
    /// # Errors
    /// Returns an error if SQLite update statements fail.
    pub fn update_bundle_cleansed(
        &self,
        bundle_id: &str,
        category: &str,
        new_species_slug: &str,
        routing_tier: RoutingTier,
        final_conf: f32,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let tier_str = match routing_tier {
            RoutingTier::ConfirmedSpecies => "ConfirmedSpecies",
            RoutingTier::NeedsReview => "NeedsReview",
            RoutingTier::NoBirdDetected => "NoBirdDetected",
        };
        conn.execute(
            "UPDATE bundles
             SET category = ?1,
                 assigned_species_slug = ?2,
                 routing_tier = ?3,
                 final_conf = ?4,
                 is_user_override = 0
             WHERE bundle_id = ?5",
            params![category, new_species_slug, tier_str, final_conf, bundle_id],
        )?;
        let _ = conn.execute(
            "UPDATE bundle_decisions
             SET category = ?1,
                 assigned_species_slug = ?2,
                 routing_tier = ?3,
                 final_conf = ?4,
                 is_user_override = 0
             WHERE bundle_id = ?5",
            params![category, new_species_slug, tier_str, final_conf, bundle_id],
        );
        Ok(())
    }

    /// Updates a bundle's classification as a manual user override.
    ///
    /// # Arguments
    /// * `bundle_id` - Identifier of the bundle being updated.
    /// * `new_species_slug` - Sanitized species directory slug.
    /// * `routing_tier` - Destination sorting tier ([`RoutingTier`]).
    /// * `final_conf` - Final confidence score.
    ///
    /// # Errors
    /// Returns an error if SQLite update statements fail.
    pub fn update_bundle_override(
        &self,
        bundle_id: &str,
        new_species_slug: &str,
        routing_tier: RoutingTier,
        final_conf: f32,
    ) -> Result<()> {
        let category = AssetCategory::from_slug(new_species_slug);
        self.update_bundle_override_with_category(
            bundle_id,
            category.as_str(),
            new_species_slug,
            routing_tier,
            final_conf,
            crate::types::ReviewState::HumanCorrected,
        )
    }

    /// Prunes/deletes a bundle and its related operations from SQLite manifest.
    pub fn delete_bundle(&self, bundle_id: &str) -> Result<bool> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM hardlink_operations WHERE bundle_id = ?1",
            params![bundle_id],
        )?;
        let rows = tx.execute(
            "DELETE FROM bundles WHERE bundle_id = ?1",
            params![bundle_id],
        )?;
        tx.commit()?;
        Ok(rows > 0)
    }

    /// Returns whether the bundle was recorded as dataless during its processing run.
    pub fn get_bundle_was_dataless(&self, bundle_id: &str) -> Result<Option<bool>> {
        let conn = self.lock_conn()?;
        let mut stmt =
            conn.prepare("SELECT was_dataless FROM bundles WHERE bundle_id = ?1 LIMIT 1")?;
        let mut rows = stmt.query(params![bundle_id])?;
        if let Some(row) = rows.next()? {
            let val: i64 = row.get(0)?;
            Ok(Some(val != 0))
        } else {
            Ok(None)
        }
    }

    /// Records a pending download failure for a bundle in manifest.sqlite.
    pub fn record_pending_download_failure(
        &self,
        run_id: &str,
        bundle: &AssetBundle,
        error_message: &str,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT OR REPLACE INTO pending_failures (
                bundle_id, run_id, primary_path, error_message, status, failed_at
            ) VALUES (?1, ?2, ?3, ?4, 'pending_download_failed', ?5)",
            params![
                bundle.bundle_id,
                run_id,
                bundle.primary_image.to_string_lossy().to_string(),
                error_message,
                now,
            ],
        )?;
        Ok(())
    }

    /// Queries all pending failures, optionally scoped to a run_id.
    pub fn get_pending_failures(&self, run_id: Option<&str>) -> Result<Vec<PendingFailure>> {
        let conn = self.lock_conn()?;
        let query = if run_id.is_some() {
            "SELECT bundle_id, run_id, primary_path, error_message, status, failed_at
             FROM pending_failures WHERE run_id = ?1 ORDER BY failed_at ASC"
        } else {
            "SELECT bundle_id, run_id, primary_path, error_message, status, failed_at
             FROM pending_failures ORDER BY failed_at ASC"
        };

        let mut stmt = conn.prepare(query)?;
        let row_mapper = |row: &rusqlite::Row| {
            let bundle_id: String = row.get(0)?;
            let run_id: String = row.get(1)?;
            let primary_path_str: String = row.get(2)?;
            let error_message: String = row.get(3)?;
            let status: String = row.get(4)?;
            let failed_at: String = row.get(5)?;
            Ok(PendingFailure {
                bundle_id,
                run_id,
                primary_path: PathBuf::from(primary_path_str),
                error_message,
                status,
                failed_at,
            })
        };

        let mut list = Vec::new();
        if let Some(id) = run_id {
            let rows = stmt.query_map(params![id], row_mapper)?;
            for r in rows {
                list.push(r?);
            }
        } else {
            let rows = stmt.query_map([], row_mapper)?;
            for r in rows {
                list.push(r?);
            }
        }
        Ok(list)
    }

    /// Looks up the bundle ID for a given file inode from recorded hardlink operations.
    pub fn get_bundle_id_by_inode(&self, inode: u64) -> Result<Option<String>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare("SELECT bundle_id FROM hardlink_operations WHERE source_inode = ?1 LIMIT 1")?;
        let mut rows = stmt.query(params![inode as i64])?;
        if let Some(row) = rows.next()? {
            let b_id: Option<String> = row.get(0).ok();
            Ok(b_id)
        } else {
            Ok(None)
        }
    }

    /// Updates the destination path for an existing hardlink operation by bundle ID and source inode.
    pub fn update_hardlink_destination_by_inode(
        &self,
        bundle_id: &str,
        source_inode: u64,
        new_dest_path: &Path,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let rows = conn.execute(
            "UPDATE hardlink_operations
             SET dest_path = ?1, status = 'linked'
             WHERE bundle_id = ?2 AND source_inode = ?3 AND operation_type = 'hardlink'",
            params![
                new_dest_path.to_string_lossy().to_string(),
                bundle_id,
                source_inode as i64,
            ],
        )?;
        Ok(rows > 0)
    }

    /// Updates the destination path for an existing hardlink operation by bundle ID and filename or extension pattern.
    pub fn update_hardlink_destination_by_filename(
        &self,
        bundle_id: &str,
        filename: &str,
        new_dest_path: &Path,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let pattern = format!("%{filename}");
        let rows = conn.execute(
            "UPDATE hardlink_operations
             SET dest_path = ?1, status = 'linked'
             WHERE bundle_id = ?2 AND (dest_path LIKE ?3 OR source_path LIKE ?3) AND operation_type = 'hardlink'",
            params![
                new_dest_path.to_string_lossy().to_string(),
                bundle_id,
                pattern,
            ],
        )?;
        if rows > 0 {
            return Ok(true);
        }

        if let Some(ext) = Path::new(filename).extension().and_then(|e| e.to_str()) {
            let ext_pattern = format!("%.{ext}");
            let rows = conn.execute(
                "UPDATE hardlink_operations
                 SET dest_path = ?1, status = 'linked'
                 WHERE bundle_id = ?2 AND (dest_path LIKE ?3 OR source_path LIKE ?3) AND operation_type = 'hardlink'",
                params![
                    new_dest_path.to_string_lossy().to_string(),
                    bundle_id,
                    ext_pattern,
                ],
            )?;
            return Ok(rows > 0);
        }

        Ok(false)
    }

    /// Updates the destination path for an existing in-place rename operation by bundle ID and source inode.
    pub fn update_inplace_destination_by_inode(
        &self,
        bundle_id: &str,
        source_inode: u64,
        new_dest_path: &Path,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let rows = conn.execute(
            "UPDATE hardlink_operations
             SET dest_path = ?1, status = 'renamed'
             WHERE bundle_id = ?2 AND source_inode = ?3 AND operation_type = 'in_place_rename'",
            params![
                new_dest_path.to_string_lossy().to_string(),
                bundle_id,
                source_inode as i64,
            ],
        )?;
        Ok(rows > 0)
    }

    /// Updates the destination path for an existing in-place rename operation by bundle ID and filename pattern.
    pub fn update_inplace_destination_by_filename(
        &self,
        bundle_id: &str,
        filename: &str,
        new_dest_path: &Path,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let pattern = format!("%{filename}");
        let rows = conn.execute(
            "UPDATE hardlink_operations
             SET dest_path = ?1, status = 'renamed'
             WHERE bundle_id = ?2 AND (dest_path LIKE ?3 OR source_path LIKE ?3) AND operation_type = 'in_place_rename'",
            params![
                new_dest_path.to_string_lossy().to_string(),
                bundle_id,
                pattern,
            ],
        )?;
        if rows > 0 {
            return Ok(true);
        }

        if let Some(ext) = Path::new(filename).extension().and_then(|e| e.to_str()) {
            let ext_pattern = format!("%.{ext}");
            let rows = conn.execute(
                "UPDATE hardlink_operations
                 SET dest_path = ?1, status = 'renamed'
                 WHERE bundle_id = ?2 AND dest_path LIKE ?3 AND operation_type = 'in_place_rename'",
                params![
                    new_dest_path.to_string_lossy().to_string(),
                    bundle_id,
                    ext_pattern,
                ],
            )?;
            return Ok(rows > 0);
        }

        Ok(false)
    }

    /// Records hardlink operations in the database.
    pub fn record_hardlink_operations(&self, ops: &[HardlinkOperation]) -> Result<()> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        for op in ops {
            let op_type = if op.operation_type.is_empty() {
                "hardlink"
            } else {
                &op.operation_type
            };
            tx.execute(
                "INSERT INTO hardlink_operations (run_id, bundle_id, source_path, dest_path, source_inode, status, operation_type, executed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    op.run_id,
                    op.bundle_id,
                    op.source_path.to_string_lossy().to_string(),
                    op.dest_path.to_string_lossy().to_string(),
                    op.source_inode as i64,
                    op.status,
                    op_type,
                    op.executed_at,
                ],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    /// Queries all operations recorded for a given run ID.
    pub fn get_run_operations(&self, run_id: &str) -> Result<Vec<HardlinkOperation>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT op_id, run_id, bundle_id, source_path, dest_path, source_inode, status, executed_at, operation_type
             FROM hardlink_operations WHERE run_id = ?1 ORDER BY op_id ASC",
        )?;

        let rows = stmt.query_map(params![run_id], |row| {
            let op_id: i64 = row.get(0)?;
            let run_id: String = row.get(1)?;
            let bundle_id: Option<String> = row.get(2).ok();
            let source_str: String = row.get(3)?;
            let dest_str: String = row.get(4)?;
            let source_inode: i64 = row.get(5)?;
            let status: String = row.get(6)?;
            let executed_at: Option<String> = row.get(7)?;
            let operation_type: String = row.get(8).unwrap_or_else(|_| "hardlink".to_string());

            Ok(HardlinkOperation {
                op_id: Some(op_id),
                run_id,
                bundle_id: bundle_id.unwrap_or_default(),
                source_path: PathBuf::from(source_str),
                dest_path: PathBuf::from(dest_str),
                source_inode: source_inode as u64,
                status,
                operation_type,
                executed_at,
            })
        })?;

        let mut ops = Vec::new();
        for r in rows {
            ops.push(r?);
        }
        Ok(ops)
    }

    /// Queries all operations recorded for a given bundle ID.
    pub fn get_bundle_operations(&self, bundle_id: &str) -> Result<Vec<HardlinkOperation>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT op_id, run_id, bundle_id, source_path, dest_path, source_inode, status, executed_at, operation_type
             FROM hardlink_operations WHERE bundle_id = ?1 ORDER BY op_id ASC",
        )?;

        let rows = stmt.query_map(params![bundle_id], |row| {
            let op_id: i64 = row.get(0)?;
            let run_id: String = row.get(1)?;
            let b_id: Option<String> = row.get(2).ok();
            let source_str: String = row.get(3)?;
            let dest_str: String = row.get(4)?;
            let source_inode: i64 = row.get(5)?;
            let status: String = row.get(6)?;
            let executed_at: Option<String> = row.get(7)?;
            let operation_type: String = row.get(8).unwrap_or_else(|_| "hardlink".to_string());

            Ok(HardlinkOperation {
                op_id: Some(op_id),
                run_id,
                bundle_id: b_id.unwrap_or_default(),
                source_path: PathBuf::from(source_str),
                dest_path: PathBuf::from(dest_str),
                source_inode: source_inode as u64,
                status,
                operation_type,
                executed_at,
            })
        })?;

        let mut ops = Vec::new();
        for r in rows {
            ops.push(r?);
        }
        Ok(ops)
    }

    /// Updates the destination path and status for a hardlink operation by op_id.
    pub fn update_operation_dest(&self, op_id: i64, new_dest: &Path) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE hardlink_operations SET dest_path = ?1, status = 'linked' WHERE op_id = ?2",
            params![new_dest.to_string_lossy().to_string(), op_id],
        )?;
        Ok(())
    }

    /// Returns the organization mode configured for the latest run, if any.
    pub fn get_latest_run_mode(&self) -> Result<Option<OrganizationMode>> {
        let conn = self.lock_conn()?;
        let mut stmt =
            conn.prepare("SELECT config_json FROM runs ORDER BY started_at DESC LIMIT 1")?;
        let mut rows = stmt.query([])?;
        if let Some(row) = rows.next()? {
            let config_str: String = row.get(0)?;
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&config_str) {
                if let Some(mode_str) = val.get("mode").and_then(|m| m.as_str()) {
                    if mode_str == "in_place" || mode_str == "in-place" {
                        return Ok(Some(OrganizationMode::InPlace));
                    } else if mode_str == "in_place_rename" || mode_str == "in-place-rename" {
                        return Ok(Some(OrganizationMode::InPlaceRename));
                    } else if mode_str == "hierarchy" {
                        return Ok(Some(OrganizationMode::HierarchicalHardlinkHierarchy));
                    }
                }
            }
        }
        Ok(None)
    }

    /// Resolves the `bundle_id` for an in-place rename operation, creating a minimal
    /// placeholder bundle record if the schema enforces `NOT NULL` on `bundle_id`.
    fn resolve_or_create_inplace_bundle_id(
        conn: &rusqlite::Connection,
        run_id: &str,
        explicit_bundle_id: Option<&str>,
        original_stem: &str,
        source_inode: u64,
    ) -> Result<Option<String>> {
        if let Some(b_id) = explicit_bundle_id {
            return Ok(Some(b_id.to_string()));
        }

        let mut stmt = conn.prepare(
            "SELECT bundle_id FROM bundles WHERE run_id = ?1 AND original_stem = ?2 LIMIT 1",
        )?;
        let mut rows = stmt.query(params![run_id, original_stem])?;
        if let Some(row) = rows.next()? {
            return Ok(Some(row.get(0)?));
        }

        if source_inode != 0 {
            let mut inode_stmt =
                conn.prepare("SELECT bundle_id FROM bundles WHERE source_inode = ?1 LIMIT 1")?;
            let mut inode_rows = inode_stmt.query(params![source_inode as i64])?;
            if let Some(row) = inode_rows.next()? {
                return Ok(Some(row.get(0)?));
            }
        }

        let is_not_null = conn
            .prepare("PRAGMA table_info(hardlink_operations)")?
            .query_map([], |row| {
                let col_name: String = row.get(1)?;
                let not_null: i32 = row.get(3)?;
                Ok((col_name, not_null))
            })?
            .any(|res| res.is_ok_and(|(col, nn)| col == "bundle_id" && nn == 1));

        if !is_not_null {
            return Ok(None);
        }

        let dummy_id = format!("{original_stem}_inplace");
        let _ = conn.execute(
            "INSERT OR IGNORE INTO bundles (
                bundle_id, run_id, source_inode, trip_folder, original_stem,
                assigned_species_slug, frame_conf, final_conf, routing_tier,
                top5_predictions_json, bundle_json
            ) VALUES (?1, ?2, 0, '', ?3, '', 0.0, 0.0, 'NoBirdDetected', '[]', '{}')",
            params![dummy_id, run_id, original_stem],
        );
        Ok(Some(dummy_id))
    }

    /// Records an in-place file rename in the database for tracking and rollback.
    pub fn record_inplace_rename(
        &self,
        run_id: &str,
        original_path: &Path,
        renamed_path: &Path,
    ) -> Result<()> {
        self.record_inplace_rename_for_bundle(run_id, None, original_path, renamed_path)
    }

    /// Records an in-place file rename associated with an optional explicit `bundle_id`.
    ///
    /// # Arguments
    /// * `run_id` - Run identifier owning the operation.
    /// * `explicit_bundle_id` - Optional known `bundle_id` (used when renaming already-renamed files).
    /// * `original_path` - Source file path prior to renaming.
    /// * `renamed_path` - Destination file path after renaming.
    ///
    /// # Returns
    /// `Ok(())` once the `in_place_rename` operation is persisted to `hardlink_operations`.
    ///
    /// # Errors
    /// Returns an error if SQLite queries or inserts fail.
    pub fn record_inplace_rename_for_bundle(
        &self,
        run_id: &str,
        explicit_bundle_id: Option<&str>,
        original_path: &Path,
        renamed_path: &Path,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        let source_inode = fs::metadata(renamed_path)
            .or_else(|_| fs::metadata(original_path))
            .map_or(0, |m| m.ino());

        let original_stem = original_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        let bundle_id = Self::resolve_or_create_inplace_bundle_id(
            &conn,
            run_id,
            explicit_bundle_id,
            original_stem,
            source_inode,
        )?;

        conn.execute(
            "INSERT INTO hardlink_operations (run_id, bundle_id, source_path, dest_path, source_inode, status, operation_type, executed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                run_id,
                bundle_id,
                original_path.to_string_lossy().to_string(),
                renamed_path.to_string_lossy().to_string(),
                source_inode as i64,
                "renamed",
                "in_place_rename",
                now,
            ],
        )?;

        Ok(())
    }

    /// Reverts all in-place renames for the given run ID in reverse order.
    /// Renames files back from their current renamed path to their original path,
    /// ensuring zero data deletion and updating their operation status to 'reverted'.
    pub fn rollback_inplace_renames(&self, run_id: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT op_id, source_path, dest_path
             FROM hardlink_operations
             WHERE run_id = ?1 AND operation_type = 'in_place_rename' AND status = 'renamed'
             ORDER BY op_id DESC",
        )?;

        let rows = stmt.query_map(params![run_id], |row| {
            let op_id: i64 = row.get(0)?;
            let source_str: String = row.get(1)?;
            let dest_str: String = row.get(2)?;
            Ok((op_id, PathBuf::from(source_str), PathBuf::from(dest_str)))
        })?;

        let mut renames = Vec::new();
        for r in rows {
            renames.push(r?);
        }
        drop(stmt);

        let mut rolled_back = 0usize;
        for (op_id, source_path, dest_path) in renames {
            if dest_path == source_path {
                conn.execute(
                    "UPDATE hardlink_operations SET status = 'reverted' WHERE op_id = ?1",
                    params![op_id],
                )?;
                continue;
            }

            if dest_path.exists() {
                fs::rename(&dest_path, &source_path).with_context(|| {
                    format!(
                        "Failed to rollback in-place rename from '{}' to '{}'",
                        dest_path.display(),
                        source_path.display()
                    )
                })?;
                rolled_back += 1;
            }

            conn.execute(
                "UPDATE hardlink_operations SET status = 'reverted' WHERE op_id = ?1",
                params![op_id],
            )?;
        }

        Ok(rolled_back)
    }

    /// Updates status of hardlink operations (e.g. marking as "unlinked").
    pub fn update_operation_status(&self, op_id: i64, new_status: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE hardlink_operations SET status = ?1 WHERE op_id = ?2",
            params![new_status, op_id],
        )?;
        Ok(())
    }

    /// Returns the most recent run ID recorded in the database.
    pub fn get_latest_run_id(&self) -> Result<Option<String>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT run_id FROM runs ORDER BY started_at DESC LIMIT 1")?;
        let mut rows = stmt.query([])?;
        if let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            Ok(Some(id))
        } else {
            Ok(None)
        }
    }

    /// Queries all bundle decisions and original bundle metadata for relinking and reports.
    pub fn get_all_bundles(
        &self,
        run_id: Option<&str>,
    ) -> Result<Vec<(BundleDecision, AssetBundle)>> {
        let conn = self.lock_conn()?;
        let query = if run_id.is_some() {
            "SELECT bundle_id, burst_id, detection_conf, bbox_json, assigned_species_slug, frame_conf, final_conf, routing_tier, top5_predictions_json, bundle_json, is_user_override, relative_path, category, review_state
             FROM bundles WHERE run_id = ?1"
        } else {
            "SELECT bundle_id, burst_id, detection_conf, bbox_json, assigned_species_slug, frame_conf, final_conf, routing_tier, top5_predictions_json, bundle_json, is_user_override, relative_path, category, review_state
             FROM bundles"
        };

        let mut stmt = conn.prepare(query)?;
        let row_mapper = |row: &rusqlite::Row| {
            let bundle_id: String = row.get(0)?;
            let burst_id: Option<String> = row.get(1)?;
            let detection_confidence: f32 = row.get(2)?;
            let bbox_json: String = row.get(3)?;
            let assigned_species_slug: String = row.get(4)?;
            let frame_confidence: f32 = row.get(5)?;
            let final_confidence: f32 = row.get(6)?;
            let routing_tier_str: String = row.get(7)?;
            let top5_json: String = row.get(8)?;
            let bundle_json: String = row.get(9)?;
            let is_user_override_val: i64 = row.get(10).unwrap_or(0);
            let relative_path_str: Option<String> = row.get(11).unwrap_or(None);
            let category_str: Option<String> = row.get(12).unwrap_or(None);
            let review_state_str: Option<String> = row.get(13).unwrap_or(None);

            let bbox_xyxy_norm: Option<[f32; 4]> = serde_json::from_str(&bbox_json).ok();
            let top_predictions: Vec<SpeciesPrediction> =
                serde_json::from_str(&top5_json).unwrap_or_default();
            let mut asset_bundle: AssetBundle =
                serde_json::from_str(&bundle_json).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?;

            if asset_bundle.relative_path.is_none() && relative_path_str.is_some() {
                asset_bundle.relative_path = relative_path_str.map(PathBuf::from);
            }

            let routing_tier = match routing_tier_str.as_str() {
                "ConfirmedSpecies" => RoutingTier::ConfirmedSpecies,
                "NeedsReview" => RoutingTier::NeedsReview,
                _ => RoutingTier::NoBirdDetected,
            };

            let category = category_str
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(|| AssetCategory::from_slug(&assigned_species_slug));
            let classification = Classification::from_db_fields(category, &assigned_species_slug);

            let decision = BundleDecision {
                bundle_id,
                burst_id,
                detection_confidence,
                bbox_xyxy_norm,
                top_predictions,
                frame_confidence,
                final_confidence,
                classification,
                routing_tier,
                is_user_override: is_user_override_val != 0,
                review_state: resolve_review_state(
                    review_state_str.as_deref(),
                    is_user_override_val != 0,
                ),
            };

            Ok((decision, asset_bundle))
        };

        let mut results = Vec::new();
        if let Some(id) = run_id {
            let rows = stmt.query_map(params![id], row_mapper)?;
            for r in rows {
                results.push(r?);
            }
        } else {
            let rows = stmt.query_map([], row_mapper)?;
            for r in rows {
                results.push(r?);
            }
        }

        Ok(results)
    }

    /// Returns a map of bundle_id, source_inode, relative_path, and portable key -> (BundleDecision, AssetBundle) of all previously recorded bundles.
    pub fn get_existing_bundle_map(&self) -> Result<ExistingBundleMap> {
        let all = self.get_all_bundles(None)?;
        let mut by_id = std::collections::HashMap::new();
        let mut by_inode = std::collections::HashMap::new();
        let mut by_relative_path = std::collections::HashMap::new();
        let mut by_portable_key = std::collections::HashMap::new();

        for (dec, bundle) in all {
            by_id.insert(bundle.bundle_id.clone(), (dec.clone(), bundle.clone()));
            if bundle.source_inode != 0 {
                by_inode.insert(bundle.source_inode, (dec.clone(), bundle.clone()));
            }
            if let Some(ref rel_path) = bundle.relative_path {
                match by_relative_path.entry(rel_path.clone()) {
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert((dec.clone(), bundle.clone()));
                    }
                    std::collections::hash_map::Entry::Occupied(mut e) => {
                        if dec.is_user_override && !e.get().0.is_user_override {
                            e.insert((dec.clone(), bundle.clone()));
                        }
                    }
                }
            }
            let key = (
                bundle.trip_folder_name.clone(),
                bundle.original_stem.clone(),
            );
            match by_portable_key.entry(key) {
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert((dec, bundle));
                }
                std::collections::hash_map::Entry::Occupied(mut e) => {
                    if dec.is_user_override && !e.get().0.is_user_override {
                        e.insert((dec, bundle));
                    }
                }
            }
        }
        Ok(ExistingBundleMap {
            by_id,
            by_inode,
            by_relative_path,
            by_portable_key,
        })
    }

    /// Retrieves the cached resolved location for a trip directory path.
    pub fn get_directory_location(
        &self,
        path_key: &str,
    ) -> Result<Option<crate::location::resolver::ResolvedLocation>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT resolved_name, region_code, latitude, longitude, source
             FROM directory_locations WHERE path_key = ?1",
        )?;
        let mut rows = stmt.query(params![path_key])?;
        if let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            let region_code: String = row.get(1)?;
            let latitude: f64 = row.get(2)?;
            let longitude: f64 = row.get(3)?;
            let source: String = row.get(4)?;
            Ok(Some(crate::location::resolver::ResolvedLocation {
                name,
                region_code,
                latitude,
                longitude,
                source,
            }))
        } else {
            Ok(None)
        }
    }

    /// Retrieves the resolved location for a trip directory path or any of its parent ancestors,
    /// selecting the most specific (deepest) match.
    pub fn get_hierarchical_directory_location(
        &self,
        path: &Path,
    ) -> Result<Option<crate::location::resolver::ResolvedLocation>> {
        let mut curr = Some(path);
        while let Some(p) = curr {
            let s = p.to_string_lossy();
            if !s.is_empty() && s != "." {
                if let Some(loc) = self.get_directory_location(&s)? {
                    return Ok(Some(loc));
                }
            }
            curr = p.parent();
        }
        // Finally check "." or empty root if present
        self.get_directory_location(".")
    }

    /// Saves or updates the resolved location for a trip directory path.
    pub fn set_directory_location(
        &self,
        path_key: &str,
        loc: &crate::location::resolver::ResolvedLocation,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let updated_at = Utc::now().timestamp_millis();
        conn.execute(
            "INSERT OR REPLACE INTO directory_locations (
                path_key, resolved_name, region_code, latitude, longitude, source, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                path_key,
                loc.name,
                loc.region_code,
                loc.latitude,
                loc.longitude,
                loc.source,
                updated_at,
            ],
        )?;
        // If directory location was previously marked skipped, remove the skip marker
        conn.execute(
            "DELETE FROM skipped_directory_locations WHERE path_key = ?1",
            params![path_key],
        )?;
        Ok(())
    }

    /// Retrieves the persisted directory signature for the given `path_key` (typically `"."` for trip root).
    ///
    /// # Arguments
    /// * `path_key` - Key representing the directory path (e.g. `"."`).
    ///
    /// # Returns
    /// `Ok(Some(DirectorySignature))` if a record exists, `Ok(None)` if no record found.
    ///
    /// # Errors
    /// Returns error if SQLite query fails.
    pub fn get_directory_sync_state(
        &self,
        path_key: &str,
    ) -> Result<Option<crate::scanner::probe::DirectorySignature>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT max_mtime_secs, total_entry_count, dir_node_count
             FROM directory_sync_state WHERE path_key = ?1",
        )?;
        let mut rows = stmt.query(params![path_key])?;
        if let Some(row) = rows.next()? {
            let max_mtime_secs: i64 = row.get(0)?;
            let total_entry_count: i64 = row.get(1)?;
            let dir_node_count: i64 = row.get(2)?;
            Ok(Some(crate::scanner::probe::DirectorySignature {
                max_mtime_secs,
                total_entry_count: total_entry_count as u64,
                dir_node_count: dir_node_count as u64,
            }))
        } else {
            Ok(None)
        }
    }

    /// Persists or updates the directory signature for the given `path_key`.
    ///
    /// # Arguments
    /// * `path_key` - Key representing the directory path (e.g. `"."`).
    /// * `sig` - Composite directory signature.
    ///
    /// # Errors
    /// Returns error if SQLite execution fails.
    pub fn set_directory_sync_state(
        &self,
        path_key: &str,
        sig: &crate::scanner::probe::DirectorySignature,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            r#"
            INSERT INTO directory_sync_state (path_key, max_mtime_secs, total_entry_count, dir_node_count, last_scanned_at)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(path_key) DO UPDATE SET
                max_mtime_secs = excluded.max_mtime_secs,
                total_entry_count = excluded.total_entry_count,
                dir_node_count = excluded.dir_node_count,
                last_scanned_at = excluded.last_scanned_at
            "#,
            params![
                path_key,
                sig.max_mtime_secs,
                sig.total_entry_count as i64,
                sig.dir_node_count as i64,
                now,
            ],
        )?;
        Ok(())
    }

    /// Marks a directory path as skipped for location resolution by the user.
    ///
    /// # Arguments
    /// * `path_key` - Directory path string or trip key.
    ///
    /// # Errors
    /// Returns error if SQLite execution fails.
    pub fn mark_directory_location_skipped(&self, path_key: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        let updated_at = Utc::now().timestamp_millis();
        conn.execute(
            "INSERT OR REPLACE INTO skipped_directory_locations (path_key, updated_at) VALUES (?1, ?2)",
            params![path_key, updated_at],
        )?;
        Ok(())
    }

    /// Checks if a directory path was previously skipped for location resolution.
    ///
    /// # Arguments
    /// * `path_key` - Directory path string or trip key.
    ///
    /// # Returns
    /// True if the directory was marked as skipped, false otherwise.
    ///
    /// # Errors
    /// Returns error if SQLite execution fails.
    pub fn is_directory_location_skipped(&self, path_key: &str) -> Result<bool> {
        let conn = self.lock_conn()?;
        let mut stmt =
            conn.prepare("SELECT 1 FROM skipped_directory_locations WHERE path_key = ?1")?;
        let mut rows = stmt.query(params![path_key])?;
        Ok(rows.next()?.is_some())
    }

    /// Retrieves all directory paths marked as skipped for location resolution.
    ///
    /// # Returns
    /// A set of `path_key` strings that were skipped.
    ///
    /// # Errors
    /// Returns error if SQLite query fails.
    pub fn get_all_skipped_directory_locations(&self) -> Result<std::collections::HashSet<String>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT path_key FROM skipped_directory_locations")?;
        let mut set = std::collections::HashSet::new();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let path_key: String = row.get(0)?;
            set.insert(path_key);
        }
        Ok(set)
    }

    /// Retrieves the resolved location for a specific photo bundle, if explicitly overridden.
    pub fn get_bundle_location(
        &self,
        bundle_id: &str,
    ) -> Result<Option<crate::location::resolver::ResolvedLocation>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT resolved_name, region_code, latitude, longitude, source
             FROM bundle_locations WHERE bundle_id = ?1",
        )?;
        let mut rows = stmt.query(params![bundle_id])?;
        if let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            let region_code: String = row.get(1)?;
            let latitude: f64 = row.get(2)?;
            let longitude: f64 = row.get(3)?;
            let source: String = row.get(4)?;
            Ok(Some(crate::location::resolver::ResolvedLocation {
                name,
                region_code,
                latitude,
                longitude,
                source,
            }))
        } else {
            Ok(None)
        }
    }

    /// Retrieves all directory location overrides in a single query mapped by `path_key`.
    ///
    /// # Returns
    /// Returns a `HashMap` mapping directory paths (`path_key`) to their `ResolvedLocation`.
    ///
    /// # Errors
    /// Returns error if SQLite query fails.
    pub fn get_all_directory_locations(
        &self,
    ) -> Result<std::collections::HashMap<String, crate::location::resolver::ResolvedLocation>>
    {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT path_key, resolved_name, region_code, latitude, longitude, source
             FROM directory_locations",
        )?;
        let mut map = std::collections::HashMap::new();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let path_key: String = row.get(0)?;
            let name: String = row.get(1)?;
            let region_code: String = row.get(2)?;
            let latitude: f64 = row.get(3)?;
            let longitude: f64 = row.get(4)?;
            let source: String = row.get(5)?;
            map.insert(
                path_key,
                crate::location::resolver::ResolvedLocation {
                    name,
                    region_code,
                    latitude,
                    longitude,
                    source,
                },
            );
        }
        Ok(map)
    }

    /// Retrieves all explicit bundle location overrides in a single query mapped by `bundle_id`.
    ///
    /// # Returns
    /// Returns a `HashMap` mapping bundle IDs to their overridden `ResolvedLocation`.
    ///
    /// # Errors
    /// Returns error if SQLite query fails.
    pub fn get_all_bundle_locations(
        &self,
    ) -> Result<std::collections::HashMap<String, crate::location::resolver::ResolvedLocation>>
    {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT bundle_id, resolved_name, region_code, latitude, longitude, source
             FROM bundle_locations",
        )?;
        let mut map = std::collections::HashMap::new();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let bundle_id: String = row.get(0)?;
            let name: String = row.get(1)?;
            let region_code: String = row.get(2)?;
            let latitude: f64 = row.get(3)?;
            let longitude: f64 = row.get(4)?;
            let source: String = row.get(5)?;
            map.insert(
                bundle_id,
                crate::location::resolver::ResolvedLocation {
                    name,
                    region_code,
                    latitude,
                    longitude,
                    source,
                },
            );
        }
        Ok(map)
    }

    /// Finds bundle entry candidates matching the query by prioritized search ladder:
    /// - Priority 1: Exact `bundle_id` match.
    /// - Priority 2: Path separator provided: exact path matches take strict precedence over fuzzy path matches.
    /// - Priority 3: Exact primary filename match.
    /// - Priority 4: Exact `original_stem` match.
    /// - Priority 5: Fuzzy prefix/suffix filename or stem match.
    ///
    /// # Arguments
    /// * `query` - Identifier query string (bundle ID, relative path within trip folder,
    ///   primary filename, bare stem, or `./<file>` for explicit root directory disambiguation).
    ///
    /// # Returns
    /// Returns `Ok(Vec<(BundleDecision, AssetBundle)>)` containing matching candidate entries at the highest
    /// matching priority tier (0, 1, or multiple if ambiguous).
    ///
    /// # Errors
    /// Returns an error if database querying fails.
    pub fn find_candidate_bundle_entries_by_query(
        &self,
        query: &str,
    ) -> Result<Vec<(crate::types::BundleDecision, crate::types::AssetBundle)>> {
        let query_trim = query.trim();
        if query_trim.is_empty() || query_trim == "./" || query_trim == ".\\" {
            return Ok(Vec::new());
        }
        let (is_explicit_root, clean_query) = if let Some(stripped) = query_trim.strip_prefix("./")
        {
            (
                !stripped.contains('/') && !stripped.contains('\\'),
                stripped,
            )
        } else if let Some(stripped) = query_trim.strip_prefix(".\\") {
            (
                !stripped.contains('/') && !stripped.contains('\\'),
                stripped,
            )
        } else {
            (false, query_trim)
        };
        if clean_query.is_empty() {
            return Ok(Vec::new());
        }
        let normalized_query = clean_query.replace('\\', "/");
        let target_path = std::path::Path::new(&normalized_query);
        let has_path_sep = normalized_query.contains('/');
        let stem = target_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(clean_query);

        let target_s = target_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let target_s_prefix = if target_s.is_empty() {
            String::new()
        } else {
            format!("{target_s}_")
        };
        let target_s_suffix = if target_s.is_empty() {
            String::new()
        } else {
            format!("_{target_s}")
        };

        let all = self.get_all_bundles(None)?;

        let is_in_root = |b: &AssetBundle| -> bool {
            b.relative_path.as_ref().map_or_else(
                || b.trip_folder_name.is_empty(),
                |p| p.parent().is_none_or(|par| par.as_os_str().is_empty()),
            )
        };

        // Priority 1: Exact bundle_id match
        let id_matches: Vec<(crate::types::BundleDecision, crate::types::AssetBundle)> = all
            .iter()
            .filter(|(_, b)| b.bundle_id == clean_query)
            .cloned()
            .collect();
        if !id_matches.is_empty() {
            return Ok(id_matches);
        }

        // Priority 2: If query has path separators, match against relative_path or primary_image
        if has_path_sep {
            let mut exact_path_matches: Vec<(
                crate::types::BundleDecision,
                crate::types::AssetBundle,
            )> = Vec::new();
            let mut fuzzy_path_matches: Vec<(
                crate::types::BundleDecision,
                crate::types::AssetBundle,
            )> = Vec::new();
            for (dec, bundle) in &all {
                if is_explicit_root && !is_in_root(bundle) {
                    continue;
                }
                let mut exact_matched = false;
                if let Some(ref rel) = bundle.relative_path {
                    if rel == target_path
                        || rel.ends_with(target_path)
                        || rel.with_extension("") == target_path
                        || (rel.parent() == target_path.parent()
                            && rel.file_stem() == target_path.file_stem())
                    {
                        exact_matched = true;
                    }
                }
                if !exact_matched
                    && (bundle.primary_image == target_path
                        || bundle.primary_image.ends_with(target_path))
                {
                    exact_matched = true;
                }
                if !exact_matched {
                    for comp in &bundle.companion_images {
                        if comp == target_path || comp.ends_with(target_path) {
                            exact_matched = true;
                            break;
                        }
                    }
                }
                if !exact_matched {
                    for sc in &bundle.sidecar_files {
                        if sc == target_path || sc.ends_with(target_path) {
                            exact_matched = true;
                            break;
                        }
                    }
                }

                if exact_matched {
                    exact_path_matches.push((dec.clone(), bundle.clone()));
                } else if let Some(ref rel) = bundle.relative_path {
                    if let (Some(rel_p), Some(target_p)) = (rel.parent(), target_path.parent()) {
                        if rel_p == target_p && !target_s.is_empty() {
                            let rel_s = rel.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                            if rel_s == target_s
                                || target_s == bundle.original_stem
                                || rel_s.starts_with(&target_s_prefix)
                                || rel_s.ends_with(&target_s_suffix)
                            {
                                fuzzy_path_matches.push((dec.clone(), bundle.clone()));
                            }
                        }
                    }
                }
            }

            if !exact_path_matches.is_empty() {
                return Ok(exact_path_matches);
            }
            if !fuzzy_path_matches.is_empty() {
                return Ok(fuzzy_path_matches);
            }
        } else {
            // Priority 3: Exact primary filename match
            let filename_matches: Vec<(crate::types::BundleDecision, crate::types::AssetBundle)> =
                all.iter()
                    .filter(|(_, b)| {
                        if is_explicit_root && !is_in_root(b) {
                            return false;
                        }
                        b.primary_image
                            .file_name()
                            .is_some_and(|f| f.to_string_lossy() == clean_query)
                    })
                    .cloned()
                    .collect();
            if !filename_matches.is_empty() {
                return Ok(filename_matches);
            }

            // Priority 4: Exact original_stem match
            let stem_matches: Vec<(crate::types::BundleDecision, crate::types::AssetBundle)> = all
                .iter()
                .filter(|(_, b)| {
                    if is_explicit_root && !is_in_root(b) {
                        return false;
                    }
                    b.original_stem == clean_query || b.original_stem == stem
                })
                .cloned()
                .collect();
            if !stem_matches.is_empty() {
                return Ok(stem_matches);
            }

            // Priority 5: Fuzzy prefix/suffix filename or stem match
            let mut fuzzy_matches: Vec<(crate::types::BundleDecision, crate::types::AssetBundle)> =
                Vec::new();
            for (dec, bundle) in &all {
                if is_explicit_root && !is_in_root(bundle) {
                    continue;
                }
                if !clean_query.is_empty()
                    && (bundle.original_stem.starts_with(&format!("{clean_query}_"))
                        || bundle.original_stem.starts_with(&format!("{stem}_")))
                {
                    fuzzy_matches.push((dec.clone(), bundle.clone()));
                    continue;
                }
                if let Some(s) = bundle.primary_image.file_stem().and_then(|s| s.to_str()) {
                    if s == stem {
                        fuzzy_matches.push((dec.clone(), bundle.clone()));
                        continue;
                    }
                }
                for comp in &bundle.companion_images {
                    if let Some(s) = comp.file_stem().and_then(|s| s.to_str()) {
                        if s == stem {
                            fuzzy_matches.push((dec.clone(), bundle.clone()));
                            break;
                        }
                    }
                }
            }
            if !fuzzy_matches.is_empty() {
                return Ok(fuzzy_matches);
            }
        }

        Ok(Vec::new())
    }

    /// Finds a bundle by bundle_id, path (relative_path or primary_image), original_stem, or primary filename.
    ///
    /// # Arguments
    /// * `query` - Identifier query string (bundle ID, relative path within trip folder,
    ///   primary filename, bare stem, or `./<file>` for explicit root directory disambiguation).
    ///
    /// # Returns
    /// Returns `Ok(Some(AssetBundle))` if a unique matching bundle is found, `Ok(None)` if no
    /// candidate matches, or `Err` if the query is ambiguous and matches multiple bundles.
    ///
    /// # Errors
    /// Returns an error if multiple candidate bundles match an ambiguous query, listing the choices,
    /// or if database querying fails.
    pub fn find_bundle_by_query(&self, query: &str) -> Result<Option<crate::types::AssetBundle>> {
        let candidates = self.find_candidate_bundle_entries_by_query(query)?;
        match candidates.len() {
            0 => Ok(None),
            1 => Ok(candidates.into_iter().next().map(|(_, b)| b)),
            _ => {
                use std::fmt::Write;
                let mut msg = format!("Multiple photo bundles matched query '{query}':\n");
                for (_, b) in &candidates {
                    let rel = b.relative_path.as_ref().map_or_else(
                        || b.primary_image.to_string_lossy().to_string(),
                        |p| p.to_string_lossy().to_string(),
                    );
                    let _ = writeln!(msg, "  - {rel}");
                }
                msg.push_str("Specify an unambiguous relative path using --file (e.g. --file \"<trip>/<file>\").");
                Err(anyhow::anyhow!(msg))
            }
        }
    }

    /// Saves or updates the explicit location override for a photo bundle.
    pub fn set_bundle_location(
        &self,
        bundle_id: &str,
        loc: &crate::location::resolver::ResolvedLocation,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let updated_at = Utc::now().timestamp_millis();
        conn.execute(
            "INSERT OR REPLACE INTO bundle_locations (
                bundle_id, resolved_name, region_code, latitude, longitude, source, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                bundle_id,
                loc.name,
                loc.region_code,
                loc.latitude,
                loc.longitude,
                loc.source,
                updated_at,
            ],
        )?;
        Ok(())
    }

    /// Retrieves the cached base64 micro-thumbnail data URI for a bundle if present.
    pub fn get_thumbnail_data_uri(&self, bundle_id: &str) -> Result<Option<String>> {
        let conn = self.lock_conn()?;
        let mut stmt =
            conn.prepare("SELECT data_uri FROM bundle_thumbnails WHERE bundle_id = ?1")?;
        let mut rows = stmt.query(params![bundle_id])?;
        if let Some(row) = rows.next()? {
            let uri: String = row.get(0)?;
            Ok(Some(uri))
        } else {
            Ok(None)
        }
    }

    /// Retrieves all cached micro-thumbnails as a map of `bundle_id -> data_uri`.
    pub fn get_all_thumbnails(&self) -> Result<std::collections::HashMap<String, String>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("SELECT bundle_id, data_uri FROM bundle_thumbnails")?;
        let mut rows = stmt.query([])?;
        let mut map = std::collections::HashMap::new();
        while let Some(row) = rows.next()? {
            let bundle_id: String = row.get(0)?;
            let data_uri: String = row.get(1)?;
            map.insert(bundle_id, data_uri);
        }
        Ok(map)
    }

    /// Stores or replaces the micro-thumbnail data URI for a specific bundle.
    pub fn store_thumbnail(&self, bundle_id: &str, data_uri: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        let updated_at = Utc::now().timestamp_millis();
        conn.execute(
            "INSERT OR REPLACE INTO bundle_thumbnails (bundle_id, data_uri, updated_at) VALUES (?1, ?2, ?3)",
            params![bundle_id, data_uri, updated_at],
        )?;
        Ok(())
    }

    /// Bulk stores or replaces micro-thumbnail data URIs in a single transaction.
    pub fn store_thumbnails_bulk(&self, items: &[(&str, &str)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        let updated_at = Utc::now().timestamp_millis();
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO bundle_thumbnails (bundle_id, data_uri, updated_at) VALUES (?1, ?2, ?3)",
            )?;
            for (bundle_id, data_uri) in items {
                stmt.execute(params![bundle_id, data_uri, updated_at])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Imports bundle decisions, locations, and cached thumbnails from a child manifest database
    /// into this manifest database, prefixing bundle metadata if relative paths need adjustments.
    /// Synchronizes the child's run status in `parent_child_sync`.
    /// Returns the number of imported bundles.
    pub fn import_child_manifest(&self, child_db_path: &Path, rel_subdir: &Path) -> Result<usize> {
        let child_db = Self::open(child_db_path)?;
        let child_key = rel_subdir.to_string_lossy().to_string();

        // Cleanse prior child records if re-importing
        self.prune_child_records(&child_key)?;

        let child_bundles = child_db.get_all_bundles(None)?;
        let latest_run_id = child_db.get_latest_run_id()?.unwrap_or_default();
        let deep_mtime = child_db
            .get_directory_sync_state(".")
            .ok()
            .flatten()
            .map_or(0, |s| s.max_mtime_secs);

        if child_bundles.is_empty() {
            let sync_record = ChildSyncRecord {
                child_rel_path: child_key,
                manifest_path: child_db_path.to_string_lossy().to_string(),
                child_last_run_id: latest_run_id,
                imported_at: Utc::now().to_rfc3339(),
                bundle_count: 0,
                deep_mtime_secs: deep_mtime,
            };
            self.record_child_sync(&sync_record)?;
            return Ok(0);
        }

        let import_run_id = format!("import_{}", Utc::now().timestamp_millis());
        self.record_run(
            &import_run_id,
            rel_subdir,
            rel_subdir,
            false,
            r#"{"source":"child_manifest_import"}"#,
        )?;

        let mut decisions = Vec::with_capacity(child_bundles.len());
        let mut bundles = Vec::with_capacity(child_bundles.len());

        for (dec, mut bundle) in child_bundles {
            // Adjust relative_path if present to include the child subdir relative to the parent
            if let Some(ref rel) = bundle.relative_path {
                if !rel.starts_with(rel_subdir) {
                    bundle.relative_path = Some(rel_subdir.join(rel));
                }
            } else {
                bundle.relative_path = Some(rel_subdir.join(&bundle.original_stem));
            }

            decisions.push(dec);
            bundles.push(bundle);
        }

        self.record_bundles(&import_run_id, &decisions, &bundles)?;
        self.complete_run(&import_run_id)?;

        // Import child directory locations
        {
            let dir_locs = {
                let conn = child_db.lock_conn()?;
                let mut stmt = conn.prepare(
                    "SELECT path_key, resolved_name, region_code, latitude, longitude, source, updated_at FROM directory_locations",
                )?;
                let mut rows = stmt.query([])?;
                let mut locs = Vec::new();
                while let Some(row) = rows.next()? {
                    let key: String = row.get(0)?;
                    let name: String = row.get(1)?;
                    let region: String = row.get(2)?;
                    let lat: f64 = row.get(3)?;
                    let lon: f64 = row.get(4)?;
                    let src: String = row.get(5)?;
                    let full_key = if key == "." || key.is_empty() {
                        rel_subdir.to_string_lossy().to_string()
                    } else if !Path::new(&key).starts_with(rel_subdir) {
                        rel_subdir.join(&key).to_string_lossy().to_string()
                    } else {
                        key
                    };
                    locs.push((full_key, name, region, lat, lon, src));
                }
                locs
            };

            for (k, name, region, lat, lon, src) in dir_locs {
                let loc = crate::location::resolver::ResolvedLocation {
                    name,
                    region_code: region,
                    latitude: lat,
                    longitude: lon,
                    source: src,
                };
                let _ = self.set_directory_location(&k, &loc);
            }
        }

        // Import child skipped directory locations
        if let Ok(child_skipped) = child_db.get_all_skipped_directory_locations() {
            for key in child_skipped {
                let full_key = if key == "." || key.is_empty() {
                    rel_subdir.to_string_lossy().to_string()
                } else if !Path::new(&key).starts_with(rel_subdir) {
                    rel_subdir.join(&key).to_string_lossy().to_string()
                } else {
                    key
                };
                let _ = self.mark_directory_location_skipped(&full_key);
            }
        }

        // Import child thumbnails
        if let Ok(child_thumbs) = child_db.get_all_thumbnails() {
            if !child_thumbs.is_empty() {
                let thumb_slice: Vec<(&str, &str)> = child_thumbs
                    .iter()
                    .map(|(b, u)| (b.as_str(), u.as_str()))
                    .collect();
                let _ = self.store_thumbnails_bulk(&thumb_slice);
            }
        }

        // Import child bundle decisions and visual embeddings
        if let Ok(child_decisions) = child_db.query_decisions() {
            if let Ok(conn) = self.lock_conn() {
                for (dec, cat, emb) in child_decisions {
                    let _ = insert_bundle_decision(&conn, &dec, &cat, emb.as_deref());
                }
            }
        }

        // Record child sync entry in parent_child_sync
        let sync_record = ChildSyncRecord {
            child_rel_path: child_key,
            manifest_path: child_db_path.to_string_lossy().to_string(),
            child_last_run_id: latest_run_id,
            imported_at: Utc::now().to_rfc3339(),
            bundle_count: bundles.len(),
            deep_mtime_secs: deep_mtime,
        };
        self.record_child_sync(&sync_record)?;

        Ok(bundles.len())
    }

    /// Prunes all imported records, bundles, locations, and sync state for a child directory.
    ///
    /// # Arguments
    /// * `child_rel_path` - Relative path key of the child directory.
    ///
    /// # Returns
    /// The number of bundles removed.
    ///
    /// # Errors
    /// Returns error if SQLite execution fails.
    pub fn prune_child_records(&self, child_rel_path: &str) -> Result<usize> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;

        let _ = tx.execute(
            "DELETE FROM hardlink_operations WHERE bundle_id IN (
                SELECT bundle_id FROM bundles 
                WHERE trip_folder = ?1 
                   OR relative_path = ?1 
                   OR relative_path LIKE (?1 || '/%')
                   OR run_id IN (SELECT run_id FROM runs WHERE input_root = ?1)
            )",
            params![child_rel_path],
        );

        let _ = tx.execute(
            "DELETE FROM bundle_decisions WHERE bundle_id IN (
                SELECT bundle_id FROM bundles 
                WHERE trip_folder = ?1 
                   OR relative_path = ?1 
                   OR relative_path LIKE (?1 || '/%')
                   OR run_id IN (SELECT run_id FROM runs WHERE input_root = ?1)
            )",
            params![child_rel_path],
        );

        let _ = tx.execute(
            "DELETE FROM bundle_locations WHERE bundle_id IN (
                SELECT bundle_id FROM bundles 
                WHERE trip_folder = ?1 
                   OR relative_path = ?1 
                   OR relative_path LIKE (?1 || '/%')
                   OR run_id IN (SELECT run_id FROM runs WHERE input_root = ?1)
            )",
            params![child_rel_path],
        );

        let _ = tx.execute(
            "DELETE FROM bundle_thumbnails WHERE bundle_id IN (
                SELECT bundle_id FROM bundles 
                WHERE trip_folder = ?1 
                   OR relative_path = ?1 
                   OR relative_path LIKE (?1 || '/%')
                   OR run_id IN (SELECT run_id FROM runs WHERE input_root = ?1)
            )",
            params![child_rel_path],
        );

        let _ = tx.execute(
            "DELETE FROM pending_failures WHERE run_id IN (SELECT run_id FROM runs WHERE input_root = ?1)",
            params![child_rel_path],
        );

        let removed_bundles = tx.execute(
            "DELETE FROM bundles 
             WHERE trip_folder = ?1 
                OR relative_path = ?1 
                OR relative_path LIKE (?1 || '/%')
                OR run_id IN (SELECT run_id FROM runs WHERE input_root = ?1)",
            params![child_rel_path],
        )?;

        let _ = tx.execute(
            "DELETE FROM runs WHERE input_root = ?1",
            params![child_rel_path],
        );

        let _ = tx.execute(
            "DELETE FROM directory_locations WHERE path_key = ?1 OR path_key LIKE (?1 || '/%')",
            params![child_rel_path],
        );
        let _ = tx.execute(
            "DELETE FROM skipped_directory_locations WHERE path_key = ?1 OR path_key LIKE (?1 || '/%')",
            params![child_rel_path],
        );

        let _ = tx.execute(
            "DELETE FROM parent_child_sync WHERE child_rel_path = ?1",
            params![child_rel_path],
        );

        tx.commit()?;
        Ok(removed_bundles)
    }

    /// Prunes any child records whose directory key is not present in `valid_child_rel_paths`.
    /// Prunes child directories recorded in parent_child_sync or imported runs that are no longer in `valid_child_rel_paths`.
    ///
    /// # Arguments
    /// * `valid_child_rel_paths` - Slice of relative path keys for currently existing child directories.
    ///
    /// # Returns
    /// Number of child directories pruned.
    ///
    /// # Errors
    /// Returns error if SQLite execution fails.
    pub fn prune_missing_children(&self, valid_child_rel_paths: &[String]) -> Result<usize> {
        let tracked_children = {
            let conn = self.lock_conn()?;
            let mut stmt = conn.prepare("SELECT child_rel_path FROM parent_child_sync")?;
            let mut tracked: Vec<String> = stmt
                .query_map([], |row| row.get(0))?
                .filter_map(std::result::Result::ok)
                .collect();

            // Also check runs table for any legacy imported child runs not yet in parent_child_sync
            let mut run_stmt = conn.prepare(
                "SELECT DISTINCT input_root FROM runs WHERE input_root != '' AND input_root != '.'",
            )?;
            let run_inputs: Vec<String> = run_stmt
                .query_map([], |row| row.get(0))?
                .filter_map(std::result::Result::ok)
                .collect();

            for input in run_inputs {
                if !input.is_empty() && !tracked.contains(&input) {
                    tracked.push(input);
                }
            }
            tracked
        };

        let mut pruned_count = 0;
        for child in tracked_children {
            if !valid_child_rel_paths.iter().any(|v| v == &child) {
                self.prune_child_records(&child)?;
                pruned_count += 1;
            }
        }

        Ok(pruned_count)
    }

    /// Counts the number of bundles currently in the database belonging to a given child directory.
    ///
    /// # Arguments
    /// * `child_rel_path` - Relative path key of the child directory.
    ///
    /// # Returns
    /// The number of matching bundles.
    ///
    /// # Errors
    /// Returns error if SQLite query fails.
    pub fn count_child_bundles(&self, child_rel_path: &str) -> Result<usize> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT COUNT(*) FROM bundles 
             WHERE relative_path = ?1 
                OR relative_path LIKE (?1 || '/%')
                OR run_id IN (SELECT run_id FROM runs WHERE input_root = ?1)",
        )?;
        let count: i64 = stmt.query_row(params![child_rel_path], |row| row.get(0))?;
        usize::try_from(count).context("Failed to convert bundle count to usize")
    }

    /// Retrieves the synchronization record for a child directory, if present.
    ///
    /// # Arguments
    /// * `child_rel_path` - Relative path key of the child directory.
    ///
    /// # Returns
    /// `Ok(Some(ChildSyncRecord))` if previously synchronized, `Ok(None)` otherwise.
    ///
    /// # Errors
    /// Returns error if SQLite query fails.
    pub fn get_child_sync(&self, child_rel_path: &str) -> Result<Option<ChildSyncRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT child_rel_path, manifest_path, child_last_run_id, imported_at, bundle_count, deep_mtime_secs
             FROM parent_child_sync WHERE child_rel_path = ?1",
        )?;
        let mut rows = stmt.query(params![child_rel_path])?;
        if let Some(row) = rows.next()? {
            let bundle_count: i64 = row.get(4)?;
            Ok(Some(ChildSyncRecord {
                child_rel_path: row.get(0)?,
                manifest_path: row.get(1)?,
                child_last_run_id: row.get(2)?,
                imported_at: row.get(3)?,
                bundle_count: bundle_count as usize,
                deep_mtime_secs: row.get(5)?,
            }))
        } else {
            Ok(None)
        }
    }

    /// Records or updates synchronization metadata for a child directory.
    ///
    /// # Arguments
    /// * `sync` - Synchronization metadata record.
    ///
    /// # Errors
    /// Returns error if SQLite execution fails.
    pub fn record_child_sync(&self, sync: &ChildSyncRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            r#"
            INSERT INTO parent_child_sync (
                child_rel_path, manifest_path, child_last_run_id, imported_at, bundle_count, deep_mtime_secs
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(child_rel_path) DO UPDATE SET
                manifest_path = excluded.manifest_path,
                child_last_run_id = excluded.child_last_run_id,
                imported_at = excluded.imported_at,
                bundle_count = excluded.bundle_count,
                deep_mtime_secs = excluded.deep_mtime_secs
            "#,
            params![
                sync.child_rel_path,
                sync.manifest_path,
                sync.child_last_run_id,
                sync.imported_at,
                sync.bundle_count as i64,
                sync.deep_mtime_secs,
            ],
        )?;
        Ok(())
    }

    /// Retrieves all child synchronization records.
    ///
    /// # Returns
    /// A vector of [`ChildSyncRecord`] entries.
    ///
    /// # Errors
    /// Returns error if SQLite query fails.
    pub fn get_all_child_syncs(&self) -> Result<Vec<ChildSyncRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT child_rel_path, manifest_path, child_last_run_id, imported_at, bundle_count, deep_mtime_secs
             FROM parent_child_sync ORDER BY child_rel_path ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let bundle_count: i64 = row.get(4)?;
            Ok(ChildSyncRecord {
                child_rel_path: row.get(0)?,
                manifest_path: row.get(1)?,
                child_last_run_id: row.get(2)?,
                imported_at: row.get(3)?,
                bundle_count: bundle_count as usize,
                deep_mtime_secs: row.get(5)?,
            })
        })?;

        let mut syncs = Vec::new();
        for r in rows {
            syncs.push(r?);
        }
        Ok(syncs)
    }

    /// Inserts or replaces a bundle decision along with its taxonomic category and visual embedding.
    ///
    /// # Arguments
    /// * `decision` - Bundle classification decision.
    /// * `category` - Singular taxonomic or genre category ([`AssetCategory`]).
    /// * `embedding` - Optional 512-dimensional visual embedding vector.
    ///
    /// # Errors
    /// Returns an error if SQLite execution fails or embedding serialization fails.
    pub fn insert_bundle_decision(
        &self,
        decision: &BundleDecision,
        category: &AssetCategory,
        embedding: Option<&[f32]>,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        insert_bundle_decision(&conn, decision, category, embedding)
    }

    /// Queries all bundle decisions along with their taxonomic category and visual embedding.
    ///
    /// # Returns
    /// A vector of [`QueriedDecision`] tuples.
    ///
    /// # Errors
    /// Returns an error if SQLite query fails or deserialization of embeddings fails.
    pub fn query_decisions(&self) -> Result<Vec<QueriedDecision>> {
        let conn = self.lock_conn()?;
        query_decisions(&conn)
    }
}

/// A tuple containing a bundle decision, its taxonomic category, and optional 512-dim visual embedding.
pub type QueriedDecision = (BundleDecision, AssetCategory, Option<Vec<f32>>);

/// Serializes a 512-dimensional `f32` embedding vector into 2,048 little-endian bytes.
///
/// # Arguments
/// * `embedding` - A slice of exactly 512 IEEE-754 single-precision floats.
///
/// # Returns
/// A byte vector containing exactly 2,048 bytes (`512 * 4`).
///
/// # Errors
/// Returns [`AvicullError::DatabaseError`] if the embedding slice does not contain exactly 512 dimensions.
pub fn serialize_embedding_512(embedding: &[f32]) -> std::result::Result<Vec<u8>, AvicullError> {
    if embedding.len() != 512 {
        return Err(AvicullError::DatabaseError(format!(
            "Expected 512-dimensional embedding, found {} dimensions",
            embedding.len()
        )));
    }
    let mut bytes = Vec::with_capacity(512 * 4);
    for &val in embedding {
        bytes.extend_from_slice(&val.to_le_bytes());
    }
    Ok(bytes)
}

/// Deserializes 2,048 little-endian bytes into a 512-dimensional `f32` embedding vector.
///
/// # Arguments
/// * `bytes` - A byte slice of exactly 2,048 little-endian IEEE-754 single-precision float bytes.
///
/// # Returns
/// A vector of 512 `f32` floats.
///
/// # Errors
/// Returns [`AvicullError::DatabaseError`] if the byte slice length is not exactly 2,048 bytes.
pub fn deserialize_embedding_512(bytes: &[u8]) -> std::result::Result<Vec<f32>, AvicullError> {
    if bytes.len() != 2048 {
        return Err(AvicullError::DatabaseError(format!(
            "Expected 2048 bytes for 512-dim embedding, found {} bytes",
            bytes.len()
        )));
    }
    let mut embedding = Vec::with_capacity(512);
    let (chunks, _) = bytes.as_chunks::<4>();
    for &chunk in chunks {
        embedding.push(f32::from_le_bytes(chunk));
    }
    Ok(embedding)
}

fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let pragma_sql = match table {
        "bundle_decisions" => "PRAGMA table_info(bundle_decisions)",
        "bundles" => "PRAGMA table_info(bundles)",
        _ => return Ok(false),
    };
    let mut stmt = conn.prepare(pragma_sql)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let col_name: String = row.get(1)?;
        if col_name.eq_ignore_ascii_case(column) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let mut stmt = conn.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1")?;
    let mut rows = stmt.query(params![table])?;
    Ok(rows.next()?.is_some())
}

/// Backfills `bundle_id` on legacy `hardlink_operations` rows where `bundle_id` is `NULL` or empty.
///
/// Matches rows against `bundles` first by `source_inode` (when `> 0`) and falls back to
/// `file_stem` prefix matching against `original_stem`. Safe to run idempotently on every open.
fn backfill_unlinked_hardlink_operations(conn: &Connection) -> Result<()> {
    let unlinked: Vec<(i64, String, String, i64)> = {
        let mut stmt = conn.prepare(
            "SELECT rowid, source_path, dest_path, source_inode
             FROM hardlink_operations
             WHERE bundle_id IS NULL OR bundle_id = ''",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
        let mut items = Vec::new();
        for r in rows {
            items.push(r?);
        }
        items
    };

    if unlinked.is_empty() {
        return Ok(());
    }

    let mut by_inode = conn.prepare(
        "SELECT bundle_id FROM bundles WHERE source_inode = ?1 ORDER BY rowid DESC LIMIT 1",
    )?;
    let mut by_stem = conn.prepare(
        "SELECT bundle_id FROM bundles
         WHERE original_stem = ?1 OR ?1 LIKE original_stem || '_%' OR ?1 LIKE original_stem || '.%'
         ORDER BY LENGTH(original_stem) DESC, rowid DESC
         LIMIT 1",
    )?;
    let mut update_stmt =
        conn.prepare("UPDATE hardlink_operations SET bundle_id = ?1 WHERE rowid = ?2")?;

    for (rowid, source_path, dest_path, source_inode) in unlinked {
        let matched_by_inode: Option<String> = if source_inode > 0 {
            by_inode
                .query_row(params![source_inode], |r| r.get(0))
                .optional()?
        } else {
            None
        };

        let matched_bundle_id = if let Some(id) = matched_by_inode {
            Some(id)
        } else {
            let stem = Path::new(&source_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    Path::new(&dest_path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.is_empty())
                });
            if let Some(s) = stem {
                by_stem.query_row(params![s], |r| r.get(0)).optional()?
            } else {
                None
            }
        };

        if let Some(bundle_id) = matched_bundle_id {
            update_stmt.execute(params![bundle_id, rowid])?;
        }
    }

    Ok(())
}

/// Migrates database tables to ensure `category` and `visual_embedding` columns exist.
///
/// Idempotently executes:
/// ```sql
/// ALTER TABLE bundle_decisions ADD COLUMN category TEXT NOT NULL DEFAULT 'No_Subject_Detected';
/// ALTER TABLE bundle_decisions ADD COLUMN visual_embedding BLOB;
/// ```
/// and ensures both `bundle_decisions` and `bundles` tables are up-to-date without data loss.
///
/// # Arguments
/// * `conn` - Active SQLite connection.
///
/// # Errors
/// Returns an error if any schema query or `ALTER TABLE` statement fails.
pub fn migrate_bundle_decisions(conn: &Connection) -> Result<()> {
    if table_exists(conn, "bundle_decisions")? {
        if !has_column(conn, "bundle_decisions", "category")? {
            conn.execute(
                "ALTER TABLE bundle_decisions ADD COLUMN category TEXT NOT NULL DEFAULT 'No_Subject_Detected'",
                [],
            )?;
        }
        if !has_column(conn, "bundle_decisions", "visual_embedding")? {
            conn.execute(
                "ALTER TABLE bundle_decisions ADD COLUMN visual_embedding BLOB",
                [],
            )?;
        }
        if !has_column(conn, "bundle_decisions", "review_state")? {
            conn.execute(
                "ALTER TABLE bundle_decisions ADD COLUMN review_state TEXT NOT NULL DEFAULT 'none'",
                [],
            )?;
        }
        conn.execute(
            "UPDATE bundle_decisions SET review_state = 'human_corrected' WHERE is_user_override = 1 AND review_state = 'none'",
            [],
        )?;
    } else {
        conn.execute(
            r#"
            CREATE TABLE IF NOT EXISTS bundle_decisions (
                bundle_id TEXT PRIMARY KEY,
                burst_id TEXT,
                detection_conf REAL NOT NULL,
                bbox_json TEXT,
                assigned_species_slug TEXT NOT NULL,
                frame_conf REAL NOT NULL,
                final_conf REAL NOT NULL,
                routing_tier TEXT NOT NULL,
                top5_predictions_json TEXT NOT NULL,
                is_user_override INTEGER NOT NULL DEFAULT 0,
                review_state TEXT NOT NULL DEFAULT 'none',
                category TEXT NOT NULL DEFAULT 'No_Subject_Detected',
                visual_embedding BLOB
            );
            CREATE INDEX IF NOT EXISTS idx_bundle_decisions_cat ON bundle_decisions(category);
            "#,
            [],
        )?;
    }

    if table_exists(conn, "bundles")? {
        if !has_column(conn, "bundles", "category")? {
            conn.execute(
                "ALTER TABLE bundles ADD COLUMN category TEXT NOT NULL DEFAULT 'No_Subject_Detected'",
                [],
            )?;
        }
        if !has_column(conn, "bundles", "visual_embedding")? {
            conn.execute("ALTER TABLE bundles ADD COLUMN visual_embedding BLOB", [])?;
        }
        if !has_column(conn, "bundles", "review_state")? {
            conn.execute(
                "ALTER TABLE bundles ADD COLUMN review_state TEXT NOT NULL DEFAULT 'none'",
                [],
            )?;
        }
        conn.execute(
            "UPDATE bundles SET review_state = 'human_corrected' WHERE is_user_override = 1 AND review_state = 'none'",
            [],
        )?;
    }

    // Generic, data-driven reconciliation to fix legacy deprecated categories and slugs in SQLite
    if table_exists(conn, "bundle_decisions")? {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT assigned_species_slug, category FROM bundle_decisions WHERE is_user_override = 0",
        )?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .filter_map(std::result::Result::ok)
            .collect();

        for (slug, cat_str) in rows {
            let slug_cat = AssetCategory::from_slug(&slug);
            let target_cat = if slug_cat == AssetCategory::NoSubjectDetected {
                let parsed: AssetCategory =
                    cat_str.parse().unwrap_or(AssetCategory::NoSubjectDetected);
                if parsed == AssetCategory::Bird {
                    AssetCategory::NoSubjectDetected
                } else {
                    parsed
                }
            } else {
                slug_cat
            };
            if target_cat.as_str() != cat_str {
                let _ = conn.execute(
                    "UPDATE bundle_decisions SET category = ?1 WHERE assigned_species_slug = ?2 AND category = ?3 AND is_user_override = 0",
                    rusqlite::params![target_cat.as_str(), slug, cat_str],
                );
            }
        }

        // Remap deprecated Botanical or non-biological subjects to neutral sentinel
        let _ = conn.execute(
            "UPDATE bundle_decisions
             SET category = 'No_Subject_Detected',
                 assigned_species_slug = '_No_Subject_Detected',
                 routing_tier = 'NoBirdDetected',
                 top5_predictions_json = '[]',
                 detection_conf = 0.0,
                 frame_conf = 0.0,
                 final_conf = 0.0,
                 is_user_override = 0,
                 review_state = 'none'
             WHERE category = 'Botanical' OR assigned_species_slug IN ('Banyan_Tree', 'Sacred_Lotus', 'Rhododendron', 'Rhododendron_arboreum', 'Wild_Mushroom', 'Indian_Lotus', 'Water_Lily', 'Indian_Banyan', 'Vada_Tree')",
            [],
        );
    }

    if table_exists(conn, "bundles")? {
        let has_override = has_column(conn, "bundles", "is_user_override")?;
        let select_sql = if has_override {
            "SELECT DISTINCT assigned_species_slug, category FROM bundles WHERE is_user_override = 0"
        } else {
            "SELECT DISTINCT assigned_species_slug, category FROM bundles"
        };
        let mut stmt = conn.prepare(select_sql)?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .filter_map(std::result::Result::ok)
            .collect();

        for (slug, cat_str) in rows {
            let slug_cat = AssetCategory::from_slug(&slug);
            let target_cat = if slug_cat == AssetCategory::NoSubjectDetected {
                let parsed: AssetCategory =
                    cat_str.parse().unwrap_or(AssetCategory::NoSubjectDetected);
                if parsed == AssetCategory::Bird {
                    AssetCategory::NoSubjectDetected
                } else {
                    parsed
                }
            } else {
                slug_cat
            };
            if target_cat.as_str() != cat_str {
                let update_sql = if has_override {
                    "UPDATE bundles SET category = ?1 WHERE assigned_species_slug = ?2 AND category = ?3 AND is_user_override = 0"
                } else {
                    "UPDATE bundles SET category = ?1 WHERE assigned_species_slug = ?2 AND category = ?3"
                };
                let _ = conn.execute(
                    update_sql,
                    rusqlite::params![target_cat.as_str(), slug, cat_str],
                );
            }
        }

        // Remap deprecated Botanical or non-biological subjects to neutral sentinel
        let has_review_state = has_column(conn, "bundles", "review_state")?;
        let botanical_sql = if has_override && has_review_state {
            "UPDATE bundles
             SET category = 'No_Subject_Detected',
                 assigned_species_slug = '_No_Subject_Detected',
                 routing_tier = 'NoBirdDetected',
                 top5_predictions_json = '[]',
                 detection_conf = 0.0,
                 frame_conf = 0.0,
                 final_conf = 0.0,
                 is_user_override = 0,
                 review_state = 'none'
             WHERE category = 'Botanical' OR assigned_species_slug IN ('Banyan_Tree', 'Sacred_Lotus', 'Rhododendron', 'Rhododendron_arboreum', 'Wild_Mushroom', 'Indian_Lotus', 'Water_Lily', 'Indian_Banyan', 'Vada_Tree')"
        } else if has_override {
            "UPDATE bundles
             SET category = 'No_Subject_Detected',
                 assigned_species_slug = '_No_Subject_Detected',
                 routing_tier = 'NoBirdDetected',
                 top5_predictions_json = '[]',
                 detection_conf = 0.0,
                 frame_conf = 0.0,
                 final_conf = 0.0,
                 is_user_override = 0
             WHERE category = 'Botanical' OR assigned_species_slug IN ('Banyan_Tree', 'Sacred_Lotus', 'Rhododendron', 'Rhododendron_arboreum', 'Wild_Mushroom', 'Indian_Lotus', 'Water_Lily', 'Indian_Banyan', 'Vada_Tree')"
        } else {
            "UPDATE bundles
             SET category = 'No_Subject_Detected',
                 assigned_species_slug = '_No_Subject_Detected',
                 routing_tier = 'NoBirdDetected',
                 top5_predictions_json = '[]',
                 detection_conf = 0.0,
                 frame_conf = 0.0,
                 final_conf = 0.0
             WHERE category = 'Botanical' OR assigned_species_slug IN ('Banyan_Tree', 'Sacred_Lotus', 'Rhododendron', 'Rhododendron_arboreum', 'Wild_Mushroom', 'Indian_Lotus', 'Water_Lily', 'Indian_Banyan', 'Vada_Tree')"
        };
        let _ = conn.execute(botanical_sql, []);
    }

    Ok(())
}

/// Backward-compatible alias for [`migrate_bundle_decisions`].
///
/// # Arguments
/// * `conn` - Active SQLite connection.
///
/// # Errors
/// Returns an error if schema migration fails.
pub fn migrate_db(conn: &Connection) -> Result<()> {
    migrate_bundle_decisions(conn)
}

/// Inserts or replaces a bundle decision record along with its taxonomic category and visual embedding.
///
/// # Arguments
/// * `conn` - Active SQLite connection.
/// * `decision` - Bundle classification decision.
/// * `category` - Singular taxonomic or genre category ([`AssetCategory`]).
/// * `embedding` - Optional 512-dimensional visual embedding vector.
///
/// # Errors
/// Returns an error if SQLite execution fails or embedding serialization fails.
pub fn insert_bundle_decision(
    conn: &Connection,
    decision: &BundleDecision,
    category: &AssetCategory,
    embedding: Option<&[f32]>,
) -> Result<()> {
    migrate_bundle_decisions(conn)?;

    let bbox_json = serde_json::to_string(&decision.bbox_xyxy_norm).unwrap_or_default();
    let top5_json = serde_json::to_string(&decision.top_predictions).unwrap_or_default();
    let routing_tier_str = match decision.routing_tier {
        RoutingTier::ConfirmedSpecies => "ConfirmedSpecies",
        RoutingTier::NeedsReview => "NeedsReview",
        RoutingTier::NoBirdDetected => "NoBirdDetected",
    };

    let blob_bytes = match embedding {
        Some(emb) if emb.len() == 512 && emb.iter().any(|&v| v != 0.0) => {
            Some(serialize_embedding_512(emb)?)
        }
        _ => None,
    };

    conn.execute(
        "INSERT INTO bundle_decisions (
            bundle_id, burst_id, detection_conf, bbox_json, assigned_species_slug,
            frame_conf, final_conf, routing_tier, top5_predictions_json,
            is_user_override, review_state, category, visual_embedding
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
        ON CONFLICT(bundle_id) DO UPDATE SET
            burst_id = excluded.burst_id,
            detection_conf = excluded.detection_conf,
            bbox_json = excluded.bbox_json,
            assigned_species_slug = excluded.assigned_species_slug,
            frame_conf = excluded.frame_conf,
            final_conf = excluded.final_conf,
            routing_tier = excluded.routing_tier,
            top5_predictions_json = excluded.top5_predictions_json,
            is_user_override = excluded.is_user_override,
            review_state = excluded.review_state,
            category = excluded.category,
            visual_embedding = COALESCE(excluded.visual_embedding, bundle_decisions.visual_embedding)",
        params![
            decision.bundle_id,
            decision.burst_id,
            decision.detection_confidence,
            bbox_json,
            decision.assigned_species_slug(),
            decision.frame_confidence,
            decision.final_confidence,
            routing_tier_str,
            top5_json,
            i32::from(decision.is_user_override),
            decision.review_state.as_str(),
            category.as_str(),
            blob_bytes,
        ],
    )?;

    if table_exists(conn, "bundles")? {
        let _ = conn.execute(
            "UPDATE bundles SET
                category = ?1,
                visual_embedding = COALESCE(?2, visual_embedding),
                routing_tier = ?3,
                final_conf = ?4,
                frame_conf = ?5,
                burst_id = ?6,
                assigned_species_slug = ?7,
                is_user_override = ?8,
                review_state = ?9,
                detection_conf = ?10,
                bbox_json = ?11,
                top5_predictions_json = ?12
             WHERE bundle_id = ?13",
            params![
                category.as_str(),
                blob_bytes,
                routing_tier_str,
                decision.final_confidence,
                decision.frame_confidence,
                decision.burst_id,
                decision.assigned_species_slug(),
                i32::from(decision.is_user_override),
                decision.review_state.as_str(),
                decision.detection_confidence,
                bbox_json,
                top5_json,
                decision.bundle_id,
            ],
        );
    }

    Ok(())
}

fn resolve_review_state(raw: Option<&str>, is_user_override: bool) -> crate::types::ReviewState {
    let parsed = raw
        .and_then(|s| s.parse::<crate::types::ReviewState>().ok())
        .unwrap_or(crate::types::ReviewState::None);
    if is_user_override && parsed == crate::types::ReviewState::None {
        crate::types::ReviewState::HumanCorrected
    } else {
        parsed
    }
}

/// Queries all bundle decisions along with their taxonomic category and visual embedding.
///
/// # Arguments
/// * `conn` - Active SQLite connection.
///
/// # Returns
/// A vector of [`QueriedDecision`] tuples.
///
/// # Errors
/// Returns an error if SQLite query fails or deserialization of 2,048-byte embeddings fails.
pub fn query_decisions(conn: &Connection) -> Result<Vec<QueriedDecision>> {
    migrate_bundle_decisions(conn)?;

    let mut stmt = conn.prepare(
        "SELECT bundle_id, burst_id, detection_conf, bbox_json, assigned_species_slug,
                frame_conf, final_conf, routing_tier, top5_predictions_json,
                is_user_override, category, visual_embedding, review_state
         FROM bundle_decisions
         ORDER BY bundle_id ASC",
    )?;

    let rows = stmt.query_map([], |row| {
        let bundle_id: String = row.get(0)?;
        let burst_id: Option<String> = row.get(1)?;
        let detection_confidence: f32 = row.get(2)?;
        let bbox_json: Option<String> = row.get(3)?;
        let assigned_species_slug: String = row.get(4)?;
        let frame_confidence: f32 = row.get(5)?;
        let final_confidence: f32 = row.get(6)?;
        let routing_tier_str: String = row.get(7)?;
        let top5_json: String = row.get(8)?;
        let is_user_override: i64 = row.get(9).unwrap_or(0);
        let category_str: String = row
            .get(10)
            .unwrap_or_else(|_| "No_Subject_Detected".to_string());
        let blob_opt: Option<Vec<u8>> = row.get(11)?;
        let review_state_str: Option<String> = row.get(12).unwrap_or(None);

        let bbox_xyxy_norm: Option<[f32; 4]> =
            bbox_json.and_then(|s| serde_json::from_str(&s).ok());
        let top_predictions: Vec<SpeciesPrediction> =
            serde_json::from_str(&top5_json).unwrap_or_default();

        let routing_tier = match routing_tier_str.as_str() {
            "ConfirmedSpecies" => RoutingTier::ConfirmedSpecies,
            "NeedsReview" => RoutingTier::NeedsReview,
            _ => RoutingTier::NoBirdDetected,
        };

        let is_override_bool = is_user_override != 0;
        let slug_cat = AssetCategory::from_slug(&assigned_species_slug);
        let category = if is_override_bool {
            category_str
                .parse()
                .unwrap_or(AssetCategory::NoSubjectDetected)
        } else if slug_cat == AssetCategory::NoSubjectDetected {
            let parsed_category: AssetCategory = category_str
                .parse()
                .unwrap_or(AssetCategory::NoSubjectDetected);
            if parsed_category == AssetCategory::Bird {
                AssetCategory::NoSubjectDetected
            } else {
                parsed_category
            }
        } else {
            slug_cat
        };

        let embedding = match blob_opt {
            Some(bytes) => match deserialize_embedding_512(&bytes) {
                Ok(emb) => Some(emb),
                Err(e) => {
                    return Err(rusqlite::Error::FromSqlConversionFailure(
                        11,
                        rusqlite::types::Type::Blob,
                        Box::new(e),
                    ));
                }
            },
            None => None,
        };

        let classification =
            Classification::from_db_fields(category.clone(), &assigned_species_slug);

        let decision = BundleDecision {
            bundle_id,
            burst_id,
            detection_confidence,
            bbox_xyxy_norm,
            top_predictions,
            frame_confidence,
            final_confidence,
            classification,
            routing_tier,
            is_user_override: is_override_bool,
            review_state: resolve_review_state(review_state_str.as_deref(), is_override_bool),
        };

        Ok((decision, category, embedding))
    })?;

    let mut results = Vec::new();
    for r in rows {
        results.push(r?);
    }
    Ok(results)
}
