fn main() {
    let root = std::path::Path::new(".");

    // Should fire: the chain never prunes with `.filter_entry`.
    let entries = walkdir::WalkDir::new(root).into_iter().filter_map(Result::ok);
    for entry in entries {
        println!("{:?}", entry.path());
    }

    // Should not fire: pruned before the iterator is consumed.
    let filtered = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.file_name() != "avicull_catalog_files")
        .filter_map(Result::ok);
    for entry in filtered {
        println!("{:?}", entry.path());
    }

    // Should not fire: the chain is pruned even though it spans several lines
    // and is consumed by an inline `for` head.
    for entry in walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.file_name() != "birds_hierarchy")
        .filter_map(Result::ok)
    {
        println!("{:?}", entry.path());
    }

    // Should not fire: `filter_entry` is the first call on the iterator.
    let pruned_first = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.file_name() != "@eaDir")
        .filter_map(Result::ok);
    for entry in pruned_first {
        println!("{:?}", entry.path());
    }
}
