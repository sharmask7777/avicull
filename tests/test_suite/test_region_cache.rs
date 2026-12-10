use avicull::classifier::*;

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
