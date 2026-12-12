//! # Integration Test: Test Geo
//!
//! EXIF GPS extraction, sibling propagation, and gazetteer resolution.

use avicull::geo::*;
use avicull::types::*;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use tempfile::tempdir;

#[test]
fn test_geo_sibling_propagation() {
    let b1 = AssetBundle {
        bundle_id: "b1".to_string(),
        source_inode: 1,
        trip_folder_name: "TripA".to_string(),
        original_stem: "IMG_1".to_string(),
        primary_image: PathBuf::from("IMG_1.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: Some(GpsCoordinate {
            latitude: 27.1,
            longitude: 77.5,
            source: LocationSource::ExifGps,
        }),
        resolved_location_name: None,
        relative_path: None,
    };

    let b2 = AssetBundle {
        bundle_id: "b2".to_string(),
        source_inode: 2,
        trip_folder_name: "TripA".to_string(),
        original_stem: "IMG_2".to_string(),
        primary_image: PathBuf::from("IMG_2.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None, // Missing GPS!
        resolved_location_name: None,
        relative_path: None,
    };

    let mut bundles = vec![b1, b2];
    resolve_locations(&mut bundles, None, None).expect("resolve_locations failed");

    assert_eq!(
        bundles[0].gps_coords.unwrap().source,
        LocationSource::ExifGps
    );
    assert_eq!(
        bundles[1].gps_coords.unwrap().source,
        LocationSource::SiblingPropagation
    );
    assert!((bundles[1].gps_coords.unwrap().latitude - 27.1).abs() < 1e-4);
    assert!((bundles[1].gps_coords.unwrap().longitude - 77.5).abs() < 1e-4);
}

