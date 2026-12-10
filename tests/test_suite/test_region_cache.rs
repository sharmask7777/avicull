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
fn test_ensure_offline_returns_static_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let entry = ensure_region_checklist(
        "IN-RJ",
        0.0,
        0.0,
        dir.path(),
        true,
        REGION_CACHE_TTL_SECS,
        None,
    );
    assert_eq!(entry.region_code, "IN-RJ");
    let static_ids: Vec<String> = EMBEDDED_REGIONAL_CHECKLISTS["IN-RJ"]
        .iter()
        .cloned()
        .collect();
    assert_eq!(entry.taxon_ids.len(), static_ids.len());
    assert!(entry.taxon_ids.contains(&"paisto1".to_string()));
    assert!(!entry.taxon_ids.is_empty());
}
