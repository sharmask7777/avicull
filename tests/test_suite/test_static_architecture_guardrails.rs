//! # Static Architecture & Safety Guardrail Tests
//!
//! Enforces permanent architectural invariants and prevents regression across:
//! 1. Directory walker skips for unhidden (`avicull_catalog_files`) and legacy (`.avicull`) catalog dirs.
//! 2. Default species reclassification policy (`ReclassifyMode::Fast`).
//! 3. High-volume dual thumbnail embedding threshold (`ThumbnailEmbeddingPolicy::Auto` -> 2,500 cutoff).
//! 4. View-rendering zero-image-I/O guarantee (presentation decoupled from source assets).

use avicull::catalog::{
    ThumbnailEmbeddingPolicy, CATALOG_FILES_DIR, DEFAULT_CATALOG_FILENAME, LEGACY_CATALOG_FILES_DIR,
};
use avicull::cli::{ReclassifyMode, RenderCatalogArgs};
use avicull::db::{ExistingBundleMap, ManifestDb};
use avicull::organizer::batch::should_skip_directory;
use avicull::organizer::reconcile::{
    reconcile_inplace_manual_renames, reconcile_manual_disk_moves,
};
use avicull::organizer::render_catalog_standalone;
use avicull::scanner::should_skip_dir;
use avicull::types::{AssetBundle, BundleDecision, Classification, RoutingTier, SpeciesPrediction};
use std::fs;
use std::path::Path;
use std::time::Instant;
use tempfile::tempdir;

#[test]
fn test_guardrail_directory_walkers_never_omit_catalog_dirs() {
    // Invariant 1: scanner::should_skip_dir MUST skip CATALOG_FILES_DIR and LEGACY_CATALOG_FILES_DIR
    assert!(
        should_skip_dir(CATALOG_FILES_DIR),
        "scanner::should_skip_dir must skip CATALOG_FILES_DIR ({CATALOG_FILES_DIR})"
    );
    assert!(
        should_skip_dir(LEGACY_CATALOG_FILES_DIR),
        "scanner::should_skip_dir must skip LEGACY_CATALOG_FILES_DIR ({LEGACY_CATALOG_FILES_DIR})"
    );
    assert!(
        should_skip_dir("birds_hierarchy"),
        "scanner::should_skip_dir must skip birds_hierarchy output directory"
    );
    assert!(
        should_skip_dir("@eaDir"),
        "scanner::should_skip_dir must skip Synology @eaDir metadata"
    );
    assert!(
        should_skip_dir("Family.photoslibrary"),
        "scanner::should_skip_dir must skip macOS Apple Photos packages"
    );
    assert!(
        !should_skip_dir("2024_05_Kaziranga"),
        "scanner::should_skip_dir must NOT skip legitimate trip subdirectories"
    );

    // Invariant 2: organizer::batch::should_skip_directory MUST skip CATALOG_FILES_DIR and LEGACY_CATALOG_FILES_DIR
    assert!(
        should_skip_directory(CATALOG_FILES_DIR),
        "organizer::batch::should_skip_directory must skip CATALOG_FILES_DIR ({CATALOG_FILES_DIR})"
    );
    assert!(
        should_skip_directory(LEGACY_CATALOG_FILES_DIR),
        "organizer::batch::should_skip_directory must skip LEGACY_CATALOG_FILES_DIR ({LEGACY_CATALOG_FILES_DIR})"
    );
    assert!(
        should_skip_directory("birds_hierarchy"),
        "organizer::batch::should_skip_directory must skip birds_hierarchy"
    );
    assert!(
        should_skip_directory("@eaDir"),
        "organizer::batch::should_skip_directory must skip @eaDir"
    );
    assert!(
        should_skip_directory("Library.photoslibrary"),
        "organizer::batch::should_skip_directory must skip .photoslibrary"
    );
    assert!(
        !should_skip_directory("2023_11_Leh"),
        "organizer::batch::should_skip_directory must NOT skip legitimate trip subdirectories"
    );
}

