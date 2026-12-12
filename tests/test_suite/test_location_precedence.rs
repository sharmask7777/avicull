//! # Integration Test: Test Location Precedence
//!
//! LocationSource precedence trait unification.

use anyhow::Result;
use avicull::location::resolver::ResolvedLocation;
use avicull::manifest::ManifestDb;
use avicull::types::LocationSource;
use tempfile::tempdir;

#[test]
fn test_bundle_location_sqlite_schema_and_crud() -> Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path)?;

    // Initially none
    let none_loc = db.get_bundle_location("bundle_123")?;
    assert!(none_loc.is_none());

    let loc = ResolvedLocation {
        name: "Lalbagh Botanical Garden".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.9507,
        longitude: 77.5848,
        source: "ImageOverride".to_string(),
    };

    db.set_bundle_location("bundle_123", &loc)?;

    let fetched = db
        .get_bundle_location("bundle_123")?
        .expect("Found bundle location");
    assert_eq!(fetched.name, "Lalbagh Botanical Garden");
    assert_eq!(fetched.region_code, "IN-KA");
    assert!((fetched.latitude - 12.9507).abs() < 1e-4);
    assert!((fetched.longitude - 77.5848).abs() < 1e-4);

    // Verify LocationSource enum has ImageLocationOverride and SubdirectoryGazetteer
    let _source1 = LocationSource::ImageLocationOverride;
    let _source2 = LocationSource::SubdirectoryGazetteer;

    Ok(())
}

#[test]
fn test_hierarchical_directory_location_matching() -> Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path)?;

    let parent_loc = ResolvedLocation {
        name: "Karnataka".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 15.3173,
        longitude: 75.7139,
        source: "KarnatakaParent".to_string(),
    };

    let sub_loc = ResolvedLocation {
        name: "Turahalli Forest".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.8856,
        longitude: 77.5342,
        source: "TurahalliSubdir".to_string(),
    };

    // Store parent location under "Trip_Bangalore"
    db.set_directory_location("Trip_Bangalore", &parent_loc)?;

    // Store subdirectory location under "Trip_Bangalore/Turahalli"
    db.set_directory_location("Trip_Bangalore/Turahalli", &sub_loc)?;

    // Subdirectory path "Trip_Bangalore/Turahalli" should match sub_loc exactly
    let matched_sub = db
        .get_hierarchical_directory_location(std::path::Path::new("Trip_Bangalore/Turahalli"))?
        .expect("Subdirectory match");
    assert_eq!(matched_sub.name, "Turahalli Forest");

    // Deeper subfolder "Trip_Bangalore/Turahalli/ZoneA" should inherit "Turahalli Forest" (closest ancestor)
    let matched_nested = db
        .get_hierarchical_directory_location(std::path::Path::new(
            "Trip_Bangalore/Turahalli/ZoneA",
        ))?
        .expect("Inherited subdirectory match");
    assert_eq!(matched_nested.name, "Turahalli Forest");

    // Sibling subfolder "Trip_Bangalore/CubbonPark" should fall back to parent "Trip_Bangalore"
    let matched_sibling = db
        .get_hierarchical_directory_location(std::path::Path::new("Trip_Bangalore/CubbonPark"))?
        .expect("Parent fallback match");
    assert_eq!(matched_sibling.name, "Karnataka");

    // Completely unmapped directory should return None
    let matched_none =
        db.get_hierarchical_directory_location(std::path::Path::new("UnrelatedTrip/Photos"))?;
    assert!(matched_none.is_none());

    Ok(())
}

