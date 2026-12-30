//! Tests for standalone inference runner resolution and embedded assets extraction.

use avicull::classifier::{
    resolve_build_taxonomy_script, resolve_build_taxonomy_script_in, resolve_inference_script,
    resolve_inference_script_in, resolve_script_cache_dir_from, sync_regional_checklists,
    EMBEDDED_BUILD_TAXONOMY_SCRIPT, EMBEDDED_INFERENCE_SCRIPT, EMBEDDED_REGIONAL_CHECKLISTS_JSON,
};
use std::fs;
use tempfile::tempdir;

#[test]
fn test_embedded_assets_are_non_empty_and_valid() {
    assert!(
        !EMBEDDED_INFERENCE_SCRIPT.trim().is_empty(),
        "Embedded infer.py must not be empty"
    );
    assert!(
        EMBEDDED_INFERENCE_SCRIPT.contains("class DetectionBox")
            || EMBEDDED_INFERENCE_SCRIPT.contains("BioCLIP")
            || EMBEDDED_INFERENCE_SCRIPT.contains("def main"),
        "Embedded infer.py should contain python inference definitions"
    );
    assert!(
        EMBEDDED_INFERENCE_SCRIPT.contains("HF_HUB_OFFLINE"),
        "Embedded infer.py must enforce HF_HUB_OFFLINE to guarantee local execution"
    );
    assert!(
        EMBEDDED_INFERENCE_SCRIPT.contains("HF_HUB_VERBOSITY"),
        "Embedded infer.py must configure HF_HUB_VERBOSITY to silence hub warnings"
    );

    assert!(
        !EMBEDDED_REGIONAL_CHECKLISTS_JSON.trim().is_empty(),
        "Embedded regional_checklists.json must not be empty"
    );
    let parsed: serde_json::Value = serde_json::from_str(EMBEDDED_REGIONAL_CHECKLISTS_JSON)
        .expect("Embedded regional_checklists.json must be valid JSON");
    assert!(
        parsed.is_object(),
        "regional_checklists.json must deserialize to a JSON object"
    );
}

#[test]
fn test_resolve_inference_script_from_cwd() {
    let cwd_dir = tempdir().expect("Failed to create cwd tempdir");
    let cache_dir = tempdir().expect("Failed to create cache tempdir");

    let scripts_dir = cwd_dir.path().join("scripts");
    fs::create_dir_all(&scripts_dir).expect("Failed to create scripts dir");
    let local_infer = scripts_dir.join("infer.py");
    fs::write(&local_infer, "# local dev infer.py").expect("Failed to write dummy infer.py");

    let resolved = resolve_inference_script_in(cwd_dir.path(), None, cache_dir.path())
        .expect("Should resolve from cwd");
    assert_eq!(resolved, local_infer);
    assert_eq!(
        fs::read_to_string(&resolved).expect("read file"),
        "# local dev infer.py"
    );
}

#[test]
fn test_resolve_inference_script_from_exe_dir() {
    let cwd_dir = tempdir().expect("Failed to create cwd tempdir");
    let exe_dir = tempdir().expect("Failed to create exe tempdir");
    let cache_dir = tempdir().expect("Failed to create cache tempdir");

    let exe_scripts_dir = exe_dir.path().join("scripts");
    fs::create_dir_all(&exe_scripts_dir).expect("Failed to create exe scripts dir");
    let exe_infer = exe_scripts_dir.join("infer.py");
    fs::write(&exe_infer, "# exe next-to-binary infer.py").expect("Failed to write exe infer.py");

    let resolved =
        resolve_inference_script_in(cwd_dir.path(), Some(exe_dir.path()), cache_dir.path())
            .expect("Should resolve from exe_dir");
    assert_eq!(resolved, exe_infer);
    assert_eq!(
        fs::read_to_string(&resolved).expect("read file"),
        "# exe next-to-binary infer.py"
    );
}

