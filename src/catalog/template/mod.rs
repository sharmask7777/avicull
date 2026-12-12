//! # Catalog HTML, CSS & JavaScript Template Engine
//!
//! Generates the self-contained HTML5 single-page application for reviewing wildlife photo archives.

mod markup;

use super::CatalogPayload;
use std::sync::LazyLock;

const STYLES_CSS: &str = include_str!("styles.css");
const APP_JS: &str = include_str!("app.js");

pub(super) static CURATED_MULTI_TAXA_JS_OBJ: LazyLock<String> = LazyLock::new(|| {
    let map = crate::types::curated_multi_taxa_map();
    let mut non_avian = std::collections::BTreeMap::new();
    for (k, v) in map {
        if *v != crate::types::AssetCategory::Bird
            && *v != crate::types::AssetCategory::NoSubjectDetected
        {
            non_avian.insert(k.as_str(), v.as_str());
        }
    }
    serde_json::to_string(&non_avian).unwrap_or_else(|_| "{}".to_string())
});

/// Escapes `</` and `<!--` sequences in JSON payloads so they cannot break out of
/// an inline `<script>` tag.
fn escape_json_for_script_tag(json: &str) -> String {
    json.replace("</", r"<\/").replace("<!--", r"<\!--")
}

/// Renders the complete, self-contained standalone HTML catalog document.
///
/// # Arguments
/// * `payload` - Reference to [`CatalogPayload`] containing catalog metadata, stats, and photo items.
///
/// # Returns
/// A complete HTML5 string containing embedded JSON data, interactive JavaScript client,
/// responsive gallery cards with bounded pagination, and species correction interfaces.
#[must_use]
pub fn render_catalog_html(payload: &CatalogPayload) -> String {
    let raw_json = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    let json_data = escape_json_for_script_tag(&raw_json);
    let trip_name_escaped = html_escape(&payload.trip_name);
    let mode_display = match payload.mode.as_str() {
        "hierarchy" => "Hierarchy (APFS Hard Links)",
        "in-place-rename" => "In-Place Renamed",
        _ => "In-Place (Non-Destructive)",
    };

    let trip_location_display = payload
        .trip_location_name
        .as_deref()
        .map_or_else(|| "Set Location".to_string(), html_escape);

    let body = markup::render_body_markup(
        payload,
        &trip_name_escaped,
        mode_display,
        &trip_location_display,
        &json_data,
    );

    // Replace both the compact token and tsc's spaced object-literal emit
    // (`{ curated_multi_taxa_json }`); removing either arm breaks rendering.
    let app_js = APP_JS
        .replace(
            "{curated_multi_taxa_json}",
            CURATED_MULTI_TAXA_JS_OBJ.as_str(),
        )
        .replace(
            "{ curated_multi_taxa_json }",
            CURATED_MULTI_TAXA_JS_OBJ.as_str(),
        );

    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\"/>\n  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\"/>\n  <title>{trip_name_escaped} — Avicull Photo Catalog</title>\n  <style>\n{STYLES_CSS}\n  </style>\n</head>\n{body}\n<script>\n{app_js}\n</script>\n\n</body>\n</html>\n"
    )
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{CatalogPayload, CatalogStats};

    #[test]
    fn test_html_escape() {
        assert_eq!(html_escape("test & verify"), "test &amp; verify");
        assert_eq!(
            html_escape("<script>alert(1)</script>"),
            "&lt;script&gt;alert(1)&lt;/script&gt;"
        );
        assert_eq!(
            html_escape(r#"say "hello" and 'world'"#),
            "say &quot;hello&quot; and &#39;world&#39;"
        );
        assert_eq!(html_escape("No special chars 123"), "No special chars 123");
    }

    #[test]
    fn test_render_catalog_html_modes_and_stats() {
        let stats = CatalogStats {
            total_photos: 10,
            species_count: 3,
            confirmed_count: 5,
            needs_review_count: 3,
            no_bird_count: 2,
            bird_count: 6,
            mammalia_count: 2,
            insecta_count: 1,
            reptilia_count: 0,
            amphibia_count: 0,
            scenery_count: 1,
            architecture_count: 0,
            portrait_count: 0,
            abstract_count: 0,
            no_subject_count: 0,
            ..Default::default()
        };

        let payload_hierarchy = CatalogPayload {
            trip_name: "Leh <Ladakh> & Co.".to_string(),
            mode: "hierarchy".to_string(),
            catalog_dir: "/Photos/Leh".to_string(),
            trip_location_name: Some("Leh, India".to_string()),
            directories: vec!["Birds".to_string()],
            generated_at: "2026-10-31T12:00:00Z".to_string(),
            stats: stats.clone(),
            items: vec![],
            species_list: vec!["House Sparrow".to_string()],
            multi_taxa: vec![],
        };

        let html_hierarchy = render_catalog_html(&payload_hierarchy);
        assert!(html_hierarchy.contains("<!DOCTYPE html>"));
        assert!(html_hierarchy.contains("Leh &lt;Ladakh&gt; &amp; Co. — Avicull Photo Catalog"));
        assert!(html_hierarchy.contains("Hierarchy (APFS Hard Links)"));
        assert!(html_hierarchy.contains("Leh, India"));
        assert!(html_hierarchy.contains(r#"id="catalog-data""#));

        let payload_inplace = CatalogPayload {
            trip_name: "Bangalore".to_string(),
            mode: "in-place".to_string(),
            catalog_dir: "/Photos/Bangalore".to_string(),
            trip_location_name: None,
            directories: vec![],
            generated_at: "2026-10-31T12:00:00Z".to_string(),
            stats,
            items: vec![],
            species_list: vec![],
            multi_taxa: vec![],
        };

        let html_inplace = render_catalog_html(&payload_inplace);
        assert!(html_inplace.contains("In-Place (Non-Destructive)"));
        assert!(html_inplace.contains("Set Location"));

        let mut payload_rename = payload_inplace;
        payload_rename.mode = "in-place-rename".to_string();
        let html_rename = render_catalog_html(&payload_rename);
        assert!(html_rename.contains("In-Place Renamed"));
    }

    #[test]
    fn test_render_catalog_html_escapes_special_characters_in_location() {
        let payload = CatalogPayload {
            trip_name: "Test".to_string(),
            mode: "in-place".to_string(),
            catalog_dir: "/Photos/Test".to_string(),
            trip_location_name: Some("K' Gudi <Chamarajanagar> & Co.".to_string()),
            directories: vec![],
            generated_at: "2026-10-31T12:00:00Z".to_string(),
            stats: CatalogStats {
                total_photos: 1,
                species_count: 1,
                confirmed_count: 1,
                needs_review_count: 0,
                no_bird_count: 0,
                bird_count: 1,
                mammalia_count: 0,
                insecta_count: 0,
                reptilia_count: 0,
                amphibia_count: 0,
                scenery_count: 0,
                architecture_count: 0,
                portrait_count: 0,
                abstract_count: 0,
                no_subject_count: 0,
                ..Default::default()
            },
            items: vec![],
            species_list: vec![],
            multi_taxa: vec![],
        };

        let html = render_catalog_html(&payload);
        assert!(html.contains("K&#39; Gudi &lt;Chamarajanagar&gt; &amp; Co."));
    }

    #[test]
    fn test_render_catalog_html_includes_species_deep_dive_modal_and_trigger() {
        let payload = CatalogPayload {
            trip_name: "Test".to_string(),
            mode: "in-place".to_string(),
            catalog_dir: "/Photos/Test".to_string(),
            trip_location_name: None,
            directories: vec![],
            generated_at: "2026-10-31T12:00:00Z".to_string(),
            stats: CatalogStats::default(),
            items: vec![],
            species_list: vec![],
            multi_taxa: vec![],
        };

        let html = render_catalog_html(&payload);
        assert!(html.contains("onclick=\"openSpeciesDeepDiveModal()\""));
        assert!(html.contains("id=\"speciesDeepDiveModal\""));
        assert!(html.contains("function openSpeciesDeepDiveModal()"));
        assert!(html.contains("function searchSpeciesInGallery("));
    }

    #[test]
    fn test_render_catalog_html_includes_species_deep_dive_category_pills() {
        let payload = CatalogPayload {
            trip_name: "Test".to_string(),
            mode: "in-place".to_string(),
            catalog_dir: "/Photos/Test".to_string(),
            trip_location_name: None,
            directories: vec![],
            generated_at: "2026-10-31T12:00:00Z".to_string(),
            stats: CatalogStats::default(),
            items: vec![],
            species_list: vec![],
            multi_taxa: vec![],
        };

        let html = render_catalog_html(&payload);
        assert!(html.contains("id=\"speciesDdCategoryPills\""));
        assert!(html.contains("function setSpeciesDeepDiveCategory("));
        assert!(html.contains("function renderSpeciesDeepDiveCategoryPills("));
    }
}
