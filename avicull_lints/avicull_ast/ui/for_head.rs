fn main() {
    let root = std::path::Path::new(".");

    // Should fire: the chain is consumed by a `for` head and never prunes.
    for entry in walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(Result::ok)
    {
        println!("{:?}", entry.path());
    }

    // Should not fire: the inline `for` head's chain prunes.
    for entry in walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.file_name() != "birds_hierarchy")
        .filter_map(Result::ok)
    {
        println!("{:?}", entry.path());
    }
}
