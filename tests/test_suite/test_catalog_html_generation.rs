//! # Catalog HTML Generation & Client-Side Script Tests
//!
//! Verifies all aspects of HTML catalog generation:
//! 1. Card Layout & Metadata Display (species, separate date and location lines)
//! 2. Directory Overrides Tab & Bulk Location Management
//! 3. Reclassification Review Modal DOM & Script Execution

use crate::common::{make_test_catalog_item, run_catalog_js_in_node};
use avicull::catalog::{generate_html_catalog, CatalogItem};
use avicull::types::{OrganizationMode, RoutingTier, SpeciesPrediction};
use std::path::PathBuf;
use tempfile::tempdir;

fn make_card_item(species: &str, date: Option<&str>, location: Option<&str>) -> CatalogItem {
    let mut item = make_test_catalog_item("b1", species);
    item.original_stem = "IMG_001".into();
    item.current_path = PathBuf::from("IMG_001.CR2");
    item.primary_image = PathBuf::from("IMG_001.CR2");
    item.capture_date = date.map(String::from);
    item.location_name = location.map(String::from);
    item
}

fn item_with_subdir(subdir: &str) -> CatalogItem {
    let mut item = make_test_catalog_item("b1", "House Sparrow");
    item.original_stem = "IMG_001".into();
    item.current_path = PathBuf::from(format!("{subdir}/IMG_001.CR2"));
    item.primary_image = PathBuf::from(format!("{subdir}/IMG_001.CR2"));
    item.location_name = Some("Leh".into());
    item.subdirectory = Some(subdir.to_string());
    item
}

fn make_reclassify_item(
    id: &str,
    stem: &str,
    subdir: &str,
    species: &str,
    confidence: f32,
) -> CatalogItem {
    let mut item = make_test_catalog_item(id, species);
    item.original_stem = stem.into();
    item.current_path = PathBuf::from(format!("{subdir}/{stem}.jpg"));
    item.primary_image = PathBuf::from(format!("{subdir}/{stem}.jpg"));
    item.routing_tier = if confidence >= 0.85 {
        RoutingTier::ConfirmedSpecies
    } else {
        RoutingTier::NeedsReview
    };
    item.confidence = confidence;
    item.capture_date = Some("2026-02-07".into());
    item.location_name = Some("Test Loc".into());
    item.subdirectory = Some(subdir.to_string());
    item.top_predictions = vec![
        SpeciesPrediction {
            taxon_id: "tx1".into(),
            common_name: species.into(),
            folder_slug: species.replace(' ', "_"),
            scientific_name: "Test sci".into(),
            visual_prob: confidence,
            geo_prior: 1.0,
            combined_score: confidence,
        },
        SpeciesPrediction {
            taxon_id: "tx2".into(),
            common_name: "Alternative Bird".into(),
            folder_slug: "Alternative_Bird".into(),
            scientific_name: "Alt sci".into(),
            visual_prob: 0.25,
            geo_prior: 1.0,
            combined_score: 0.25,
        },
    ];
    item
}

// ---------------------------------------------------------------------------
// 1. Card Rendering Tests
// ---------------------------------------------------------------------------

#[test]
fn test_catalog_html_card_title_displays_species_only() {
    let dir = tempdir().unwrap();
    let item = make_card_item("Oriental Magpie-Robin", Some("2025-05-18"), None);
    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test Trip", &[item], OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();
    assert!(
        html.contains("Oriental Magpie-Robin"),
        "species name absent from HTML"
    );
    assert!(
        !html.contains("20250518"),
        "raw date slug must not appear in HTML"
    );
    assert!(
        !html.contains("K_Gudi"),
        "location slug must not appear in HTML"
    );
}

#[test]
fn test_catalog_html_card_renders_date_and_location_on_distinct_lines() {
    let dir = tempdir().unwrap();
    let item = make_card_item(
        "Rose-ringed Parakeet",
        Some("2025-05-18"),
        Some("K Gudi Wilderness"),
    );
    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test Trip", &[item], OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    // Cards are DOM-built (CodeQL XSS hardening): classes set via el().
    assert!(
        html.contains("'card-date'") && html.contains("'card-location'"),
        "expected card-date/card-location DOM construction in HTML"
    );
}

