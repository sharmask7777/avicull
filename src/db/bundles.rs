//! Bundle, run, and pending-failure persistence.

use crate::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, RoutingTier, SpeciesPrediction,
};
use anyhow::Result;
use chrono::Utc;
use rusqlite::params;
use std::path::{Path, PathBuf};

use super::embeddings::resolve_review_state;
use super::{ExistingBundleMap, ManifestDb, PendingFailure};

impl ManifestDb {
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn record_run(
        &self,
        run_id: &str,
        input_root: impl AsRef<Path>,
        output_root: impl AsRef<Path>,
        dry_run: bool,
        config_json: &str,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        Self::record_run_on_conn(
            &conn,
            run_id,
            input_root.as_ref(),
            output_root.as_ref(),
            dry_run,
            config_json,
        )
    }

    pub(super) fn record_run_on_conn(
        conn: &rusqlite::Connection,
        run_id: &str,
        input_root: &Path,
        output_root: &Path,
        dry_run: bool,
        config_json: &str,
    ) -> Result<()> {
        let started_at = Utc::now().to_rfc3339();

        conn.execute(
            "INSERT OR REPLACE INTO runs (run_id, started_at, input_root, output_root, dry_run, config_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                run_id,
                started_at,
                input_root.to_string_lossy().to_string(),
                output_root.to_string_lossy().to_string(),
                i32::from(dry_run),
                config_json,
            ],
        )?;