#[test]
fn test_guardrail_reconcile_walker_skips_catalog_directories() {
    let dir = tempdir().expect("create tempdir");
    let root = dir.path();

    // Create an unhidden catalog dir with fake assets
    let unhidden_dir = root.join(CATALOG_FILES_DIR).join("previews");
    fs::create_dir_all(&unhidden_dir).expect("create unhidden catalog dir");
    fs::write(unhidden_dir.join("IMG_0001.jpg"), b"fake preview").expect("write unhidden preview");

    // Create a legacy catalog dir with fake assets
    let legacy_dir = root.join(LEGACY_CATALOG_FILES_DIR).join("previews");
    fs::create_dir_all(&legacy_dir).expect("create legacy catalog dir");
    fs::write(legacy_dir.join("IMG_0002.jpg"), b"legacy preview").expect("write legacy preview");

    // Open a fresh manifest DB
    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    let db = ManifestDb::open(&db_path).expect("open manifest db");

    let mut bundle_map = ExistingBundleMap::new();

    // 1. Reconcile moved files across root — should encounter ZERO moved/displaced files
    let reconciled_hierarchy = reconcile_manual_disk_moves(root, &db, &mut bundle_map)
        .expect("reconcile hierarchy should succeed");
    assert_eq!(
        reconciled_hierarchy, 0,
        "Reconcile hierarchy walker must skip CATALOG_FILES_DIR and LEGACY_CATALOG_FILES_DIR"
    );

    // 2. Reconcile in-place renames across root — should encounter ZERO moved/displaced files
    let reconciled_inplace = reconcile_inplace_manual_renames(root, &db, &mut bundle_map)
        .expect("reconcile in-place should succeed");
    assert_eq!(
        reconciled_inplace, 0,
        "Reconcile in-place walker must skip CATALOG_FILES_DIR and LEGACY_CATALOG_FILES_DIR"
    );
}

#[test]
fn test_guardrail_reclassify_mode_default_is_fast() {
    // Invariant: Default reclassify mode must be Fast (pure Rust re-scoring from stored visual embeddings)
    // reserving expensive neural network inference (Forced) for explicit opt-in.
    assert_eq!(
        ReclassifyMode::default(),
        ReclassifyMode::Fast,
        "Default ReclassifyMode must be Fast"
    );
}

#[test]
fn test_guardrail_thumbnail_embedding_policy_and_threshold() {
    // Invariant: Default policy is Auto
    assert_eq!(
        ThumbnailEmbeddingPolicy::default(),
        ThumbnailEmbeddingPolicy::Auto,
        "Default ThumbnailEmbeddingPolicy must be Auto"
    );

    // Invariant: Auto resolves to Forced (embedded base64) for <= 2500 photos
    assert_eq!(
        ThumbnailEmbeddingPolicy::Auto.resolve(0),
        ThumbnailEmbeddingPolicy::Forced
    );
    assert_eq!(
        ThumbnailEmbeddingPolicy::Auto.resolve(100),
        ThumbnailEmbeddingPolicy::Forced
    );
    assert_eq!(
        ThumbnailEmbeddingPolicy::Auto.resolve(2500),
        ThumbnailEmbeddingPolicy::Forced
    );
    assert!(ThumbnailEmbeddingPolicy::Auto.should_embed(2500));

    // Invariant: Auto resolves to Suppressed (disk preview links) for > 2500 photos
    assert_eq!(
        ThumbnailEmbeddingPolicy::Auto.resolve(2501),
        ThumbnailEmbeddingPolicy::Suppressed
    );
    assert_eq!(
        ThumbnailEmbeddingPolicy::Auto.resolve(50_000),
        ThumbnailEmbeddingPolicy::Suppressed
    );
    assert!(!ThumbnailEmbeddingPolicy::Auto.should_embed(2501));
    assert!(!ThumbnailEmbeddingPolicy::Auto.should_embed(50_000));

    // Invariant: Suppressed and Forced override counts
    assert_eq!(
        ThumbnailEmbeddingPolicy::Suppressed.resolve(10),
        ThumbnailEmbeddingPolicy::Suppressed
    );
    assert!(!ThumbnailEmbeddingPolicy::Suppressed.should_embed(10));
    assert_eq!(
        ThumbnailEmbeddingPolicy::Forced.resolve(100_000),
        ThumbnailEmbeddingPolicy::Forced
    );
    assert!(ThumbnailEmbeddingPolicy::Forced.should_embed(100_000));
}

