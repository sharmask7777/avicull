//! # Dynamic Regional Checklist Cache & iNaturalist Gateway Tests
//!
//! Validates scientific name normalization, dynamic region cache freshness/TTL,
//! gateway outage latching, representative GPS selection, and `--update-region-cache`.

use crate::common::{copy_models_fixture_to_temp, make_test_bundle, make_test_organize_args};
use avicull::classifier::*;
use avicull::classifier::{inat_gateway_open, inat_gateway_open_with, reset_inat_gateway};
use std::path::{Path, PathBuf};

#[test]
fn test_map_scientific_names_handles_subspecies_and_case() {
    let tax = vec![
        TaxonomyRecord {
            taxon_id: "mamm_chinkara1".into(),
            category: "Mammalia".into(),
            common_name: "Chinkara".into(),
            scientific_name: "Gazella bennettii".into(),
        },
        TaxonomyRecord {
            taxon_id: "mamm_tiger1".into(),
            category: "Mammalia".into(),
            common_name: "Bengal Tiger".into(),
            scientific_name: "Panthera tigris tigris".into(),
        },
    ];
    let got = map_scientific_names_to_taxon_ids(
        &[
            "gazella  BENNETTII".into(),
            "Panthera tigris".into(),
            "Bogus bogus".into(),
        ],
        &tax,
    );
    assert_eq!(
        got,
        vec!["mamm_chinkara1".to_string(), "mamm_tiger1".to_string()]
    );
}

#[test]
fn test_impala_not_returned_for_rajasthan_names() {
    let tax = load_embedded_taxonomy_records();
    let got = map_scientific_names_to_taxon_ids(&["Gazella bennettii".into()], &tax);
    assert!(got.contains(&"mamm_chinkara1".to_string()));
    assert!(!got.contains(&"mamm_impala1".to_string()));
}

#[test]
fn test_cache_fresh_within_ttl_and_stale_after() {
    let dir = tempfile::tempdir().unwrap();
    let path = region_cache_path(dir.path(), "IN-RJ").unwrap();
    let entry = RegionCacheEntry {
        region_code: "IN-RJ".into(),
        taxon_ids: vec!["crseag1".into()],
        source: "merged".into(),
        fetched_at_unix_secs: 1_000,
    };
    write_region_cache(&path, &entry).unwrap();
    assert!(is_region_cache_fresh(&path, 90 * 86400, 1_000 + 10));
    assert!(!is_region_cache_fresh(
        &path,
        90 * 86400,
        1_000 + 90 * 86400 + 1
    ));
    let loaded = load_cached_region(&path).unwrap();
    assert_eq!(loaded.taxon_ids, vec!["crseag1".to_string()]);
}

#[test]
fn test_corrupt_cache_is_missing_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = region_cache_path(dir.path(), "IN-RJ").unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"{not json").unwrap();
    assert!(load_cached_region(&path).is_none());
    assert!(!is_region_cache_fresh(&path, 90 * 86400, 2_000));
}

