#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::todo
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use avicull::catalog::service::CatalogRow;
use avicull::types::{AssetCategory, ReviewState, RoutingTier};
use avicull_gui::os_open::open_url;
use avicull_gui::prefs::{GuiPrefs, PrefsWriter};
use avicull_gui::texture_cache::{
    CachedImage, TextureCache, DEFAULT_GRID_BUDGET_BYTES, DEFAULT_LOUPE_BUDGET_BYTES,
};
use avicull_gui::theme::ThemePalette;

fn make_catalog_row(stem: &str, primary: PathBuf) -> CatalogRow {
    CatalogRow {
        bundle_id: format!("bundle-{stem}"),
        original_stem: stem.to_string(),
        primary_image: primary.clone(),
        current_path: primary,
        companion_images: vec![],
        sidecar_files: vec![],
        relative_path: None,
        trip_folder_name: "trip".to_string(),
        subdirectory: None,
        capture_timestamp_ms: None,
        capture_date: None,
        location_name: None,
        location_source: None,
        burst_id: None,
        assigned_species: "House Sparrow".to_string(),
        assigned_species_slug: "House_Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        category: AssetCategory::Bird,
        routing_tier: RoutingTier::ConfirmedSpecies,
        frame_confidence: 0.95,
        confidence: 0.95,
        detection_confidence: 0.95,
        is_user_override: false,
        review_state: ReviewState::None,
        top_predictions: vec![],
        is_local: true,
        is_evicted: false,
    }
}

fn make_rgba_image(width: u32, height: u32, fill: u8) -> Arc<CachedImage> {
    let byte_len = (width as usize) * (height as usize) * 4;
    Arc::new(CachedImage::from_rgba(
        width,
        height,
        vec![fill; byte_len],
        "image/png",
    ))
}

fn write_tiny_png(path: &std::path::Path, width: u32, height: u32) {
    let img = image::RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([(x % 255) as u8, (y % 255) as u8, 128, 255])
    });
    img.save_with_format(path, image::ImageFormat::Png)
        .expect("write test PNG");
}

#[test]
fn test_lru_cache_evicts_oldest_when_byte_budget_exceeded() {
    let budget = 64 * 1024;
    let cache = TextureCache::with_budget_and_workers(budget, 0);

    // 128 x 64 x 4 = 32,768 bytes (32 KB) each
    let img_a = make_rgba_image(128, 64, 1);
    let img_b = make_rgba_image(128, 64, 2);
    let img_c = make_rgba_image(128, 64, 3);
    assert_eq!(img_a.byte_size(), 32 * 1024);

    assert!(cache.insert("a".to_string(), img_a));
    assert!(cache.insert("b".to_string(), img_b));
    assert_eq!(cache.stats().entry_count, 2);
    assert_eq!(cache.stats().bytes_used, 64 * 1024);

    // Touch "a" so "b" becomes the least recently used entry.
    assert!(cache.get("a").is_some());

    // Inserting "c" must evict "b" (oldest unused), keeping bytes_used <= budget.
    assert!(cache.insert("c".to_string(), img_c));

    let stats = cache.stats();
    assert_eq!(stats.entry_count, 2);
    assert!(stats.bytes_used <= budget);
    assert_eq!(stats.evicted_count, 1);
    assert!(cache.get("b").is_none());
    assert!(cache.get("a").is_some());
    assert!(cache.get("c").is_some());
}

#[test]
fn test_stale_viewport_generation_cancels_before_decode() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let previews_dir = tmp.path().join("avicull_catalog_files").join("previews");
    std::fs::create_dir_all(&previews_dir).expect("mkdir previews");
    let png_path = previews_dir.join("IMG_0001.png");
    write_tiny_png(&png_path, 8, 8);
    // Row points directly to a local web-renderable PNG so resolve_preview_bytes finds it if invoked.
    let row = make_catalog_row("IMG_0001", png_path);

    // Deterministic single-step queue with no background threads racing the gen bump.
    let cache = TextureCache::with_budget_and_workers(DEFAULT_GRID_BUDGET_BYTES, 0);
    cache.set_viewport_generation(1);
    cache.request(
        "bundle-IMG_0001".to_string(),
        row.clone(),
        tmp.path().to_path_buf(),
        false,
        1,
    );

    // Bump generation before the queued job runs; it must be pruned immediately.
    cache.set_viewport_generation(2);
    assert!(!cache.process_next_job());

    let stats = cache.stats();
    assert_eq!(stats.cancelled_count, 1);
    assert_eq!(stats.entry_count, 0);
    assert_eq!(stats.bytes_used, 0);
    assert!(cache.get("bundle-IMG_0001").is_none());

    // Direct submission with a stale generation is also cancelled immediately.
    cache.request(
        "bundle-IMG_0001-stale".to_string(),
        row,
        tmp.path().to_path_buf(),
        false,
        1,
    );
    assert_eq!(cache.stats().cancelled_count, 2);
    assert!(!cache.process_next_job());
}