#[test]
fn test_catalog_html_card_omits_date_line_when_capture_date_is_null() {
    let dir = tempdir().unwrap();
    let item = make_card_item("Oriental Magpie-Robin", None, Some("K Gudi"));
    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test Trip", &[item], OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    assert!(
        html.contains("\"capture_date\":null"),
        "capture_date must be null in payload when no date provided"
    );
    assert!(
        !html.contains("2025-"),
        "no date string should appear in the HTML when no date is set"
    );
}

// ---------------------------------------------------------------------------
// 2. Directory Overrides Tab & Bulk Location Management
// ---------------------------------------------------------------------------

#[test]
fn test_catalog_html_location_modal_contains_bulk_directory_elements() {
    let dir = tempdir().unwrap();
    let items = vec![
        item_with_subdir("Leh Valley"),
        item_with_subdir("Leh Valley/Shey Marshes"),
    ];
    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test", &items, OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();
    assert!(
        html.contains("bulkLocationRows") || html.contains("bulk-location"),
        "bulk location rows container not found"
    );
    assert!(
        html.contains("renderBulkLocationRows"),
        "renderBulkLocationRows JS function not found"
    );
    assert!(
        html.contains("renderBulkLocationPreview"),
        "renderBulkLocationPreview JS function not found"
    );
    assert!(
        html.contains("buildBulkLocationCommands"),
        "buildBulkLocationCommands JS function not found"
    );
}

#[test]
fn test_catalog_html_location_modal_excludes_empty_location_rows() {
    let dir = tempdir().unwrap();
    let items = vec![item_with_subdir("Trip A"), item_with_subdir("Trip B")];
    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test", &items, OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    assert!(
        html.contains("!r.location || !r.location.trim()")
            || html.contains("r.location && r.location.trim()"),
        "Empty location guard not found in renderBulkLocationPreview / buildBulkLocationCommands"
    );
}

#[test]
fn test_catalog_html_node_script_executes_bulk_location_batch() {
    let dir = tempdir().unwrap();
    let items = vec![
        item_with_subdir("Trip A"),
        item_with_subdir("Trip A/Morning"),
        item_with_subdir("Trip B"),
    ];
    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test Trip", &items, OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    let output = run_catalog_js_in_node(
        &html,
        r#"
bulkLocationRowsData = [
  { subdir: 'Trip A', location: 'Leh Ladakh' },
  { subdir: 'Trip A/Morning', location: '' },
  { subdir: 'Trip B', location: '   ' }
];

const cmds = buildBulkLocationCommands();
const cmdsText = cmds.join('\n');

if (!cmdsText.includes('--location "Leh Ladakh"')) {
  console.error("FAIL: Expected location 'Leh Ladakh' in commands, got:\n" + cmdsText);
  process.exit(1);
}
if (cmdsText.includes('Trip B') || cmdsText.includes('Trip A/Morning')) {
  console.error("FAIL: Empty location rows should not produce commands, got:\n" + cmdsText);
  process.exit(1);
}

console.log("NODE BULK LOCATION TEST PASSED");
"#,
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "Node script failed with exit code {:?}\nSTDOUT:\n{}\nSTDERR:\n{}",
        output.status.code(),
        stdout,
        stderr
    );
    assert!(stdout.contains("NODE BULK LOCATION TEST PASSED"));
}

// ---------------------------------------------------------------------------
// 3. Reclassification Review Modal DOM & Script Execution
// ---------------------------------------------------------------------------