#[test]
fn test_guardrail_view_rendering_zero_image_io_and_missing_source_resilience() {
    let dir = tempdir().expect("create tempdir");
    let root = dir.path();

    let db_path = root.join(CATALOG_FILES_DIR).join("manifest.sqlite");
    fs::create_dir_all(db_path.parent().expect("parent dir")).expect("create catalog dir");
    let db = ManifestDb::open_or_create(&db_path).expect("open manifest db");

    let run_id = "run-001";
    db.record_run(run_id, root, root, false, "{}")
        .expect("record run in db");

    // Populate manifest with 50 bundles whose primary image files DO NOT EXIST on disk
    for i in 1..=50 {
        let stem = format!("NONEXISTENT_STEM_{i:04}");
        let non_existent_image = root.join("missing_trip").join(format!("{stem}.CR2"));

        let bundle = AssetBundle {
            bundle_id: stem.clone(),
            original_stem: stem.clone(),
            primary_image: non_existent_image,
            trip_folder_name: "missing_trip".to_string(),
            companion_images: Vec::new(),
            sidecar_files: Vec::new(),
            source_inode: 100_000 + i as u64,
            capture_timestamp_ms: None,
            gps_coords: None,
            resolved_location_name: Some("Kaziranga".to_string()),
            relative_path: None,
        };

        let pred = SpeciesPrediction {
            taxon_id: "grhhor1".to_string(),
            common_name: "Great Hornbill".to_string(),
            scientific_name: "Buceros bicornis".to_string(),
            folder_slug: "Buceros_bicornis_Great_Hornbill".to_string(),
            visual_prob: 0.98,
            geo_prior: 1.0,
            combined_score: 0.98,
        };

        let decision = BundleDecision {
            bundle_id: stem,
            burst_id: None,
            detection_confidence: 0.98,
            bbox_xyxy_norm: None,
            top_predictions: vec![pred.clone()],
            frame_confidence: 0.98,
            final_confidence: 0.98,
            classification: Classification::from_slug(&pred.folder_slug),
            routing_tier: RoutingTier::ConfirmedSpecies,
            is_user_override: false,
            review_state: Default::default(),
        };

        db.record_bundle(run_id, &bundle, &decision)
            .expect("record bundle in db");
    }

    let catalog_path = root.join(DEFAULT_CATALOG_FILENAME);

    // Measure standalone view rendering execution time
    let start = Instant::now();
    let render_args = RenderCatalogArgs {
        input: root.to_path_buf(),
        output_file: Some(catalog_path.clone()),
        trip_name: Some("Test Zero IO Catalog".to_string()),
        mode: None,
        no_thumbnails: false,
    };

    let rendered_path = render_catalog_standalone(&render_args)
        .expect("render_catalog_standalone must succeed with zero image I/O");
    let elapsed = start.elapsed();

    // Guardrails:
    // 1. Must succeed despite 100% of underlying RAW/image files being non-existent on disk
    assert!(
        rendered_path.exists(),
        "Catalog HTML must exist at output path"
    );
    let html = fs::read_to_string(&rendered_path).expect("read catalog HTML");
    assert!(
        html.contains("Great Hornbill"),
        "Catalog must contain projected species names"
    );
    assert!(
        html.contains("NONEXISTENT_STEM_0001"),
        "Catalog must contain projected bundle stems"
    );

    // 2. Performance SLA: 50 items rendered from SQLite state must execute in < 250ms (typically < 15ms)
    assert!(
        elapsed.as_millis() < 250,
        "Catalog rendering SLA violated: took {}ms (expected < 250ms)",
        elapsed.as_millis()
    );
}

#[test]
fn test_guardrail_source_code_view_rendering_never_imports_image_scanners() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let template_dir = manifest_dir.join("src/catalog/template");
    let mut content = String::new();
    for file in ["mod.rs", "markup.rs", "app.ts", "app.js", "styles.css"] {
        content.push_str(
            &fs::read_to_string(template_dir.join(file))
                .unwrap_or_else(|e| panic!("read catalog/template/{file}: {e}")),
        );
    }

    // Static source code guardrail:
    // Ensure catalog::template NEVER imports WalkDir, image::open, or filesystem scanners
    assert!(
        !content.contains("use walkdir::WalkDir;"),
        "catalog::template must never import WalkDir"
    );
    assert!(
        !content.contains("scan_input_tree"),
        "catalog::template must never call scan_input_tree"
    );
    assert!(
        !content.contains("image::open"),
        "catalog::template must never call image::open"
    );
}

