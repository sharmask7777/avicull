use avicull::classifier::*;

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