#[test]
fn test_resolve_inference_script_extracts_to_cache_when_missing() {
    let cwd_dir = tempdir().expect("Failed to create cwd tempdir");
    let cache_dir = tempdir().expect("Failed to create cache tempdir");

    let target_cache_infer = cache_dir.path().join("infer.py");
    assert!(
        !target_cache_infer.exists(),
        "Target cache script should not exist initially"
    );

    let resolved = resolve_inference_script_in(cwd_dir.path(), None, cache_dir.path())
        .expect("Should extract and resolve from cache");

    assert_eq!(resolved, target_cache_infer);
    assert!(resolved.is_file(), "Resolved path must be an existing file");

    let content = fs::read_to_string(&resolved).expect("Failed to read extracted script");
    assert_eq!(
        content, EMBEDDED_INFERENCE_SCRIPT,
        "Extracted script must match embedded payload exactly"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::metadata(&resolved)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(
            perms & 0o111,
            0o111,
            "Extracted script should have executable permissions (0o755)"
        );
    }
}

#[test]
fn test_resolve_inference_script_updates_stale_cache_when_hash_differs() {
    let cwd_dir = tempdir().expect("Failed to create cwd tempdir");
    let cache_dir = tempdir().expect("Failed to create cache tempdir");

    let target_cache_infer = cache_dir.path().join("infer.py");
    fs::write(&target_cache_infer, "# stale outdated code")
        .expect("Failed to write stale infer.py");

    let resolved = resolve_inference_script_in(cwd_dir.path(), None, cache_dir.path())
        .expect("Should update stale script in cache");

    assert_eq!(resolved, target_cache_infer);
    let updated_content =
        fs::read_to_string(&resolved).expect("Failed to read updated cache script");
    assert_eq!(
        updated_content, EMBEDDED_INFERENCE_SCRIPT,
        "Stale script must be updated to match embedded content"
    );
}

#[test]
fn test_resolve_inference_script_preserves_valid_cache() {
    let cwd_dir = tempdir().expect("Failed to create cwd tempdir");
    let cache_dir = tempdir().expect("Failed to create cache tempdir");

    let target_cache_infer = cache_dir.path().join("infer.py");
    fs::write(&target_cache_infer, EMBEDDED_INFERENCE_SCRIPT)
        .expect("Failed to write matching infer.py");

    let resolved = resolve_inference_script_in(cwd_dir.path(), None, cache_dir.path())
        .expect("Should resolve valid cache script");

    assert_eq!(resolved, target_cache_infer);
    let content = fs::read_to_string(&resolved).expect("Failed to read cache script");
    assert_eq!(content, EMBEDDED_INFERENCE_SCRIPT);
}

#[test]
fn test_sync_regional_checklists_extracts_when_missing() {
    let models_dir = tempdir().expect("Failed to create models tempdir");
    let checklist_file = models_dir.path().join("regional_checklists.json");
    assert!(!checklist_file.exists());

    let synced =
        sync_regional_checklists(models_dir.path()).expect("Should extract regional checklists");
    assert_eq!(synced, checklist_file);
    assert!(checklist_file.is_file());

    let content = fs::read_to_string(&checklist_file).expect("Failed to read extracted checklists");
    assert_eq!(content, EMBEDDED_REGIONAL_CHECKLISTS_JSON);
}

#[test]
fn test_sync_regional_checklists_overwrites_empty_file() {
    let models_dir = tempdir().expect("Failed to create models tempdir");
    let checklist_file = models_dir.path().join("regional_checklists.json");
    fs::write(&checklist_file, "").expect("Failed to write empty checklists file");

    let synced = sync_regional_checklists(models_dir.path())
        .expect("Should overwrite empty regional checklists");
    assert_eq!(synced, checklist_file);
    let content = fs::read_to_string(&checklist_file).expect("Failed to read checklists");
    assert_eq!(content, EMBEDDED_REGIONAL_CHECKLISTS_JSON);
}