#[test]
fn test_guardrail_detection_confidence_routing_floor() {
    use avicull::burst::{smooth_burst_consensus, ClassifiedBundleItem};
    use avicull::types::{ConfidenceMode, RoutingTier, SpeciesPrediction};

    // Construct a bundle with low detection confidence (e.g. 0.27, representing a weak detection on a statue/waterfall)
    // but high visual score (0.85, manufactured by top-5 normalization or prior)
    let pred = SpeciesPrediction {
        taxon_id: "goleag".to_string(),
        common_name: "Golden Eagle".to_string(),
        scientific_name: "Aquila chrysaetos".to_string(),
        folder_slug: "Golden_Eagle".to_string(),
        visual_prob: 0.85,
        geo_prior: 1.0,
        combined_score: 0.85,
    };

    let item_weak_det = ClassifiedBundleItem {
        bundle_id: "weak_det_bundle_001".to_string(),
        trip_folder: "test_trip".to_string(),
        capture_timestamp_ms: Some(1_000_000),
        embedding: vec![0.1; 512],
        detection_confidence: 0.27, // Low detection confidence!
        bbox_norm: None,
        top_predictions: vec![pred.clone()],
        posteriors: vec![("goleag".to_string(), 0.85)],
    };

    let item_marginal_det = ClassifiedBundleItem {
        bundle_id: "marginal_det_bundle_002".to_string(),
        trip_folder: "test_trip".to_string(),
        capture_timestamp_ms: Some(1_005_000),
        embedding: vec![0.1; 512],
        detection_confidence: 0.47, // Marginal detection confidence (< 0.50)
        bbox_norm: None,
        top_predictions: vec![pred.clone()],
        posteriors: vec![("goleag".to_string(), 0.85)],
    };

    let item_solid_det = ClassifiedBundleItem {
        bundle_id: "solid_det_bundle_003".to_string(),
        trip_folder: "test_trip".to_string(),
        capture_timestamp_ms: Some(1_010_000),
        embedding: vec![0.1; 512],
        detection_confidence: 0.88, // Solid bird detection
        bbox_norm: None,
        top_predictions: vec![pred],
        posteriors: vec![("goleag".to_string(), 0.85)],
    };

    let decisions = smooth_burst_consensus(
        &[item_weak_det, item_marginal_det, item_solid_det],
        3000,
        0.80,
        ConfidenceMode::PerFrame,
        0.65,
    );

    assert_eq!(decisions.len(), 3);

    // Guardrail Invariant 1: Weak detection (< 0.35) must be rejected to NoBirdDetected
    assert_eq!(
        decisions[0].routing_tier,
        RoutingTier::NoBirdDetected,
        "Weak detection (0.27) must be routed to NoBirdDetected, NEVER ConfirmedSpecies"
    );

    // Guardrail Invariant 2: Marginal detection (0.35..0.50) must be routed to NeedsReview
    assert_eq!(
        decisions[1].routing_tier,
        RoutingTier::NeedsReview,
        "Marginal detection (0.47) must be routed to NeedsReview, NEVER ConfirmedSpecies"
    );

    // Guardrail Invariant 3: Solid detection (>= 0.50) with high confidence is ConfirmedSpecies
    assert_eq!(
        decisions[2].routing_tier,
        RoutingTier::ConfirmedSpecies,
        "Solid detection (0.88) with high confidence must be ConfirmedSpecies"
    );
}

#[test]
fn test_guardrail_generic_architecture_no_personal_context_leaks() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files_to_check = [
        manifest_dir.join("src/burst.rs"),
        manifest_dir.join("src/classifier.rs"),
        manifest_dir.join("src/detector.rs"),
        manifest_dir.join("src/geo.rs"),
        manifest_dir.join("src/organizer/reconcile.rs"),
        manifest_dir.join("scripts/infer.py"),
    ];

    let banned_trip_strings = [
        "pictures_seattle",
        "Discovery park",
        "Wallace falls",
        "met museum",
        "Parents in Seattle",
    ];

    for file_path in &files_to_check {
        if file_path.exists() {
            let content = fs::read_to_string(file_path)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", file_path.display()));
            for banned in &banned_trip_strings {
                assert!(
                    !content.to_lowercase().contains(&banned.to_lowercase()),
                    "Personal context leak / ad-hoc bandaid detected in {}: found '{}'. Architecture must remain completely generic!",
                    file_path.display(),
                    banned
                );
            }
        }
    }
}

#[test]
fn test_guardrail_subdirectory_location_token_resolution() {
    use avicull::location::resolver::{apply_location_precedence_cached, ResolvedLocation};
    use avicull::types::{AssetBundle, LocationSource};
    use std::collections::HashMap;
    use std::path::PathBuf;

    let mut bundle = AssetBundle {
        bundle_id: "ny_bundle_001".to_string(),
        original_stem: "met_museum_21".to_string(),
        primary_image: PathBuf::from("US 2016/JPEGs/New York/processed/met museum-21.jpg"),
        trip_folder_name: "US 2016".to_string(),
        companion_images: Vec::new(),
        sidecar_files: Vec::new(),
        source_inode: 12345,
        capture_timestamp_ms: None,
        gps_coords: None,
        resolved_location_name: None,
        relative_path: Some(PathBuf::from(
            "US 2016/JPEGs/New York/processed/met museum-21.jpg",
        )),
    };

    let bundle_locations = HashMap::new();
    let mut directory_locations = HashMap::new();
    // Simulate user setting a broad default for the root trip folder "US 2016" -> Seattle
    directory_locations.insert(
        "US 2016".to_string(),
        ResolvedLocation {
            name: "Seattle".to_string(),
            region_code: "US-WA".to_string(),
            latitude: 47.6062,
            longitude: -122.3321,
            source: "TripFolderGazetteer".to_string(),
        },
    );

    apply_location_precedence_cached(&mut bundle, &bundle_locations, &directory_locations);

    // Invariant: The subfolder "New York" in the path must resolve to New York via the gazetteer,
    // NOT blindly inherit the parent trip folder's Seattle coordinates!
    let coords = bundle.gps_coords.expect("coords must be resolved");
    assert_eq!(
        coords.source,
        LocationSource::SubdirectoryGazetteer,
        "Subdirectory location must be SubdirectoryGazetteer"
    );
    assert_eq!(
        bundle.resolved_location_name.as_deref(),
        Some("New York"),
        "Subdirectory name must resolve to New York"
    );
    assert!((coords.latitude - 40.7128).abs() < 1.0);
    assert!((coords.longitude - (-74.0060)).abs() < 1.0);
}

