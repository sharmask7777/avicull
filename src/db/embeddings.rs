//! 512-dim embedding serialization and `bundle_decisions` table operations.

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
    AssetCategory, AvicullError, BundleDecision, Classification, RoutingTier, SpeciesPrediction,
};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

use super::ManifestDb;

impl ManifestDb {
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
pub(super) fn backfill_unlinked_hardlink_operations(conn: &Connection) -> Result<()> {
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

    if !decision.is_human_reviewed() {
        let already_reviewed: bool = conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM bundle_decisions
                    WHERE bundle_id = ?1
                      AND (is_user_override = 1 OR review_state IN ('human_corrected', 'human_validated'))
                    UNION ALL
                    SELECT 1 FROM bundles
                    WHERE bundle_id = ?1
                      AND (is_user_override = 1 OR review_state IN ('human_corrected', 'human_validated'))
                )",
                params![decision.bundle_id],
                |row| row.get(0),
            )
            .unwrap_or(false);
        if already_reviewed {
            return Ok(());
        }
    }

    let bbox_json = serde_json::to_string(&decision.bbox_xyxy_norm)?;
    let top5_json = serde_json::to_string(&decision.top_predictions)?;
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

pub(super) fn resolve_review_state(
    raw: Option<&str>,
    is_user_override: bool,
) -> crate::types::ReviewState {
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