#[test]
fn test_sync_regional_checklists_preserves_existing_custom_content() {
    let models_dir = tempdir().expect("Failed to create models tempdir");
    let checklist_file = models_dir.path().join("regional_checklists.json");
    fs::write(&checklist_file, r#"{"TEST-REG": ["custom_taxon"]}"#)
        .expect("Failed to write custom checklists file");

    let synced = sync_regional_checklists(models_dir.path())
        .expect("Should preserve valid existing checklists");
    assert_eq!(synced, checklist_file);
    let content = fs::read_to_string(&checklist_file).expect("Failed to read checklists");
    assert_eq!(content, r#"{"TEST-REG": ["custom_taxon"]}"#);
}

#[test]
fn test_resolve_inference_script_live() {
    let resolved = resolve_inference_script().expect("resolve_inference_script should succeed");
    assert!(
        resolved.is_file(),
        "Live resolved inference script must exist as a file"
    );
    let content = fs::read_to_string(&resolved).expect("Must read resolved script");
    assert!(!content.trim().is_empty());
}

#[test]
fn test_build_inference_command_offline_invariants() {
    use avicull::organizer::engine::build_inference_command;
    use std::path::Path;

    let infer_script = Path::new("/path/to/infer.py");
    let models_dir = Path::new("/path/to/models");
    let batch_file = Path::new("/path/to/batch.json");
    let output_file = Path::new("/path/to/output.json");

    let cmd = build_inference_command(
        infer_script,
        models_dir,
        batch_file,
        output_file,
        0.25,
        0.5,
        None,
    );

    assert_eq!(cmd.get_program(), "uv");

    let envs: std::collections::HashMap<_, _> = cmd
        .get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().to_string(),
                v.map(|s| s.to_string_lossy().to_string()),
            )
        })
        .collect();

    assert_eq!(
        envs.get("HF_HUB_OFFLINE"),
        Some(&Some("1".to_string())),
        "HF_HUB_OFFLINE must be set to 1 for offline inference"
    );
    assert_eq!(
        envs.get("HF_HUB_VERBOSITY"),
        Some(&Some("error".to_string())),
        "HF_HUB_VERBOSITY must be set to error"
    );
    assert_eq!(
        envs.get("TRANSFORMERS_OFFLINE"),
        Some(&Some("1".to_string())),
        "TRANSFORMERS_OFFLINE must be set to 1"
    );
    assert_eq!(
        envs.get("TRANSFORMERS_VERBOSITY"),
        Some(&Some("error".to_string())),
        "TRANSFORMERS_VERBOSITY must be set to error"
    );
    assert_eq!(
        envs.get("HF_HUB_DISABLE_SYMLINKS_WARNING"),
        Some(&Some("1".to_string())),
        "HF_HUB_DISABLE_SYMLINKS_WARNING must be set to 1"
    );
}

#[test]
fn test_embedded_build_taxonomy_script_is_non_empty_and_valid() {
    assert!(
        !EMBEDDED_BUILD_TAXONOMY_SCRIPT.trim().is_empty(),
        "Embedded build_taxonomy_embeddings.py must not be empty"
    );
    assert!(
        EMBEDDED_BUILD_TAXONOMY_SCRIPT.contains("def build_taxonomy_pipeline")
            && EMBEDDED_BUILD_TAXONOMY_SCRIPT.contains("def main"),
        "Embedded build_taxonomy_embeddings.py should contain pipeline definitions"
    );
}

#[test]
fn test_resolve_build_taxonomy_script_from_cwd() {
    let cwd_dir = tempdir().expect("Failed to create cwd tempdir");
    let cache_dir = tempdir().expect("Failed to create cache tempdir");

    let scripts_dir = cwd_dir.path().join("scripts");
    fs::create_dir_all(&scripts_dir).expect("Failed to create scripts dir");
    let local_script = scripts_dir.join("build_taxonomy_embeddings.py");
    fs::write(&local_script, "# local dev build_taxonomy_embeddings.py")
        .expect("Failed to write dummy script");

    let resolved = resolve_build_taxonomy_script_in(cwd_dir.path(), None, cache_dir.path())
        .expect("Should resolve from cwd");
    assert_eq!(resolved, local_script);
}

#[test]
fn test_resolve_build_taxonomy_script_from_exe_dir() {
    let cwd_dir = tempdir().expect("Failed to create cwd tempdir");
    let exe_dir = tempdir().expect("Failed to create exe tempdir");
    let cache_dir = tempdir().expect("Failed to create cache tempdir");

    let exe_scripts_dir = exe_dir.path().join("scripts");
    fs::create_dir_all(&exe_scripts_dir).expect("Failed to create exe scripts dir");
    let exe_script = exe_scripts_dir.join("build_taxonomy_embeddings.py");
    fs::write(
        &exe_script,
        "# exe next-to-binary build_taxonomy_embeddings.py",
    )
    .expect("Failed to write exe script");

    let resolved =
        resolve_build_taxonomy_script_in(cwd_dir.path(), Some(exe_dir.path()), cache_dir.path())
            .expect("Should resolve from exe_dir");
    assert_eq!(resolved, exe_script);
}