#[test]
fn test_guardrail_catalog_command_builders_stay_modular_and_refresh_catalog() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let content = fs::read_to_string(manifest_dir.join("src/catalog/template/app.ts"))
        .expect("read catalog/template/app.ts");

    assert_eq!(
        content.matches("findAvicullCmd().trim()").count(),
        3,
        "findAvicullCmd().trim() must only be called in buildAvicullScriptBlock and generateBatchScriptContent"
    );
    assert_eq!(
        content.matches(r#"render-catalog --input ".""#).count(),
        1,
        "render-catalog --input \".\" must only be defined in renderCatalogRefreshBlock"
    );
    assert_eq!(
        content.matches("2>/dev/null || $AVICULL_CMD").count(),
        1,
        "avicull fallback invocation must only be defined in buildAvicullInvocation"
    );
    for fn_name in [
        "copyCurrentCommand",
        "copyLocationCommand",
        "copyBulkLocationCommands",
        "copyReclassifyCommand",
        "copyBatchScript",
    ] {
        assert!(
            content.contains(&format!("function {fn_name}(")),
            "Expected {fn_name} in template.rs"
        );
    }
    assert!(
        content.matches("copyCommandTextWithFeedback(").count() >= 5,
        "All command copy helpers must route through copyCommandTextWithFeedback"
    );
}

/// Recursively collects all `.rs` files under `dir`.
fn collect_rs_files_recursive(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let entries = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("failed to read directory {}: {e}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files_recursive(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

/// Scans test source lines for process-wide env mutations or direct writes to repo `fixtures/`.
fn find_hermeticity_violations(src: &str) -> Vec<(usize, String)> {
    const BANNED_ENV_PATTERNS: [&str; 4] = [
        concat!("std::env::", "set_var"),
        concat!("std::env::", "remove_var"),
        concat!("env::", "set_var"),
        concat!("env::", "remove_var"),
    ];
    const BANNED_FIXTURE_PATTERNS: [&str; 3] = [
        concat!(".join(\"", "fixtures"),
        concat!("Path::new(\"", "fixtures"),
        concat!("PathBuf::from(\"", "fixtures"),
    ];

    let mut violations = Vec::new();
    for (idx, raw_line) in src.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        if BANNED_ENV_PATTERNS.iter().any(|pat| trimmed.contains(pat)) {
            violations.push((
                idx + 1,
                "never mutate process-wide env (`set_var`/`remove_var`); use Command::env/env_remove in a subprocess instead.".to_string(),
            ));
        }
        if BANNED_FIXTURE_PATTERNS
            .iter()
            .any(|pat| trimmed.contains(pat))
        {
            violations.push((
                idx + 1,
                "never write directly to repo `fixtures/`; write to `tempfile::tempdir()` instead."
                    .to_string(),
            ));
        }
    }
    violations
}

#[test]
fn test_guardrail_test_suite_hermetic_isolation() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let suite_dir = manifest_dir.join("tests/test_suite");
    let mut rs_files = Vec::new();
    collect_rs_files_recursive(&suite_dir, &mut rs_files);

    for path in rs_files {
        let content = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        let violations = find_hermeticity_violations(&content);
        assert!(
            violations.is_empty(),
            "Test isolation violation(s) in {}: {violations:?}",
            path.display()
        );
    }
}

#[test]
fn test_guardrail_hermetic_isolation_catches_synthetic_violations() {
    let sample = [
        concat!("let _ = std::env::", "set_var(\"EBIRD_API_KEY\", \"abc\");"),
        concat!("let _ = env::", "remove_var(\"EBIRD_API_KEY\");"),
        concat!(
            "let _ = root.join(\"",
            "fixtures/test_taxa_catalog.html\");"
        ),
        concat!("let _ = Path::new(\"", "fixtures/foo.html\");"),
        concat!("let _ = PathBuf::from(\"", "fixtures\");"),
        "// Path::new(\"fixtures/comment_ignored.html\")",
    ]
    .join("\n");

    let violations = find_hermeticity_violations(&sample);
    let lines: Vec<usize> = violations.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, vec![1, 2, 3, 4, 5]);
}

