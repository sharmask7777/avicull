use avicull::catalog::{
    generate_html_catalog, CatalogItem, CatalogPayload, DEFAULT_CATALOG_FILENAME,
};
use avicull::cli::{OrganizeAllArgs, OrganizeArgs, ReclassifyMode, RenderCatalogArgs};
use avicull::organizer::{render_catalog_standalone, run_organize, run_organize_all};
use avicull::types::{AssetCategory, OrganizationMode, RoutingTier, SpeciesPrediction};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::tempdir;

fn write_valid_jpeg(path: &Path) {
    let img = image::RgbImage::from_pixel(16, 16, image::Rgb([120, 160, 200]));
    img.save_with_format(path, image::ImageFormat::Jpeg)
        .expect("write valid test jpeg");
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create dst dir");
    for entry in fs::read_dir(src).expect("read src dir") {
        let entry = entry.expect("dir entry");
        let ty = entry.file_type().expect("file type");
        let dst_path = dst.join(entry.file_name());
        if ty.is_symlink() {
            let target = fs::read_link(entry.path()).expect("read symlink");
            std::os::unix::fs::symlink(target, dst_path).expect("recreate symlink");
        } else if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst_path);
        } else {
            fs::copy(entry.path(), dst_path).expect("copy file");
        }
    }
}

fn extract_catalog_payload(html_path: &Path) -> CatalogPayload {
    let html = fs::read_to_string(html_path).expect("read catalog html");
    let start_marker = r#"<script id="catalog-data" type="application/json">"#;
    let start_idx = html
        .find(start_marker)
        .expect("catalog-data script tag missing")
        + start_marker.len();
    let end_idx = html[start_idx..]
        .find("</script>")
        .expect("closing script tag missing")
        + start_idx;
    serde_json::from_str(html[start_idx..end_idx].trim()).expect("parse CatalogPayload JSON")
}

fn make_organize_args(
    input: PathBuf,
    output: Option<PathBuf>,
    mode: OrganizationMode,
    no_models_dir: PathBuf,
) -> OrganizeArgs {
    OrganizeArgs {
        input,
        output,
        dry_run: false,
        force: false,
        reclassify: false,
        reclassify_mode: ReclassifyMode::Fast,
        view_only: false,
        min_confidence: 0.65,
        min_detect: 0.25,
        burst_window_ms: 3000,
        confidence_mode: "burst-consensus".to_string(),
        mode,
        geo_prior_weight: 1.0,
        locations_file: None,
        default_lat: None,
        default_lon: None,
        models_dir: Some(no_models_dir),
        threads: Some(1),
        location: None,
        no_prompt: true,
        max_cache_size: "5GB".to_string(),
        verbose: false,
        update_region_cache: false,
    }
}

fn assert_all_item_paths_relative(payload: &CatalogPayload, forbidden_prefix: Option<&Path>) {
    assert!(!payload.items.is_empty(), "payload must contain items");
    for item in &payload.items {
        let check = |field: &str, val: &str| {
            assert!(
                !val.starts_with('/'),
                "Field '{field}' must be relative, got absolute path: {val}"
            );
            if let Some(prefix) = forbidden_prefix {
                let prefix_str = prefix.to_string_lossy();
                assert!(
                    !val.contains(prefix_str.as_ref()),
                    "Field '{field}' leaked old prefix '{prefix_str}': {val}"
                );
            }
        };
        check("current_path", &item.current_path);
        check("local_src", &item.local_src);
        check("preview_url", &item.preview_url);
        check("thumb_src", &item.thumb_src);
        for sc in &item.sidecar_files {
            check("sidecar_files", sc);
        }
        for comp in &item.companion_files {
            check("companion_files", comp);
        }
    }
}