#[test]
fn test_set_viewport_generation_prunes_stale_jobs_and_keeps_current() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let previews_dir = tmp.path().join("avicull_catalog_files").join("previews");
    std::fs::create_dir_all(&previews_dir).expect("mkdir previews");
    let png_path = previews_dir.join("IMG_PRUNE.png");
    write_tiny_png(&png_path, 6, 4);

    let cache = TextureCache::with_budget_and_workers(DEFAULT_GRID_BUDGET_BYTES, 0);
    cache.set_viewport_generation(1);
    cache.request(
        "stale-a".to_string(),
        make_catalog_row("stale-a", png_path.clone()),
        tmp.path().to_path_buf(),
        false,
        1,
    );
    cache.request(
        "stale-b".to_string(),
        make_catalog_row("stale-b", png_path.clone()),
        tmp.path().to_path_buf(),
        false,
        1,
    );
    // Request a job at generation 2 (future/current) and re-request "stale-a" at generation 2.
    cache.request(
        "current-c".to_string(),
        make_catalog_row("IMG_PRUNE", png_path.clone()),
        tmp.path().to_path_buf(),
        false,
        2,
    );

    cache.set_viewport_generation(2);
    assert_eq!(cache.stats().cancelled_count, 2);

    // Re-requesting a previously stale key at generation 2 must succeed (stale in_flight was cleared).
    cache.request(
        "stale-a".to_string(),
        make_catalog_row("IMG_PRUNE", png_path),
        tmp.path().to_path_buf(),
        false,
        2,
    );

    assert!(cache.process_next_job());
    assert!(cache.process_next_job());
    assert!(!cache.process_next_job());
    assert_eq!(cache.stats().entry_count, 2);
    assert!(cache.get("current-c").is_some());
    assert!(cache.get("stale-a").is_some());
    assert!(cache.get("stale-b").is_none());
}

#[test]
fn test_texture_cache_decodes_via_resolve_preview_bytes_on_worker_pool() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let previews_dir = tmp.path().join("avicull_catalog_files").join("previews");
    std::fs::create_dir_all(&previews_dir).expect("mkdir previews");
    let png_path = previews_dir.join("IMG_0002.png");
    write_tiny_png(&png_path, 12, 8);

    let row = make_catalog_row("IMG_0002", png_path);
    let cache = TextureCache::with_budget_and_workers(DEFAULT_LOUPE_BUDGET_BYTES, 2);
    cache.set_viewport_generation(1);
    cache.request(
        "bundle-IMG_0002".to_string(),
        row,
        tmp.path().to_path_buf(),
        false,
        1,
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    let decoded = loop {
        if let Some(img) = cache.get("bundle-IMG_0002") {
            break img;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for decoded image"
        );
        std::thread::sleep(Duration::from_millis(10));
    };

    assert_eq!(decoded.width, 12);
    assert_eq!(decoded.height, 8);
    assert_eq!(decoded.byte_size(), 12 * 8 * 4);
    assert_eq!(cache.stats().entry_count, 1);
    assert_eq!(cache.stats().bytes_used, 12 * 8 * 4);
}

