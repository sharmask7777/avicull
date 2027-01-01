//! Integration tests for `CatalogSnapshot` active-path locality hardening.

use avicull::catalog::service::CatalogSnapshot;
use avicull::db::ManifestDb;
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, Classification, OrganizationMode, ReviewState,
    RoutingTier, CATALOG_FILES_DIR,
};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn seed_archive(root: &Path, bundles: Vec<AssetBundle>) {
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path).unwrap();
    db.record_run("run-1", root, root, false, r#"{"mode":"in-place"}"#)
        .unwrap();

    let decisions: Vec<BundleDecision> = bundles
        .iter()
        .map(|bundle| BundleDecision {
            bundle_id: bundle.bundle_id.clone(),
            burst_id: None,
            detection_confidence: 0.9,
            bbox_xyxy_norm: None,
            top_predictions: vec![],
            frame_confidence: 0.9,
            final_confidence: 0.9,
            classification: Classification::granular(AssetCategory::Bird, "Painted_Stork"),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: false,
            review_state: ReviewState::None,
        })
        .collect();

    db.record_bundles("run-1", &decisions, &bundles).unwrap();
    db.complete_run("run-1").unwrap();
}

fn bundle_for(id: &str, primary_image: std::path::PathBuf) -> AssetBundle {
    AssetBundle {
        bundle_id: id.to_string(),
        source_inode: 1,
        trip_folder_name: "Trip".to_string(),
        original_stem: format!("STEM_{id}"),
        primary_image,
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    }
}

#[test]
fn test_catalog_snapshot_locality_handles_symlinked_active_paths() {
    let temp = TempDir::new().unwrap();
    let root = temp.path().join("archive");
    fs::create_dir_all(&root).unwrap();

    let real_file = root.join("real_image.JPG");
    fs::write(&real_file, b"local image bytes").unwrap();
    let file_link = root.join("linked_image.JPG");
    std::os::unix::fs::symlink(&real_file, &file_link).unwrap();

    let real_dir = root.join("not_an_image_dir");
    fs::create_dir_all(&real_dir).unwrap();
    let dir_link = root.join("linked_dir.JPG");
    std::os::unix::fs::symlink(&real_dir, &dir_link).unwrap();

    seed_archive(
        &root,
        vec![
            bundle_for("b-file-link", file_link.clone()),
            bundle_for("b-dir-link", dir_link.clone()),
        ],
    );

    let snapshot = CatalogSnapshot::load(&root, Some(OrganizationMode::InPlace)).unwrap();
    let file_row = snapshot
        .rows
        .iter()
        .find(|row| row.bundle_id == "b-file-link")
        .unwrap();
    assert!(
        file_row.is_local,
        "symlink to a regular local file is local"
    );
    assert!(!file_row.is_evicted);

    let dir_row = snapshot
        .rows
        .iter()
        .find(|row| row.bundle_id == "b-dir-link")
        .unwrap();
    assert!(
        !dir_row.is_local,
        "symlink to a directory is not a local primary image file"
    );
    assert!(!dir_row.is_evicted);

    // Snapshot locality inspection is read-only and must preserve the symlinks.
    assert!(fs::symlink_metadata(&file_link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(fs::symlink_metadata(&dir_link)
        .unwrap()
        .file_type()
        .is_symlink());
}