#[test]
fn test_resolve_build_taxonomy_script_extracts_and_updates_cache() {
    let cwd_dir = tempdir().expect("Failed to create cwd tempdir");
    let cache_dir = tempdir().expect("Failed to create cache tempdir");

    let target_cache_script = cache_dir.path().join("build_taxonomy_embeddings.py");
    assert!(!target_cache_script.exists());

    let resolved = resolve_build_taxonomy_script_in(cwd_dir.path(), None, cache_dir.path())
        .expect("Should extract build_taxonomy_embeddings.py to cache");
    assert_eq!(resolved, target_cache_script);
    assert!(resolved.is_file());
    assert_eq!(
        fs::read_to_string(&resolved).expect("read extracted script"),
        EMBEDDED_BUILD_TAXONOMY_SCRIPT
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::metadata(&resolved)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(perms & 0o111, 0o111);
    }

    fs::write(&target_cache_script, "# stale script").expect("write stale script");
    let updated = resolve_build_taxonomy_script_in(cwd_dir.path(), None, cache_dir.path())
        .expect("Should overwrite stale script");
    assert_eq!(
        fs::read_to_string(&updated).expect("read updated script"),
        EMBEDDED_BUILD_TAXONOMY_SCRIPT
    );
}

#[test]
fn test_resolve_build_taxonomy_script_live() {
    let resolved =
        resolve_build_taxonomy_script().expect("resolve_build_taxonomy_script should succeed");
    assert!(resolved.is_file());
}

#[test]
fn test_build_taxonomy_embeddings_command_uses_resolved_script_path() {
    use avicull::organizer::engine::build_taxonomy_embeddings_command;
    use std::path::Path;

    let script_path = Path::new("/tmp/custom_cache/scripts/build_taxonomy_embeddings.py");
    let models_dir = Path::new("/tmp/custom_cache/models");

    let cmd = build_taxonomy_embeddings_command(script_path, models_dir);
    assert_eq!(cmd.get_program(), "uv");

    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().to_string())
        .collect();
    assert_eq!(
        args,
        vec![
            "run",
            "--with",
            "torch,open-clip-torch,safetensors,ultralytics",
            "python3",
            "/tmp/custom_cache/scripts/build_taxonomy_embeddings.py",
            "/tmp/custom_cache/models",
        ]
    );
}

#[test]
fn test_models_update_outside_repo_resolves_embedded_script() {
    use std::process::Command;

    let temp_cwd = tempdir().expect("create temp cwd");
    let temp_cache = tempdir().expect("create temp cache");
    let temp_models = tempdir().expect("create temp models");
    let temp_bin = tempdir().expect("create temp bin");
    let args_log = temp_cwd.path().join("uv_args.txt");

    let uv_shim = temp_bin.path().join("uv");
    let shim_script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\nexit 0\n",
        args_log.display()
    );
    fs::write(&uv_shim, shim_script).expect("write uv shim");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&uv_shim, fs::Permissions::from_mode(0o755)).expect("chmod uv shim");
    }

    let existing_path = std::env::var("PATH").unwrap_or_default();
    let combined_path = format!("{}:{existing_path}", temp_bin.path().display());

    let output = Command::new(env!("CARGO_BIN_EXE_avicull"))
        .current_dir(temp_cwd.path())
        .env("AVICULL_CACHE_DIR", temp_cache.path())
        .env("PATH", combined_path)
        .args([
            "models",
            "update",
            "--cache-dir",
            temp_models
                .path()
                .to_str()
                .expect("models path should be valid utf-8"),
        ])
        .output()
        .expect("execute avicull models update");

    assert!(
        output.status.success(),
        "avicull models update should succeed outside repo; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let logged = fs::read_to_string(&args_log).expect("uv shim should have been invoked");
    let lines: Vec<&str> = logged.lines().collect();
    let expected_script = temp_cache
        .path()
        .join("scripts")
        .join("build_taxonomy_embeddings.py");
    assert!(
        expected_script.is_file(),
        "Expected extracted script at {}",
        expected_script.display()
    );
    assert!(
        lines.contains(&expected_script.to_str().expect("utf8 path")),
        "uv should receive extracted script path {}, got args: {lines:?}",
        expected_script.display()
    );
    assert!(
        temp_models
            .path()
            .join("regional_checklists.json")
            .is_file(),
        "models update should sync regional_checklists.json into cache_dir"
    );
    let extracted_curated = temp_cache
        .path()
        .join("scripts")
        .join("curated_multi_taxa.json");
    assert!(
        extracted_curated.is_file(),
        "models update should extract curated_multi_taxa.json alongside build_taxonomy_embeddings.py"
    );
    assert_eq!(
        fs::read_to_string(&extracted_curated).expect("read extracted curated_multi_taxa.json"),
        avicull::types::CURATED_MULTI_TAXA_JSON
    );
}

