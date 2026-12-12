//! Schema initialization and migrations for the SQLite manifest store.

//! # Manifest Database & Atomic SQLite Operations
//!
//! Organizes state persistence across avicull runs:
//! - **Schema Versioning**: Embedded SQL migrations for bundle classifications, hardlink journals, and directory locations.
//! - **Two-Phase Journaling**: Hard link creations and in-place file renames are logged with status `"planned"`
//!   before executing disk writes, guaranteeing atomic crash recovery.
//! - **Sub-Second Delta Re-runs**: In-memory [`ExistingBundleMap`] caches previously processed bundles by
//!   APFS inode, relative path, and portable `(trip_folder, original_stem)` keys, bypassing neural inference
//!   on subsequent runs.

use anyhow::Result;
use rusqlite::Connection;

use super::embeddings::{backfill_unlinked_hardlink_operations, migrate_bundle_decisions};

pub(super) fn init_schema(conn: &Connection) -> Result<()> {
    // Configure resilient busy timeouts for concurrent / network operations
    let _ = conn.busy_timeout(std::time::Duration::from_secs(5));

    // Inquire existing journal mode: if already configured to a rollback mode (DELETE/TRUNCATE),
    // keep it to avoid re-enabling WAL on network/NFS mounts that cannot support POSIX shared memory.
    let current_journal: String = conn
        .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
        .unwrap_or_else(|_| "wal".to_string());
    if current_journal.to_lowercase() != "delete" && current_journal.to_lowercase() != "truncate" {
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

    migrate_bundle_decisions(conn)?;
    backfill_unlinked_hardlink_operations(conn)?;

    Ok(())
}