#[test]
fn test_strict_four_tier_location_precedence() -> Result<()> {
    use avicull::location::resolver::apply_location_precedence;
    use avicull::types::{AssetBundle, GpsCoordinate, LocationSource};
    use std::path::PathBuf;

    let dir = tempdir()?;
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path)?;

    // 1. Bundle with embedded EXIF GPS
    let mut bundle_exif = AssetBundle {
        bundle_id: "bundle_exif".to_string(),
        source_inode: 101,
        trip_folder_name: "Trip_Bangalore".to_string(),
        original_stem: "IMG_0001".to_string(),
        primary_image: PathBuf::from("Trip_Bangalore/IMG_0001.CR2"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: Some(GpsCoordinate {
            latitude: 12.9716,
            longitude: 77.5946,
            source: LocationSource::ExifGps,
        }),
        resolved_location_name: Some("Bangalore City".to_string()),
        relative_path: Some(PathBuf::from("Trip_Bangalore/IMG_0001.CR2")),
    };

    // Store image override, subdirectory override, and parent directory override in DB
    let img_override = ResolvedLocation {
        name: "Custom Spot".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.1111,
        longitude: 77.1111,
        source: "ImageOverride".to_string(),
    };
    db.set_bundle_location("bundle_exif", &img_override)?;

    let subdir_override = ResolvedLocation {
        name: "Turahalli Subdir".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.2222,
        longitude: 77.2222,
        source: "SubdirOverride".to_string(),
    };
    db.set_directory_location("Trip_Bangalore", &subdir_override)?;

    // Apply precedence
    apply_location_precedence(&mut bundle_exif, &db)?;

    // Invariant 1: Embedded EXIF GPS MUST NOT be overridden by image, subdir, or parent override!
    assert_eq!(
        bundle_exif.gps_coords.unwrap().source,
        LocationSource::ExifGps
    );
    assert!((bundle_exif.gps_coords.unwrap().latitude - 12.9716).abs() < 1e-4);

    // 2. Bundle WITHOUT EXIF GPS, but WITH image-level override
    let mut bundle_img_override = AssetBundle {
        bundle_id: "bundle_no_exif".to_string(),
        source_inode: 102,
        trip_folder_name: "Trip_Bangalore".to_string(),
        original_stem: "IMG_0002".to_string(),
        primary_image: PathBuf::from("Trip_Bangalore/IMG_0002.CR2"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("Trip_Bangalore/IMG_0002.CR2")),
    };
    db.set_bundle_location("bundle_no_exif", &img_override)?;
    apply_location_precedence(&mut bundle_img_override, &db)?;

    // Invariant 2: Image override takes precedence over subdirectory & parent
    assert_eq!(
        bundle_img_override.gps_coords.unwrap().source,
        LocationSource::ImageLocationOverride
    );
    assert_eq!(
        bundle_img_override.resolved_location_name.as_deref(),
        Some("Custom Spot")
    );
    assert!((bundle_img_override.gps_coords.unwrap().latitude - 12.1111).abs() < 1e-4);

    // 3. Bundle WITHOUT EXIF, WITHOUT image override, inside Subdirectory
    let mut bundle_subdir = AssetBundle {
        bundle_id: "bundle_subdir".to_string(),
        source_inode: 103,
        trip_folder_name: "Trip_Bangalore".to_string(),
        original_stem: "IMG_0003".to_string(),
        primary_image: PathBuf::from("Trip_Bangalore/Turahalli/IMG_0003.CR2"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("Trip_Bangalore/Turahalli/IMG_0003.CR2")),
    };
    db.set_directory_location("Trip_Bangalore/Turahalli", &subdir_override)?;
    apply_location_precedence(&mut bundle_subdir, &db)?;

    // Invariant 3: Subdirectory override is applied
    assert_eq!(
        bundle_subdir.gps_coords.unwrap().source,
        LocationSource::SubdirectoryGazetteer
    );
    assert_eq!(
        bundle_subdir.resolved_location_name.as_deref(),
        Some("Turahalli Subdir")
    );

    Ok(())
}

