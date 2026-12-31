//! Hardlink and in-place rename operation tracking and rollback.

use crate::types::OrganizationMode;
use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::params;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::{HardlinkOperation, ManifestDb, RunSummary};

fn parse_mode_from_config_json(config_str: &str) -> Option<OrganizationMode> {
    let val = serde_json::from_str::<serde_json::Value>(config_str).ok()?;
    let mode_str = val.get("mode").and_then(|m| m.as_str())?;
    match mode_str {
        "in_place" | "in-place" => Some(OrganizationMode::InPlace),
        "in_place_rename" | "in-place-rename" => Some(OrganizationMode::InPlaceRename),
        "hierarchy" => Some(OrganizationMode::HierarchicalHardlinkHierarchy),
        _ => None,
    }
}

impl ManifestDb {
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn update_hardlink_destination_by_filename(
        &self,
        bundle_id: &str,
        filename: &str,
        new_dest_path: &Path,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let escaped = super::escape_like_pattern(filename);
        let pattern = format!("%/{escaped}");
        let rows = conn.execute(
            "UPDATE hardlink_operations
             SET dest_path = ?1, status = 'linked'
             WHERE bundle_id = ?2 AND (dest_path LIKE ?3 ESCAPE '\\' OR source_path LIKE ?3 ESCAPE '\\') AND operation_type = 'hardlink'",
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
            let ext_pattern = format!("%.{}", super::escape_like_pattern(ext));
            let rows = conn.execute(
                "UPDATE hardlink_operations
                 SET dest_path = ?1, status = 'linked'
                 WHERE bundle_id = ?2 AND (dest_path LIKE ?3 ESCAPE '\\' OR source_path LIKE ?3 ESCAPE '\\') AND operation_type = 'hardlink'",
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn update_inplace_destination_by_filename(
        &self,
        bundle_id: &str,
        filename: &str,
        new_dest_path: &Path,
    ) -> Result<bool> {
        let conn = self.lock_conn()?;
        let escaped = super::escape_like_pattern(filename);
        let pattern = format!("%/{escaped}");
        let rows = conn.execute(
            "UPDATE hardlink_operations
             SET dest_path = ?1, status = 'renamed'
             WHERE bundle_id = ?2 AND (dest_path LIKE ?3 ESCAPE '\\' OR source_path LIKE ?3 ESCAPE '\\') AND operation_type = 'in_place_rename'",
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
            let ext_pattern = format!("%.{}", super::escape_like_pattern(ext));
            let rows = conn.execute(
                "UPDATE hardlink_operations
                 SET dest_path = ?1, status = 'renamed'
                 WHERE bundle_id = ?2 AND dest_path LIKE ?3 ESCAPE '\\' AND operation_type = 'in_place_rename'",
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn record_hardlink_operations(&self, ops: &[HardlinkOperation]) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch("SAVEPOINT stmt_sp;")?;
        let tx = &*conn;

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

        conn.execute_batch("RELEASE SAVEPOINT stmt_sp;")?;
        Ok(())
    }

    /// Queries all operations recorded for a given run ID.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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

    /// Restores the complete `hardlink_operations` journal for a bundle to a previously captured snapshot.
    ///
    /// Used to roll back disk/operation mutations after a failed edit while preserving original
    /// `op_id`, status, and timestamp values.
    ///
    /// # Errors
    /// Returns an error if SQLite execution fails while restoring the journal.
    pub(crate) fn restore_bundle_operations(
        &self,
        bundle_id: &str,
        previous: &[HardlinkOperation],
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute_batch("SAVEPOINT restore_bundle_ops_sp;")?;
        let res = (|| -> Result<()> {
            conn.execute(
                "DELETE FROM hardlink_operations WHERE bundle_id = ?1",
                params![bundle_id],
            )?;
            for op in previous {
                let op_type = if op.operation_type.is_empty() {
                    "hardlink"
                } else {
                    op.operation_type.as_str()
                };
                if let Some(op_id) = op.op_id {
                    conn.execute(
                        "INSERT INTO hardlink_operations (op_id, run_id, bundle_id, source_path, dest_path, source_inode, status, operation_type, executed_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            op_id,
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
                } else {
                    conn.execute(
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
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                conn.execute_batch("RELEASE SAVEPOINT restore_bundle_ops_sp;")?;
                Ok(())
            }
            Err(e) => {
                if let Err(rb_err) =
                    conn.execute_batch("ROLLBACK TO SAVEPOINT restore_bundle_ops_sp;")
                {
                    return Err(e.context(format!(
                        "Failed to roll back operation journal restore: {rb_err}"
                    )));
                }
                conn.execute_batch("RELEASE SAVEPOINT restore_bundle_ops_sp;")?;
                Err(e)
            }
        }
    }

    /// Queries all active (`linked` or `renamed`) operations grouped by `bundle_id`, ordered by `op_id ASC`.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked or queried.
    pub(crate) fn get_all_active_operations_by_bundle(
        &self,
    ) -> Result<std::collections::HashMap<String, Vec<HardlinkOperation>>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT op_id, run_id, bundle_id, source_path, dest_path, source_inode, status, executed_at, operation_type
             FROM hardlink_operations
             WHERE status IN ('linked', 'renamed') AND bundle_id IS NOT NULL
             ORDER BY op_id ASC",
        )?;

        let rows = stmt.query_map([], |row| {
            let op_id: i64 = row.get(0)?;
            let run_id: String = row.get(1)?;
            let b_id: String = row.get(2)?;
            let source_str: String = row.get(3)?;
            let dest_str: String = row.get(4)?;
            let source_inode: i64 = row.get(5)?;
            let status: String = row.get(6)?;
            let executed_at: Option<String> = row.get(7)?;
            let operation_type: String = row.get(8).unwrap_or_else(|_| "hardlink".to_string());

            Ok(HardlinkOperation {
                op_id: Some(op_id),
                run_id,
                bundle_id: b_id,
                source_path: PathBuf::from(source_str),
                dest_path: PathBuf::from(dest_str),
                source_inode: source_inode as u64,
                status,
                operation_type,
                executed_at,
            })
        })?;

        let mut map: std::collections::HashMap<String, Vec<HardlinkOperation>> =
            std::collections::HashMap::new();
        for r in rows {
            let op = r?;
            map.entry(op.bundle_id.clone()).or_default().push(op);
        }
        Ok(map)
    }

    /// Updates the destination path and status for a hardlink operation by op_id.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn update_operation_dest(&self, op_id: i64, new_dest: &Path) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE hardlink_operations SET dest_path = ?1, status = 'linked' WHERE op_id = ?2",
            params![new_dest.to_string_lossy().to_string(), op_id],
        )?;
        Ok(())
    }

    /// Returns the organization mode configured for the latest run, if any.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn get_latest_run_mode(&self) -> Result<Option<OrganizationMode>> {
        let conn = self.lock_conn()?;
        let mut stmt =
            conn.prepare("SELECT config_json FROM runs ORDER BY started_at DESC LIMIT 1")?;
        let mut rows = stmt.query([])?;
        if let Some(row) = rows.next()? {
            let config_str: String = row.get(0)?;
            return Ok(parse_mode_from_config_json(&config_str));
        }
        Ok(None)
    }

    /// Lists recorded runs ordered newest-first with bundle and operation counts.
    ///
    /// # Returns
    /// A vector of [`RunSummary`] records ordered descending by `started_at`, then `run_id`.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked or queried.
    pub fn list_runs(&self) -> Result<Vec<RunSummary>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT r.run_id,
                    r.started_at,
                    r.completed_at,
                    r.dry_run,
                    r.config_json,
                    (SELECT COUNT(*) FROM bundles b WHERE b.run_id = r.run_id),
                    (SELECT COUNT(*) FROM hardlink_operations o WHERE o.run_id = r.run_id)
             FROM runs r
             ORDER BY r.started_at DESC, r.run_id DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let config_json: String = row.get(4)?;
            let dry_run_val: i64 = row.get(3)?;
            let bundle_count: i64 = row.get(5)?;
            let op_count: i64 = row.get(6)?;
            Ok(RunSummary {
                run_id: row.get(0)?,
                started_at: row.get(1)?,
                completed_at: row.get(2)?,
                mode: parse_mode_from_config_json(&config_json),
                dry_run: dry_run_val != 0,
                bundle_count: usize::try_from(bundle_count).unwrap_or(0),
                op_count: usize::try_from(op_count).unwrap_or(0),
            })
        })?;
        let mut runs = Vec::new();
        for row in rows {
            runs.push(row?);
        }
        Ok(runs)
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
        conn.execute(
            "INSERT OR IGNORE INTO bundles (
                bundle_id, run_id, source_inode, trip_folder, original_stem,
                assigned_species_slug, frame_conf, final_conf, routing_tier,
                top5_predictions_json, bundle_json
            ) VALUES (?1, ?2, 0, '', ?3, '', 0.0, 0.0, 'NoBirdDetected', '[]', '{}')",
            params![dummy_id, run_id, original_stem],
        )?;
        Ok(Some(dummy_id))
    }

    /// Records an in-place file rename in the database for tracking and rollback.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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

            if dest_path.symlink_metadata().is_ok() {
                if source_path.symlink_metadata().is_ok() {
                    continue;
                }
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn update_operation_status(&self, op_id: i64, new_status: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE hardlink_operations SET status = ?1 WHERE op_id = ?2",
            params![new_status, op_id],
        )?;
        Ok(())
    }

    /// Returns the most recent run ID recorded in the database.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
}
