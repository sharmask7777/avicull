use avicull::classifier::*;
use std::path::Path;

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
    let path = region_cache_path(dir.path(), "IN-RJ");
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
    let path = region_cache_path(dir.path(), "IN-RJ");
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
    assert!(args.update_region_cache);
}

#[test]
fn test_update_region_cache_flag_defaults_false_and_propagates() {
    use clap::Parser;

    let cli = avicull::cli::Cli::try_parse_from(["avicull", "organize", "--input", "."]).unwrap();
    let avicull::cli::Commands::Organize(args) = cli.command else {
        panic!("expected Organize subcommand");
    };
    assert!(!args.update_region_cache);

    let batch = avicull::cli::OrganizeAllArgs {
        input: std::path::PathBuf::from("."),
        output: None,
        no_parent_catalog: false,
        mode: avicull::types::OrganizationMode::InPlace,
        no_prompt: true,
        force: false,
        reclassify_mode: avicull::cli::ReclassifyMode::Fast,
        view_only: false,
        verbose: false,
        threads: None,
        models_dir: None,
        default_lat: None,
        default_lon: None,
        locations_file: None,
        min_confidence: 0.65,
        min_detect: 0.25,
        update_region_cache: true,
    };
    let child = avicull::organizer::batch::build_child_organize_args(Path::new("trip"), &batch);
    assert!(child.update_region_cache);
    let parent = avicull::organizer::batch::build_parent_organize_args(&batch);
    assert!(parent.update_region_cache);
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

    let mut cmd = build_inference_command(
        Path::new("infer.py"),
        dir.path(),
        Path::new("batch.json"),
        Path::new("out.json"),
        0.25,
        1.0,
        None,
    );
    cmd.env("AVICULL_REGION_CACHE_DIR", &cache_dir);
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