#[test]
fn test_guardrail_test_suite_module_doc_headers() {
    // Every test_suite module must open with a `//!` doc header describing its
    // scope (Task 10 audit). Fails if a new module is added without one.
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let suite_dir = manifest_dir.join("tests/test_suite");
    let mut rs_files = Vec::new();
    collect_rs_files_recursive(&suite_dir, &mut rs_files);
    let mut missing = Vec::new();
    for path in &rs_files {
        if path.file_name().is_some_and(|n| n == "main.rs") {
            continue;
        }
        let content = fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        if !content.trim_start().starts_with("//!") {
            missing.push(path.display().to_string());
        }
    }
    assert!(
        missing.is_empty(),
        "test_suite modules missing `//!` doc header: {missing:?}"
    );
}

#[test]
fn test_guardrail_cargo_toml_strict_doc_lints() {
    // Task 10: missing_errors_doc / missing_panics_doc must be denied (not
    // allowed) once every pub Result fn carries an `# Errors` section.
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cargo_toml = fs::read_to_string(manifest_dir.join("Cargo.toml")).expect("read Cargo.toml");
    assert!(
        cargo_toml.contains("missing_errors_doc = \"deny\""),
        "Cargo.toml must deny missing_errors_doc"
    );
    assert!(
        cargo_toml.contains("missing_panics_doc = \"deny\""),
        "Cargo.toml must deny missing_panics_doc"
    );
}

#[test]
fn test_guardrail_snapshot_harness_requires_update_flag() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let snapshot_rs = manifest_dir.join("tests/test_suite/test_catalog_snapshot.rs");
    let content = fs::read_to_string(&snapshot_rs).expect("read test_catalog_snapshot.rs");
    assert!(
        !content.contains("!snapshot_path.exists() || std::env::var(\"UPDATE_SNAPSHOTS\")"),
        "test_catalog_snapshot.rs must fail loudly when a .snap file is missing unless UPDATE_SNAPSHOTS=1 is explicitly set"
    );
}

#[test]
fn test_guardrail_modularization_public_api_parity_with_main() {
    // PR #103 review: the modularization splits (db.rs -> db/, template.rs ->
    // template/, burst threshold parameterization) must preserve every public
    // API. This is a static check against the `main` versions captured in git
    // at test time when available; when git history is unavailable (shallow
    // export), it falls back to pinning the current modular surface.
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let checks: [(&str, &[&str]); 3] = [
        (
            "src/db.rs",
            &[
                "src/db/mod.rs",
                "src/db/bundles.rs",
                "src/db/embeddings.rs",
                "src/db/locations.rs",
                "src/db/operations.rs",
                "src/db/rollup.rs",
                "src/db/schema.rs",
                "src/db/search.rs",
            ],
        ),
        ("src/burst.rs", &["src/burst.rs"]),
        (
            "src/catalog/template.rs",
            &[
                "src/catalog/template/mod.rs",
                "src/catalog/template/markup.rs",
                "src/catalog/mod.rs",
            ],
        ),
    ];
    for (main_path, head_files) in checks {
        let mut head_src = String::new();
        for f in head_files {
            head_src.push_str(
                &fs::read_to_string(manifest_dir.join(f))
                    .unwrap_or_else(|e| panic!("read {f}: {e}")),
            );
        }
        let git_out = std::process::Command::new("git")
            .args(["show", &format!("main:{main_path}")])
            .current_dir(manifest_dir)
            .output();
        if let Ok(out) = git_out {
            if out.status.success() {
                let main_src = String::from_utf8_lossy(&out.stdout);
                for name in pub_fn_names(&main_src) {
                    assert!(
                        pub_fn_names(&head_src).contains(&name),
                        "{main_path} pub fn `{name}` missing after modularization split"
                    );
                }
                continue;
            }
        }
        // Fallback (no git history): the modular surface must be non-empty.
        assert!(
            !pub_fn_names(&head_src).is_empty(),
            "{main_path} modular replacement has no pub fns"
        );
    }
}

fn pub_fn_names(src: &str) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for line in src.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("pub fn ") {
            if let Some(word) = rest
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
            {
                if !word.is_empty() {
                    out.insert(word.to_string());
                }
            }
        } else if let Some(rest) = t.strip_prefix("pub async fn ") {
            if let Some(word) = rest
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
            {
                if !word.is_empty() {
                    out.insert(word.to_string());
                }
            }
        }
    }
    out
}

