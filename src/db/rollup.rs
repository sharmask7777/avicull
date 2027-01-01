//! Hierarchical child-manifest import and pruning.

use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::params;
use std::path::Path;

use super::embeddings::insert_bundle_decision;
use super::{ChildSyncRecord, ManifestDb};

impl ManifestDb {
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn import_child_manifest(&self, child_db_path: &Path, rel_subdir: &Path) -> Result<usize> {
        if !child_db_path.exists() {
            anyhow::bail!(
                "Child manifest database does not exist: {}",
                child_db_path.display()
            );
        }
        let child_db = Self::open(child_db_path)?;
        let child_key = rel_subdir.to_string_lossy().to_string();

        let child_bundles = child_db.get_all_bundles(None)?;
        let latest_run_id = child_db.get_latest_run_id()?.unwrap_or_default();
        if child_bundles.is_empty() && latest_run_id.is_empty() {
            eprintln!(
                "Warning: Skipping empty stray child manifest '{}' (0 bundles, 0 runs); leaving parent manifest intact.",
                child_db_path.display()
            );
            return Ok(0);
        }
        let child_mode = child_db.get_latest_run_mode()?;
        let state_fp = child_db.child_state_fingerprint(&latest_run_id)?;

        let conn = self.lock_conn()?;
        conn.execute_batch("BEGIN IMMEDIATE;")?;

        let res = (|| -> Result<usize> {
            Self::prune_child_records_on_conn(&conn, &child_key)?;

            if child_bundles.is_empty() {
                let sync_record = ChildSyncRecord {
                    child_rel_path: child_key.clone(),
                    manifest_path: child_db_path.to_string_lossy().to_string(),
                    child_last_run_id: latest_run_id,
                    imported_at: Utc::now().to_rfc3339(),
                    bundle_count: 0,
                    // Legacy column stores the deterministic child_state_fingerprint digest.
                    deep_mtime_secs: state_fp,
                };
                Self::record_child_sync_on_conn(&conn, &sync_record)?;
                return Ok(0);
            }

            let import_run_id = format!("import_{}", Utc::now().timestamp_millis());
            let run_config_json = match child_mode {
                Some(crate::types::OrganizationMode::InPlace) => {
                    r#"{"source":"child_manifest_import","mode":"in_place"}"#
                }
                Some(crate::types::OrganizationMode::InPlaceRename) => {
                    r#"{"source":"child_manifest_import","mode":"in_place_rename"}"#
                }
                Some(crate::types::OrganizationMode::HierarchicalHardlinkHierarchy) => {
                    r#"{"source":"child_manifest_import","mode":"hierarchy"}"#
                }
                None => r#"{"source":"child_manifest_import"}"#,
            };
            Self::record_run_on_conn(
                &conn,
                &import_run_id,
                rel_subdir,
                rel_subdir,
                false,
                run_config_json,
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

            let was_dataless_flags = vec![false; decisions.len()];
            Self::record_bundles_with_locality_on_conn(
                &conn,
                &import_run_id,
                &decisions,
                &bundles,
                &was_dataless_flags,
            )?;
            Self::complete_run_on_conn(&conn, &import_run_id)?;

            // Import child directory locations
            {
                let dir_locs = {
                    let child_conn = child_db.lock_conn()?;
                    let mut stmt = child_conn.prepare(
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
                    Self::set_directory_location_on_conn(&conn, &k, &loc)?;
                }
            }

            // Import child bundle location overrides
            let child_bundle_locs = child_db.list_bundle_location_entries()?;
            for (bundle_id, loc) in child_bundle_locs {
                Self::set_bundle_location_on_conn(&conn, &bundle_id, &loc)?;
            }

            // Import child skipped directory locations
            let child_skipped = child_db.get_all_skipped_directory_locations()?;
            for key in child_skipped {
                let full_key = if key == "." || key.is_empty() {
                    rel_subdir.to_string_lossy().to_string()
                } else if !Path::new(&key).starts_with(rel_subdir) {
                    rel_subdir.join(&key).to_string_lossy().to_string()
                } else {
                    key
                };
                Self::mark_directory_location_skipped_on_conn(&conn, &full_key)?;
            }

            // Import child thumbnails
            let child_thumbs = child_db.get_all_thumbnails()?;
            if !child_thumbs.is_empty() {
                let thumb_slice: Vec<(&str, &str)> = child_thumbs
                    .iter()
                    .map(|(b, u)| (b.as_str(), u.as_str()))
                    .collect();
                Self::store_thumbnails_bulk_on_conn(&conn, &thumb_slice)?;
            }

            // Import child bundle decisions and visual embeddings
            let child_decisions = child_db.query_decisions()?;
            for (dec, cat, emb) in child_decisions {
                insert_bundle_decision(&conn, &dec, &cat, emb.as_deref())?;
            }

            // Record child sync entry in parent_child_sync
            let sync_record = ChildSyncRecord {
                child_rel_path: child_key.clone(),
                manifest_path: child_db_path.to_string_lossy().to_string(),
                child_last_run_id: latest_run_id,
                imported_at: Utc::now().to_rfc3339(),
                bundle_count: bundles.len(),
                // Legacy column stores the deterministic child_state_fingerprint digest.
                deep_mtime_secs: state_fp,
            };
            Self::record_child_sync_on_conn(&conn, &sync_record)?;

            Ok(bundles.len())
        })();

        match res {
            Ok(n) => {
                if let Err(commit_err) = conn.execute_batch("COMMIT;") {
                    return match conn.execute_batch("ROLLBACK;") {
                        Ok(()) => Err(anyhow::anyhow!(
                            "Failed to commit child manifest import for '{child_key}': {commit_err}"
                        )),
                        Err(rollback_err) => Err(anyhow::anyhow!(
                            "Failed to commit child manifest import for '{child_key}' ({commit_err}) and failed to roll back ({rollback_err})"
                        )),
                    };
                }
                Ok(n)
            }
            Err(err) => match conn.execute_batch("ROLLBACK;") {
                Ok(()) => Err(err),
                Err(rollback_err) => Err(anyhow::anyhow!(
                    "Child manifest import failed ({err:#}) and failed to roll back: {rollback_err}"
                )),
            },
        }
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
        let conn = self.lock_conn()?;
        conn.execute_batch("SAVEPOINT prune_child_sp;")?;
        let removed_bundles = match Self::prune_child_records_on_conn(&conn, child_rel_path) {
            Ok(n) => {
                conn.execute_batch("RELEASE SAVEPOINT prune_child_sp;")?;
                n
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK TO SAVEPOINT prune_child_sp;");
                let _ = conn.execute_batch("RELEASE SAVEPOINT prune_child_sp;");
                return Err(e);
            }
        };
        Ok(removed_bundles)
    }

    fn prune_child_records_on_conn(
        conn: &rusqlite::Connection,
        child_rel_path: &str,
    ) -> Result<usize> {
        const CHILD_BUNDLE_PREDICATE: &str = "
            trip_folder = ?1
            OR relative_path = ?1
            OR relative_path LIKE ?2 ESCAPE '\\'
            OR run_id IN (SELECT run_id FROM runs WHERE input_root = ?1)";

        let escaped_prefix = format!("{}/%", super::escape_like_pattern(child_rel_path));

        for table in [
            "hardlink_operations",
            "bundle_decisions",
            "bundle_locations",
            "bundle_thumbnails",
        ] {
            let sql = format!(
                "DELETE FROM {table} WHERE bundle_id IN (SELECT bundle_id FROM bundles WHERE {CHILD_BUNDLE_PREDICATE})"
            );
            conn.execute(&sql, params![child_rel_path, escaped_prefix])?;
        }

        conn.execute(
            "DELETE FROM pending_failures WHERE run_id IN (SELECT run_id FROM runs WHERE input_root = ?1)",
            params![child_rel_path],
        )?;

        let removed_bundles = conn.execute(
            &format!("DELETE FROM bundles WHERE {CHILD_BUNDLE_PREDICATE}"),
            params![child_rel_path, escaped_prefix],
        )?;

        conn.execute(
            "DELETE FROM runs WHERE input_root = ?1",
            params![child_rel_path],
        )?;

        conn.execute(
            "DELETE FROM directory_locations WHERE path_key = ?1 OR path_key LIKE ?2 ESCAPE '\\'",
            params![child_rel_path, escaped_prefix],
        )?;
        conn.execute(
            "DELETE FROM skipped_directory_locations WHERE path_key = ?1 OR path_key LIKE ?2 ESCAPE '\\'",
            params![child_rel_path, escaped_prefix],
        )?;

        conn.execute(
            "DELETE FROM parent_child_sync WHERE child_rel_path = ?1",
            params![child_rel_path],
        )?;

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
        let escaped_prefix = format!("{}/%", super::escape_like_pattern(child_rel_path));
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT COUNT(*) FROM bundles 
             WHERE trip_folder = ?1
                OR relative_path = ?1 
                OR relative_path LIKE ?2 ESCAPE '\\'
                OR run_id IN (SELECT run_id FROM runs WHERE input_root = ?1)",
        )?;
        let count: i64 =
            stmt.query_row(params![child_rel_path, escaped_prefix], |row| row.get(0))?;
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
        Self::record_child_sync_on_conn(&conn, sync)
    }

    pub(super) fn record_child_sync_on_conn(
        conn: &rusqlite::Connection,
        sync: &ChildSyncRecord,
    ) -> Result<()> {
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

    /// Retrieves all imported child synchronization records ordered by `child_rel_path`.
    ///
    /// # Returns
    /// A vector of [`ChildSyncRecord`] entries.
    ///
    /// # Errors
    /// Returns an error if querying `parent_child_sync` fails.
    pub fn get_child_sync_records(&self) -> Result<Vec<ChildSyncRecord>> {
        self.get_all_child_syncs()
    }

    /// Finds the most specific imported child manifest owning `bundle`, if any.
    ///
    /// Matches `bundle.relative_path` component-wise against each recorded `child_rel_path`
    /// (preferring the deepest match so nested child manifests take precedence over parents).
    /// Falls back to an exact match on `bundle.trip_folder_name` only when `relative_path` is
    /// absent or has no parent directory component, avoiding cross-child mismatches.
    ///
    /// # Arguments
    /// * `bundle` - Asset bundle to resolve to an owning child manifest.
    ///
    /// # Returns
    /// `Ok(Some(ChildSyncRecord))` for the deepest matching child, or `Ok(None)` if unowned.
    ///
    /// # Errors
    /// Returns an error if querying `parent_child_sync` fails.
    pub fn find_owning_child_for_bundle(
        &self,
        bundle: &crate::types::AssetBundle,
    ) -> Result<Option<ChildSyncRecord>> {
        let syncs = self.get_all_child_syncs()?;
        let has_rel_dir = bundle.relative_path.as_ref().is_some_and(|rel| {
            let rel_clean = rel.strip_prefix(".").unwrap_or(rel);
            rel_clean
                .parent()
                .is_some_and(|p| !p.as_os_str().is_empty())
        });

        if let Some(rel) = &bundle.relative_path {
            let rel_clean = rel.strip_prefix(".").unwrap_or(rel);
            let mut best: Option<(usize, ChildSyncRecord)> = None;
            for rec in &syncs {
                let child_path = Path::new(&rec.child_rel_path);
                let child_clean = child_path.strip_prefix(".").unwrap_or(child_path);
                if child_clean.as_os_str().is_empty() {
                    continue;
                }
                if rel_clean == child_clean || rel_clean.starts_with(child_clean) {
                    let depth = child_clean.components().count();
                    if best
                        .as_ref()
                        .is_none_or(|(best_depth, _)| depth > *best_depth)
                    {
                        best = Some((depth, rec.clone()));
                    }
                }
            }
            if let Some((_, matched)) = best {
                return Ok(Some(matched));
            }
        }

        if !has_rel_dir && !bundle.trip_folder_name.is_empty() {
            if let Some(rec) = syncs
                .into_iter()
                .find(|r| r.child_rel_path == bundle.trip_folder_name)
            {
                return Ok(Some(rec));
            }
        }

        Ok(None)
    }

    /// Returns `true` when this manifest contains zero bundles and zero recorded runs
    /// (e.g. an empty stray `avicull_catalog_files/manifest.sqlite` created inside a leaf subfolder).
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked or queried.
    pub(crate) fn is_empty_stray_manifest(&self) -> Result<bool> {
        let conn = self.lock_conn()?;
        let has_data: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM bundles LIMIT 1) OR EXISTS(SELECT 1 FROM runs LIMIT 1)",
            [],
            |row| row.get(0),
        )?;
        Ok(!has_data)
    }