#[test]
fn test_geo_trip_folder_gazetteer_toml() {
    let dir = tempdir().expect("create temp dir");
    let toml_path = dir.path().join("locations.toml");
    let mut f = File::create(&toml_path).unwrap();
    writeln!(
        f,
        r#"
[ranganathittu]
lat = 12.4244
lon = 76.6563
"#
    )
    .unwrap();

    let b1 = AssetBundle {
        bundle_id: "b1".to_string(),
        source_inode: 1,
        trip_folder_name: "2025-12_Ranganathittu_Trip".to_string(),
        original_stem: "IMG_1".to_string(),
        primary_image: PathBuf::from("IMG_1.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };

    let mut bundles = vec![b1];
    resolve_locations(&mut bundles, Some(&toml_path), None).expect("resolve_locations failed");

    let coords = bundles[0]
        .gps_coords
        .expect("Should resolve coords via toml gazetteer");
    assert_eq!(coords.source, LocationSource::TripFolderGazetteer);
    assert!((coords.latitude - 12.4244).abs() < 1e-4);
    assert!((coords.longitude - 76.6563).abs() < 1e-4);
}

#[test]
fn test_geo_embedded_gazetteer_fallback() {
    let b1 = AssetBundle {
        bundle_id: "b1".to_string(),
        source_inode: 1,
        trip_folder_name: "2024-08_Ladakh_Leh_Birds".to_string(),
        original_stem: "IMG_1".to_string(),
        primary_image: PathBuf::from("IMG_1.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };

    let mut bundles = vec![b1];
    resolve_locations(&mut bundles, None, None).expect("resolve_locations failed");

    let coords = bundles[0]
        .gps_coords
        .expect("Should resolve coords via built-in gazetteer");
    assert_eq!(coords.source, LocationSource::TripFolderGazetteer);
    assert!((coords.latitude - 34.1526).abs() < 0.5); // Leh coordinates ~ 34.15 N, 77.57 E
}

#[test]
fn test_geo_default_fallback_coordinates() {
    let b1 = AssetBundle {
        bundle_id: "b1".to_string(),
        source_inode: 1,
        trip_folder_name: "Unknown_Somewhere_Unknown".to_string(),
        original_stem: "IMG_1".to_string(),
        primary_image: PathBuf::from("IMG_1.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };

    let mut bundles = vec![b1];
    resolve_locations(&mut bundles, None, Some((10.0, 20.0))).expect("resolve_locations failed");

    let coords = bundles[0]
        .gps_coords
        .expect("Should resolve coords via default fallback");
    assert_eq!(coords.source, LocationSource::UserDefaultRegion);
    assert_eq!(coords.latitude, 10.0);
    assert_eq!(coords.longitude, 20.0);
}

#[test]
fn test_geo_companion_exif_gps_fallback() {
    // When primary image has no GPS but companion JPG has valid EXIF GPS
    let fixture_with_gps = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "tests/fixtures/local_user_samples/ranthambore oct 2025/processed - oct 2 safari/1X7A0806_Needs_Review_Red-vented_Bulbul_20251002_Ranthambore.jpg",
    );

    if !fixture_with_gps.exists() {
        return;
    }

    let b1 = AssetBundle {
        bundle_id: "b_companion".to_string(),
        source_inode: 101,
        trip_folder_name: "Safari".to_string(),
        original_stem: "RAW_1".to_string(),
        primary_image: PathBuf::from("nonexistent_raw.CR2"),
        companion_images: vec![fixture_with_gps],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    };

    let mut bundles = vec![b1];
    resolve_locations(&mut bundles, None, None).expect("resolve_locations failed");

    // Must resolve either from companion EXIF or gazetteer fallback
    assert!(bundles[0].gps_coords.is_some());
}

#[test]
fn test_geo_load_locations_toml_valid_and_malformed() {
    let temp = tempdir().unwrap();

    // 1. Valid TOML loading
    let valid_toml = temp.path().join("locations_valid.toml");
    std::fs::write(&valid_toml, "[leh]\nlat = 34.15\nlon = 77.57\n").unwrap();
    let map = load_locations_toml(&valid_toml).expect("load valid locations.toml");
    assert_eq!(map.get("leh"), Some(&(34.15, 77.57)));

    // 2. Malformed TOML parsing error
    let invalid_toml = temp.path().join("locations_invalid.toml");
    std::fs::write(&invalid_toml, "invalid [[[ toml syntax").unwrap();
    let err = load_locations_toml(&invalid_toml);
    assert!(err.is_err());
}

/// Builds a minimal valid JPEG containing a TIFF/EXIF APP1 segment with GPSLatitude and GPSLongitude.
fn build_jpeg_with_exif_gps(lat_deg: u32, lat_ref: u8, lon_deg: u32, lon_ref: u8) -> Vec<u8> {
    // Little-endian TIFF header + IFD0 (1 tag: GPSInfoIFDPointer 0x8825) + GPS IFD (4 tags)
    let mut tiff = Vec::new();
    // TIFF header: "II", 42, offset to IFD0 = 8
    tiff.extend_from_slice(b"II");
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes());

    // IFD0 at offset 8: 1 entry (12 bytes) + next IFD (4 bytes) -> GPS IFD starts at offset 26
    let gps_ifd_offset: u32 = 26;
    tiff.extend_from_slice(&1u16.to_le_bytes());
    // Tag 0x8825 (GPSInfoIFDPointer), LONG (4), count 1, value = gps_ifd_offset
    tiff.extend_from_slice(&0x8825u16.to_le_bytes());
    tiff.extend_from_slice(&4u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&gps_ifd_offset.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes()); // next IFD = 0

    // GPS IFD at offset 26: 4 entries (4 * 12 = 48 bytes) + next IFD (4 bytes) -> data starts at 26 + 2 + 48 + 4 = 80
    let lat_data_offset: u32 = 80;
    let lon_data_offset: u32 = 80 + 24;
    tiff.extend_from_slice(&4u16.to_le_bytes());

    // Tag 0x0001 GPSLatitudeRef (ASCII=2, count=2, inline: [lat_ref, 0, 0, 0])
    tiff.extend_from_slice(&0x0001u16.to_le_bytes());
    tiff.extend_from_slice(&2u16.to_le_bytes());
    tiff.extend_from_slice(&2u32.to_le_bytes());
    tiff.extend_from_slice(&[lat_ref, 0, 0, 0]);

    // Tag 0x0002 GPSLatitude (RATIONAL=5, count=3, offset=lat_data_offset)
    tiff.extend_from_slice(&0x0002u16.to_le_bytes());
    tiff.extend_from_slice(&5u16.to_le_bytes());
    tiff.extend_from_slice(&3u32.to_le_bytes());
    tiff.extend_from_slice(&lat_data_offset.to_le_bytes());

    // Tag 0x0003 GPSLongitudeRef (ASCII=2, count=2, inline: [lon_ref, 0, 0, 0])
    tiff.extend_from_slice(&0x0003u16.to_le_bytes());
    tiff.extend_from_slice(&2u16.to_le_bytes());
    tiff.extend_from_slice(&2u32.to_le_bytes());
    tiff.extend_from_slice(&[lon_ref, 0, 0, 0]);

    // Tag 0x0004 GPSLongitude (RATIONAL=5, count=3, offset=lon_data_offset)
    tiff.extend_from_slice(&0x0004u16.to_le_bytes());
    tiff.extend_from_slice(&5u16.to_le_bytes());
    tiff.extend_from_slice(&3u32.to_le_bytes());
    tiff.extend_from_slice(&lon_data_offset.to_le_bytes());

    tiff.extend_from_slice(&0u32.to_le_bytes()); // next IFD = 0

    // Latitude 3 rationals (deg/1, 0/1, 0/1)
    for (num, den) in [(lat_deg, 1u32), (0, 1), (0, 1)] {
        tiff.extend_from_slice(&num.to_le_bytes());
        tiff.extend_from_slice(&den.to_le_bytes());
    }
    // Longitude 3 rationals (deg/1, 0/1, 0/1)
    for (num, den) in [(lon_deg, 1u32), (0, 1), (0, 1)] {
        tiff.extend_from_slice(&num.to_le_bytes());
        tiff.extend_from_slice(&den.to_le_bytes());
    }

    let app1_payload_len = (2 + 6 + tiff.len()) as u16;
    let mut jpeg = Vec::new();
    jpeg.extend_from_slice(&[0xFF, 0xD8]); // SOI
    jpeg.extend_from_slice(&[0xFF, 0xE1]); // APP1
    jpeg.extend_from_slice(&app1_payload_len.to_be_bytes());
    jpeg.extend_from_slice(b"Exif\0\0");
    jpeg.extend_from_slice(&tiff);
    jpeg.extend_from_slice(&[0xFF, 0xD9]); // EOI
    jpeg
}

#[test]
fn test_geo_extracts_gps_even_when_timestamp_already_present() {
    let dir = tempdir().expect("create temp dir");
    let img_path = dir.path().join("with_gps.jpg");
    std::fs::write(&img_path, build_jpeg_with_exif_gps(27, b'N', 77, b'E')).unwrap();

    let mut bundles = vec![AssetBundle {
        bundle_id: "b_ts_set".to_string(),
        source_inode: 1,
        trip_folder_name: "Unknown_Trip".to_string(),
        original_stem: "with_gps".to_string(),
        primary_image: img_path,
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: Some(1_700_000_000_000),
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    }];

    resolve_locations(&mut bundles, None, None).expect("resolve_locations");
    let gps = bundles[0]
        .gps_coords
        .expect("EXIF GPS must still be extracted when capture_timestamp_ms is already Some(...)");
    assert_eq!(gps.source, LocationSource::ExifGps);
    assert!((gps.latitude - 27.0).abs() < 1e-4);
    assert!((gps.longitude - 77.0).abs() < 1e-4);
}

#[test]
fn test_geo_invalid_locations_file_returns_err() {
    let dir = tempdir().expect("create temp dir");
    let missing_toml = dir.path().join("does_not_exist.toml");
    let mut bundles = vec![];
    let res = resolve_locations(&mut bundles, Some(&missing_toml), None);
    assert!(
        res.is_err(),
        "Explicit missing --locations-file must return Err instead of silently falling back"
    );
}

#[test]
fn test_geo_rejects_out_of_bounds_exif_lat_and_lon() {
    let dir = tempdir().expect("create temp dir");
    let bad_lat_path = dir.path().join("bad_lat.jpg");
    std::fs::write(&bad_lat_path, build_jpeg_with_exif_gps(95, b'N', 77, b'E')).unwrap();
    let (coords_bad_lat, _) = extract_exif_metadata(&bad_lat_path);
    assert!(
        coords_bad_lat.is_none(),
        "Out-of-range EXIF latitude (|lat| > 90.0) must be rejected, got {coords_bad_lat:?}"
    );

    let bad_lon_path = dir.path().join("bad_lon.jpg");
    std::fs::write(&bad_lon_path, build_jpeg_with_exif_gps(27, b'N', 185, b'E')).unwrap();
    let (coords_bad_lon, _) = extract_exif_metadata(&bad_lon_path);
    assert!(
        coords_bad_lon.is_none(),
        "Out-of-range EXIF longitude (|lon| > 180.0) must be rejected, got {coords_bad_lon:?}"
    );
}

#[test]
fn test_geo_skips_os_username_and_volume_prefixes_during_gazetteer_match() {
    let mut bundles = vec![AssetBundle {
        bundle_id: "b_os_prefix".to_string(),
        source_inode: 1,
        trip_folder_name: "Unknown_Trip".to_string(),
        original_stem: "IMG_1".to_string(),
        primary_image: PathBuf::from("/Users/leh/Unknown_Trip/IMG_1.JPG"),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: None,
    }];

    resolve_locations(&mut bundles, None, None).expect("resolve_locations");
    assert!(
        bundles[0].gps_coords.is_none(),
        "OS username path segment '/Users/leh/' must NOT match 'Leh' in gazetteer, got {:?}",
        bundles[0].gps_coords
    );
}