/// TS-parity guardrail (PR #103 follow-up): the shipped catalog client is
/// compiled from `app.ts` under strict tsc settings (noImplicitAny,
/// strictNullChecks, noUncheckedIndexedAccess). `any` must never creep back
/// in — the Rust mirror interfaces in app.ts (CatalogItem/CatalogPayload,
/// mirroring src/catalog/model.rs serde keys) are the type contract.
/// The compiled `app.js` is committed alongside app.ts; this test also
/// asserts the two stay in sync (same named-function surface).
fn ts_strip_literals_and_comments(src: &str) -> String {
    // Template/nesting/regex-aware scanner. A naive quote-pairing stripper
    // desyncs on this file (regex literals like /`/g and nested template
    // literals in species-deep-dive markup), silently blanking real code.
    // States: code (with ${} brace-depth stack) and template text.
    // Templates emit an empty `` pair but keep ${...} code; strings emit
    // an empty pair; regex literals emit /REGEX/; comments are dropped.
    let mut stripper = TsStripper {
        src,
        bytes: src.as_bytes(),
        out: String::with_capacity(src.len()),
        stack: vec![(TsCtx::Code, 0)],
        last_sig: '\0',
        last_word: String::new(),
        i: 0,
    };
    stripper.run();
    stripper.out
}

struct TsStripper<'a> {
    src: &'a str,
    bytes: &'a [u8],
    out: String,
    stack: Vec<(TsCtx, usize)>,
    last_sig: char,
    last_word: String,
    i: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum TsCtx {
    Code,
    Tmpl,
}

impl TsStripper<'_> {
    fn run(&mut self) {
        while self.i < self.bytes.len() {
            let (ctx, depth) = *self.stack.last().expect("stack");
            let c = self.bytes[self.i] as char;
            if ctx == TsCtx::Tmpl {
                self.step_template(c);
            } else if !self.step_code(c, depth) {
                self.emit_plain(c);
            }
        }
    }

    fn emit_plain(&mut self, c: char) {
        let ch_len = self.src[self.i..].chars().next().map_or(1, char::len_utf8);
        self.out.push_str(&self.src[self.i..self.i + ch_len]);
        if c.is_ascii_alphanumeric() || c == '_' || c == '$' {
            self.last_word.push(c);
        } else if !c.is_whitespace() {
            self.last_sig = c;
            self.last_word.clear();
        }
        self.i += ch_len;
    }

    fn reset(&mut self, sig: char) {
        self.last_sig = sig;
        self.last_word.clear();
    }

    fn step_template(&mut self, c: char) {
        if c == '\\' {
            self.i += 2;
            return;
        }
        if c == '`' {
            self.stack.pop();
            self.out.push_str("``");
            self.i += 1;
            self.reset('`');
            return;
        }
        if c == '$' && self.i + 1 < self.bytes.len() && self.bytes[self.i + 1] == b'{' {
            self.stack.push((TsCtx::Code, 1));
            self.out.push_str("${");
            self.i += 2;
            self.reset('{');
            return;
        }
        if c == '\n' {
            self.out.push('\n');
        }
        self.i += self.src[self.i..].chars().next().map_or(1, char::len_utf8);
    }

    fn regex_allowed(&self) -> bool {
        self.last_sig == '\0'
            || "(,=:[!&|?{};+-*%<>^~/".contains(self.last_sig)
            || matches!(
                self.last_word.as_str(),
                "return"
                    | "typeof"
                    | "case"
                    | "in"
                    | "of"
                    | "new"
                    | "delete"
                    | "void"
                    | "instanceof"
            )
    }

    fn skip_line_comment(&mut self) {
        self.i += 2;
        while self.i < self.bytes.len() && self.bytes[self.i] != b'\n' {
            self.i += 1;
        }
    }

    fn skip_block_comment(&mut self) {
        self.i += 2;
        while self.i + 1 < self.bytes.len()
            && !(self.bytes[self.i] == b'*' && self.bytes[self.i + 1] == b'/')
        {
            if self.bytes[self.i] == b'\n' {
                self.out.push('\n');
            }
            self.i += 1;
        }
        self.i += 2;
    }

    fn skip_regex_literal(&mut self) {
        self.i += 1;
        let mut in_class = false;
        let mut prev_backslash = false;
        while self.i < self.bytes.len() {
            let ch = self.bytes[self.i];
            self.i += 1;
            if prev_backslash {
                prev_backslash = false;
                continue;
            }
            if ch == b'\\' {
                prev_backslash = true;
                continue;
            }
            if ch == b'[' {
                in_class = true;
                continue;
            }
            if ch == b']' {
                in_class = false;
                continue;
            }
            if ch == b'\n' {
                break;
            }
            if ch == b'/' && !in_class {
                break;
            }
        }
        while self.i < self.bytes.len() && (self.bytes[self.i] as char).is_ascii_alphabetic() {
            self.i += 1;
        }
        self.out.push_str("/REGEX/");
        self.reset('/');
    }

    fn skip_quoted(&mut self, c: char) {
        let quote = self.bytes[self.i];
        self.i += 1;
        let mut prev_backslash = false;
        while self.i < self.bytes.len() {
            let ch = self.bytes[self.i];
            self.i += 1;
            if ch == b'\n' {
                self.out.push('\n');
            }
            if prev_backslash {
                prev_backslash = false;
                continue;
            }
            if ch == b'\\' {
                prev_backslash = true;
                continue;
            }
            if ch == quote {
                break;
            }
        }
        self.out.push(c);
        self.out.push(c);
        self.reset(c);
    }

    fn step_brace_close(&mut self, depth: usize) -> bool {
        if self.stack.len() <= 1 {
            return false;
        }
        let new_depth = depth.saturating_sub(1);
        if new_depth == 0 {
            self.stack.pop();
        } else if let Some(top) = self.stack.last_mut() {
            top.1 = new_depth;
        }
        self.out.push('}');
        self.i += 1;
        self.reset('}');
        true
    }

    fn step_code(&mut self, c: char, depth: usize) -> bool {
        if c == '/' && self.peek_is(b'/') {
            self.skip_line_comment();
            return true;
        }
        if c == '/' && self.peek_is(b'*') {
            self.skip_block_comment();
            return true;
        }
        if c == '/' && self.regex_allowed() {
            self.skip_regex_literal();
            return true;
        }
        if c == '"' || c == '\'' {
            self.skip_quoted(c);
            return true;
        }
        if c == '`' {
            self.stack.push((TsCtx::Tmpl, 0));
            self.i += 1;
            return true;
        }
        if c == '{' && self.stack.len() > 1 {
            if let Some(top) = self.stack.last_mut() {
                top.1 += 1;
            }
            self.out.push(c);
            self.i += 1;
            self.reset('{');
            return true;
        }
        if c == '}' {
            return self.step_brace_close(depth);
        }
        false
    }

    fn peek_is(&self, b: u8) -> bool {
        self.i + 1 < self.bytes.len() && self.bytes[self.i + 1] == b
    }
}

