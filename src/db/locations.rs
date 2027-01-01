//! Directory/bundle location caching and thumbnail storage.

use anyhow::Result;
use chrono::Utc;
use rusqlite::params;
use std::path::Path;

use super::ManifestDb;

impl ManifestDb {
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn set_directory_location(
        &self,
        path_key: &str,
        loc: &crate::location::resolver::ResolvedLocation,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        Self::set_directory_location_on_conn(&conn, path_key, loc)
    }

    pub(super) fn set_directory_location_on_conn(
        conn: &rusqlite::Connection,
        path_key: &str,
        loc: &crate::location::resolver::ResolvedLocation,
    ) -> Result<()> {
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

    /// Removes any saved directory location override for `path_key`.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked or written.
    pub fn delete_directory_location(&self, path_key: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM directory_locations WHERE path_key = ?1",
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
        Self::mark_directory_location_skipped_on_conn(&conn, path_key)
    }

    pub(super) fn mark_directory_location_skipped_on_conn(
        conn: &rusqlite::Connection,
        path_key: &str,
    ) -> Result<()> {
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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

    /// Retrieves all directory location overrides in deterministic `path_key` order.
    ///
    /// # Returns
    /// A vector of `(path_key, ResolvedLocation)` pairs ordered ascending by `path_key`.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked or queried.
    pub fn list_directory_location_entries(
        &self,
    ) -> Result<Vec<(String, crate::location::resolver::ResolvedLocation)>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT path_key, resolved_name, region_code, latitude, longitude, source
             FROM directory_locations
             ORDER BY path_key ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                crate::location::resolver::ResolvedLocation {
                    name: row.get(1)?,
                    region_code: row.get(2)?,
                    latitude: row.get(3)?,
                    longitude: row.get(4)?,
                    source: row.get(5)?,
                },
            ))
        })?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row?);
        }
        Ok(entries)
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
        Ok(self
            .list_directory_location_entries()?
            .into_iter()
            .collect())
    }

    /// Retrieves all explicit bundle location overrides in deterministic `bundle_id` order.
    ///
    /// # Returns
    /// A vector of `(bundle_id, ResolvedLocation)` pairs ordered ascending by `bundle_id`.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked or queried.
    pub fn list_bundle_location_entries(
        &self,
    ) -> Result<Vec<(String, crate::location::resolver::ResolvedLocation)>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT bundle_id, resolved_name, region_code, latitude, longitude, source
             FROM bundle_locations
             ORDER BY bundle_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                crate::location::resolver::ResolvedLocation {
                    name: row.get(1)?,
                    region_code: row.get(2)?,
                    latitude: row.get(3)?,
                    longitude: row.get(4)?,
                    source: row.get(5)?,
                },
            ))
        })?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row?);
        }
        Ok(entries)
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
        Ok(self.list_bundle_location_entries()?.into_iter().collect())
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
    pub fn set_bundle_location(
        &self,
        bundle_id: &str,
        loc: &crate::location::resolver::ResolvedLocation,
    ) -> Result<()> {
        let conn = self.lock_conn()?;
        Self::set_bundle_location_on_conn(&conn, bundle_id, loc)
    }

    pub(super) fn set_bundle_location_on_conn(
        conn: &rusqlite::Connection,
        bundle_id: &str,
        loc: &crate::location::resolver::ResolvedLocation,
    ) -> Result<()> {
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

    /// Removes any saved location override for `bundle_id`.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked or written.
    pub fn delete_bundle_location(&self, bundle_id: &str) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM bundle_locations WHERE bundle_id = ?1",
            params![bundle_id],
        )?;
        Ok(())
    }

    /// Retrieves the cached base64 micro-thumbnail data URI for a bundle if present.
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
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
    ///
    /// # Errors
    /// Returns an error if the SQLite manifest cannot be locked, queried, or written.
    pub fn store_thumbnails_bulk(&self, items: &[(&str, &str)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let conn = self.lock_conn()?;
        Self::store_thumbnails_bulk_on_conn(&conn, items)
    }

    pub(super) fn store_thumbnails_bulk_on_conn(
        conn: &rusqlite::Connection,
        items: &[(&str, &str)],
    ) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        conn.execute_batch("SAVEPOINT stmt_sp;")?;
        let updated_at = Utc::now().timestamp_millis();
        {
            let mut stmt = conn.prepare(
                "INSERT OR REPLACE INTO bundle_thumbnails (bundle_id, data_uri, updated_at) VALUES (?1, ?2, ?3)",
            )?;
            for (bundle_id, data_uri) in items {
                stmt.execute(params![bundle_id, data_uri, updated_at])?;
            }
        }
        conn.execute_batch("RELEASE SAVEPOINT stmt_sp;")?;
        Ok(())
    }
}