#[test]
fn test_resolve_script_cache_dir_ignores_empty_env_values() {
    use std::path::PathBuf;

    assert_eq!(
        resolve_script_cache_dir_from(Some(""), Some("/Users/example")),
        PathBuf::from("/Users/example/.cache/avicull/scripts")
    );
    assert_eq!(
        resolve_script_cache_dir_from(Some(""), Some("")),
        std::env::temp_dir().join("avicull/scripts")
    );
    assert_eq!(
        resolve_script_cache_dir_from(Some("/custom/cache"), Some("/Users/example")),
        PathBuf::from("/custom/cache/scripts")
    );
}

#[test]
fn test_resolve_embedded_script_extracts_shared_helper() {
    let dir = tempfile::tempdir().unwrap();
    let empty_cwd = dir.path().join("empty_cwd");
    let cache_dir = dir.path().join("cache");
    std::fs::create_dir_all(&empty_cwd).unwrap();

    let infer_path = resolve_inference_script_in(&empty_cwd, None, &cache_dir).unwrap();
    assert_eq!(infer_path, cache_dir.join("infer.py"));
    assert!(
        cache_dir.join("_shared.py").is_file(),
        "_shared.py must be extracted alongside infer.py"
    );
}

#[test]
fn test_resolve_build_taxonomy_script_extracts_curated_multi_taxa_and_runs_standalone() {
    use std::process::Command;

    let dir = tempfile::tempdir().unwrap();
    let empty_cwd = dir.path().join("empty_cwd");
    let cache_dir = dir.path().join("cache").join("scripts");
    std::fs::create_dir_all(&empty_cwd).unwrap();

    let script_path = resolve_build_taxonomy_script_in(&empty_cwd, None, &cache_dir).unwrap();
    assert_eq!(script_path, cache_dir.join("build_taxonomy_embeddings.py"));
    assert!(
        cache_dir.join("_shared.py").is_file(),
        "_shared.py must be extracted alongside build_taxonomy_embeddings.py"
    );

    let curated_path = cache_dir.join("curated_multi_taxa.json");
    assert!(
        curated_path.is_file(),
        "curated_multi_taxa.json must be extracted alongside build_taxonomy_embeddings.py"
    );
    assert_eq!(
        fs::read_to_string(&curated_path).expect("read extracted curated_multi_taxa.json"),
        avicull::types::CURATED_MULTI_TAXA_JSON
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::metadata(&curated_path)
            .expect("curated_multi_taxa.json metadata")
            .permissions()
            .mode();
        assert_eq!(perms & 0o777, 0o644);
    }

    fs::write(&curated_path, "[]").expect("write stale curated_multi_taxa.json");
    resolve_build_taxonomy_script_in(&empty_cwd, None, &cache_dir).unwrap();
    assert_eq!(
        fs::read_to_string(&curated_path).expect("read refreshed curated_multi_taxa.json"),
        avicull::types::CURATED_MULTI_TAXA_JSON
    );

    let output = Command::new("python3")
        .current_dir(&empty_cwd)
        .args([
            "-c",
            "import importlib.util, sys; \
             s = sys.argv[1]; \
             sys.path.insert(0, sys.argv[2]); \
             spec = importlib.util.spec_from_file_location('bte', s); \
             mod = importlib.util.module_from_spec(spec); \
             sys.modules['bte'] = mod; \
             spec.loader.exec_module(mod); \
             entries = mod.load_curated_non_avian_taxa(); \
             assert len(entries) >= 10, len(entries)",
            script_path.to_str().expect("utf8 script path"),
            cache_dir.to_str().expect("utf8 cache dir"),
        ])
        .output()
        .expect("execute python3 on extracted build_taxonomy_embeddings.py");

    assert!(
        output.status.success(),
        "extracted build_taxonomy_embeddings.py must load curated taxa standalone; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