#[test]
fn test_prefs_roundtrip_and_corrupt_file_falls_back_to_defaults() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let prefs_path = tmp.path().join("nested").join("gui_state.json");

    let expected = GuiPrefs {
        recent_archives: vec![PathBuf::from("/Volumes/Photos/TripA")],
        left_sidebar_open: false,
        right_inspector_open: true,
        left_width: 280.0,
        right_width: 340.0,
        thumb_size: 220.0,
        propagate_burst: true,
        window_size: Some((1440.0, 900.0)),
    };

    expected.save_to(&prefs_path).expect("save prefs");
    let loaded = GuiPrefs::load_from(&prefs_path);
    assert_eq!(loaded, expected);

    // Corrupt JSON must fall back cleanly to defaults without panicking.
    std::fs::write(&prefs_path, "{ not valid json !!!").expect("write corrupt prefs");
    let fallback = GuiPrefs::load_from(&prefs_path);
    assert_eq!(fallback, GuiPrefs::default());

    // Missing file must also return defaults.
    let missing = tmp.path().join("does_not_exist.json");
    assert_eq!(GuiPrefs::load_from(&missing), GuiPrefs::default());
}

#[test]
fn test_prefs_background_writer_coalesces_and_flushes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let prefs_path = tmp.path().join("nested").join("gui_state.json");
    let writer = PrefsWriter::spawn(prefs_path.clone());

    let first = GuiPrefs {
        left_sidebar_open: false,
        ..GuiPrefs::default()
    };
    writer.request_save(&first);

    let mut second = first.clone();
    second.right_inspector_open = false;
    second.recent_archives = vec![PathBuf::from("/Volumes/Photos/TripB")];
    writer.request_save(&second);

    writer.flush();
    let loaded = GuiPrefs::load_from(&prefs_path);
    assert_eq!(loaded, second, "flush must persist the latest queued prefs");

    let mut third = second.clone();
    third.thumb_size = 240.0;
    writer.request_save(&third);
    writer.flush();
    assert_eq!(
        GuiPrefs::load_from(&prefs_path),
        third,
        "subsequent flush must persist newer prefs"
    );
}

#[test]
fn test_theme_palettes_have_distinct_light_and_dark_surfaces() {
    let light = ThemePalette::for_appearance(false);
    let dark = ThemePalette::for_appearance(true);

    assert!(!light.is_dark);
    assert!(dark.is_dark);
    assert_ne!(light.surface_base, dark.surface_base);
    assert_ne!(light.surface_sidebar, dark.surface_sidebar);
    assert_ne!(light.surface_card, dark.surface_card);
    assert_ne!(light.text_primary, dark.text_primary);
    assert_ne!(light.border, dark.border);
    assert_ne!(light.accent, dark.accent);
    // Light mode background should be brighter than dark mode background.
    assert!(light.surface_base.l > dark.surface_base.l);
}

#[test]
fn test_open_url_rejects_non_http_schemes() {
    assert!(open_url("file:///etc/passwd").is_err());
    assert!(open_url("").is_err());
}

#[test]
fn test_negative_cache_suppresses_repeated_misses_and_clears() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let missing = tmp.path().join("does_not_exist.jpg");
    let row = make_catalog_row("MISSING_0001", missing);
    let cache = TextureCache::with_budget_and_workers(DEFAULT_LOUPE_BUDGET_BYTES, 0);
    cache.set_viewport_generation(1);

    cache.request(
        "grid:MISSING_0001".to_string(),
        row.clone(),
        tmp.path().to_path_buf(),
        false,
        1,
    );
    assert!(cache.process_next_job());
    assert!(cache.get("grid:MISSING_0001").is_none());
    assert!(cache.is_negatively_cached("grid:MISSING_0001"));
    assert_eq!(cache.stats().negative_count, 1);

    // Subsequent request for the same missing key must be suppressed without queueing a job.
    cache.request(
        "grid:MISSING_0001".to_string(),
        row.clone(),
        tmp.path().to_path_buf(),
        false,
        1,
    );
    assert!(!cache.process_next_job());

    // Clearing the negative cache allows re-probing (e.g. after archive reload).
    cache.clear_negative_cache();
    assert!(!cache.is_negatively_cached("grid:MISSING_0001"));
    assert_eq!(cache.stats().negative_count, 0);
    cache.request(
        "grid:MISSING_0001".to_string(),
        row,
        tmp.path().to_path_buf(),
        false,
        1,
    );
    assert!(cache.process_next_job());
}