#[test]
fn test_apply_location_precedence_cached_parity() -> Result<()> {
    use avicull::location::resolver::{
        apply_location_precedence, apply_location_precedence_cached, ResolvedLocation,
    };
    use avicull::types::{AssetBundle, LocationSource};
    use std::path::PathBuf;

    let dir = tempdir()?;
    let db_path = dir.path().join("manifest.sqlite");
    let db = ManifestDb::open_or_create(&db_path)?;

    let img_override = ResolvedLocation {
        name: "Custom Image Spot".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.3333,
        longitude: 77.3333,
        source: "ImageOverride".to_string(),
    };
    db.set_bundle_location("bundle_test_1", &img_override)?;

    let dir_override = ResolvedLocation {
        name: "Custom Dir Spot".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.4444,
        longitude: 77.4444,
        source: "DirOverride".to_string(),
    };
    db.set_directory_location("Trip_Bangalore/Sub", &dir_override)?;

    let bundle_locs = db.get_all_bundle_locations()?;
    let dir_locs = db.get_all_directory_locations()?;
    assert_eq!(bundle_locs.len(), 1);
    assert_eq!(dir_locs.len(), 1);

    let mut b1 = AssetBundle {
        bundle_id: "bundle_test_1".to_string(),
        source_inode: 201,
        trip_folder_name: "Trip_Bangalore".to_string(),
        original_stem: "IMG_0001".to_string(),
        primary_image: PathBuf::from("Trip_Bangalore/Sub/IMG_0001.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("Trip_Bangalore/Sub/IMG_0001.JPG")),
    };
    let mut b1_cached = b1.clone();

    apply_location_precedence(&mut b1, &db)?;
    apply_location_precedence_cached(&mut b1_cached, &bundle_locs, &dir_locs);

    assert_eq!(b1.gps_coords, b1_cached.gps_coords);
    assert_eq!(b1.resolved_location_name, b1_cached.resolved_location_name);
    assert_eq!(
        b1_cached.gps_coords.unwrap().source,
        LocationSource::ImageLocationOverride
    );

    // Test directory fallback
    let mut b2 = AssetBundle {
        bundle_id: "bundle_test_2".to_string(),
        source_inode: 202,
        trip_folder_name: "Trip_Bangalore".to_string(),
        original_stem: "IMG_0002".to_string(),
        primary_image: PathBuf::from("Trip_Bangalore/Sub/IMG_0002.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("Trip_Bangalore/Sub/IMG_0002.JPG")),
    };
    let mut b2_cached = b2.clone();

    apply_location_precedence(&mut b2, &db)?;
    apply_location_precedence_cached(&mut b2_cached, &bundle_locs, &dir_locs);

    assert_eq!(b2.gps_coords, b2_cached.gps_coords);
    assert_eq!(b2.resolved_location_name, b2_cached.resolved_location_name);
    assert_eq!(
        b2_cached.gps_coords.unwrap().source,
        LocationSource::SubdirectoryGazetteer
    );

    // Test root-relative parent "." parity between DB and cached lookup
    let dot_override = ResolvedLocation {
        name: "Root Dot Spot".to_string(),
        region_code: "IN-KA".to_string(),
        latitude: 12.5555,
        longitude: 77.5555,
        source: "DirOverride".to_string(),
    };
    db.set_directory_location(".", &dot_override)?;
    let dir_locs_with_dot = db.get_all_directory_locations()?;

    let mut b_dot = AssetBundle {
        bundle_id: "bundle_test_dot".to_string(),
        source_inode: 203,
        trip_folder_name: "RootTrip".to_string(),
        original_stem: "IMG_0003".to_string(),
        primary_image: PathBuf::from("IMG_0003.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from("IMG_0003.JPG")),
    };
    let mut b_dot_cached = b_dot.clone();

    apply_location_precedence(&mut b_dot, &db)?;
    apply_location_precedence_cached(&mut b_dot_cached, &bundle_locs, &dir_locs_with_dot);

    assert_eq!(b_dot.gps_coords, b_dot_cached.gps_coords);
    assert_eq!(
        b_dot.resolved_location_name,
        b_dot_cached.resolved_location_name
    );

    Ok(())
}