    /// Computes a deterministic 64-bit content fingerprint over `latest_run_id` and the
    /// imported manifest state (`bundles`, `bundle_decisions`, `directory_locations`,
    /// `skipped_directory_locations`, and `bundle_thumbnails`) inside a single lock guard
    /// so parent rollups detect in-place child edits even when `run_id` and `bundle_count`
    /// are unchanged.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked or queried.
    pub(crate) fn child_state_fingerprint(&self, latest_run_id: &str) -> Result<i64> {
        fn hash_field(hasher: &mut blake3::Hasher, bytes: &[u8]) {
            let len = bytes.len() as u64;
            hasher.update(&len.to_le_bytes());
            hasher.update(bytes);
        }

        let mut hasher = blake3::Hasher::new();
        hash_field(&mut hasher, b"run_id");
        hash_field(&mut hasher, latest_run_id.as_bytes());

        let conn = self.lock_conn()?;

        hash_field(&mut hasher, b"bundles");
        let mut bundle_stmt = conn.prepare(
            "SELECT bundle_id,
                    COALESCE(category, ''),
                    COALESCE(assigned_species_slug, ''),
                    COALESCE(routing_tier, ''),
                    COALESCE(final_conf, 0.0),
                    COALESCE(is_user_override, 0),
                    COALESCE(review_state, 'none'),
                    COALESCE(relative_path, ''),
                    COALESCE(lat, 0.0),
                    COALESCE(lon, 0.0),
                    COALESCE(location_source, ''),
                    COALESCE(burst_id, ''),
                    COALESCE(was_dataless, 0)
             FROM bundles
             ORDER BY bundle_id ASC",
        )?;
        let bundle_rows = bundle_stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, f64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, f64>(8)?,
                row.get::<_, f64>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, String>(11)?,
                row.get::<_, i64>(12)?,
            ))
        })?;
        for row in bundle_rows {
            let (bid, cat, slug, tier, fconf, ov, rs, rel, lat, lon, lsrc, burst, dl) = row?;
            hash_field(&mut hasher, bid.as_bytes());
            hash_field(&mut hasher, cat.as_bytes());
            hash_field(&mut hasher, slug.as_bytes());
            hash_field(&mut hasher, tier.as_bytes());
            hash_field(&mut hasher, &fconf.to_le_bytes());
            hash_field(&mut hasher, &ov.to_le_bytes());
            hash_field(&mut hasher, rs.as_bytes());
            hash_field(&mut hasher, rel.as_bytes());
            hash_field(&mut hasher, &lat.to_le_bytes());
            hash_field(&mut hasher, &lon.to_le_bytes());
            hash_field(&mut hasher, lsrc.as_bytes());
            hash_field(&mut hasher, burst.as_bytes());
            hash_field(&mut hasher, &dl.to_le_bytes());
        }

        if super::has_column(&conn, "bundle_decisions", "bundle_id").unwrap_or(false) {
            hash_field(&mut hasher, b"bundle_decisions");
            let mut stmt = conn.prepare(
                "SELECT bundle_id,
                        COALESCE(category, ''),
                        COALESCE(assigned_species_slug, ''),
                        COALESCE(routing_tier, ''),
                        COALESCE(final_conf, 0.0),
                        COALESCE(is_user_override, 0),
                        COALESCE(review_state, 'none'),
                        COALESCE(LENGTH(visual_embedding), 0)
                 FROM bundle_decisions
                 ORDER BY bundle_id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, f64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            })?;
            for row in rows {
                let (bid, cat, slug, tier, fconf, ov, rs, emb_len) = row?;
                hash_field(&mut hasher, bid.as_bytes());
                hash_field(&mut hasher, cat.as_bytes());
                hash_field(&mut hasher, slug.as_bytes());
                hash_field(&mut hasher, tier.as_bytes());
                hash_field(&mut hasher, &fconf.to_le_bytes());
                hash_field(&mut hasher, &ov.to_le_bytes());
                hash_field(&mut hasher, rs.as_bytes());
                hash_field(&mut hasher, &emb_len.to_le_bytes());
            }
        }

        if super::has_column(&conn, "directory_locations", "path_key").unwrap_or(false) {
            hash_field(&mut hasher, b"directory_locations");
            let mut stmt = conn.prepare(
                "SELECT path_key, COALESCE(resolved_name, ''), COALESCE(region_code, ''),
                        COALESCE(latitude, 0.0), COALESCE(longitude, 0.0), COALESCE(source, '')
                 FROM directory_locations
                 ORDER BY path_key ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, f64>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })?;
            for row in rows {
                let (key, name, region, lat, lon, src) = row?;
                hash_field(&mut hasher, key.as_bytes());
                hash_field(&mut hasher, name.as_bytes());
                hash_field(&mut hasher, region.as_bytes());
                hash_field(&mut hasher, &lat.to_le_bytes());
                hash_field(&mut hasher, &lon.to_le_bytes());
                hash_field(&mut hasher, src.as_bytes());
            }
        }

        if super::has_column(&conn, "skipped_directory_locations", "path_key").unwrap_or(false) {
            hash_field(&mut hasher, b"skipped_directory_locations");
            let mut stmt = conn.prepare(
                "SELECT path_key FROM skipped_directory_locations ORDER BY path_key ASC",
            )?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for row in rows {
                hash_field(&mut hasher, row?.as_bytes());
            }
        }

        if super::has_column(&conn, "bundle_thumbnails", "bundle_id").unwrap_or(false) {
            hash_field(&mut hasher, b"bundle_thumbnails");
            let mut stmt = conn.prepare(
                "SELECT bundle_id, COALESCE(LENGTH(data_uri), 0), COALESCE(updated_at, 0)
                 FROM bundle_thumbnails
                 ORDER BY bundle_id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (bid, len, updated_at) = row?;
                hash_field(&mut hasher, bid.as_bytes());
                hash_field(&mut hasher, &len.to_le_bytes());
                hash_field(&mut hasher, &updated_at.to_le_bytes());
            }
        }

        let digest = hasher.finalize();
        let bytes = digest.as_bytes();
        Ok(i64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }
}