#[test]
fn test_guardrail_catalog_ts_strict_no_any_and_js_parity() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ts = fs::read_to_string(manifest_dir.join("src/catalog/template/app.ts"))
        .expect("read catalog/template/app.ts");
    let js = fs::read_to_string(manifest_dir.join("src/catalog/template/app.js"))
        .expect("read catalog/template/app.js");

    // No explicit `any` in the TS source. tsc noImplicitAny does not ban the
    // explicit spelling, so this gate is the only enforcement. It strips
    // line comments and string/template literals first (both can contain
    // `//` or the word "any" legitimately), then matches `any` as a type
    // token: after `:`/`as`/`<`/`,`/`(` (with optional space), before
    // `[]`/`,`/`)`/`;`/`>`/`|`/`}`/`=`/EOL. This catches `Record<string,any>`,
    // `x:any`, `Array< any >` etc. that spacing-sensitive substrings miss.
    let stripped = ts_strip_literals_and_comments(&ts);
    let any_re =
        regex::Regex::new(r"(?m)(?:^|\s|[:=<,(|&]|\bas\s+)(any)(?:\s*(?:\[\]|[,)\]>;|}]|=)|$)")
            .expect("any regex");
    if let Some(cap) = any_re.captures_iter(&stripped).next() {
        let whole = cap.get(0).expect("match").as_str();
        // Locate line number from byte offset.
        let start = cap.get(0).expect("match").start();
        let line_no = stripped[..start].matches('\n').count() + 1;
        panic!(
            "app.ts:{line_no} must not use explicit `any` (matched `{whole}`); use precise types"
        );
    }
    for directive in ["@ts-ignore", "@ts-nocheck", "@ts-expect-error"] {
        assert!(
            !stripped.contains(directive),
            "app.ts must not suppress type errors ({directive})"
        );
    }

    // Named-function parity between app.ts source and compiled app.js.
    let fn_names = |src: &str| -> std::collections::BTreeSet<String> {
        src.lines()
            .filter_map(|l| {
                let t = l.trim_start();
                t.strip_prefix("function ")
                    .and_then(|r| r.split('(').next())
                    .map(str::to_string)
            })
            .collect()
    };
    let (ts_fns, js_fns) = (fn_names(&ts), fn_names(&js));
    assert_eq!(
        ts_fns, js_fns,
        "app.ts and compiled app.js named-function surfaces diverged; recompile with `tsc -p src/catalog/template/tsconfig.json`"
    );
    assert!(!ts_fns.is_empty(), "app.ts must define named functions");

    // The curated-multi-taxa placeholder must survive compilation verbatim
    // (mod.rs textually replaces it at render time).
    assert!(
        ts.contains("curated_multi_taxa_json") && js.contains("curated_multi_taxa_json"),
        "curated_multi_taxa_json placeholder must exist in both app.ts and app.js"
    );

    // Strict mirror interfaces must stay present.
    for iface in [
        "interface CatalogItem",
        "interface CatalogPayload",
        "interface PayloadPrediction",
    ] {
        assert!(
            ts.contains(iface),
            "app.ts must define `{iface}` mirroring src/catalog/model.rs"
        );
    }
}