#[test]
fn test_parse_ebird_spplist() {
    assert_eq!(
        parse_ebird_spplist(r#"["crseag1","brakit1"]"#),
        vec!["brakit1".to_string(), "crseag1".to_string()]
    );
    assert_eq!(
        parse_ebird_spplist(r#"["crseag1","crseag1"]"#),
        vec!["crseag1".to_string()]
    );
    assert!(parse_ebird_spplist("not json").is_empty());
    assert!(parse_ebird_spplist("{}").is_empty());
}

#[test]
fn test_parse_inat_species_counts() {
    let body = r#"{"total_results":2,"results":[{"taxon":{"name":"Gazella bennettii"}},{"taxon":{"name":"Panthera tigris"}}]}"#;
    assert_eq!(
        parse_inat_species_counts(body),
        vec![
            "Gazella bennettii".to_string(),
            "Panthera tigris".to_string()
        ]
    );
    assert!(parse_inat_species_counts(r#"{"results":[{"taxon":{}},{"id":3}]}"#).is_empty());
    assert!(parse_inat_species_counts("not json").is_empty());
}

#[test]
fn test_fetch_failure_is_none_not_panic() {
    assert!(fetch_ebird_region_checklist("IN-RJ", "", 1).is_none());
}

#[test]
fn test_merge_prefers_static_when_fetch_empty() {
    let got = merge_region_sources(&["crseag1".into()], &[], &[]);
    assert_eq!(got, vec!["crseag1".to_string()]);
}

#[test]
fn test_merge_unions_bird_and_mammal_sources() {
    let got = merge_region_sources(
        &["crseag1".into()],
        &["brakit1".into()],
        &["mamm_chinkara1".into()],
    );
    assert_eq!(
        got,
        vec![
            "brakit1".to_string(),
            "crseag1".to_string(),
            "mamm_chinkara1".to_string()
        ]
    );
}

#[test]
fn test_static_echo_is_always_stale_for_ensure() {
    let entry =
        ensure_region_checklist("ZZ-QQ", 0.0, 0.0, Path::new("/nonexistent"), true, 0, None);
    assert_eq!(entry.source, "static");
    assert!(entry.taxon_ids.is_empty());
    assert!(!is_region_cache_fresh_ensure_static(Some(entry)));
}

#[test]
fn test_update_region_cache_flag_parses() {
    use clap::Parser;

    let cli = avicull::cli::Cli::try_parse_from([
        "avicull",
        "organize",
        "--input",
        ".",
        "--update-region-cache",
    ])
    .expect("--update-region-cache must parse");
    let avicull::cli::Commands::Organize(args) = cli.command else {
        panic!("expected Organize subcommand");
    };
    assert!(args.shared.update_region_cache);
}

#[test]
fn test_update_region_cache_flag_defaults_false_and_propagates() {
    use clap::Parser;

    let cli = avicull::cli::Cli::try_parse_from(["avicull", "organize", "--input", "."]).unwrap();
    let avicull::cli::Commands::Organize(args) = cli.command else {
        panic!("expected Organize subcommand");
    };
    assert!(!args.shared.update_region_cache);

    let mut batch = crate::common::make_test_organize_all_args(std::path::PathBuf::from("."), None);
    batch.shared.threads = None;
    batch.shared.update_region_cache = true;
    let child = avicull::organizer::batch::build_child_organize_args(Path::new("trip"), &batch);
    assert!(child.update_region_cache);
    let parent = avicull::organizer::batch::build_parent_organize_args(&batch);
    assert!(parent.update_region_cache);
}

fn write_region_entry(models_dir: &Path, region: &str, source: &str, age_secs: u64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    write_region_cache(
        &region_cache_path(models_dir, region).unwrap(),
        &RegionCacheEntry {
            region_code: region.into(),
            taxon_ids: vec!["crseag1".into()],
            source: source.into(),
            fetched_at_unix_secs: now.saturating_sub(age_secs),
        },
    )
    .unwrap();
}

#[test]
fn test_forced_refresh_returns_all_regions_from_cached_bundles() {
    use avicull::organizer::engine::{RegionCollection, TripRegionMap};

    let dir = tempfile::tempdir().unwrap();
    let bundle = |id: &str, folder: &str, gps: Option<(f64, f64)>| avicull::types::AssetBundle {
        bundle_id: id.into(),
        source_inode: 1,
        trip_folder_name: folder.into(),
        original_stem: id.into(),
        primary_image: PathBuf::from(format!("/in/{folder}/{id}.jpg")),
        companion_images: vec![],
        sidecar_files: vec![],
        capture_timestamp_ms: None,
        gps_coords: gps.map(|(latitude, longitude)| avicull::types::GpsCoordinate {
            latitude,
            longitude,
            source: avicull::types::LocationSource::ExifGps,
        }),
        resolved_location_name: None,
        relative_path: Some(PathBuf::from(format!("{folder}/{id}.jpg"))),
    };
    let all = [
        bundle("a", "TripOne", Some((26.9, 75.8))),
        bundle("b", "TripOne", None),
        bundle("c", "TripTwo", None),
        bundle("d", "TripTwo", None),
    ];
    let mut regions = TripRegionMap::new();
    regions.insert("c".into(), "IN-UT".into());
    regions.insert("d".into(), "IN-UT".into());
    // Forced refresh selects every bundle, including ones not being reclassified.
    let selected: Vec<&avicull::types::AssetBundle> = all.iter().collect();
    let collection = RegionCollection::collect(&selected, &regions);

    // Representative GPS is taken from the first bundle of the region; none -> 0,0 (iNat off).
    assert_eq!(collection.representatives.get("IN-UT"), Some(&(0.0, 0.0)));
    assert!(!collection.representatives.contains_key("IN-RJ"));
    // Siblings of a due trip folder are pulled in ahead of unrelated regions.
    assert_eq!(
        collection.sibling_regions(&["IN-UT".into()]),
        vec!["IN-UT".to_string()]
    );
    assert_eq!(
        collection.sibling_regions(&["IN-RJ".into()]),
        vec!["IN-RJ".to_string()]
    );

    // Forced refresh keeps every region even when everything is fresh and over the cap.
    let args = forced_args();
    for idx in 0..(avicull::classifier::REGION_FETCH_MAX_PER_RUN + 5) {
        write_region_entry(dir.path(), &format!("ZZ-{idx:02}"), "inat", 60);
    }
    let plan = collection.plan(dir.path(), &args);
    assert_eq!(plan, vec!["IN-UT".to_string()]);

    // Without force, fresh entries are kept but always fill up to the cap.
    let mut wide = TripRegionMap::new();
    let mut wide_bundles = Vec::new();
    for idx in 0..(avicull::classifier::REGION_FETCH_MAX_PER_RUN + 5) {
        let id = format!("w{idx}");
        wide_bundles.push(bundle(&id, "Wide", None));
        wide.insert(id, format!("ZZ-{idx:02}"));
    }
    let wide_refs: Vec<&avicull::types::AssetBundle> = wide_bundles.iter().collect();
    let wide_collection = RegionCollection::collect(&wide_refs, &wide);
    // Regions without any cache are due, yet the cap still bounds how many get fetched.
    // (the forced pass above re-read the shared fixture files, which the real E2E also writes.)
    let capped = wide_collection.plan(dir.path(), &default_args());
    assert_eq!(capped.len(), avicull::classifier::REGION_FETCH_MAX_PER_RUN);
}

fn default_args() -> avicull::types::OrganizeConfig {
    forced_args_with(false)
}

fn forced_args() -> avicull::types::OrganizeConfig {
    forced_args_with(true)
}

fn forced_args_with(update_region_cache: bool) -> avicull::types::OrganizeConfig {
    let mut args = make_test_organize_args(PathBuf::from("."), None, PathBuf::new());
    args.shared.update_region_cache = update_region_cache;
    (&args).into()
}

#[test]
fn test_inat_gateway_outage_latches_for_process() {
    reset_inat_gateway();
    assert!(!inat_gateway_open_with(false));
    // A later probe would succeed, but the latched outage keeps lookups off.
    assert!(!inat_gateway_open());
    reset_inat_gateway();
}

#[test]
fn test_build_inference_command_sets_region_cache_env() {
    use avicull::organizer::engine::build_inference_command;
    use std::ffi::OsStr;

    let dir = tempfile::tempdir().unwrap();
    let cache_dir = dir.path().join("region_cache");
    let cmd = build_inference_command(
        Path::new("infer.py"),
        dir.path(),
        Path::new("batch.json"),
        Path::new("out.json"),
        0.25,
        1.0,
        None,
    );
    assert!(
        !cmd.get_envs()
            .any(|(k, _)| k == OsStr::new("AVICULL_REGION_CACHE_DIR")),
        "unset cache dir must not export AVICULL_REGION_CACHE_DIR"
    );

    let cmd = build_inference_command(
        Path::new("infer.py"),
        dir.path(),
        Path::new("batch.json"),
        Path::new("out.json"),
        0.25,
        1.0,
        Some(&cache_dir),
    );
    assert_eq!(
        cmd.get_envs()
            .find(|(k, _)| *k == OsStr::new("AVICULL_REGION_CACHE_DIR"))
            .and_then(|(_, v)| v),
        Some(cache_dir.as_os_str())
    );
}

#[test]
fn test_ensure_offline_returns_static_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    // 0.0/0.0 disables the iNaturalist lookup; an empty explicit key disables eBird.
    let entry = ensure_region_checklist(
        "IN-RJ",
        0.0,
        0.0,
        dir.path(),
        true,
        REGION_CACHE_TTL_SECS,
        Some(""),
    );
    assert_eq!(entry.region_code, "IN-RJ");
    assert_eq!(entry.source, REGION_SOURCE_STATIC);
    assert!(!entry.taxon_ids.is_empty());
}

#[test]
fn test_representative_prefers_first_nonzero_gps() {
    use avicull::organizer::engine::{RegionCollection, TripRegionMap};

    let mk = |id: &str, gps: Option<(f64, f64)>| {
        let mut bundle = make_test_bundle(id, PathBuf::from(format!("/in/Trip/{id}.jpg")));
        bundle.gps_coords = gps.map(|(latitude, longitude)| avicull::types::GpsCoordinate {
            latitude,
            longitude,
            source: avicull::types::LocationSource::ExifGps,
        });
        bundle.relative_path = Some(PathBuf::from(format!("Trip/{id}.jpg")));
        bundle
    };
    let all = [
        mk("a", None),
        mk("b", Some((0.0, 0.0))),
        mk("c", Some((26.9, 75.8))),
        mk("d", Some((27.0, 76.0))),
    ];
    let mut regions = TripRegionMap::new();
    for id in ["a", "b", "c", "d"] {
        regions.insert(id.into(), "IN-RJ".into());
    }
    let selected: Vec<&avicull::types::AssetBundle> = all.iter().collect();
    let collection = RegionCollection::collect(&selected, &regions);
    assert_eq!(
        collection.representatives.get("IN-RJ"),
        Some(&(26.9, 75.8)),
        "first finite non-zero GPS must win over earlier (0,0)"
    );
}

#[test]
fn test_refresh_summary_counts() {
    let mut s = avicull::classifier::RegionRefreshSummary {
        over_cap: 2,
        ..Default::default()
    };
    s.record(avicull::classifier::RegionRefreshOutcome::Fetched);
    s.record(avicull::classifier::RegionRefreshOutcome::Failed);
    s.record(avicull::classifier::RegionRefreshOutcome::SkippedFresh);
    assert_eq!(
        s.line(),
        "region cache refresh: fetched=1 skipped-fresh=1 failed=1 over-cap=2"
    );
}

#[test]
fn test_ensure_outcome_offline_is_not_fetched() {
    let dir = tempfile::tempdir().unwrap();
    reset_inat_gateway();
    assert!(!inat_gateway_open_with(false));
    let (entry, outcome) = ensure_region_checklist_outcome(
        "ZZ-QQ",
        26.9,
        75.8,
        dir.path(),
        true,
        REGION_CACHE_TTL_SECS,
        Some(""),
    );
    assert_eq!(entry.source, REGION_SOURCE_STATIC);
    assert_eq!(
        outcome,
        avicull::classifier::RegionRefreshOutcome::Failed,
        "a closed iNaturalist gateway must surface as a source failure, not a fetch"
    );
    reset_inat_gateway();
}

#[test]
fn test_forced_region_refresh_bypasses_signature_early_return() {
    // Unchanged trip already organized: without the flag the signature check short-circuits, with
    // the flag the run must reach the region refresh and never re-run classification.
    let temp = tempfile::tempdir().unwrap();
    // Folder name resolves via the gazetteer to IN-RJ (26.0173, 76.5026), so the
    // forced refresh has a real region + GPS even though the fake JPEG has no EXIF.
    let input = temp.path().join("Trip");
    let child = input.join("Ranthambore");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::write(child.join("DSC_1.jpg"), b"fake_jpeg_payload").unwrap();

    // Hermetic: copy the fixture models dir to temp so no organize run (and no
    // region refresh) ever fetches into or rewrites the committed fixtures.
    // A stale synthetic region cache (old fetched_at, inat source) proves the forced refresh
    // actually ran on the cached trip: a skip would short-circuit on this stale-but-non-static
    // entry and never fetch, so only a real refresh can move it.
    let models_dir = copy_models_fixture_to_temp(temp.path());
    let cache_path = models_dir.join("region_cache").join("IN-RJ.json");
    std::fs::create_dir_all(cache_path.parent().unwrap()).unwrap();
    let stale_entry = RegionCacheEntry {
        region_code: "IN-RJ".into(),
        taxon_ids: vec!["stale_taxon1".into()],
        source: "inat".into(),
        fetched_at_unix_secs: 1_000,
    };
    write_region_cache(&cache_path, &stale_entry).unwrap();
    let before_bytes = std::fs::read_to_string(&cache_path).unwrap();

    let bin = Path::new(env!("CARGO_BIN_EXE_avicull"));
    let models_arg = models_dir.to_str().unwrap().to_string();
    let run = |extra: &[&str]| {
        let mut args = vec![
            "organize",
            "--input",
            input.to_str().unwrap(),
            "--models-dir",
            models_arg.as_str(),
            "--no-prompt",
        ];
        args.extend_from_slice(extra);
        std::process::Command::new(bin)
            .args(&args)
            .env_remove("EBIRD_API_KEY")
            .output()
            .expect("run organize")
    };
    assert!(run(&[]).status.success(), "initial organize");
    let db_path = avicull::resolve_manifest_db_path(None, Some(&input), None, None);
    let before = avicull::db::ManifestDb::open(&db_path)
        .unwrap()
        .get_latest_run_id()
        .unwrap()
        .unwrap_or_default();

    // A stale-but-non-static seed keeps the plain run short-circuiting on the signature while the
    // forced run still reaches the refresh; the helper re-seeds it so iNaturalist traffic from the
    // initial organize cannot leak into the assertion under test.
    let seed_stale = || write_region_cache(&cache_path, &stale_entry).unwrap();
    seed_stale();

    let plain = run(&[]);
    assert!(plain.status.success());
    assert!(
        String::from_utf8_lossy(&plain.stdout).contains("already up to date"),
        "unchanged trip must short-circuit without the flag"
    );

    seed_stale();
    let forced = run(&["--update-region-cache"]);
    assert!(forced.status.success());
    let stdout = String::from_utf8_lossy(&forced.stdout);
    assert!(
        !stdout.contains("(unchanged signature)"),
        "forced refresh must bypass the signature short-circuit, stdout: {stdout}"
    );
    assert!(
        !stdout.contains("Running detection and classification"),
        "cached bundles must not be reclassified, stdout: {stdout}"
    );
    let after = avicull::db::ManifestDb::open(&db_path)
        .unwrap()
        .get_latest_run_id()
        .unwrap()
        .unwrap_or_default();
    assert_eq!(
        before, after,
        "a forced region refresh alone must not start a new classification run"
    );
    assert!(
        stdout.contains("region cache refresh:"),
        "forced refresh must print the one-line summary, stdout: {stdout}"
    );
    // Hermeticity: reachability of iNaturalist is split on the summary line, the run's own report of
    // what the forced refresh did. A reachable network is a full success (`fetched=1`) that must
    // rewrite the file with a live source and a fresh `fetched_at` (no eBird key here, so `inat`); an unreachable one fails the
    // gateway (`failed=1`) and leaves the stale bytes + seed source untouched, because partial
    // failures are never pinned. `skipped-fresh` proves nothing (the seed is silently accepted) and
    // `over-cap` means no attempt, so both are rejected here.
    assert!(
        stdout.contains("fetched=1") || stdout.contains("failed=1"),
        "the stale seed must be refetched rather than skipped or capped, stdout: {stdout}"
    );
    let after_bytes = std::fs::read_to_string(&cache_path).unwrap_or_default();
    if stdout.contains("failed=1") {
        assert_eq!(
            after_bytes, before_bytes,
            "an unreachable source must leave the stale cache untouched, stdout: {stdout}"
        );
        assert!(
            after_bytes.contains("\"inat\""),
            "the stale seed source must survive a failed refresh, got: {after_bytes}"
        );
    } else {
        assert_ne!(
            after_bytes, before_bytes,
            "a successful forced refresh must rewrite the stale cache file, stdout: {stdout}"
        );
        let rewritten: RegionCacheEntry = serde_json::from_str(&after_bytes).unwrap();
        assert!(
            matches!(rewritten.source.as_str(), "inat" | "ebird+inat"),
            "a successful refresh must carry a live source, got: {after_bytes}"
        );
        assert!(
            rewritten.fetched_at_unix_secs > stale_entry.fetched_at_unix_secs,
            "a successful refresh must stamp a fresh fetched_at, got: {after_bytes}"
        );
    }
}

#[test]
fn test_sibling_regions_and_plan_use_region_codes_not_bundle_ids() {
    use avicull::organizer::RegionCollection;
    use avicull::types::OrganizeConfig;
    use std::collections::{BTreeMap, HashMap};

    let tmp = tempfile::tempdir().unwrap();
    let models_dir = tmp.path().join("models");
    std::fs::create_dir_all(&models_dir).unwrap();

    // Create >15 unrelated fresh regions plus 2 regions in the same trip: IN-RJ (due) and IN-UT (fresh).
    let mut regions_for = HashMap::new();
    let mut representatives = BTreeMap::new();
    regions_for.insert("b_rj_1".to_string(), "IN-RJ".to_string());
    representatives.insert("IN-RJ".to_string(), (26.9, 75.8));
    regions_for.insert("b_ut_1".to_string(), "IN-UT".to_string());
    representatives.insert("IN-UT".to_string(), (29.5, 79.6));

    // Write fresh cache for IN-UT and 16 unrelated regions.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let write_fresh = |code: &str| {
        let p = avicull::classifier::region_cache_path(&models_dir, code).unwrap();
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let entry = serde_json::json!({
            "region_code": code,
            "source": "inat",
            "fetched_at_unix_secs": now,
            "species": ["Coppersmith Barbet"]
        });
        std::fs::write(p, entry.to_string()).unwrap();
    };
    write_fresh("IN-UT");
    for i in 0..16 {
        let code = format!("US-S{:02}", i);
        regions_for.insert(format!("b_us_{i}"), code.clone());
        representatives.insert(code.clone(), (37.0 + i as f64 * 0.1, -122.0));
        write_fresh(&code);
    }

    let collection = RegionCollection {
        regions_for: &regions_for,
        representatives,
    };

    let siblings = collection.sibling_regions(&["IN-RJ".to_string()]);
    assert!(
        !siblings.iter().any(|r| r.starts_with("b_")),
        "sibling_regions must never return bundle_ids as region codes, got: {siblings:?}"
    );
    assert!(
        siblings.contains(&"IN-RJ".to_string()),
        "seed region IN-RJ must be in sibling_regions: {siblings:?}"
    );

    let cfg = OrganizeConfig {
        update_region_cache: false,
        ..Default::default()
    };
    let planned = collection.plan(&models_dir, &cfg);
    assert!(
        !planned.iter().any(|r| r.starts_with("b_")),
        "plan must never contain bundle_ids, got: {planned:?}"
    );
    assert!(
        planned.contains(&"IN-RJ".to_string()),
        "due region IN-RJ must be planned: {planned:?}"
    );
}