        Ok(())
    }

    /// Records a single bundle classification decision and metadata.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn complete_run(&self, run_id: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        Self::complete_run_on_conn(&conn, run_id)
    }

    pub(super) fn complete_run_on_conn(conn: &rusqlite::Connection, run_id: &str) -> Result<()> {
        let completed_at = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE runs SET completed_at = ?1 WHERE run_id = ?2",
            params![completed_at, run_id],
        )?;
        Ok(())
    }

    /// Records bundle classification decisions and metadata.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn record_bundles_with_locality(
        &self,
        run_id: &str,
        decisions: &[BundleDecision],
        source_bundles: &[AssetBundle],
        was_dataless_flags: &[bool],
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        Self::record_bundles_with_locality_on_conn(
            &conn,
            run_id,
            decisions,
            source_bundles,
            was_dataless_flags,
        )
    }

    pub(super) fn record_bundles_with_locality_on_conn(
        conn: &rusqlite::Connection,
        run_id: &str,
        decisions: &[BundleDecision],
        source_bundles: &[AssetBundle],
        was_dataless_flags: &[bool],
    ) -> Result<()> {
        // SAVEPOINT (not BEGIN): rustqlite unchecked_transaction issues BEGIN
        // which fails under rollup's outer BEGIN IMMEDIATE. SAVEPOINT nests
        // correctly and still provides atomicity for standalone callers.
        conn.execute_batch("SAVEPOINT record_bundles_sp;")?;
        let tx = conn;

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
                        i32::from(dec.has_user_override()),
                        dec.review_state.as_str(),
                        bundle.relative_path.as_ref().map(|p| p.to_string_lossy().to_string()),
                        was_dataless_val,
                        category.as_str(),
                    ],
                )?;
            }
        }

        conn.execute_batch("RELEASE SAVEPOINT record_bundles_sp;")?;
        Ok(())
    }

    /// Updates the routing tier of a specific bundle in the database.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
        let tier_str = super::routing_tier_to_db_str(routing_tier);
        let review_state_str = review_state.as_str();
        conn.execute_batch("SAVEPOINT stmt_sp;")?;
        let tx = &*conn;
        let res = (|| -> Result<()> {
            tx.execute(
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
            tx.execute(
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
            )?;
            Ok(())
        })();
        match res {
            Ok(()) => {
                conn.execute_batch("RELEASE SAVEPOINT stmt_sp;")?;
                Ok(())
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK TO SAVEPOINT stmt_sp;");
                let _ = conn.execute_batch("RELEASE SAVEPOINT stmt_sp;");
                Err(e)
            }
        }
    }

    /// Restores a bundle's persisted decision fields verbatim in `bundles` and `bundle_decisions`.
    ///
    /// # Arguments
    /// * `bundle_id` - Identifier of the bundle being restored.
    /// * `category` - Previous singular taxonomic or genre category string.
    /// * `species_slug` - Previous assigned subject slug.
    /// * `decision` - Previous [`BundleDecision`] snapshot to restore.
    ///
    /// # Errors
    /// Returns an error if SQLite update statements fail.
    pub fn restore_bundle_decision_state(
        &self,
        bundle_id: &str,
        category: &str,
        species_slug: &str,
        decision: &BundleDecision,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        let tier_str = super::routing_tier_to_db_str(decision.routing_tier);
        let review_state_str = decision.review_state.as_str();
        let is_override_val = i32::from(decision.has_user_override());
        conn.execute_batch("SAVEPOINT stmt_sp;")?;
        let tx = &*conn;
        let res = (|| -> Result<()> {
            tx.execute(
                "UPDATE bundles
                 SET category = ?1,
                     assigned_species_slug = ?2,
                     routing_tier = ?3,
                     final_conf = ?4,
                     is_user_override = ?5,
                     review_state = ?6
                 WHERE bundle_id = ?7",
                params![
                    category,
                    species_slug,
                    tier_str,
                    decision.final_confidence,
                    is_override_val,
                    review_state_str,
                    bundle_id,
                ],
            )?;
            tx.execute(
                "UPDATE bundle_decisions
                 SET category = ?1,
                     assigned_species_slug = ?2,
                     routing_tier = ?3,
                     final_conf = ?4,
                     is_user_override = ?5,
                     review_state = ?6
                 WHERE bundle_id = ?7",
                params![
                    category,
                    species_slug,
                    tier_str,
                    decision.final_confidence,
                    is_override_val,
                    review_state_str,
                    bundle_id,
                ],
            )?;
            Ok(())
        })();
        match res {
            Ok(()) => {
                conn.execute_batch("RELEASE SAVEPOINT stmt_sp;")?;
                Ok(())
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK TO SAVEPOINT stmt_sp;");
                let _ = conn.execute_batch("RELEASE SAVEPOINT stmt_sp;");
                Err(e)
            }
        }
    }

    /// Updates the serialized `bundle_json` payload for an existing bundle row.
    ///
    /// # Errors
    /// Returns an error if JSON serialization or SQLite execution fails.
    pub fn update_bundle_json(&self, bundle_id: &str, bundle: &AssetBundle) -> Result<()> {
        let bundle_json = serde_json::to_string(bundle)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE bundles SET bundle_json = ?1 WHERE bundle_id = ?2",
            params![bundle_json, bundle_id],
        )?;
        Ok(())
    }

    /// Marks a bundle as human-validated without changing its species or category.
    ///
    /// # Errors
    /// Returns an error if SQLite update statements fail.
    pub fn validate_bundle(&self, bundle_id: &str, routing_tier: RoutingTier) -> Result<()> {
        let conn = self.lock_conn()?;
        let tier_str = super::routing_tier_to_db_str(routing_tier);
        conn.execute_batch("SAVEPOINT stmt_sp;")?;
        let tx = &*conn;
        let res = (|| -> Result<()> {
            tx.execute(
                "UPDATE bundles
                 SET routing_tier = ?1,
                     final_conf = 1.0,
                     is_user_override = 1,
                     review_state = 'human_validated'
                 WHERE bundle_id = ?2",
                params![tier_str, bundle_id],
            )?;
            tx.execute(
                "UPDATE bundle_decisions
                 SET routing_tier = ?1,
                     final_conf = 1.0,
                     is_user_override = 1,
                     review_state = 'human_validated'
                 WHERE bundle_id = ?2",
                params![tier_str, bundle_id],
            )?;
            Ok(())
        })();
        match res {
            Ok(()) => {
                conn.execute_batch("RELEASE SAVEPOINT stmt_sp;")?;
                Ok(())
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK TO SAVEPOINT stmt_sp;");
                let _ = conn.execute_batch("RELEASE SAVEPOINT stmt_sp;");
                Err(e)
            }
        }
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
        let tier_str = super::routing_tier_to_db_str(routing_tier);
        conn.execute_batch("SAVEPOINT stmt_sp;")?;
        let tx = &*conn;
        tx.execute(
            "UPDATE bundles
             SET category = ?1,
                 assigned_species_slug = ?2,
                 routing_tier = ?3,
                 final_conf = ?4,
                 is_user_override = 0
             WHERE bundle_id = ?5",
            params![category, new_species_slug, tier_str, final_conf, bundle_id],
        )?;
        tx.execute(
            "UPDATE bundle_decisions
             SET category = ?1,
                 assigned_species_slug = ?2,
                 routing_tier = ?3,
                 final_conf = ?4,
                 is_user_override = 0
             WHERE bundle_id = ?5",
            params![category, new_species_slug, tier_str, final_conf, bundle_id],
        )?;
        conn.execute_batch("RELEASE SAVEPOINT stmt_sp;")?;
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn delete_bundle(&self, bundle_id: &str) -> Result<bool> {
        let conn = self.lock_conn()?;
        conn.execute_batch("SAVEPOINT stmt_sp;")?;
        let tx = &*conn;
        tx.execute(
            "DELETE FROM hardlink_operations WHERE bundle_id = ?1",
            params![bundle_id],
        )?;
        let rows = tx.execute(
            "DELETE FROM bundles WHERE bundle_id = ?1",
            params![bundle_id],
        )?;
        conn.execute_batch("RELEASE SAVEPOINT stmt_sp;")?;
        Ok(rows > 0)
    }

    /// Returns whether the bundle was recorded as dataless during its processing run.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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

    /// Looks up all stored bundle decisions and metadata, omitting the `visual_embedding` BLOB column.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or deserialized.
    pub fn get_all_bundles(
        &self,
        run_id: Option<&str>,
    ) -> Result<Vec<(BundleDecision, AssetBundle)>> {
        self.get_all_bundles_lightweight(run_id)
    }

    /// Looks up a single `(BundleDecision, AssetBundle)` by exact `bundle_id`.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or deserialized.
    pub fn get_bundle_by_id(
        &self,
        bundle_id: &str,
    ) -> Result<Option<(BundleDecision, AssetBundle)>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT bundle_id, burst_id, detection_conf, bbox_json, assigned_species_slug, frame_conf, final_conf, routing_tier, top5_predictions_json, bundle_json, is_user_override, relative_path, category, review_state
             FROM bundles WHERE bundle_id = ?1 LIMIT 1",
        )?;
        let mut rows = stmt.query_map(params![bundle_id], map_bundle_row)?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// Reads all stored `(BundleDecision, AssetBundle)` rows while explicitly omitting the
    /// `visual_embedding` BLOB column from the SQL `SELECT`.
    ///
    /// # Arguments
    /// * `run_id` - Optional run identifier filter; `None` returns bundles across all runs.
    ///
    /// # Returns
    /// A vector of `(BundleDecision, AssetBundle)` pairs.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or deserialized.
    pub fn get_all_bundles_lightweight(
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
        let mut results = Vec::new();
        if let Some(id) = run_id {
            let rows = stmt.query_map(params![id], map_bundle_row)?;
            for r in rows {
                results.push(r?);
            }
        } else {
            let rows = stmt.query_map([], map_bundle_row)?;
            for r in rows {
                results.push(r?);
            }
        }

        Ok(results)
    }

    /// Returns a map of bundle_id, source_inode, relative_path, and portable key -> (BundleDecision, AssetBundle) of all previously recorded bundles.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
                        if dec.has_user_override() && !e.get().0.has_user_override() {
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
                    if dec.has_user_override() && !e.get().0.has_user_override() {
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
}

fn map_bundle_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(BundleDecision, AssetBundle)> {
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
    let mut asset_bundle: AssetBundle = serde_json::from_str(&bundle_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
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
        review_state: resolve_review_state(review_state_str.as_deref(), is_user_override_val != 0),
    };

    Ok((decision, asset_bundle))
}