#[test]
fn test_dot_input_and_symlinked_root_emit_relative_catalog_paths() {
    let tmp = tempdir().expect("create tempdir");
    let real_trip = tmp.path().join("real_trip");
    let sub = real_trip.join("day1");
    fs::create_dir_all(&sub).expect("create sub dir");

    write_valid_jpeg(&sub.join("IMG_0001.JPG"));
    File::create(sub.join("IMG_0001.JPG.xmp"))
        .expect("create xmp")
        .write_all(b"<x:xmpmeta/>")
        .expect("write xmp");

    // 1. Run CLI with `--input .` inside real_trip
    let no_models = tmp.path().join("no_models");
    let bin_path = env!("CARGO_BIN_EXE_avicull");
    let out = Command::new(bin_path)
        .current_dir(&real_trip)
        .args([
            "organize",
            "--input",
            ".",
            "--mode",
            "in-place",
            "--models-dir",
            no_models.to_str().unwrap(),
            "--no-prompt",
        ])
        .output()
        .expect("run avicull --input .");
    assert!(
        out.status.success(),
        "avicull --input . failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let payload_dot = extract_catalog_payload(&real_trip.join(DEFAULT_CATALOG_FILENAME));
    assert_all_item_paths_relative(&payload_dot, None);
    assert!(payload_dot.items[0].is_local, "item must be local");

    // 2. Run via a symlinked parent directory (simulates macOS /var -> /private/var or symlinked mounts)
    let symlink_trip = tmp.path().join("symlink_trip");
    std::os::unix::fs::symlink(&real_trip, &symlink_trip).expect("create symlink");
    let payload_sym = extract_catalog_payload(&symlink_trip.join(DEFAULT_CATALOG_FILENAME));
    assert_all_item_paths_relative(&payload_sym, None);

    // Re-render through symlinked input path
    let render_args = RenderCatalogArgs {
        input: symlink_trip,
        output_file: None,
        trip_name: None,
        mode: None,
        no_thumbnails: false,
    };
    let rendered = render_catalog_standalone(&render_args).expect("render via symlink");
    let payload_sym_rendered = extract_catalog_payload(&rendered);
    assert_all_item_paths_relative(&payload_sym_rendered, None);
    assert!(payload_sym_rendered.items[0].is_local);
}

#[test]
fn test_moved_inplace_catalog_rerender_rebases_paths_and_locality() {
    let tmp = tempdir().expect("create tempdir");
    let loc_a = tmp.path().join("loc_a");
    let loc_b = tmp.path().join("loc_b");
    fs::create_dir_all(&loc_a).expect("create loc_a");
    fs::create_dir_all(&loc_b).expect("create loc_b");

    let trip_a = loc_a.join("trip_inplace");
    let sub_a = trip_a.join("day1");
    fs::create_dir_all(&sub_a).expect("create sub_a");
    fs::write(sub_a.join("IMG_0010.CR2"), b"fake_cr2_payload").expect("write cr2");
    write_valid_jpeg(&sub_a.join("IMG_0010.JPG"));
    File::create(sub_a.join("IMG_0010.CR2.xmp"))
        .expect("create xmp")
        .write_all(b"<x:xmpmeta/>")
        .expect("write xmp");

    let org_args = make_organize_args(
        trip_a.clone(),
        None,
        OrganizationMode::InPlace,
        tmp.path().join("no_models"),
    );
    run_organize(&org_args).expect("initial organize");

    let trip_b = loc_b.join("trip_inplace_moved");
    fs::rename(&trip_a, &trip_b).expect("move directory from loc_a to loc_b");

    let render_args = RenderCatalogArgs {
        input: trip_b.clone(),
        output_file: None,
        trip_name: None,
        mode: None,
        no_thumbnails: false,
    };
    let rendered_html = render_catalog_standalone(&render_args).expect("render moved catalog");
    let payload = extract_catalog_payload(&rendered_html);

    assert_all_item_paths_relative(&payload, Some(&loc_a));
    assert!(
        !payload.items[0].companion_files.is_empty(),
        "companion_files must be preserved and rebased"
    );
    assert!(
        !payload.items[0].sidecar_files.is_empty(),
        "sidecar_files must be preserved and rebased"
    );
    assert!(
        payload.items[0].is_local,
        "re-rendered item in moved directory must remain is_local=true"
    );
    let expected_dir = trip_b.canonicalize().expect("canon trip_b");
    assert_eq!(
        PathBuf::from(&payload.catalog_dir),
        expected_dir,
        "catalog_dir must update to moved location"
    );
}

#[test]
fn test_moved_inplace_rename_catalog_rerender_rebases_paths_and_locality() {
    let tmp = tempdir().expect("create tempdir");
    let loc_a = tmp.path().join("loc_a");
    let loc_b = tmp.path().join("loc_b");
    fs::create_dir_all(&loc_a).expect("create loc_a");
    fs::create_dir_all(&loc_b).expect("create loc_b");

    let trip_a = loc_a.join("trip_rename");
    let sub_a = trip_a.join("day1");
    fs::create_dir_all(&sub_a).expect("create sub_a");
    write_valid_jpeg(&sub_a.join("IMG_0020.JPG"));
    File::create(sub_a.join("IMG_0020.JPG.xmp"))
        .expect("create xmp")
        .write_all(b"<x:xmpmeta/>")
        .expect("write xmp");

    let org_args = make_organize_args(
        trip_a.clone(),
        None,
        OrganizationMode::InPlaceRename,
        tmp.path().join("no_models"),
    );
    run_organize(&org_args).expect("initial in-place-rename organize");

    // Apply a species correction so an in_place_rename operation is recorded and file renamed on disk
    let db_a = avicull::db::ManifestDb::open(
        &trip_a
            .join(avicull::catalog::CATALOG_FILES_DIR)
            .join("manifest.sqlite"),
    )
    .expect("open db_a");
    avicull::organizer::apply_bundle_correction_with_category(
        &db_a,
        &trip_a,
        OrganizationMode::InPlaceRename,
        "day1/IMG_0020.JPG",
        "Bird",
        "House Sparrow",
        Some(&trip_a),
        false,
    )
    .expect("apply rename correction");
    drop(db_a);

    let trip_b = loc_b.join("trip_rename_moved");
    fs::rename(&trip_a, &trip_b).expect("move renamed directory");

    let render_args = RenderCatalogArgs {
        input: trip_b.clone(),
        output_file: None,
        trip_name: None,
        mode: Some(OrganizationMode::InPlaceRename),
        no_thumbnails: false,
    };
    let rendered_html =
        render_catalog_standalone(&render_args).expect("render moved rename catalog");
    let payload = extract_catalog_payload(&rendered_html);

    assert_all_item_paths_relative(&payload, Some(&loc_a));
    assert!(
        payload.items[0].is_local,
        "re-rendered in-place-rename item must remain is_local=true"
    );
    assert!(
        payload.items[0].current_path.contains("House_Sparrow"),
        "re-rendered in-place-rename item must preserve renamed filename: {}",
        payload.items[0].current_path
    );
    assert!(
        trip_b.join(&payload.items[0].current_path).exists(),
        "rebased in-place-rename current_path must exist under moved directory"
    );

    // Subsequent `avicull correct` in the moved directory must also rename on disk
    let db_b = avicull::db::ManifestDb::open(
        &trip_b
            .join(avicull::catalog::CATALOG_FILES_DIR)
            .join("manifest.sqlite"),
    )
    .expect("open db_b");
    avicull::organizer::apply_bundle_correction_with_category(
        &db_b,
        &trip_b,
        OrganizationMode::InPlaceRename,
        "day1/IMG_0020.JPG",
        "Bird",
        "Painted Stork",
        Some(&trip_b),
        false,
    )
    .expect("apply second correction after move");
    let payload_after_correct = extract_catalog_payload(&trip_b.join(DEFAULT_CATALOG_FILENAME));
    assert_all_item_paths_relative(&payload_after_correct, Some(&loc_a));
    assert!(
        payload_after_correct.items[0]
            .current_path
            .contains("Painted_Stork"),
        "moved directory correction must rename file on disk: {}",
        payload_after_correct.items[0].current_path
    );
    assert!(trip_b
        .join(&payload_after_correct.items[0].current_path)
        .exists());
}

#[test]
fn test_moved_hierarchy_catalog_rerender_rebases_paths_and_locality() {
    let tmp = tempdir().expect("create tempdir");
    let loc_a = tmp.path().join("loc_a");
    let loc_b = tmp.path().join("loc_b");
    fs::create_dir_all(&loc_a).expect("create loc_a");
    fs::create_dir_all(&loc_b).expect("create loc_b");

    let photos_a = loc_a.join("photos");
    let trip_sub = photos_a.join("trip1");
    let hier_a = loc_a.join("birds_hierarchy");
    fs::create_dir_all(&trip_sub).expect("create trip1");
    write_valid_jpeg(&trip_sub.join("IMG_0030.JPG"));
    File::create(trip_sub.join("IMG_0030.JPG.xmp"))
        .expect("create xmp")
        .write_all(b"<x:xmpmeta/>")
        .expect("write xmp");

    let org_args = make_organize_args(
        photos_a.clone(),
        Some(hier_a.clone()),
        OrganizationMode::HierarchicalHardlinkHierarchy,
        tmp.path().join("no_models"),
    );
    run_organize(&org_args).expect("initial hierarchy organize");

    let hier_b = loc_b.join("birds_hierarchy_moved");
    fs::rename(&hier_a, &hier_b).expect("move birds_hierarchy");
    fs::remove_dir_all(&photos_a).expect("remove original source dir to verify self-containment");

    let render_args = RenderCatalogArgs {
        input: hier_b.clone(),
        output_file: None,
        trip_name: None,
        mode: Some(OrganizationMode::HierarchicalHardlinkHierarchy),
        no_thumbnails: false,
    };
    let rendered_html = render_catalog_standalone(&render_args).expect("render moved hierarchy");
    let payload = extract_catalog_payload(&rendered_html);

    assert_all_item_paths_relative(&payload, Some(&loc_a));
    assert!(
        payload.items[0].is_local,
        "re-rendered hierarchy item must remain is_local=true"
    );
    assert!(
        hier_b.join(&payload.items[0].current_path).exists(),
        "rebased current_path '{}' must exist under moved hierarchy root",
        payload.items[0].current_path
    );
}

#[test]
fn test_copied_archive_organize_cache_hit_emits_new_paths() {
    let tmp = tempdir().expect("create tempdir");
    let loc_a = tmp.path().join("loc_a");
    let loc_b = tmp.path().join("loc_b");
    let trip_a = loc_a.join("trip_copy");
    fs::create_dir_all(trip_a.join("day1")).expect("create trip_a");
    write_valid_jpeg(&trip_a.join("day1/IMG_0040.JPG"));
    File::create(trip_a.join("day1/IMG_0040.JPG.xmp"))
        .expect("create xmp")
        .write_all(b"<x:xmpmeta/>")
        .expect("write xmp");

    let no_models = tmp.path().join("no_models");
    let org_a = make_organize_args(
        trip_a.clone(),
        None,
        OrganizationMode::InPlace,
        no_models.clone(),
    );
    run_organize(&org_a).expect("organize trip_a");

    let trip_b = loc_b.join("trip_copy");
    copy_dir_all(&trip_a, &trip_b);

    // Advance copied directory mtime so directory probe detects the copy and enters cache-hit organize
    let touch_status = Command::new("touch")
        .args([
            "-m",
            "-t",
            "203001010000",
            trip_b.join("day1").to_str().unwrap(),
        ])
        .status()
        .expect("touch trip_b/day1");
    assert!(touch_status.success());

    // Run organize on copied archive without models (must hit cache and emit relative paths)
    let org_b = make_organize_args(trip_b.clone(), None, OrganizationMode::InPlace, no_models);
    run_organize(&org_b).expect("organize trip_b");

    let payload = extract_catalog_payload(&trip_b.join(DEFAULT_CATALOG_FILENAME));
    assert_all_item_paths_relative(&payload, Some(&loc_a));
    assert!(payload.items[0].is_local);
    assert_eq!(
        PathBuf::from(&payload.catalog_dir),
        trip_b.canonicalize().expect("canon trip_b")
    );
}

#[test]
fn test_catalog_script_resolves_live_file_url_directory_and_colocated_batch_script() {
    let dir = tempdir().expect("create tempdir");
    let catalog_path = dir.path().join(DEFAULT_CATALOG_FILENAME);

    let item = CatalogItem {
        bundle_id: "bundle-port-1".to_string(),
        original_stem: "IMG_5001".to_string(),
        current_path: PathBuf::from("day1/IMG_5001.CR2"),
        primary_image: dir.path().join("day1/IMG_5001.CR2"),
        companion_images: vec![],
        sidecar_files: vec![],
        relative_preview_path: None,
        is_local: Some(true),
        assigned_species: "House Sparrow".to_string(),
        scientific_name: Some("Passer domesticus".to_string()),
        routing_tier: RoutingTier::ConfirmedSpecies,
        review_state: Default::default(),
        confidence: 0.95,
        capture_date: Some("2026-10-25".to_string()),
        location_name: Some("Leh".to_string()),
        location_source: None,
        subdirectory: Some("day1".to_string()),
        top_predictions: vec![SpeciesPrediction {
            taxon_id: "houspa".to_string(),
            common_name: "House Sparrow".to_string(),
            folder_slug: "House_Sparrow".to_string(),
            scientific_name: "Passer domesticus".to_string(),
            visual_prob: 0.95,
            geo_prior: 1.0,
            combined_score: 0.95,
        }],
        category: AssetCategory::Bird,
    };

    generate_html_catalog(
        "Portability Test",
        &[item],
        OrganizationMode::InPlace,
        &catalog_path,
    )
    .expect("generate catalog");

    let html_content = fs::read_to_string(&catalog_path).expect("read catalog");
    let script_start = html_content.find("<script>").expect("<script> missing");
    let script_end = html_content.rfind("</script>").expect("</script> missing");
    let script_content = &html_content[script_start + 8..script_end];

    let mut payload = extract_catalog_payload(&catalog_path);
    payload.catalog_dir = "/Old/Original/Trip".to_string();
    let payload_json = serde_json::to_string(&payload).expect("serialize payload");

    let runner_js = format!(
        r#"
const assert = require('assert');
const makeStubEl = () => ({{
  textContent: '',
  value: '',
  classList: {{ add: () => {{}}, remove: () => {{}} }},
  style: {{}}
}});
const document = {{
  getElementById: (id) => {{
    if (id === 'catalog-data') return {{ textContent: {payload_json:?} }};
    return makeStubEl();
  }},
  addEventListener: () => {{}}
}};

// Case 1: Opened via file:// from a moved directory containing spaces
var window = {{
  location: {{
    protocol: 'file:',
    pathname: '/Moved/My%20Trips/2026%20Leh/catalog.html'
  }},
  matchMedia: () => ({{ matches: false, addEventListener: () => {{}} }})
}};

{script_content}

assert.strictEqual(CATALOG_DATA.catalog_dir, '/Moved/My Trips/2026 Leh');
const cmds = buildMoveCommandsForItem(items[0], 'Painted Stork', 'Bird').join('\n');
assert(cmds.includes('cd "/Moved/My Trips/2026 Leh"'), 'Expected live moved directory in command: ' + cmds);
assert(!cmds.includes('/Old/Original/Trip'), 'Stale catalog_dir must not appear in command');

batchCommands.push({{ key: 'day1/IMG_5001.CR2', stem: 'IMG_5001', commands: buildMoveCommandsForItem(items[0], 'Painted Stork', 'Bird') }});
const dlScript = generateBatchScriptContent(true);
assert(dlScript.includes('SCRIPT_DIR='), 'Downloaded script should support colocated SCRIPT_DIR detection');
assert(dlScript.includes('cd "/Moved/My Trips/2026 Leh"'), 'Downloaded script fallback must target live directory');

// Case 2: Non-file URL preserves embedded catalog_dir fallback
assert.strictEqual(resolveLiveCatalogDir('/Fallback/Dir', {{ protocol: 'http:', pathname: '/catalog.html' }}), '/Fallback/Dir');

// Case 3: Downloaded apply_corrections.sh with stale http:// catalog_dir must NOT emit per-item cd to stale path
CATALOG_DATA.catalog_dir = '/Old/Original/Trip';
batchCommands.length = 0;
batchCommands.push({{ key: 'day1/IMG_5001.CR2', stem: 'IMG_5001', commands: buildMoveCommandsForItem(items[0], 'Painted Stork', 'Bird') }});
const staleDlScript = generateBatchScriptContent(true);
const heredocStart = staleDlScript.indexOf("AVICULL_ITEM_EOF");
const heredocEnd = staleDlScript.lastIndexOf("AVICULL_ITEM_EOF");
const heredocBody = staleDlScript.slice(heredocStart, heredocEnd);
assert(!heredocBody.includes('cd "/Old/Original/Trip"'), 'Per-item heredoc must not override SCRIPT_DIR with stale cd');

// Case 4: Inspector Finder/hydrate cmds, copyEvictedMaterializeCmd, and materialize_evicted.sh are CWD-portable and shell-escaped
CATALOG_DATA.catalog_dir = '/Moved/My "Special" $Dir';
items[0].current_path = 'day1/IMG "5001".CR2';
items[0].is_local = false;
let capturedClipboard = [];
Object.defineProperty(globalThis, 'navigator', {{
  value: {{ clipboard: {{ writeText: (t) => {{ capturedClipboard.push(t); return Promise.resolve(); }} }} }},
  configurable: true
}});
copyEvictedMaterializeCmd('bundle-port-1');
assert(capturedClipboard[0].includes('cd "/Moved/My \\"Special\\" \\$Dir" && head -c 1 "day1/IMG \\"5001\\".CR2"'), 'copyEvictedMaterializeCmd must cd and shell-escape: ' + capturedClipboard[0]);

const evictedScript = generateEvictedBatchScriptContent([items[0]]);
assert(evictedScript.includes('SCRIPT_DIR='), 'materialize_evicted.sh must support colocated SCRIPT_DIR');
assert(evictedScript.includes('cd "/Moved/My \\"Special\\" \\$Dir"'), 'materialize_evicted.sh fallback must shell-escape catalog_dir');

let inspectorHtml = '';
const origGetEl = document.getElementById;
document.getElementById = (id) => {{
  if (id === 'inspectorBody') return {{ set innerHTML(v) {{ inspectorHtml = v; }}, style: {{}}, classList: {{ add: () => {{}}, remove: () => {{}} }} }};
  return origGetEl(id);
}};
openAssetInspector('bundle-port-1');
const decodedInspectorHtml = inspectorHtml
  .replace(/&quot;/g, '"')
  .replace(/&amp;/g, '&')
  .replace(/&gt;/g, '>');
assert(decodedInspectorHtml.includes('cd "/Moved/My \\"Special\\" \\$Dir" && open -R "day1/IMG \\"5001\\".CR2"'), 'Inspector Finder cmd must cd and escape: ' + inspectorHtml);
assert(decodedInspectorHtml.includes('cd "/Moved/My \\"Special\\" \\$Dir" && head -c 1 "day1/IMG \\"5001\\".CR2"'), 'Inspector hydrate cmd must cd and escape: ' + inspectorHtml);

console.log('NODE_PORTABILITY_OK');
"#
    );

    let js_path = dir.path().join("verify_portability.js");
    fs::write(&js_path, runner_js).expect("write js test runner");
    let node_out = Command::new("node")
        .arg(&js_path)
        .output()
        .expect("run node");
    assert!(
        node_out.status.success(),
        "Node portability test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&node_out.stdout),
        String::from_utf8_lossy(&node_out.stderr)
    );
}

#[test]
fn test_moved_organize_all_view_only_rollup_rebases_paths() {
    let tmp = tempdir().expect("create tempdir");
    let loc_a = tmp.path().join("loc_a");
    let loc_b = tmp.path().join("loc_b");
    let archive_a = loc_a.join("archive");
    let trip1 = archive_a.join("Trip_Alpha");
    fs::create_dir_all(&trip1).expect("create Trip_Alpha");
    write_valid_jpeg(&trip1.join("IMG_0050.JPG"));
    File::create(trip1.join("IMG_0050.JPG.xmp"))
        .expect("create xmp")
        .write_all(b"<x:xmpmeta/>")
        .expect("write xmp");
    fs::create_dir_all(&loc_b).expect("create loc_b");

    let no_models = tmp.path().join("no_models");
    let all_args_a = OrganizeAllArgs {
        input: archive_a.clone(),
        output: None,
        no_parent_catalog: false,
        mode: OrganizationMode::InPlace,
        no_prompt: true,
        force: false,
        reclassify_mode: ReclassifyMode::Fast,
        view_only: false,
        verbose: false,
        threads: Some(1),
        models_dir: Some(no_models.clone()),
        default_lat: None,
        default_lon: None,
        locations_file: None,
        min_confidence: 0.65,
        min_detect: 0.25,
        update_region_cache: false,
    };
    run_organize_all(&all_args_a).expect("initial organize-all");

    let archive_b = loc_b.join("archive_moved");
    fs::rename(&archive_a, &archive_b).expect("move archive");

    let all_args_b = OrganizeAllArgs {
        input: archive_b.clone(),
        output: None,
        no_parent_catalog: false,
        mode: OrganizationMode::InPlace,
        no_prompt: true,
        force: false,
        reclassify_mode: ReclassifyMode::Fast,
        view_only: true,
        verbose: false,
        threads: Some(1),
        models_dir: Some(no_models),
        default_lat: None,
        default_lon: None,
        locations_file: None,
        min_confidence: 0.65,
        min_detect: 0.25,
        update_region_cache: false,
    };
    run_organize_all(&all_args_b).expect("organize-all --view-only after move");

    let parent_payload = extract_catalog_payload(&archive_b.join(DEFAULT_CATALOG_FILENAME));
    assert_all_item_paths_relative(&parent_payload, Some(&loc_a));
    assert!(
        parent_payload.items[0].is_local,
        "parent rollup item after move must remain is_local=true"
    );
}

#[test]
fn test_moved_organize_all_inplace_rename_and_hierarchy_rollups_rebase_paths() {
    let tmp = tempdir().expect("create tempdir");
    let no_models = tmp.path().join("no_models");

    // 1. InPlaceRename organize-all -> rename -> move -> organize-all --view-only
    let loc_a = tmp.path().join("rename_loc_a");
    let loc_b = tmp.path().join("rename_loc_b");
    let archive_a = loc_a.join("archive");
    let trip1 = archive_a.join("Trip_Rename");
    fs::create_dir_all(&trip1).expect("create Trip_Rename");
    fs::create_dir_all(&loc_b).expect("create loc_b");
    write_valid_jpeg(&trip1.join("IMG_0070.JPG"));
    File::create(trip1.join("IMG_0070.JPG.xmp"))
        .expect("create xmp")
        .write_all(b"<x:xmpmeta/>")
        .expect("write xmp");

    let rename_args = OrganizeAllArgs {
        input: archive_a.clone(),
        output: None,
        no_parent_catalog: false,
        mode: OrganizationMode::InPlaceRename,
        no_prompt: true,
        force: false,
        reclassify_mode: ReclassifyMode::Fast,
        view_only: false,
        verbose: false,
        threads: Some(1),
        models_dir: Some(no_models.clone()),
        default_lat: None,
        default_lon: None,
        locations_file: None,
        min_confidence: 0.65,
        min_detect: 0.25,
        update_region_cache: false,
    };
    run_organize_all(&rename_args).expect("organize-all in-place-rename");

    let child_db = avicull::db::ManifestDb::open(
        &trip1
            .join(avicull::catalog::CATALOG_FILES_DIR)
            .join("manifest.sqlite"),
    )
    .expect("open child db");
    avicull::organizer::apply_bundle_correction_with_category(
        &child_db,
        &trip1,
        OrganizationMode::InPlaceRename,
        "IMG_0070.JPG",
        "Bird",
        "House Sparrow",
        Some(&trip1),
        false,
    )
    .expect("rename child bundle");
    drop(child_db);

    let archive_b = loc_b.join("archive_moved");
    fs::rename(&archive_a, &archive_b).expect("move rename archive");

    let mut rename_view_args = rename_args;
    rename_view_args.input = archive_b.clone();
    rename_view_args.view_only = true;
    run_organize_all(&rename_view_args).expect("organize-all --view-only after rename move");

    let rename_payload = extract_catalog_payload(&archive_b.join(DEFAULT_CATALOG_FILENAME));
    assert_all_item_paths_relative(&rename_payload, Some(&loc_a));
    assert!(
        rename_payload.items[0]
            .current_path
            .contains("House_Sparrow"),
        "parent rollup in InPlaceRename must resolve renamed path: {}",
        rename_payload.items[0].current_path
    );
    assert!(
        rename_payload.items[0].is_local,
        "parent rollup InPlaceRename item must remain is_local=true"
    );

    // 2. Hierarchy organize-all with external output -> move both -> organize-all --view-only
    let h_loc_a = tmp.path().join("hier_loc_a");
    let h_loc_b = tmp.path().join("hier_loc_b");
    let h_in_a = h_loc_a.join("photos");
    let h_out_a = h_loc_a.join("sorted");
    fs::create_dir_all(h_in_a.join("Trip_Hier")).expect("create Trip_Hier");
    fs::create_dir_all(&h_loc_b).expect("create h_loc_b");
    write_valid_jpeg(&h_in_a.join("Trip_Hier/IMG_0080.JPG"));

    let hier_args = OrganizeAllArgs {
        input: h_in_a.clone(),
        output: Some(h_out_a.clone()),
        no_parent_catalog: false,
        mode: OrganizationMode::HierarchicalHardlinkHierarchy,
        no_prompt: true,
        force: false,
        reclassify_mode: ReclassifyMode::Fast,
        view_only: false,
        verbose: false,
        threads: Some(1),
        models_dir: Some(no_models),
        default_lat: None,
        default_lon: None,
        locations_file: None,
        min_confidence: 0.65,
        min_detect: 0.25,
        update_region_cache: false,
    };
    run_organize_all(&hier_args).expect("organize-all hierarchy");

    let h_in_b = h_loc_b.join("photos");
    let h_out_b = h_loc_b.join("sorted");
    fs::rename(&h_in_a, &h_in_b).expect("move hierarchy photos");
    fs::rename(&h_out_a, &h_out_b).expect("move hierarchy output");

    let mut hier_view_args = hier_args;
    hier_view_args.input = h_in_b;
    hier_view_args.output = Some(h_out_b.clone());
    hier_view_args.view_only = true;
    run_organize_all(&hier_view_args).expect("organize-all hierarchy --view-only after move");

    let hier_payload = extract_catalog_payload(&h_out_b.join(DEFAULT_CATALOG_FILENAME));
    assert_all_item_paths_relative(&hier_payload, Some(&h_loc_a));
    assert!(
        hier_payload.items[0].is_local,
        "parent rollup hierarchy item must remain is_local=true"
    );
}

#[test]
fn test_copied_hierarchy_correction_does_not_mutate_original_and_handles_missing_files() {
    let tmp = tempdir().expect("create tempdir");
    let loc_a = tmp.path().join("loc_a");
    let loc_b = tmp.path().join("loc_b");
    let photos_a = loc_a.join("photos");
    let hier_a = loc_a.join("birds_hierarchy");
    fs::create_dir_all(photos_a.join("trip1")).expect("create photos");
    fs::create_dir_all(&loc_b).expect("create loc_b");

    write_valid_jpeg(&photos_a.join("trip1/IMG_0060.JPG"));
    File::create(photos_a.join("trip1/IMG_0060.JPG.xmp"))
        .expect("create xmp")
        .write_all(b"<x:xmpmeta/>")
        .expect("write xmp");

    let no_models = tmp.path().join("no_models");
    let org_args = make_organize_args(
        photos_a.clone(),
        Some(hier_a.clone()),
        OrganizationMode::HierarchicalHardlinkHierarchy,
        no_models,
    );
    run_organize(&org_args).expect("initial hierarchy organize");

    // Copy birds_hierarchy to loc_b while keeping loc_a intact
    let hier_b = loc_b.join("birds_hierarchy_copy");
    copy_dir_all(&hier_a, &hier_b);

    let orig_bucket_dir = hier_a.join("_No_Subject_Detected");
    let orig_link = fs::read_dir(&orig_bucket_dir)
        .expect("read orig bucket")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("IMG_0060") && n.ends_with(".JPG"))
        })
        .expect("original hardlink must exist before copy correction");

    // Correct inside hier_b; must NOT move or delete orig_link in hier_a
    let db_b = avicull::db::ManifestDb::open(
        &hier_b
            .join(avicull::catalog::CATALOG_FILES_DIR)
            .join("manifest.sqlite"),
    )
    .expect("open db_b");
    avicull::organizer::apply_bundle_correction_with_category(
        &db_b,
        &hier_b,
        OrganizationMode::HierarchicalHardlinkHierarchy,
        "trip1/IMG_0060.JPG",
        "Bird",
        "House Sparrow",
        None,
        false,
    )
    .expect("correct inside copied hierarchy");

    assert!(
        orig_link.exists(),
        "correcting copied hierarchy must never move files out of original hier_a"
    );
    let corrected_dir = hier_b.join("Bird/House_Sparrow");
    let corrected_files: Vec<PathBuf> = fs::read_dir(&corrected_dir)
        .expect("read corrected dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    assert_eq!(
        corrected_files.len(),
        2,
        "corrected JPG and XMP must both exist in hier_b: {corrected_files:?}"
    );

    // Now remove files inside hier_b and remove photos_a; re-rendering must keep paths hierarchy-relative (never leak photos_a)
    fs::remove_dir_all(&photos_a).expect("remove photos_a");
    for f in corrected_files {
        fs::remove_file(f).expect("remove file in hier_b");
    }

    let rendered = render_catalog_standalone(&RenderCatalogArgs {
        input: hier_b.clone(),
        output_file: None,
        trip_name: None,
        mode: Some(OrganizationMode::HierarchicalHardlinkHierarchy),
        no_thumbnails: false,
    })
    .expect("render moved hierarchy with missing files");
    let payload = extract_catalog_payload(&rendered);
    assert_all_item_paths_relative(&payload, Some(&loc_a));
    assert!(
        !payload.items[0].sidecar_files.is_empty(),
        "sidecar_files must remain rebased rather than silently dropped"
    );
}