#[test]
fn test_set_viewport_generation_never_lowers_generation() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let previews_dir = tmp.path().join("avicull_catalog_files").join("previews");
    std::fs::create_dir_all(&previews_dir).expect("mkdir previews");
    let png_path = previews_dir.join("IMG_MONOTONIC.png");
    write_tiny_png(&png_path, 6, 4);
    let row = make_catalog_row("IMG_MONOTONIC", png_path);

    let cache = TextureCache::with_budget_and_workers(DEFAULT_GRID_BUDGET_BYTES, 0);
    cache.set_viewport_generation(5);
    cache.set_viewport_generation(2);

    // Generation 4 is stale relative to the monotonic high-water mark of 5.
    cache.request(
        "stale-after-lower".to_string(),
        row,
        tmp.path().to_path_buf(),
        false,
        4,
    );
    assert_eq!(
        cache.stats().cancelled_count,
        1,
        "lowering generation must not make previously stale requests current"
    );
    assert!(!cache.process_next_job());
}

#[test]
fn test_loupe_high_res_request_after_reset_and_generation_set_is_served() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let previews_dir = tmp.path().join("avicull_catalog_files").join("previews");
    std::fs::create_dir_all(&previews_dir).expect("mkdir previews");
    let png_path = previews_dir.join("IMG_RESET.png");
    write_tiny_png(&png_path, 8, 8);
    let row = make_catalog_row("IMG_RESET", png_path);

    let grid = TextureCache::with_budget_and_workers(DEFAULT_GRID_BUDGET_BYTES, 0);
    let loupe = TextureCache::with_budget_and_workers(DEFAULT_LOUPE_BUDGET_BYTES, 0);

    // First archive load aligns both caches to a shared monotonic generation.
    grid.reset();
    loupe.reset();
    let first = grid.current_generation().max(loupe.current_generation());
    grid.set_viewport_generation(first);
    loupe.set_viewport_generation(first);

    // Second archive load resets both; a stale grid generation update must never lower them.
    grid.reset();
    loupe.reset();
    let second = grid.current_generation().max(loupe.current_generation());
    grid.set_viewport_generation(0);
    assert_eq!(
        grid.current_generation(),
        second,
        "setting generation 0 after reset must not lower the cache high-water mark"
    );
    loupe.set_viewport_generation(second);

    loupe.request(
        "loupe:IMG_RESET".to_string(),
        row,
        tmp.path().to_path_buf(),
        true,
        second,
    );
    assert_eq!(loupe.stats().cancelled_count, 0);
    assert!(
        loupe.process_next_job(),
        "high-res loupe job must be queued after reset + generation sync"
    );
    let decoded = loupe
        .get("loupe:IMG_RESET")
        .expect("high-res loupe job must decode and serve");
    assert_eq!(decoded.width, 8);
    assert_eq!(decoded.height, 8);
    assert!(loupe.take_dirty());
}

#[test]
fn test_overbudget_decode_is_negatively_cached_without_dirty_or_retry() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let previews_dir = tmp.path().join("avicull_catalog_files").join("previews");
    std::fs::create_dir_all(&previews_dir).expect("mkdir previews");
    let png_path = previews_dir.join("IMG_OVERSIZE.png");
    write_tiny_png(&png_path, 8, 8);
    let row = make_catalog_row("IMG_OVERSIZE", png_path);

    // 16-byte budget cannot hold an 8x8 RGBA decode (256 bytes).
    let cache = TextureCache::with_budget_and_workers(16, 0);
    cache.set_viewport_generation(1);
    let _ = cache.take_dirty();
    cache.request(
        "grid:IMG_OVERSIZE".to_string(),
        row.clone(),
        tmp.path().to_path_buf(),
        false,
        1,
    );
    assert!(cache.process_next_job());

    let stats = cache.stats();
    assert_eq!(stats.entry_count, 0);
    assert_eq!(stats.bytes_used, 0);
    assert_eq!(
        stats.negative_count, 1,
        "over-budget decoded image must be recorded in the negative cache"
    );
    assert!(
        cache.is_negatively_cached("grid:IMG_OVERSIZE"),
        "over-budget key must be suppressed after failed insert"
    );
    assert!(
        !cache.take_dirty(),
        "failed over-budget insert must not mark cache dirty"
    );

    // Subsequent request for the same key must not enqueue another decode.
    cache.request(
        "grid:IMG_OVERSIZE".to_string(),
        row,
        tmp.path().to_path_buf(),
        false,
        1,
    );
    assert!(!cache.process_next_job());
    assert_eq!(cache.stats().negative_count, 1);
}