#[test]
fn test_catalog_html_reclassify_modal_prevents_css_flex_collapse() {
    let dir = tempdir().unwrap();
    let items = vec![make_reclassify_item(
        "1",
        "IMG_001",
        "nagarhole",
        "Rufous Treepie",
        0.95,
    )];
    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test", &items, OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    assert!(
        html.contains(".diff-table-container {") || html.contains(".diff-table-container{"),
        "diff-table-container class missing"
    );
    assert!(
        html.contains("flex-shrink: 0") || html.contains("flex-shrink:0"),
        "diff-table-container must have flex-shrink: 0 to prevent collapsing in flex modal body"
    );
    assert!(
        html.contains("min-height:") || html.contains("min-height :"),
        "diff-table-container must have min-height"
    );

    assert!(
        html.contains("Review your classifications"),
        "Expected button label 'Review your classifications' in HTML"
    );
    assert!(
        html.contains("<h2>Review Your Classifications</h2>"),
        "Expected modal title 'Review Your Classifications' in HTML"
    );
    assert!(
        html.contains("id=\"reclassifyOnLocationChange\""),
        "Single tab reclassifyOnLocationChange toggle missing"
    );
    assert!(
        html.contains("id=\"bulkReclassifyOnLocationChange\""),
        "Bulk tab bulkReclassifyOnLocationChange toggle missing"
    );
    assert!(
        html.contains("id=\"btnMainReviewClassifications\""),
        "Dedicated 'Review your classifications' button missing from header in main page"
    );
    assert!(
        html.contains("Location of the current directory:"),
        "Expected explicit label 'Location of the current directory:' in header"
    );
    assert!(
        html.contains("id=\"btnModifyLocations\""),
        "Expected dedicated button 'btnModifyLocations' in header"
    );
}

#[test]
fn test_catalog_html_node_script_location_reclassify_toggle_updates_commands() {
    let dir = tempdir().unwrap();
    let items = vec![item_with_subdir("Leh Valley")];
    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test", &items, OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    let output = run_catalog_js_in_node(
        &html,
        r#"
// 1. When checked, buildLocationCommands includes --reclassify
document.getElementById('reclassifyOnLocationChange').checked = true;
let cmdsWith = buildLocationCommands("Pangong Tso");
let txtWith = cmdsWith.join('\n');
if (!txtWith.includes('--reclassify')) {
  console.error("FAIL: Expected --reclassify when checked, got:\n" + txtWith);
  process.exit(1);
}

// 2. When unchecked, buildLocationCommands omits --reclassify
document.getElementById('reclassifyOnLocationChange').checked = false;
let cmdsWithout = buildLocationCommands("Pangong Tso");
let txtWithout = cmdsWithout.join('\n');
if (txtWithout.includes('--reclassify')) {
  console.error("FAIL: Expected no --reclassify when unchecked, got:\n" + txtWithout);
  process.exit(1);
}

// 3. Bulk location commands also respect bulkReclassifyOnLocationChange
bulkLocationRowsData = [
  { subdir: 'Leh Valley', location: 'Hemis' }
];
document.getElementById('bulkReclassifyOnLocationChange').checked = true;
let bulkWith = buildBulkLocationCommands().join('\n');
if (!bulkWith.includes('--reclassify')) {
  console.error("FAIL: Expected --reclassify in bulk when checked, got:\n" + bulkWith);
  process.exit(1);
}

document.getElementById('bulkReclassifyOnLocationChange').checked = false;
let bulkWithout = buildBulkLocationCommands().join('\n');
if (bulkWithout.includes('--reclassify')) {
  console.error("FAIL: Expected no --reclassify in bulk when unchecked, got:\n" + bulkWithout);
  process.exit(1);
}

console.log("NODE RECLASSIFY TOGGLE TEST PASSED");
"#,
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "Node script failed with exit code {:?}\nSTDOUT:\n{}\nSTDERR:\n{}",
        output.status.code(),
        stdout,
        stderr
    );
    assert!(stdout.contains("NODE RECLASSIFY TOGGLE TEST PASSED"));
}

#[test]
fn test_catalog_html_node_script_reclassify_modal_scopes_to_subdirectory() {
    let dir = tempdir().unwrap();
    let items = vec![
        make_reclassify_item("1", "IMG_001", "nagarhole", "Rufous Treepie", 0.95),
        make_reclassify_item("2", "IMG_002", "nagarhole", "Indian Peafowl", 0.90),
        make_reclassify_item("3", "IMG_003", "nagarhole", "Spotted Dove", 0.85),
        make_reclassify_item("4", "IMG_004", "kabini", "Malabar Pied Hornbill", 0.92),
        make_reclassify_item("5", "IMG_005", "kabini", "Osprey", 0.88),
        make_reclassify_item("6", "IMG_006", "wayanad", "White-bellied Treepie", 0.91),
        make_reclassify_item("7", "IMG_007", "wayanad", "Jerdon's Nightjar", 0.80),
        make_reclassify_item("8", "IMG_008", "bandipur", "Grey Junglefowl", 0.89),
    ];
    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test Trip", &items, OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    let output = run_catalog_js_in_node(
        &html,
        r#"
document.getElementById('locationScopeSelect').value = 'directory';
document.getElementById('locationSubdirSelect').value = 'nagarhole';
document.getElementById('locationInput').value = '12.06000, 76.15111';

openReclassifyReviewModal();

if (reclassifyDiffItems.length !== 3) {
  console.error("Expected 3 items scoped to nagarhole, got:", reclassifyDiffItems.length);
  process.exit(1);
}

const cmds = buildReclassifyCommands().join("\n");
if (!cmds.includes('$AVICULL_CMD location --dir "nagarhole" --location "12.06000, 76.15111" --reclassify')) {
  console.error("Expected location --reclassify command, got:", cmds);
  process.exit(1);
}

console.log("RECLASSIFY MODAL TEST PASSED");
"#,
    );

    assert!(
        output.status.success(),
        "Node reclassify modal test runner must succeed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_catalog_html_node_script_reclassify_modal_renders_empty_state() {
    let dir = tempdir().unwrap();
    let items = vec![make_reclassify_item(
        "1",
        "IMG_001",
        "Gir",
        "Indian Peafowl",
        0.9,
    )];

    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test Trip", &items, OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    let output = run_catalog_js_in_node(
        &html,
        r#"
document.getElementById('locationScopeSelect').value = 'directory';
document.getElementById('locationSubdirSelect').value = 'non_existent_folder';
document.getElementById('locationInput').value = '12.06000, 76.15111';

openReclassifyReviewModal();

if (reclassifyDiffItems.length !== 0) {
  console.error("Expected 0 items for non-existent subdir, got:", reclassifyDiffItems.length);
  process.exit(1);
}

if (document.getElementById('reclassifyDiffTableBody').children.length === 0) {
  console.error("Expected an empty state row to be appended");
  process.exit(1);
}

console.log("EMPTY STATE TEST PASSED");
"#,
    );

    assert!(
        output.status.success(),
        "Node reclassify empty state test runner must succeed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_catalog_html_fallback_move_commands_do_not_rename_in_inplace_mode() {
    let dir = tempdir().unwrap();
    let items = vec![make_reclassify_item(
        "1",
        "IMG_001",
        "Gir",
        "Indian Peafowl",
        0.9,
    )];

    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test Trip", &items, OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    let output = run_catalog_js_in_node(
        &html,
        r#"
const cmds = buildMoveCommandsForItem(CATALOG_DATA.items[0], 'Painted_Stork');
const hasMv = cmds.some(cmd => cmd.trim().startsWith('mv ') || cmd.includes('  mv '));
if (hasMv) {
  console.error("In-place mode fallback move commands should NOT include mv commands:", cmds);
  process.exit(1);
}
const hasWarn = cmds.some(cmd => cmd.includes('strictly read-only'));
if (!hasWarn) {
  console.error("Expected warning about read-only in-place mode, got:", cmds);
  process.exit(1);
}
console.log("IN-PLACE NO-MV TEST PASSED");
"#,
    );

    assert!(
        output.status.success(),
        "Node in-place fallback move commands test runner must succeed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_catalog_html_correction_commands_use_relative_path_for_disambiguation() {
    let dir = tempdir().unwrap();
    let item1 = make_reclassify_item(
        "b1",
        "dubare_19",
        "Dubare - 2 and nagarhole 2024 /Processed - compressed",
        "Tickell's Blue Flycatcher",
        0.9,
    );
    let item2 = make_reclassify_item(
        "b2",
        "dubare_19",
        "Kashmir and Dubare -1  2024/Processed/Dubare compressed",
        "Tickell's Blue Flycatcher",
        0.9,
    );

    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog(
        "Test Trip",
        &[item1, item2],
        OrganizationMode::InPlace,
        &out,
    )
    .unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    let output = run_catalog_js_in_node(
        &html,
        r#"
const item1 = CATALOG_DATA.items[0];
const item2 = CATALOG_DATA.items[1];

const cmds1 = buildMoveCommandsForItem(item1, 'Painted_Stork');
const correctCmd1 = cmds1.find(cmd => cmd.includes('$AVICULL_CMD correct'));
if (!correctCmd1) {
  console.error("Missing $AVICULL_CMD correct command in cmds1:", cmds1);
  process.exit(1);
}

// Must contain relative path for unambiguous matching, NOT bare dubare_19
if (!correctCmd1.includes('--file "Dubare - 2 and nagarhole 2024 /Processed - compressed/dubare_19.jpg"')) {
  console.error("Expected unambiguous relative path in correction command, but got:", correctCmd1);
  process.exit(1);
}

const cmds2 = buildMoveCommandsForItem(item2, 'Painted_Stork');
const correctCmd2 = cmds2.find(cmd => cmd.includes('$AVICULL_CMD correct'));
if (!correctCmd2.includes('--file "Kashmir and Dubare -1  2024/Processed/Dubare compressed/dubare_19.jpg"')) {
  console.error("Expected unambiguous relative path for item2, but got:", correctCmd2);
  process.exit(1);
}

console.log("RELATIVE PATH DISAMBIGUATION TEST PASSED");
"#,
    );

    assert!(
        output.status.success(),
        "Node disambiguation test runner must succeed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_catalog_html_correction_commands_single_invocation_and_mode() {
    let dir = tempdir().unwrap();
    let item = make_reclassify_item(
        "b1",
        "1X7A7100_raw-denoise",
        "wayanad/processed",
        "Slaty-legged Crake",
        0.4,
    );
    let out = dir.path().join("bird_catalog.html");
    generate_html_catalog("Test Trip", &[item], OrganizationMode::InPlaceRename, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    let output = run_catalog_js_in_node(
        &html,
        r#"
const item = CATALOG_DATA.items[0];
const cmds = buildMoveCommandsForItem(item, 'Crimson-backed_Sunbird');
const joined = cmds.join("\n");

if (joined.includes('2>/dev/null || $AVICULL_CMD')) {
  console.error("Command must not duplicate avicull invocation or swallow stderr:\n", joined);
  process.exit(1);
}
if (!joined.includes('$AVICULL_CMD correct --category "Bird" --species "Crimson-backed_Sunbird" --file "wayanad/processed/1X7A7100_raw-denoise.jpg" --mode in-place-rename')) {
  console.error("Expected single $AVICULL_CMD invocation with nested path and --mode in-place-rename, got:\n", joined);
  process.exit(1);
}

const valAction = buildValidationAction(item);
const valJoined = valAction.avicullLines.join("\n");
if (valJoined.includes('2>/dev/null || $AVICULL_CMD')) {
  console.error("Validation command must not duplicate avicull invocation:\n", valJoined);
  process.exit(1);
}
if (!valJoined.includes('$AVICULL_CMD correct --validate --file "wayanad/processed/1X7A7100_raw-denoise.jpg" --mode in-place-rename')) {
  console.error("Expected single $AVICULL_CMD validate invocation with nested path and --mode in-place-rename, got:\n", valJoined);
  process.exit(1);
}
console.log("SINGLE INVOCATION AND MODE TEST PASSED");
"#,
    );

    assert!(
        output.status.success(),
        "Node single-invocation test must succeed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_catalog_html_renders_review_pills_badges_and_validate_controls() {
    let dir = tempdir().unwrap();
    let mut item_needs_review =
        make_reclassify_item("b_review", "img_review", "", "Indian Roller", 0.55);
    item_needs_review.routing_tier = RoutingTier::NeedsReview;
    item_needs_review.review_state = avicull::types::ReviewState::None;

    let mut item_validated = make_reclassify_item("b_val", "img_val", "", "Painted Stork", 0.95);
    item_validated.routing_tier = RoutingTier::ConfirmedSpecies;
    item_validated.review_state = avicull::types::ReviewState::HumanValidated;

    let mut item_corrected = make_reclassify_item("b_corr", "img_corr", "", "Black Ibis", 1.0);
    item_corrected.routing_tier = RoutingTier::ConfirmedSpecies;
    item_corrected.review_state = avicull::types::ReviewState::HumanCorrected;

    let out = dir.path().join("catalog.html");
    generate_html_catalog(
        "Review UI Test",
        &[item_needs_review, item_validated, item_corrected],
        OrganizationMode::InPlace,
        &out,
    )
    .unwrap();

    let html = std::fs::read_to_string(&out).unwrap();
    assert!(
        html.contains(r#"data-filter="HumanValidated""#),
        "HTML must contain HumanValidated filter pill"
    );
    assert!(
        html.contains(r#"data-filter="HumanCorrected""#),
        "HTML must contain HumanCorrected filter pill"
    );
    assert!(
        html.contains(r#"id="pillValidatedCount">1</span>"#),
        "HTML must render Human-Validated count"
    );
    assert!(
        html.contains(r#"id="pillCorrectedCount">1</span>"#),
        "HTML must render Human-Corrected count"
    );
    assert!(
        html.contains("validateItem("),
        "HTML must contain validateItem handler/button"
    );
    assert!(
        html.contains("Mark Validated"),
        "HTML must contain bulk Mark Validated button"
    );
}

#[test]
fn test_catalog_html_modal_z_index_above_floating_bars() {
    let dir = tempdir().unwrap();
    let item = make_reclassify_item("b_z", "img_z", "", "Indian Roller", 0.9);
    let out = dir.path().join("catalog.html");
    generate_html_catalog("Z-Index Test", &[item], OrganizationMode::InPlace, &out).unwrap();

    let html = std::fs::read_to_string(&out).unwrap();
    let parse_z_index = |selector: &str| -> i32 {
        let start = html
            .find(selector)
            .unwrap_or_else(|| panic!("Missing CSS selector {selector} in catalog.html"));
        let block = &html[start..];
        let end = block.find('}').expect("Unclosed CSS block");
        let rule = &block[..end];
        let z_pos = rule
            .find("z-index:")
            .unwrap_or_else(|| panic!("Missing z-index in {selector}"));
        let after = &rule[z_pos + "z-index:".len()..];
        let val_str = after
            .split(';')
            .next()
            .expect("Missing semicolon after z-index")
            .trim();
        val_str
            .parse::<i32>()
            .unwrap_or_else(|e| panic!("Invalid z-index '{val_str}' in {selector}: {e}"))
    };

    let modal_backdrop = parse_z_index(".modal-backdrop");
    let selection_bar = parse_z_index(".selection-bar");
    let inspector_drawer = parse_z_index(".inspector-drawer");

    assert!(
        modal_backdrop > selection_bar,
        ".modal-backdrop z-index ({modal_backdrop}) must be > .selection-bar ({selection_bar})"
    );
    assert!(
        modal_backdrop > inspector_drawer,
        ".modal-backdrop z-index ({modal_backdrop}) must be > .inspector-drawer ({inspector_drawer})"
    );
}

#[test]
fn test_catalog_html_toast_z_index_above_modal_backdrop() {
    let dir = tempdir().unwrap();
    let item = make_reclassify_item("b_tz", "img_tz", "", "Indian Roller", 0.9);
    let out = dir.path().join("catalog.html");
    generate_html_catalog("Toast Z-Index", &[item], OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    let parse_z_index = |selector: &str| -> i32 {
        let start = html
            .find(selector)
            .unwrap_or_else(|| panic!("Missing CSS selector {selector}"));
        let block = &html[start..];
        let end = block.find('}').expect("Unclosed CSS block");
        let rule = &block[..end];
        let z_pos = rule
            .find("z-index:")
            .unwrap_or_else(|| panic!("Missing z-index in {selector}"));
        let after = &rule[z_pos + "z-index:".len()..];
        after
            .split(';')
            .next()
            .expect("Missing semicolon")
            .trim()
            .parse::<i32>()
            .expect("Invalid z-index")
    };

    let toast_z = parse_z_index(".catalog-toast");
    let modal_z = parse_z_index(".modal-backdrop");
    assert!(
        toast_z > modal_z,
        ".catalog-toast z-index ({toast_z}) must be > .modal-backdrop ({modal_z})"
    );
}

#[test]
fn test_catalog_js_evicted_modal_and_escape_key_and_newlines() {
    let dir = tempdir().unwrap();
    let mut item = make_reclassify_item("b_ev", "img_ev", "", "Indian Roller", 0.9);
    item.current_path = std::path::PathBuf::from("sub/img_ev.CR2");
    let out = dir.path().join("catalog.html");
    generate_html_catalog("Evicted Test", &[item], OrganizationMode::InPlace, &out).unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    assert!(
        html.contains("closeEvictedModal()")
            && html.contains("closeSpeciesDeepDiveModal()")
            && html.contains("closeReclassifyModal()"),
        "HTML must wire Escape key handlers for evictedModal, speciesDeepDiveModal, and reclassifyModal"
    );

    let output = run_catalog_js_in_node(
        &html,
        r#"
const evictedModal = document.getElementById('evictedModal');

openEvictedModal();
if (!evictedModal.classList.contains('open')) {
  console.error("openEvictedModal must add 'open' class, got:", evictedModal.className);
  process.exit(1);
}
closeEvictedModal();
if (evictedModal.classList.contains('open')) {
  console.error("closeEvictedModal must remove 'open' class");
  process.exit(1);
}

// Test generateEvictedBatchScriptContent emits real newlines, no literal \\n
const scriptContent = generateEvictedBatchScriptContent([CATALOG_DATA.items[0]]);
if (scriptContent.includes('\\n')) {
  console.error("generateEvictedBatchScriptContent must not contain literal \\n:", scriptContent);
  process.exit(1);
}
if (!scriptContent.includes('\n')) {
  console.error("generateEvictedBatchScriptContent must contain real newlines");
  process.exit(1);
}

// Test openAssetInspector Copy-All emits real newlines
let copiedText = '';
navigator.clipboard = { writeText: async (t) => { copiedText = t; } };
openAssetInspector(CATALOG_DATA.items[0].bundle_id);
const copyAllBtn = document.getElementById('inspectorCopyAllBtn');
if (copyAllBtn && copyAllBtn.onclick) {
  copyAllBtn.onclick();
}
if (copiedText.includes('\\n')) {
  console.error("openAssetInspector Copy-All must not contain literal \\n:", copiedText);
  process.exit(1);
}
console.log("EVICTED MODAL, ESCAPE, NEWLINES PASSED");
"#,
    );
    assert!(
        output.status.success(),
        "Node test failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_catalog_xss_breakout_and_html_escaping() {
    let dir = tempdir().unwrap();
    let mut item = make_reclassify_item(
        "b_xss",
        "img_xss",
        "",
        "</script><script>alert(1)</script><img src=x onerror=\"alert(2)\">",
        0.9,
    );
    item.current_path =
        std::path::PathBuf::from("dir/</script><img src=x onerror=alert(3)>/img_xss.jpg");
    let out = dir.path().join("catalog.html");
    generate_html_catalog(
        "</script><script>alert(0)</script>",
        &[item],
        OrganizationMode::InPlace,
        &out,
    )
    .unwrap();
    let html = std::fs::read_to_string(&out).unwrap();

    // Must have only 3 </script> closing tags (catalog-data, inat_vertebrates.js, and main app script)
    let script_close_count = html.matches("</script>").count();
    assert_eq!(
        script_close_count, 3,
        "HTML must contain exactly 3 </script> tags (no JSON script breakout), found {script_close_count}"
    );

    let output = run_catalog_js_in_node(
        &html,
        r#"
renderGallery();
const gridHtml = document.getElementById('galleryGrid').innerHTML;
if (gridHtml.includes('<img src=x')) {
  console.error("renderGallery() failed to HTML-escape <img src=x>:", gridHtml);
  process.exit(1);
}

openAssetInspector(CATALOG_DATA.items[0].bundle_id);
const inspHtml = document.getElementById('inspectorContent').innerHTML;
if (inspHtml.includes('<img src=x')) {
  console.error("openAssetInspector() failed to HTML-escape <img src=x>:", inspHtml);
  process.exit(1);
}

CATALOG_DATA.species_list = ['<img src=x onerror="alert(4)">'];
handleSpeciesAutocomplete('img');
const acHtml = document.getElementById('reclassifyAutocomplete').innerHTML;
if (acHtml.includes('<img src=x')) {
  console.error("handleSpeciesAutocomplete() failed to HTML-escape <img src=x>:", acHtml);
  process.exit(1);
}

console.log("XSS ESCAPING PASSED");
"#,
    );
    assert!(
        output.status.success(),
        "XSS Node test failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_catalog_shell_quoting_and_empty_gallery_pagination_token() {
    let dir = tempdir().unwrap();
    let mut item = make_reclassify_item("b_sh", "img_sh", "", "Indian Roller", 0.9);
    item.current_path = std::path::PathBuf::from("dir/$HOME/`id`/\"quoted\"\\path/img_sh.jpg");
    item.subdirectory = Some("dir/$HOME/`id`/\"quoted\"\\path".to_string());
    let out = dir.path().join("catalog.html");

    for mode in [
        OrganizationMode::HierarchicalHardlinkHierarchy,
        OrganizationMode::InPlaceRename,
        OrganizationMode::InPlace,
    ] {
        generate_html_catalog("Shell Quoting", &[item.clone()], mode, &out).unwrap();
        let html = std::fs::read_to_string(&out).unwrap();
        let output = run_catalog_js_in_node(
            &html,
            r#"
const item = CATALOG_DATA.items[0];
const cmds = buildMoveCommandsForItem(item, 'Painted_Stork').join('\n');
if (!cmds.includes('\\$HOME') || !cmds.includes('\\`id\\`') || !cmds.includes('\\"quoted\\"') || !cmds.includes('\\\\path')) {
  console.error("buildMoveCommandsForItem failed to escape shell metacharacters:", cmds);
  process.exit(1);
}
const batchBlock = renderBatchItemBlock({ label: item.original_stem, commands: buildMoveCommandsForItem(item, 'Painted_Stork') }, '  ').join('\n');
if (!batchBlock.includes('\\$HOME') || !batchBlock.includes('\\`id\\`') || !batchBlock.includes('\\"quoted\\"') || !batchBlock.includes('\\\\path')) {
  console.error("renderBatchItemBlock failed to escape shell metacharacters:", batchBlock);
  process.exit(1);
}

// Test renderGallery() with 0 filtered items increments thumbnailBatchToken and clears queue
const beforeToken = thumbnailBatchToken;
highResUpgradeQueue.push({ dummy: true });
highResActiveWorkers = 2;
searchQuery = 'ZZZZ_NONEXISTENT_SPECIES_ZZZZ';
renderGallery();
if (thumbnailBatchToken <= beforeToken) {
  console.error("renderGallery() with 0 items must increment thumbnailBatchToken");
  process.exit(1);
}
if (highResUpgradeQueue.length !== 0 || highResActiveWorkers !== 0) {
  console.error("renderGallery() with 0 items must clear highResUpgradeQueue and highResActiveWorkers");
  process.exit(1);
}
console.log("SHELL QUOTING AND EMPTY GALLERY TOKEN PASSED");
"#,
        );
        assert!(
            output.status.success(),
            "Shell quoting / empty gallery Node test failed for {:?}:\n{}",
            mode,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
