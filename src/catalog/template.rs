//! # Catalog HTML, CSS & JavaScript Template Engine
//!
//! Generates the self-contained HTML5 single-page application for reviewing avian photo archives.

// The template engine produces a standalone, self-contained single-page web app with inlined CSS,
// JavaScript, SVG icons, and embedded micro-thumbnails. Splitting the HTML/JS generation across dozens of
// tiny functions incurs high runtime string allocation overhead and degrades offline single-page encapsulation.
#![allow(clippy::cognitive_complexity)]

use super::CatalogPayload;
use std::sync::LazyLock;

static CURATED_MULTI_TAXA_JS_OBJ: LazyLock<String> = LazyLock::new(|| {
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

/// Renders the complete, self-contained standalone HTML catalog document.
///
/// # Arguments
/// * `payload` - Reference to [`CatalogPayload`] containing catalog metadata, stats, and photo items.
///
/// # Returns
/// A complete HTML5 string containing embedded JSON data, interactive JavaScript client,
/// responsive gallery cards with bounded pagination, and species correction interfaces.
pub fn render_catalog_html(payload: &CatalogPayload) -> String {
    let json_data = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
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

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8"/>
  <meta name="viewport" content="width=device-width, initial-scale=1.0"/>
  <title>{trip_name} — Avicull Photo Catalog</title>
  <style>
    :root {{
      --bg-primary: #0b0f19;
      --bg-card: #151d30;
      --bg-card-hover: #1b2640;
      --border-color: #24324f;
      --border-focus: #3b82f6;
      --text-primary: #f8fafc;
      --text-secondary: #94a3b8;
      --text-muted: #64748b;
      --accent-green: #10b981;
      --accent-green-bg: rgba(16, 185, 129, 0.15);
      --accent-amber: #f59e0b;
      --accent-amber-bg: rgba(245, 158, 11, 0.15);
      --accent-slate: #64748b;
      --accent-slate-bg: rgba(100, 116, 139, 0.15);
      --accent-blue: #3b82f6;
      --accent-blue-hover: #2563eb;
    }}

    * {{
      box-sizing: border-box;
      margin: 0;
      padding: 0;
    }}

    body {{
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
      background-color: var(--bg-primary);
      color: var(--text-primary);
      line-height: 1.5;
      padding-bottom: 80px;
    }}

    header {{
      background: rgba(11, 15, 25, 0.85);
      backdrop-filter: blur(12px);
      -webkit-backdrop-filter: blur(12px);
      border-bottom: 1px solid var(--border-color);
      position: sticky;
      top: 0;
      z-index: 40;
      padding: 16px 24px;
    }}

    .header-content {{
      max-width: 1400px;
      margin: 0 auto;
      display: flex;
      justify-content: space-between;
      align-items: center;
      flex-wrap: wrap;
      gap: 16px;
    }}

    .brand-title {{
      display: flex;
      align-items: center;
      gap: 12px;
    }}

    .brand-title h1 {{
      font-size: 1.35rem;
      font-weight: 700;
      letter-spacing: -0.02em;
    }}

    .badge-mode {{
      font-size: 0.75rem;
      padding: 3px 8px;
      border-radius: 9999px;
      background: rgba(59, 130, 246, 0.15);
      color: #60a5fa;
      border: 1px solid rgba(59, 130, 246, 0.3);
      font-weight: 600;
      text-transform: uppercase;
      letter-spacing: 0.05em;
    }}

    .location-display-group {{
      display: inline-flex;
      align-items: center;
      gap: 8px;
      flex-wrap: wrap;
    }}

    .location-prefix {{
      font-size: 0.8rem;
      color: var(--text-secondary);
      font-weight: 500;
    }}

    .badge-location {{
      font-size: 0.8rem;
      padding: 4px 12px;
      border-radius: 9999px;
      background: rgba(16, 185, 129, 0.15);
      color: #34d399;
      border: 1px solid rgba(16, 185, 129, 0.3);
      font-weight: 600;
      cursor: pointer;
      display: inline-flex;
      align-items: center;
      gap: 4px;
      transition: all 0.15s ease;
    }}

    .badge-location:hover {{
      background: rgba(16, 185, 129, 0.25);
      border-color: #34d399;
    }}

    .btn-modify-locations {{
      font-size: 0.78rem;
      padding: 4px 10px;
      border-radius: 9999px;
      background: rgba(59, 130, 246, 0.12);
      color: #93c5fd;
      border: 1px solid rgba(59, 130, 246, 0.3);
      font-weight: 600;
      cursor: pointer;
      display: inline-flex;
      align-items: center;
      gap: 4px;
      transition: all 0.15s ease;
    }}

    .btn-modify-locations:hover {{
      background: rgba(59, 130, 246, 0.25);
      border-color: #60a5fa;
      color: #ffffff;
    }}

    .header-actions {{
      display: flex;
      align-items: center;
      gap: 12px;
    }}

    .btn {{
      display: inline-flex;
      align-items: center;
      gap: 8px;
      padding: 8px 16px;
      border-radius: 8px;
      font-size: 0.875rem;
      font-weight: 600;
      cursor: pointer;
      border: 1px solid transparent;
      transition: all 0.15s ease;
      text-decoration: none;
    }}

    .btn-primary {{
      background: var(--accent-blue);
      color: #ffffff;
    }}

    .btn-primary:hover {{
      background: var(--accent-blue-hover);
    }}

    .btn-secondary {{
      background: var(--bg-card);
      color: var(--text-primary);
      border-color: var(--border-color);
    }}

    .btn-secondary:hover {{
      background: var(--bg-card-hover);
      border-color: #3b82f6;
    }}

    .container {{
      max-width: 1400px;
      margin: 0 auto;
      padding: 24px;
    }}

    /* Summary Stats Grid */
    .stats-grid {{
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
      gap: 16px;
      margin-bottom: 24px;
    }}

    .stat-card {{
      background: var(--bg-card);
      border: 1px solid var(--border-color);
      border-radius: 12px;
      padding: 16px 20px;
      display: flex;
      flex-direction: column;
      gap: 4px;
    }}

    .stat-label {{
      font-size: 0.8rem;
      color: var(--text-secondary);
      text-transform: uppercase;
      letter-spacing: 0.05em;
      font-weight: 600;
    }}

    .stat-val {{
      font-size: 1.85rem;
      font-weight: 800;
      letter-spacing: -0.02em;
    }}

    .stat-confirmed .stat-val {{ color: var(--accent-green); }}
    .stat-review .stat-val {{ color: var(--accent-amber); }}
    .stat-species .stat-val {{ color: #38bdf8; }}
    .stat-species.clickable {{ cursor: pointer; transition: transform 0.15s ease, border-color 0.15s ease, box-shadow 0.15s ease; }}
    .stat-species.clickable:hover, .stat-species.clickable:focus-visible {{
      border-color: #38bdf8;
      transform: translateY(-1px);
      box-shadow: 0 4px 12px rgba(56, 189, 248, 0.15);
      outline: none;
    }}
    .modal-box.species-dd-box {{ max-width: 980px; width: 92vw; max-height: 86vh; display: flex; flex-direction: column; }}
    .modal-body.species-dd-body {{ display: grid; grid-template-columns: 290px 1fr; gap: 16px; min-height: 420px; max-height: 68vh; overflow: hidden; }}
    @media (max-width: 760px) {{
      .species-dd-body {{ grid-template-columns: 1fr; max-height: 72vh; overflow-y: auto; }}
    }}
    .species-dd-sidebar {{ display: flex; flex-direction: column; gap: 8px; border-right: 1px solid var(--border-color); padding-right: 12px; min-height: 0; }}
    @media (max-width: 760px) {{
      .species-dd-sidebar {{ border-right: none; border-bottom: 1px solid var(--border-color); padding-right: 0; padding-bottom: 12px; max-height: 240px; }}
    }}
    .species-dd-controls {{ display: flex; gap: 6px; align-items: center; }}
    .species-dd-controls input {{ flex: 1; padding: 6px 10px; border: 1px solid var(--border-color); border-radius: 6px; background: var(--bg-primary); color: var(--text-primary); font-size: 0.85rem; }}
    .species-dd-pills {{ display: flex; flex-wrap: wrap; gap: 5px; }}
    .species-dd-pills .pill {{ font-size: 0.72rem; padding: 3px 8px; }}
    .species-dd-list {{ overflow-y: auto; display: flex; flex-direction: column; gap: 4px; flex: 1; min-height: 0; }}
    .species-dd-item {{ display: flex; justify-content: space-between; align-items: center; gap: 8px; padding: 8px 10px; border-radius: 6px; border: 1px solid transparent; background: transparent; color: var(--text-primary); cursor: pointer; text-align: left; width: 100%; }}
    .species-dd-item:hover {{ background: rgba(56, 189, 248, 0.08); }}
    .species-dd-item.active {{ background: rgba(56, 189, 248, 0.15); border-color: #38bdf8; }}
    .species-dd-item-names {{ display: flex; flex-direction: column; min-width: 0; }}
    .species-dd-item-common {{ font-weight: 600; font-size: 0.88rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
    .species-dd-item-sci {{ font-size: 0.75rem; font-style: italic; color: var(--text-secondary); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
    .species-dd-item-count {{ font-size: 0.78rem; font-weight: 600; padding: 2px 7px; border-radius: 999px; background: rgba(56, 189, 248, 0.15); color: #38bdf8; flex-shrink: 0; }}
    .species-dd-detail {{ overflow-y: auto; display: flex; flex-direction: column; gap: 14px; min-height: 0; padding-right: 4px; }}
    .species-dd-detail-header {{ display: flex; justify-content: space-between; align-items: flex-start; gap: 12px; flex-wrap: wrap; border-bottom: 1px solid var(--border-color); padding-bottom: 10px; }}
    .species-dd-stats-row {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(115px, 1fr)); gap: 8px; }}
    .species-dd-stat {{ background: rgba(0, 0, 0, 0.15); border: 1px solid var(--border-color); border-radius: 6px; padding: 8px 10px; }}
    .species-dd-stat-label {{ font-size: 0.72rem; color: var(--text-secondary); text-transform: uppercase; letter-spacing: 0.03em; display: block; }}
    .species-dd-stat-val {{ font-size: 1.05rem; font-weight: 700; color: var(--text-primary); }}
    .species-dd-section h4 {{ margin: 0 0 8px 0; font-size: 0.85rem; color: var(--text-secondary); text-transform: uppercase; letter-spacing: 0.03em; }}
    .species-dd-chip-list {{ display: flex; flex-wrap: wrap; gap: 6px; }}
    .species-dd-chip {{ font-size: 0.8rem; padding: 4px 10px; border-radius: 999px; border: 1px solid var(--border-color); background: rgba(255, 255, 255, 0.03); }}
    .species-dd-folder {{ border: 1px solid var(--border-color); border-radius: 6px; margin-bottom: 8px; background: rgba(0, 0, 0, 0.12); }}
    .species-dd-folder summary {{ padding: 8px 10px; cursor: pointer; font-family: monospace; font-size: 0.8rem; display: flex; justify-content: space-between; align-items: center; gap: 8px; word-break: break-all; }}
    .species-dd-file-list {{ border-top: 1px solid var(--border-color); padding: 6px 10px; display: flex; flex-direction: column; gap: 4px; }}
    .species-dd-file-item {{ font-family: monospace; font-size: 0.76rem; color: var(--text-secondary); word-break: break-all; padding: 2px 0; }}

    /* Filters Bar */
    .controls-bar {{
      display: flex;
      flex-direction: column;
      gap: 12px;
      margin-bottom: 24px;
      background: var(--bg-card);
      border: 1px solid var(--border-color);
      border-radius: 12px;
      padding: 14px 16px;
    }}

    .controls-top-row {{
      display: flex;
      flex-wrap: wrap;
      gap: 16px;
      align-items: center;
      justify-content: space-between;
    }}

    .filter-section {{
      display: flex;
      align-items: center;
      gap: 10px;
      flex-wrap: wrap;
    }}

    .sub-pills-row {{
      display: flex;
      align-items: center;
      gap: 10px;
      flex-wrap: wrap;
      padding-top: 10px;
      border-top: 1px solid rgba(255, 255, 255, 0.05);
      transition: opacity 0.15s ease;
    }}

    .sub-pills-row.hidden {{
      display: none;
    }}

    .pills-group-label {{
      font-size: 0.72rem;
      font-weight: 700;
      text-transform: uppercase;
      letter-spacing: 0.05em;
      color: var(--text-muted);
      user-select: none;
    }}

    .search-box {{
      flex: 1;
      min-width: 260px;
      position: relative;
    }}

    .search-box input {{
      width: 100%;
      background: #0b0f19;
      border: 1px solid var(--border-color);
      border-radius: 8px;
      padding: 8px 12px 8px 36px;
      color: var(--text-primary);
      font-size: 0.875rem;
      outline: none;
      transition: border-color 0.15s ease;
    }}

    .search-box input:focus {{
      border-color: var(--border-focus);
    }}

    .search-icon {{
      position: absolute;
      left: 10px;
      top: 50%;
      transform: translateY(-50%);
      color: var(--text-muted);
      pointer-events: none;
    }}

    .filter-pills, .category-pills {{
      display: flex;
      gap: 8px;
      flex-wrap: wrap;
      align-items: center;
    }}

    .pill {{
      padding: 6px 14px;
      border-radius: 9999px;
      font-size: 0.8rem;
      font-weight: 600;
      cursor: pointer;
      background: #0b0f19;
      border: 1px solid var(--border-color);
      color: var(--text-secondary);
      transition: all 0.15s ease;
    }}

    .pill:hover, .pill.active {{
      background: var(--accent-blue);
      color: #ffffff;
      border-color: var(--accent-blue);
    }}

    .cat-pill {{
      padding: 4px 10px;
      border-radius: 9999px;
      font-size: 0.76rem;
      font-weight: 600;
      cursor: pointer;
      background: #0b0f19;
      border: 1px solid var(--border-color);
      color: var(--text-secondary);
      transition: all 0.15s ease;
      user-select: none;
    }}

    .cat-pill:hover, .cat-pill.active {{
      background: var(--accent-blue);
      color: #ffffff;
      border-color: var(--accent-blue);
    }}

    .badge-category {{
      display: inline-block;
      font-size: 0.7rem;
      font-weight: 600;
      text-transform: uppercase;
      letter-spacing: 0.04em;
      padding: 2px 6px;
      border-radius: 4px;
      background: rgba(148, 163, 184, 0.15);
      color: var(--text-secondary);
      vertical-align: middle;
    }}

    .badge-cat-bird {{
      background: rgba(59, 130, 246, 0.15);
      color: #60a5fa;
    }}

    .badge-cat-mammalia {{
      background: rgba(245, 158, 11, 0.15);
      color: #fbbf24;
    }}

    .badge-cat-insecta {{
      background: rgba(16, 185, 129, 0.15);
      color: #34d399;
    }}

    .badge-cat-scenery {{
      background: rgba(168, 85, 247, 0.15);
      color: #c084fc;
    }}

    /* Gallery Cards Grid */
    .gallery-grid {{
      display: grid;
      grid-template-columns: repeat(auto-fill, minmax(300px, 1fr));
      gap: 20px;
    }}

    .card {{
      background: var(--bg-card);
      border: 1px solid var(--border-color);
      border-radius: 12px;
      overflow: hidden;
      display: flex;
      flex-direction: column;
      transition: transform 0.15s ease, border-color 0.15s ease, box-shadow 0.15s ease;
    }}

    .card:hover {{
      transform: translateY(-2px);
      border-color: #3b82f6;
      box-shadow: 0 10px 25px -5px rgba(0, 0, 0, 0.4);
    }}

    .card-media {{
      position: relative;
      width: 100%;
      aspect-ratio: 4 / 3;
      background: #070a12;
      overflow: hidden;
      display: flex;
      align-items: center;
      justify-content: center;
    }}

    .card-media img {{
      width: 100%;
      height: 100%;
      object-fit: cover;
      display: block;
    }}

    .badge-tier {{
      position: absolute;
      top: 10px;
      right: 10px;
      font-size: 0.75rem;
      font-weight: 700;
      padding: 3px 8px;
      border-radius: 6px;
      backdrop-filter: blur(8px);
      -webkit-backdrop-filter: blur(8px);
    }}

    .badge-confirmed {{
      background: rgba(16, 185, 129, 0.9);
      color: #ffffff;
    }}

    .badge-review {{
      background: rgba(245, 158, 11, 0.9);
      color: #ffffff;
    }}

    .badge-nobird {{
      background: rgba(100, 116, 139, 0.9);
      color: #ffffff;
    }}

    .badge-review-state {{
      display: inline-block;
      font-size: 0.7rem;
      font-weight: 700;
      padding: 2px 7px;
      border-radius: 6px;
      margin-left: 6px;
      vertical-align: middle;
    }}

    .badge-validated {{
      background: rgba(59, 130, 246, 0.9);
      color: #ffffff;
    }}

    .badge-corrected {{
      background: rgba(168, 85, 247, 0.9);
      color: #ffffff;
    }}

    .btn-validate {{
      display: inline-flex;
      align-items: center;
      gap: 4px;
      padding: 5px 10px;
      border-radius: 6px;
      border: 1px solid rgba(59, 130, 246, 0.4);
      background: rgba(59, 130, 246, 0.12);
      color: #60a5fa;
      font-size: 0.78rem;
      font-weight: 600;
      cursor: pointer;
      transition: all 0.15s ease;
    }}

    .btn-validate:hover {{
      background: rgba(59, 130, 246, 0.25);
      border-color: #60a5fa;
    }}

    .card-body {{
      padding: 16px;
      display: flex;
      flex-direction: column;
      gap: 8px;
      flex: 1;
    }}

    .card-species-title {{
      font-size: 1.1rem;
      font-weight: 700;
      color: var(--text-primary);
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: 8px;
    }}

    .card-scientific {{
      font-size: 0.85rem;
      font-style: italic;
      color: var(--text-secondary);
    }}

    .card-date {{
      font-size: 0.78rem;
      color: var(--text-muted);
      margin-top: 4px;
      display: flex;
      align-items: center;
      gap: 4px;
    }}

    .card-location {{
      font-size: 0.78rem;
      color: var(--text-secondary);
      display: flex;
      align-items: center;
      gap: 4px;
    }}

    .card-path {{
      font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
      font-size: 0.72rem;
      color: #94a3b8;
      background: #0b0f19;
      padding: 4px 8px;
      border-radius: 6px;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      margin-top: 6px;
      border: 1px solid rgba(255, 255, 255, 0.05);
      cursor: pointer;
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 4px;
      transition: all 0.15s ease;
    }}

    .card-path:hover {{
      border-color: #3b82f6;
      color: #38bdf8;
      background: #111827;
    }}

    .card-path .path-icon {{
      font-size: 0.75rem;
      opacity: 0.7;
      flex-shrink: 0;
    }}

    .card-path:hover .path-icon {{
      opacity: 1;
    }}

    /* Asset Access Inspector Drawer */
    .inspector-drawer {{
      position: fixed;
      top: 0;
      right: -420px;
      width: 400px;
      max-width: 90vw;
      height: 100vh;
      background: var(--bg-card);
      border-left: 1px solid var(--border-color);
      box-shadow: -8px 0 25px rgba(0, 0, 0, 0.6);
      z-index: 60;
      display: flex;
      flex-direction: column;
      transition: right 0.25s cubic-bezier(0.16, 1, 0.3, 1);
    }}

    .inspector-drawer.open {{
      right: 0;
    }}

    .inspector-header {{
      padding: 16px 20px;
      background: #111827;
      border-bottom: 1px solid var(--border-color);
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
    }}

    .inspector-header-info {{
      min-width: 0;
    }}

    .inspector-title {{
      font-size: 1rem;
      font-weight: 700;
      color: var(--text-primary);
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
    }}

    .inspector-subtitle {{
      font-size: 0.75rem;
      color: var(--text-secondary);
      margin-top: 2px;
    }}

    .inspector-close {{
      background: transparent;
      border: none;
      color: var(--text-secondary);
      font-size: 1.4rem;
      cursor: pointer;
      padding: 4px;
      line-height: 1;
      border-radius: 6px;
    }}

    .inspector-close:hover {{
      color: var(--text-primary);
      background: rgba(255, 255, 255, 0.1);
    }}

    .inspector-body {{
      padding: 20px;
      overflow-y: auto;
      flex: 1;
      display: flex;
      flex-direction: column;
      gap: 16px;
    }}

    .inspector-section {{
      background: #0b0f19;
      border: 1px solid var(--border-color);
      border-radius: 10px;
      padding: 14px;
    }}

    .inspector-section-label {{
      font-size: 0.7rem;
      color: #64748b;
      text-transform: uppercase;
      font-weight: 700;
      letter-spacing: 0.05em;
      margin-bottom: 8px;
      display: flex;
      justify-content: space-between;
      align-items: center;
    }}

    .inspector-storage-badge {{
      display: inline-flex;
      align-items: center;
      gap: 6px;
      font-size: 0.75rem;
      font-weight: 600;
      padding: 4px 10px;
      border-radius: 6px;
      margin-bottom: 8px;
    }}

    .inspector-storage-badge.badge-local {{
      background: rgba(16, 185, 129, 0.15);
      color: #34d399;
      border: 1px solid #059669;
    }}

    .inspector-storage-badge.badge-cloud {{
      background: rgba(245, 158, 11, 0.15);
      color: #fbbf24;
      border: 1px solid #d97706;
    }}

    .inspector-storage-badge.badge-nas {{
      background: rgba(59, 130, 246, 0.15);
      color: #60a5fa;
      border: 1px solid #2563eb;
    }}

    .inspector-desc {{
      font-size: 0.75rem;
      color: var(--text-secondary);
      line-height: 1.4;
      margin: 0;
    }}

    .inspector-path-text {{
      font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
      font-size: 0.73rem;
      color: #f1f5f9;
      background: #151d30;
      border: 1px solid rgba(255, 255, 255, 0.08);
      border-radius: 6px;
      padding: 8px 10px;
      word-break: break-all;
      margin-top: 6px;
      line-height: 1.4;
    }}

    .inspector-companion-list {{
      display: flex;
      flex-direction: column;
      gap: 6px;
      margin-top: 6px;
    }}

    .inspector-companion-item {{
      display: flex;
      justify-content: space-between;
      align-items: center;
      background: #151d30;
      border: 1px solid rgba(255, 255, 255, 0.05);
      border-radius: 6px;
      padding: 6px 10px;
      font-size: 0.75rem;
      color: #cbd5e1;
    }}

    .inspector-cmd-box {{
      background: #151d30;
      border-left: 3px solid #3b82f6;
      border-radius: 0 6px 6px 0;
      padding: 8px 10px;
      font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
      font-size: 0.72rem;
      color: #38bdf8;
      word-break: break-all;
      display: flex;
      justify-content: space-between;
      align-items: center;
      gap: 8px;
      margin-top: 6px;
    }}

    .btn-inspector-action {{
      background: #2563eb;
      color: #ffffff;
      border: none;
      padding: 3px 8px;
      border-radius: 4px;
      font-size: 0.7rem;
      font-weight: 600;
      cursor: pointer;
      white-space: nowrap;
      transition: background 0.15s ease;
    }}

    .btn-inspector-action:hover {{
      background: #1d4ed8;
    }}

    .btn-inspector-action.btn-secondary-action {{
      background: #334155;
      color: #cbd5e1;
    }}

    .btn-inspector-action.btn-secondary-action:hover {{
      background: #475569;
    }}

    /* Global Toast Notification */
    .catalog-toast {{
      position: fixed;
      bottom: 24px;
      right: 24px;
      background: #1e293b;
      color: #f8fafc;
      border: 1px solid #3b82f6;
      border-radius: 8px;
      padding: 10px 16px;
      font-size: 0.8rem;
      font-weight: 500;
      box-shadow: 0 10px 25px rgba(0, 0, 0, 0.5);
      z-index: 100;
      opacity: 0;
      transform: translateY(10px);
      pointer-events: none;
      transition: all 0.25s cubic-bezier(0.16, 1, 0.3, 1);
    }}

    .catalog-toast.visible {{
      opacity: 1;
      transform: translateY(0);
    }}

    .card-actions {{
      margin-top: auto;
      padding-top: 12px;
      display: flex;
      gap: 8px;
    }}

    .btn-correct {{
      width: 100%;
      background: #1e293b;
      color: #cbd5e1;
      border: 1px solid var(--border-color);
      border-radius: 6px;
      padding: 6px 12px;
      font-size: 0.8rem;
      font-weight: 600;
      cursor: pointer;
      transition: all 0.15s ease;
      display: flex;
      align-items: center;
      justify-content: center;
      gap: 6px;
    }}

    .btn-correct:hover {{
      background: var(--accent-blue);
      color: #ffffff;
      border-color: var(--accent-blue);
    }}

    /* Cloud-Evicted / Fallback Tile */
    .card.evicted .badge-cloud {{
      display: inline-flex;
    }}

    .badge-cloud {{
      display: none;
      position: absolute;
      top: 10px;
      left: 10px;
      font-size: 0.72rem;
      font-weight: 700;
      padding: 3px 8px;
      border-radius: 6px;
      background: rgba(30, 41, 59, 0.85);
      color: #93c5fd;
      border: 1px solid rgba(147, 197, 253, 0.3);
      backdrop-filter: blur(8px);
      -webkit-backdrop-filter: blur(8px);
      align-items: center;
      gap: 4px;
    }}

    .card.is-evicted .badge-cloud {{
      display: inline-flex;
    }}

    .preview-fallback {{
      width: 100%;
      height: 100%;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      padding: 16px;
      text-align: center;
      background: radial-gradient(circle at center, #1e293b 0%, #0f172a 100%);
      color: var(--text-muted);
      gap: 8px;
    }}

    .preview-fallback-icon {{
      width: 36px;
      height: 36px;
      color: #64748b;
    }}

    .preview-fallback-text {{
      font-size: 0.8rem;
      font-weight: 600;
      color: #94a3b8;
    }}

    /* Card Selection & Multi-Select Styling */
    .card.selected {{
      border-color: var(--accent-blue);
      box-shadow: 0 0 0 2px var(--accent-blue), 0 10px 25px -5px rgba(59, 130, 246, 0.3);
      background: rgba(30, 58, 138, 0.15);
    }}

    .card-select-badge {{
      display: none;
      position: absolute;
      top: 10px;
      right: 10px;
      width: 22px;
      height: 22px;
      border-radius: 50%;
      background: var(--accent-blue);
      color: #ffffff;
      border: 2px solid #ffffff;
      align-items: center;
      justify-content: center;
      z-index: 5;
      box-shadow: 0 2px 4px rgba(0, 0, 0, 0.4);
    }}

    .card.selected .card-select-badge {{
      display: flex;
    }}

    /* Floating Selection Action Bar */
    .selection-bar {{
      position: fixed;
      bottom: 24px;
      left: 50%;
      transform: translateX(-50%) translateY(120px);
      background: rgba(15, 23, 42, 0.95);
      border: 1px solid rgba(59, 130, 246, 0.4);
      box-shadow: 0 20px 35px -5px rgba(0, 0, 0, 0.6), 0 0 15px rgba(59, 130, 246, 0.3);
      backdrop-filter: blur(12px);
      -webkit-backdrop-filter: blur(12px);
      padding: 10px 20px;
      border-radius: 9999px;
      display: flex;
      align-items: center;
      gap: 16px;
      z-index: 100;
      transition: transform 0.25s cubic-bezier(0.16, 1, 0.3, 1), opacity 0.25s ease;
      opacity: 0;
      pointer-events: none;
    }}

    .selection-bar.visible {{
      transform: translateX(-50%) translateY(0);
      opacity: 1;
      pointer-events: auto;
    }}

    .selection-bar-count {{
      font-size: 0.9rem;
      font-weight: 600;
      color: #f1f5f9;
      display: flex;
      align-items: center;
      gap: 6px;
    }}

    .selection-bar-count span {{
      background: var(--accent-blue);
      color: white;
      border-radius: 9999px;
      padding: 2px 8px;
      font-size: 0.8rem;
    }}

    .selection-bar-actions {{
      display: flex;
      align-items: center;
      gap: 8px;
    }}

    .preview-fallback-sub {{
      font-size: 0.7rem;
      color: #64748b;
    }}

    .btn-evicted-cmd {{
      margin-top: 6px;
      padding: 4px 8px;
      font-size: 0.72rem;
      font-weight: 500;
      color: #fff;
      background: var(--accent-blue, #2563eb);
      border: 1px solid rgba(255, 255, 255, 0.2);
      border-radius: 6px;
      cursor: pointer;
      display: inline-flex;
      align-items: center;
      gap: 4px;
      transition: background 0.15s ease;
    }}
    .btn-evicted-cmd:hover {{
      background: #1d4ed8;
    }}

    /* Pagination Bar */
    .pagination-bar {{
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 16px;
      margin-top: 32px;
      padding: 16px 20px;
      background: var(--bg-card);
      border: 1px solid var(--border-color);
      border-radius: 12px;
    }}

    .pagination-info {{
      font-size: 0.9rem;
      color: var(--text-secondary);
      font-weight: 500;
    }}

    .pagination-controls {{
      display: flex;
      align-items: center;
      gap: 6px;
    }}

    .pagination-btn {{
      padding: 6px 14px;
      font-size: 0.85rem;
      font-weight: 500;
      border-radius: 8px;
      background: var(--bg-primary);
      border: 1px solid var(--border-color);
      color: var(--text-primary);
      cursor: pointer;
      transition: background 0.15s ease, border-color 0.15s ease;
    }}

    .pagination-btn:hover:not(:disabled) {{
      background: #1e293b;
      border-color: #3b82f6;
    }}

    .pagination-btn:disabled {{
      opacity: 0.35;
      cursor: not-allowed;
    }}

    .pagination-pages {{
      display: flex;
      align-items: center;
      gap: 4px;
    }}

    .pagination-page-btn {{
      min-width: 34px;
      height: 34px;
      padding: 0 8px;
      display: flex;
      align-items: center;
      justify-content: center;
      font-size: 0.85rem;
      font-weight: 500;
      border-radius: 8px;
      background: var(--bg-primary);
      border: 1px solid var(--border-color);
      color: var(--text-secondary);
      cursor: pointer;
      transition: all 0.15s ease;
    }}

    .pagination-page-btn:hover {{
      border-color: #3b82f6;
      color: var(--text-primary);
    }}

    .pagination-page-btn.active {{
      background: #3b82f6;
      border-color: #3b82f6;
      color: #ffffff;
      font-weight: 600;
    }}

    .pagination-ellipsis {{
      padding: 0 4px;
      color: var(--text-muted);
      font-size: 0.85rem;
    }}

    .pagination-page-size {{
      display: flex;
      align-items: center;
      gap: 8px;
      font-size: 0.85rem;
      color: var(--text-secondary);
    }}

    .pagination-select {{
      background: var(--bg-primary);
      border: 1px solid var(--border-color);
      color: var(--text-primary);
      padding: 5px 10px;
      border-radius: 6px;
      font-size: 0.85rem;
      cursor: pointer;
      outline: none;
    }}

    .pagination-select:focus {{
      border-color: #3b82f6;
    }}

    /* Modal Backdrop and Drawer */
    .modal-backdrop {{
      position: fixed;
      top: 0;
      left: 0;
      right: 0;
      bottom: 0;
      background: rgba(0, 0, 0, 0.75);
      backdrop-filter: blur(6px);
      -webkit-backdrop-filter: blur(6px);
      display: none;
      align-items: center;
      justify-content: center;
      z-index: 200;
      padding: 20px;
    }}

    .modal-backdrop.open {{
      display: flex;
    }}

    .modal-box {{
      background: var(--bg-card);
      border: 1px solid var(--border-color);
      border-radius: 16px;
      width: 100%;
      max-width: 650px;
      max-height: 90vh;
      display: flex;
      flex-direction: column;
      overflow: hidden;
      box-shadow: 0 25px 50px -12px rgba(0, 0, 0, 0.7);
    }}

    .modal-header {{
      padding: 18px 24px;
      border-bottom: 1px solid var(--border-color);
      display: flex;
      justify-content: space-between;
      align-items: center;
    }}

    .modal-header h2 {{
      font-size: 1.15rem;
      font-weight: 700;
    }}

    .modal-close {{
      background: transparent;
      border: none;
      color: var(--text-muted);
      cursor: pointer;
      font-size: 1.25rem;
      line-height: 1;
      padding: 4px;
    }}

    .modal-close:hover {{
      color: var(--text-primary);
    }}

    .modal-body {{
      padding: 24px;
      overflow-y: auto;
      display: flex;
      flex-direction: column;
      gap: 18px;
    }}

    .selected-photo-row {{
      display: flex;
      gap: 16px;
      align-items: center;
      background: #0b0f19;
      border: 1px solid var(--border-color);
      border-radius: 10px;
      padding: 12px;
    }}

    .modal-thumb {{
      width: 70px;
      height: 70px;
      border-radius: 8px;
      object-fit: cover;
      background: #1e293b;
      flex-shrink: 0;
    }}

    .modal-photo-details {{
      display: flex;
      flex-direction: column;
      gap: 4px;
      min-width: 0;
    }}

    .modal-photo-name {{
      font-size: 0.95rem;
      font-weight: 700;
      color: var(--text-primary);
    }}

    .modal-photo-sub {{
      font-size: 0.775rem;
      color: var(--text-secondary);
      font-family: ui-monospace, monospace;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }}

    .autocomplete-wrap {{
      position: relative;
    }}

    .autocomplete-input {{
      width: 100%;
      background: #0b0f19;
      border: 1px solid var(--border-color);
      border-radius: 8px;
      padding: 10px 14px;
      color: var(--text-primary);
      font-size: 0.95rem;
      outline: none;
    }}

    .autocomplete-input:focus {{
      border-color: var(--border-focus);
    }}

    .suggestions-list {{
      position: absolute;
      top: calc(100% + 6px);
      left: 0;
      right: 0;
      background: #0f172a;
      border: 1px solid var(--border-color);
      border-radius: 8px;
      max-height: 220px;
      overflow-y: auto;
      z-index: 60;
      display: none;
      box-shadow: 0 10px 25px rgba(0, 0, 0, 0.5);
    }}

    .suggestions-list.open {{
      display: block;
    }}

    .suggestion-item {{
      padding: 10px 14px;
      cursor: pointer;
      font-size: 0.875rem;
      color: var(--text-primary);
      border-bottom: 1px solid rgba(255, 255, 255, 0.04);
    }}

    .suggestion-item:hover, .suggestion-item.highlighted {{
      background: var(--accent-blue);
      color: #ffffff;
    }}

    .command-box {{
      background: #070a12;
      border: 1px solid var(--border-color);
      border-radius: 8px;
      padding: 14px;
      font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
      font-size: 0.8rem;
      color: #38bdf8;
      white-space: pre-wrap;
      word-break: break-all;
      line-height: 1.6;
      max-height: 180px;
      overflow-y: auto;
    }}

    .modal-footer {{
      padding: 16px 24px;
      border-top: 1px solid var(--border-color);
      display: flex;
      justify-content: flex-end;
      gap: 12px;
    }}

    .empty-state {{
      grid-column: 1 / -1;
      text-align: center;
      padding: 60px 20px;
      color: var(--text-muted);
    }}

    /* Reclassification Diff Modal Styles */
    .diff-table-container {{
      min-height: 220px;
      max-height: 380px;
      flex-shrink: 0;
      overflow-y: auto;
      margin-top: 12px;
      border: 1px solid var(--border-color);
      border-radius: 8px;
      position: relative;
    }}

    .diff-table {{
      width: 100%;
      border-collapse: collapse;
      font-size: 0.85rem;
      text-align: left;
    }}

    .diff-table th {{
      position: sticky;
      top: 0;
      background: #111827;
      padding: 10px 12px;
      color: var(--text-secondary);
      border-bottom: 1px solid var(--border-color);
      z-index: 2;
    }}

    .diff-table td {{
      padding: 10px 12px;
      border-bottom: 1px solid rgba(255, 255, 255, 0.05);
      vertical-align: middle;
    }}

    .diff-table tr:hover {{
      background: rgba(255, 255, 255, 0.02);
    }}

    .diff-thumb {{
      width: 44px;
      height: 44px;
      border-radius: 6px;
      object-fit: cover;
      background: #000;
      display: inline-block;
      vertical-align: middle;
    }}

    .choice-pill-group {{
      display: inline-flex;
      background: rgba(255, 255, 255, 0.08);
      border-radius: 6px;
      padding: 2px;
      gap: 2px;
    }}

    .choice-pill {{
      padding: 4px 10px;
      border-radius: 4px;
      cursor: pointer;
      font-size: 0.75rem;
      font-weight: 600;
      border: none;
      background: transparent;
      color: var(--text-secondary);
      transition: all 0.15s ease;
    }}

    .choice-pill.active-take {{
      background: #10b981;
      color: #ffffff;
    }}

    .choice-pill.active-keep {{
      background: #3b82f6;
      color: #ffffff;
    }}

    .diff-header-bar {{
      display: flex;
      justify-content: space-between;
      align-items: center;
      padding: 8px 0;
      border-bottom: 1px solid var(--border-color);
      margin-bottom: 8px;
    }}

    .diff-bulk-btn {{
      padding: 5px 12px;
      font-size: 0.78rem;
      font-weight: 600;
      border-radius: 6px;
      cursor: pointer;
      border: 1px solid var(--border-color);
      background: var(--bg-card);
      color: var(--text-primary);
    }}

    .diff-bulk-btn:hover {{
      background: rgba(255, 255, 255, 0.1);
    }}
  </style>
</head>
<body>

<header>
  <div class="header-content">
    <div class="brand-title">
      <h1>{trip_name}</h1>
      <span class="badge-mode">{mode_display}</span>
      <div class="location-display-group">
        <span class="location-prefix">Location of the current directory:</span>
        <button class="badge-location" id="headerLocationBadge" onclick="openLocationModal()" title="View trip location for accurate regional bird classifications">
          📍 <span id="headerLocationText">{trip_location_display}</span>
        </button>
        <button class="btn-modify-locations" id="btnModifyLocations" onclick="openLocationModal()" title="Modify locations of directory and subdirectory">
          modify locations of directory and subdirectory
        </button>
      </div>
    </div>
    <div class="header-actions">
      <button class="btn btn-primary" id="btnMainReviewClassifications" onclick="openReclassifyReviewModal()" title="Review species classifications across photos" style="background: var(--accent-blue); color: #fff;">
        <svg width="15" height="15" fill="currentColor" viewBox="0 0 20 20" style="vertical-align: middle; margin-right: 4px;"><path d="M9 2a1 1 0 000 2h2a1 1 0 100-2H9z"/><path fill-rule="evenodd" d="M4 5a2 2 0 012-2 3 3 0 003 3h2a3 3 0 003-3 2 2 0 012 2v11a2 2 0 01-2 2H6a2 2 0 01-2-2V5zm9.707 5.707a1 1 0 00-1.414-1.414L9 12.586l-1.293-1.293a1 1 0 00-1.414 1.414l2 2a1 1 0 001.414 0l4-4z" clip-rule="evenodd"/></svg>
        Review your classifications
      </button>
      <button class="btn btn-secondary" id="btnCopyBatchScript" onclick="copyBatchScript()" title="Copy bash script for all queued mislabel corrections to clipboard. You must run this script in your terminal to sync the SQLite manifest, relink/rename files, and regenerate the catalog.">
        Copy Batch Script (<span id="batchCountCopy">0</span>)
      </button>
      <button class="btn btn-secondary" id="btnDownloadBatch" onclick="downloadBatchScript()" title="Download apply_corrections.sh for all queued mislabel corrections. You must run this script in your terminal (bash apply_corrections.sh) to sync the SQLite manifest, relink/rename files, and regenerate the catalog.">
        <svg width="16" height="16" fill="currentColor" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M3 17a1 1 0 011-1h12a1 1 0 110 2H4a1 1 0 01-1-1zm3.293-7.707a1 1 0 011.414 0L9 10.586V3a1 1 0 112 0v7.586l1.293-1.293a1 1 0 111.414 1.414l-3 3a1 1 0 01-1.414 0l-3-3a1 1 0 010-1.414z" clip-rule="evenodd"/></svg>
        Download apply_corrections.sh (<span id="batchCount">0</span>)
      </button>
      <button class="btn btn-secondary" id="btnEvictedFiles" onclick="openEvictedModal()" style="display:none;" title="View and download cloud-evicted photos">
        ☁️ Evicted Files (<span id="evictedFilesCount">0</span>)
      </button>
    </div>
  </div>
</header>

<div class="container">
  <div class="stats-grid">
    <div class="stat-card">
      <span class="stat-label">Total Photos</span>
      <span class="stat-val" id="statTotal">{total_photos}</span>
    </div>
    <div class="stat-card stat-species clickable" id="statSpeciesCard" role="button" tabindex="0" onclick="openSpeciesDeepDiveModal()" onkeydown="if(event.key==='Enter'||event.key===' '){{event.preventDefault();openSpeciesDeepDiveModal();}}" title="Click to explore species breakdown, locations, and photo paths">
      <span class="stat-label">Species Tally ↗</span>
      <span class="stat-val" id="statSpecies">{species_count}</span>
    </div>
    <div class="stat-card stat-confirmed">
      <span class="stat-label">Confirmed Species</span>
      <span class="stat-val" id="statConfirmed">{confirmed_count}</span>
    </div>
    <div class="stat-card stat-review">
      <span class="stat-label">Needs Review</span>
      <span class="stat-val" id="statReview">{needs_review_count}</span>
    </div>
  </div>

  <div class="controls-bar">
    <div class="controls-top-row">
      <div class="search-box">
        <svg class="search-icon" width="16" height="16" fill="currentColor" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M8 4a4 4 0 100 8 4 4 0 000-8zM2 8a6 6 0 1110.89 3.476l4.817 4.817a1 1 0 01-1.414 1.414l-4.816-4.816A6 6 0 012 8z" clip-rule="evenodd"/></svg>
        <input type="text" id="searchInput" placeholder="Search by species, category, location, date, or filename..." oninput="handleSearch()"/>
      </div>
      <div class="filter-section">
        <span class="pills-group-label">Status</span>
        <div class="filter-pills">
          <button class="pill active" data-filter="all" onclick="setFilter('all', this)">All</button>
          <button class="pill" data-filter="ConfirmedSpecies" onclick="setFilter('ConfirmedSpecies', this)">Confirmed (<span id="pillConfirmedCount">{confirmed_count}</span>)</button>
          <button class="pill" data-filter="NeedsReview" onclick="setFilter('NeedsReview', this)">Needs Review (<span id="pillNeedsReviewCount">{needs_review_count}</span>)</button>
          <button class="pill" data-filter="NoBirdDetected" onclick="setFilter('NoBirdDetected', this)">No Subject (<span id="pillNoBirdCount">{no_bird_count}</span>)</button>
          <button class="pill" data-filter="HumanValidated" onclick="setFilter('HumanValidated', this)">Human-Validated (<span id="pillValidatedCount">{human_validated_count}</span>)</button>
          <button class="pill" data-filter="HumanCorrected" onclick="setFilter('HumanCorrected', this)">Human-Corrected (<span id="pillCorrectedCount">{human_corrected_count}</span>)</button>
        </div>
      </div>
    </div>
    <div class="sub-pills-row" id="categorySubPillsRow">
      <span class="pills-group-label">Category</span>
      <div class="category-pills" id="categoryPills">
        <button class="pill category-pill active" data-category="all" onclick="setCategoryFilter('all', this)">All (<span id="catCountAll">{total_photos}</span>)</button>
        <button class="pill category-pill" data-category="Bird" onclick="setCategoryFilter('Bird', this)">Bird (<span id="catCountBird">{bird_count}</span>)</button>
        <button class="pill category-pill" data-category="Mammalia" onclick="setCategoryFilter('Mammalia', this)">Mammalia (<span id="catCountMammalia">{mammalia_count}</span>)</button>
        <button class="pill category-pill" data-category="Insecta" onclick="setCategoryFilter('Insecta', this)">Insecta (<span id="catCountInsecta">{insecta_count}</span>)</button>
        <button class="pill category-pill" data-category="Reptilia" onclick="setCategoryFilter('Reptilia', this)">Reptilia (<span id="catCountReptilia">{reptilia_count}</span>)</button>
        <button class="pill category-pill" data-category="Amphibia" onclick="setCategoryFilter('Amphibia', this)">Amphibia (<span id="catCountAmphibia">{amphibia_count}</span>)</button>
        <button class="pill category-pill" data-category="Scenery" onclick="setCategoryFilter('Scenery', this)">Scenery (<span id="catCountScenery">{scenery_count}</span>)</button>
        <button class="pill category-pill" data-category="Architecture" onclick="setCategoryFilter('Architecture', this)">Architecture (<span id="catCountArchitecture">{architecture_count}</span>)</button>
        <button class="pill category-pill" data-category="Portrait" onclick="setCategoryFilter('Portrait', this)">Portrait (<span id="catCountPortrait">{portrait_count}</span>)</button>
        <button class="pill category-pill" data-category="Abstract" onclick="setCategoryFilter('Abstract', this)">Abstract (<span id="catCountAbstract">{abstract_count}</span>)</button>
        <button class="pill category-pill" data-category="No_Subject_Detected" onclick="setCategoryFilter('No_Subject_Detected', this)">No Subject (<span id="catCountNoSubject">{no_subject_count}</span>)</button>
      </div>
    </div>
  </div>

  <div class="gallery-grid" id="galleryGrid">
    <!-- Populated by JavaScript -->
  </div>

  <!-- Pagination Controls Bar -->
  <div class="pagination-bar" id="paginationBar">
    <div class="pagination-info" id="paginationInfo">Showing 0 of 0 photos</div>
    <div class="pagination-controls" id="paginationControls">
      <button class="pagination-btn" id="btnPrevPage" onclick="goToPrevPage()">Previous</button>
      <div class="pagination-pages" id="paginationPages"></div>
      <button class="pagination-btn" id="btnNextPage" onclick="goToNextPage()">Next</button>
    </div>
    <div class="pagination-page-size">
      <label for="pageSizeSelect">Per page:</label>
      <select id="pageSizeSelect" class="pagination-select" onchange="handlePageSizeChange(this.value)">
        <option value="60" selected>60</option>
        <option value="120">120</option>
        <option value="240">240</option>
        <option value="all">All</option>
      </select>
    </div>
  </div>
</div>

<!-- Floating Multi-Selection Action Bar -->
<div class="selection-bar" id="selectionBar">
  <div class="selection-bar-count">
    Selected: <span id="selectedCountBadge">0</span>
  </div>
  <div class="selection-bar-actions">
    <button class="btn btn-secondary btn-sm" onclick="clearSelection()" title="Clear selection (Esc)" style="padding: 6px 12px; font-size: 0.8rem;">
      Clear
    </button>
    <button class="btn btn-primary btn-sm" id="btnValidateSelected" onclick="validateSelectedItems()" style="padding: 6px 14px; font-size: 0.8rem; background: #2563eb; color: #fff; font-weight: 600; border-radius: 9999px;">
      ✓ Mark Validated
    </button>
    <button class="btn btn-primary btn-sm" id="btnCorrectSelected" onclick="openModalForSelection()" style="padding: 6px 14px; font-size: 0.8rem; background: var(--accent-blue); color: #fff; font-weight: 600; border-radius: 9999px;">
      <svg width="14" height="14" fill="currentColor" viewBox="0 0 20 20" style="vertical-align: middle; margin-right: 4px;"><path d="M13.586 3.586a2 2 0 112.828 2.828l-.793.793-2.828-2.828.793-.793zM11.379 5.793L3 14.172V17h2.828l8.38-8.379-2.83-2.828z"/></svg>
      Correct Selected (<span id="selectedCountBtn">0</span>)
    </button>
  </div>
</div>

<!-- Mislabel Correction Modal -->
<div class="modal-backdrop" id="correctionModal">
  <div class="modal-box">
    <div class="modal-header">
      <h2>Correct Classification</h2>
      <button class="modal-close" onclick="closeModal()">&times;</button>
    </div>
    <div class="modal-body">
      <div class="selected-photo-row" id="modalPhotoSummary">
        <img id="modalPhotoThumb" class="modal-thumb" src="" alt="Thumbnail"/>
        <div class="modal-photo-details">
          <div class="modal-photo-name" id="modalCurrentSpecies">-</div>
          <div class="modal-photo-sub" id="modalCurrentPath">-</div>
        </div>
      </div>

      <div style="margin-bottom: 12px;">
        <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
          Category:
        </label>
        <div class="category-pills" id="modalCategoryPills" style="display: flex; flex-wrap: wrap; gap: 6px;">
          <button type="button" class="cat-pill active" data-modal-category="Bird" onclick="selectModalCategory('Bird')">Bird</button>
          <button type="button" class="cat-pill" data-modal-category="Mammalia" onclick="selectModalCategory('Mammalia')">Mammalia</button>
          <button type="button" class="cat-pill" data-modal-category="Reptilia" onclick="selectModalCategory('Reptilia')">Reptilia</button>
          <button type="button" class="cat-pill" data-modal-category="Amphibia" onclick="selectModalCategory('Amphibia')">Amphibia</button>
          <button type="button" class="cat-pill" data-modal-category="Insecta" onclick="selectModalCategory('Insecta')">Insecta</button>
          <button type="button" class="cat-pill" data-modal-category="Scenery" onclick="selectModalCategory('Scenery')">Scenery</button>
          <button type="button" class="cat-pill" data-modal-category="Portrait" onclick="selectModalCategory('Portrait')">Portrait</button>
          <button type="button" class="cat-pill" data-modal-category="Architecture" onclick="selectModalCategory('Architecture')">Architecture</button>
          <button type="button" class="cat-pill" data-modal-category="Abstract" onclick="selectModalCategory('Abstract')">Abstract</button>
          <button type="button" class="cat-pill" data-modal-category="No_Subject_Detected" onclick="selectModalCategory('No_Subject_Detected')">No Subject</button>
        </div>
      </div>

      <div>
        <label id="modalSpeciesLabel" style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
          Select Correct Species / Subject:
        </label>
        <div class="autocomplete-wrap">
          <input type="text" id="speciesSearchInput" class="autocomplete-input" placeholder="Start typing bird name (e.g. Painted Stork)..." autocomplete="off" oninput="handleSpeciesAutocomplete()"/>
          <div class="suggestions-list" id="speciesSuggestions"></div>
        </div>
      </div>

      <div>
        <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
          Generated Correction Command (`avicull correct` / `mv`):
        </label>
        <div style="font-size: 0.78rem; color: var(--text-muted); margin-bottom: 6px;">
          Note: Run from the catalog directory or execute apply_corrections.sh to sync the SQLite manifest and relink/rename files.
        </div>
        <div class="command-box" id="commandOutput">Select a species above to compute destination filename and avicull correct command...</div>
      </div>
    </div>
    <div class="modal-footer">
      <button class="btn btn-secondary" id="btnValidateModal" onclick="validateActiveModalItems()" style="border-color: rgba(59, 130, 246, 0.5); color: #60a5fa;">✓ Validate</button>
      <button class="btn btn-secondary" id="btnCopyCommand" onclick="copyCurrentCommand()">Copy Command</button>
      <button class="btn btn-primary" id="btnAddToBatch" onclick="addToBatch()">Add to Batch Script</button>
    </div>
  </div>
</div>

<!-- Trip Location Override Modal -->
<div class="modal-backdrop" id="locationModal">
  <div class="modal-box">
    <div class="modal-header">
      <h2>Update Trip Geographic Location</h2>
      <button class="modal-close" onclick="closeLocationModal()">&times;</button>
    </div>
    <div class="modal-body">
      <div style="display:flex;gap:8px;margin-bottom:16px;border-bottom:1px solid var(--border-color);padding-bottom:8px;">
        <button id="tabSingle" class="btn btn-secondary" onclick="switchLocationTab('single')"
                style="font-size:0.8rem;padding:4px 12px;background:var(--accent-blue);">Single / Selection</button>
        <button id="tabBulk" class="btn btn-secondary" onclick="switchLocationTab('bulk')"
                style="font-size:0.8rem;padding:4px 12px;">Directory Overrides</button>
      </div>

      <div id="locationSinglePanel">
        <div style="font-size: 0.85rem; color: var(--text-secondary); margin-bottom: 12px; line-height: 1.5;">
          Assigning GPS coordinates or an eBird gazetteer region refines the Bayesian priors used during classification, elevating local species probabilities and suppressing non-native false positives.
        </div>

        <div>
          <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
            Location Scope / Target:
          </label>
          <select id="locationScopeSelect" class="autocomplete-input" style="margin-bottom: 12px;" onchange="handleLocationScopeChange()">
            <option value="trip">Whole Trip / Directory</option>
            <option value="directory">Subdirectory / Sub-folder...</option>
            <option value="selection">Selected Photos (<span id="locationScopeCount">0</span>)</option>
          </select>
        </div>

        <div id="locationSubdirRow" style="display: none; margin-bottom: 12px;">
          <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
            Select Subdirectory / Sub-folder:
          </label>
          <select id="locationSubdirSelect" class="autocomplete-input" onchange="handleLocationInput()">
            <option value="">-- Choose Subdirectory --</option>
          </select>
        </div>

        <div>
          <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
            Location (Place Name, Coordinates, DMS, or Google Maps URL):
          </label>
          <input type="text" id="locationInput" class="autocomplete-input" placeholder="e.g. 34.1526, 77.5771, 34°09'N 77°34'E, Google Maps URL, or Leh" autocomplete="off" oninput="handleLocationInput()"/>
        </div>

        <div style="margin-top: 10px; margin-bottom: 6px;">
          <label style="display: flex; align-items: center; gap: 8px; font-size: 0.85rem; color: var(--text-primary); cursor: pointer; user-select: none;">
            <input type="checkbox" id="reclassifyOnLocationChange" checked onchange="handleLocationInput()" style="cursor: pointer;"/>
            Reclassify on location change (--reclassify)
          </label>
        </div>

        <div>
          <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
            Generated Location Command (`avicull location`):
          </label>
          <div class="command-box" id="locationCommandOutput">Enter a location name or coordinates above to generate location command...</div>
        </div>
      </div>

      <div id="bulkLocationPanel" style="display:none;">
        <p style="font-size:0.82rem; color:var(--text-secondary); margin-bottom:8px;">
          Set a different location for each subdirectory. Each row generates an independent
          <code>avicull location --dir … --location …</code> command.
        </p>
        <div id="bulkLocationRows"></div>
        <button class="btn btn-secondary" style="margin-top:8px;" onclick="addBulkLocationRow()">+ Add Directory Row</button>
        <div style="margin-top: 10px; margin-bottom: 6px;">
          <label style="display: flex; align-items: center; gap: 8px; font-size: 0.85rem; color: var(--text-primary); cursor: pointer; user-select: none;">
            <input type="checkbox" id="bulkReclassifyOnLocationChange" checked onchange="renderBulkLocationPreview()" style="cursor: pointer;"/>
            Reclassify on location change (--reclassify)
          </label>
        </div>
        <div style="margin-top:14px;">
          <label style="font-size:0.85rem;font-weight:600;color:var(--text-secondary);margin-bottom:6px;display:block;">
            Generated Commands:
          </label>
          <div class="command-box" id="bulkLocationCommandOutput">Add rows above to generate commands…</div>
        </div>
        <div style="display:flex;gap:8px;margin-top:8px;">
          <button class="btn btn-secondary" onclick="copyBulkLocationCommands()">Copy Commands</button>
          <button class="btn btn-primary" onclick="openReclassifyReviewModal()">Review your classifications</button>
          <button class="btn btn-primary" onclick="applyBulkLocationBatch()">Add to Batch Script</button>
        </div>
      </div>
    </div>
    <div class="modal-footer" id="locationModalFooter">
      <button class="btn btn-secondary" id="btnCopyLocationCommand" onclick="copyLocationCommand()">Copy Command</button>
      <button class="btn btn-primary" id="btnReclassifyModalTrigger" onclick="openReclassifyReviewModal()">Review your classifications</button>
      <button class="btn btn-primary" id="btnAddLocationToBatch" onclick="addLocationToBatch()">Add to Batch Script</button>
    </div>
  </div>
</div>

<!-- Reclassification Review / Diff Modal -->
<div class="modal-backdrop" id="reclassifyModal">
  <div class="modal-box" style="max-width: 780px;">
    <div class="modal-header">
      <h2>Review Your Classifications</h2>
      <button class="modal-close" onclick="closeReclassifyModal()">&times;</button>
    </div>
    <div class="modal-body">
      <div style="font-size: 0.85rem; color: var(--text-secondary); margin-bottom: 8px;">
        Location priors have recalculated potential species probabilities. Review proposed reclassifications below<span id="reclassifyScopeDesc" style="font-weight:600;color:var(--text-primary);"></span>:
      </div>

      <div class="diff-header-bar">
        <div>
          <button class="diff-bulk-btn" id="btnTakeAll" onclick="setAllReclassifyChoices('take')">✓ Take All</button>
          <button class="diff-bulk-btn" id="btnKeepAll" onclick="setAllReclassifyChoices('keep')" style="margin-left: 6px;">✕ Keep All</button>
        </div>
        <div style="font-size: 0.8rem; color: var(--text-muted);">
          Items to update: <span id="reclassifyChangeCount">0</span>
        </div>
      </div>

      <div class="diff-table-container">
        <table class="diff-table">
          <thead>
            <tr>
              <th style="width: 50px;">Photo</th>
              <th>Current Species</th>
              <th>Proposed Species</th>
              <th style="width: 140px; text-align: right;">Action</th>
            </tr>
          </thead>
          <tbody id="reclassifyDiffTableBody">
            <!-- Populated by JavaScript -->
          </tbody>
        </table>
      </div>

      <div style="margin-top: 14px;">
        <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
          Generated Batch Script Commands:
        </label>
        <div class="command-box" id="reclassifyCommandOutput">Review choices above to generate commands...</div>
      </div>
    </div>
    <div class="modal-footer">
      <button class="btn btn-secondary" onclick="closeReclassifyModal()">Cancel</button>
      <button class="btn btn-secondary" id="btnCopyReclassifyCommand" onclick="copyReclassifyCommand()">Copy Commands</button>
      <button class="btn btn-primary" id="btnApplyReclassifyBatch" onclick="applyReclassifyBatch()">Add to Batch Script</button>
    </div>
  </div>
</div>

<!-- Cloud-Evicted Files Modal -->
<div class="modal-backdrop" id="evictedModal">
  <div class="modal-box" style="max-width: 760px;">
    <div class="modal-header">
      <h2>Cloud-Evicted Files (<span id="evictedModalCount">0</span>)</h2>
      <button class="modal-close" onclick="closeEvictedModal()">&times;</button>
    </div>
    <div class="modal-body">
      <div style="font-size: 0.85rem; color: var(--text-secondary); margin-bottom: 12px; line-height: 1.4;">
        The following photos are marked as dataless faults on macOS FileProvider (iCloud Drive / cloud storage). Their metadata and classifications are cached locally, but full image payloads are currently offloaded to cloud storage.
      </div>
      <div id="evictedListContainer" style="max-height: 320px; overflow-y: auto; border: 1px solid var(--border-color); border-radius: 6px; padding: 8px; background: rgba(0,0,0,0.02); font-family: monospace; font-size: 0.8rem;">
      </div>
      <div style="margin-top: 14px;">
        <label style="font-size: 0.85rem; font-weight: 600; color: var(--text-secondary); margin-bottom: 6px; display: block;">
          Download / Materialize Command:
        </label>
        <div class="command-box" id="evictedCommandOutput">Select or view script below…</div>
      </div>
    </div>
    <div class="modal-footer">
      <button class="btn btn-secondary" onclick="closeEvictedModal()">Close</button>
      <button class="btn btn-secondary" onclick="copyEvictedBatchScript()">Copy Download Script</button>
      <button class="btn btn-primary" onclick="downloadEvictedBatchScript()">Download materialize_evicted.sh</button>
    </div>
  </div>
</div>

<!-- Species Deep Dive Modal -->
<div class="modal-backdrop" id="speciesDeepDiveModal" onclick="if(event.target===this)closeSpeciesDeepDiveModal()">
  <div class="modal-box species-dd-box">
    <div class="modal-header">
      <h2>Species Deep Dive (<span id="speciesDdTotalCount">0</span>)</h2>
      <button class="modal-close" onclick="closeSpeciesDeepDiveModal()">&times;</button>
    </div>
    <div class="modal-body species-dd-body">
      <div class="species-dd-sidebar">
        <div class="species-dd-controls">
          <input type="text" id="speciesDdSearchInput" placeholder="Filter species..." oninput="renderSpeciesDeepDiveList()" />
          <button class="btn btn-secondary" id="speciesDdSortBtn" onclick="toggleSpeciesDeepDiveSort()" title="Toggle sort order" style="padding: 6px 10px; font-size: 0.78rem; white-space: nowrap;">Count ↓</button>
        </div>
        <div class="species-dd-pills" id="speciesDdCategoryPills"></div>
        <div class="species-dd-list" id="speciesDdList"></div>
      </div>
      <div class="species-dd-detail" id="speciesDdDetail">
        <div style="color: var(--text-secondary); font-size: 0.9rem; padding: 24px 0;">Select a species to view image stats, locations, and file paths.</div>
      </div>
    </div>
    <div class="modal-footer">
      <button class="btn btn-secondary" onclick="closeSpeciesDeepDiveModal()">Close</button>
    </div>
  </div>
</div>

<!-- Asset Access Inspector Drawer -->
<div class="inspector-drawer" id="assetInspectorDrawer">
  <div class="inspector-header">
    <div class="inspector-header-info">
      <div class="inspector-title" id="inspectorTitle">Asset Access Details</div>
      <div class="inspector-subtitle" id="inspectorSubtitle">-</div>
    </div>
    <button class="inspector-close" onclick="closeAssetInspector()" title="Close Inspector (Esc)">&times;</button>
  </div>
  <div class="inspector-body" id="inspectorBody">
    <!-- Populated by JavaScript -->
  </div>
</div>

<!-- Global Toast Notification -->
<div class="catalog-toast" id="catalogToast">Copied to clipboard</div>

<!-- Embedded JSON Data for Offline Interactivity -->
<script src="avicull_catalog_files/inat_vertebrates.js"></script>
<script id="catalog-data" type="application/json">
{json_data}
</script>

<script>
  let CATALOG_DATA = {{}};
  let activeInspectorItemId = null;
  let toastTimeoutId = null;

  function showToast(message) {{
    const toast = document.getElementById('catalogToast');
    if (!toast) return;
    toast.textContent = message;
    toast.classList.add('visible');
    if (toastTimeoutId) clearTimeout(toastTimeoutId);
    toastTimeoutId = setTimeout(() => {{
      toast.classList.remove('visible');
      toastTimeoutId = null;
    }}, 2200);
  }}

  function copyTextToClipboard(text, successMsg) {{
    navigator.clipboard.writeText(text).then(() => {{
      showToast(successMsg || 'Copied to clipboard!');
    }}).catch(() => {{
      prompt('Copy text:', text);
    }});
  }}

  function openAssetInspector(itemId) {{
    const item = items.find(i => i.id === itemId);
    if (!item) return;

    activeInspectorItemId = itemId;
    const drawer = document.getElementById('assetInspectorDrawer');
    if (!drawer) return;

    const titleEl = document.getElementById('inspectorTitle');
    const subtitleEl = document.getElementById('inspectorSubtitle');
    const bodyEl = document.getElementById('inspectorBody');

    if (titleEl) titleEl.textContent = item.assigned_species || item.original_stem || 'Asset Details';
    if (subtitleEl) subtitleEl.textContent = 'Stem: ' + (item.original_stem || '') + ' • ' + (item.category || 'Photo');

    // Determine storage state
    const isLocal = item.is_local !== false;
    const pathLower = (item.current_path || '').toLowerCase();
    const isCloudPath = pathLower.includes('mobile documents') || pathLower.includes('clouddocs') || pathLower.includes('dropbox') || pathLower.includes('onedrive');
    const isNasPath = (item.current_path || '').startsWith('/Volumes/') && !isCloudPath;

    let storageBadgeClass = 'badge-local';
    let storageBadgeText = '🟢 Local APFS';
    let storageDescription = 'High-resolution primary image and metadata sidecars are present and immediately available on your local drive.';

    if (!isLocal || isCloudPath) {{
      if (!isLocal) {{
        storageBadgeClass = 'badge-cloud';
        storageBadgeText = '☁️ Cloud Evicted (Darwin SF_DATALESS)';
        storageDescription = 'Local payload has been evicted to save space. Previews render from the local catalog cache. The original file can be hydrated on demand.';
      }} else if (isCloudPath) {{
        storageBadgeClass = 'badge-cloud';
        storageBadgeText = '☁️ Cloud Storage (Synced Local)';
        storageDescription = 'File is synced locally via cloud drive (iCloud/Dropbox/OneDrive).';
      }}
    }} else if (isNasPath) {{
      storageBadgeClass = 'badge-nas';
      storageBadgeText = '🌐 NAS Directory Mount';
      storageDescription = 'File is hosted on an external or network-attached storage volume under /Volumes.';
    }}

    // Companion files markup
    const companions = item.companion_files || [];
    const sidecars = item.sidecar_files || [];
    const allCompanions = companions.concat(sidecars);

    let companionSection = '';
    if (allCompanions.length > 0) {{
      const companionItems = allCompanions.map(f => {{
        return `
          <div class="inspector-companion-item">
            <span style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap; margin-right: 8px;">${{escHtml(f)}}</span>
            <button class="btn-inspector-action btn-secondary-action" data-copy-text="${{escHtml(f)}}" data-copy-msg="Copied companion path!" onclick="copyTextToClipboard(this.dataset.copyText, this.dataset.copyMsg)">Copy</button>
          </div>
        `;
      }}).join('');

      const allPathsText = [item.current_path].concat(allCompanions).join('\\n');

      companionSection = `
        <div class="inspector-section">
          <div class="inspector-section-label">
            <span>Companion & Sidecars (${{allCompanions.length}})</span>
            <button class="btn-inspector-action btn-secondary-action" data-copy-text="${{escHtml(allPathsText)}}" data-copy-msg="Copied all bundle paths!" onclick="copyTextToClipboard(this.dataset.copyText, this.dataset.copyMsg)">Copy All</button>
          </div>
          <div class="inspector-companion-list">
            ${{companionItems}}
          </div>
        </div>
      `;
    }}

    // Shell commands
    const targetPath = item.current_path || item.primary_filename;
    const escTarget = escapeShellArg(targetPath);
    const escCatalogDir = CATALOG_DATA.catalog_dir ? escapeShellArg(CATALOG_DATA.catalog_dir) : '';
    const cdPrefix = escCatalogDir ? `cd "${{escCatalogDir}}" && ` : '';
    const finderCmd = `${{cdPrefix}}open -R "${{escTarget}}"`;

    let actionsMarkup = `
      <div style="margin-bottom: 8px;">
        <div style="font-size: 0.68rem; color: #94a3b8; margin-bottom: 2px;">Reveal in macOS Finder:</div>
        <div class="inspector-cmd-box">
          <span style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap;">${{escHtml(finderCmd)}}</span>
          <button class="btn-inspector-action btn-secondary-action" data-copy-text="${{escHtml(finderCmd)}}" data-copy-msg="Copied Finder reveal command!" onclick="copyTextToClipboard(this.dataset.copyText, this.dataset.copyMsg)">Copy</button>
        </div>
      </div>
    `;

    if (!isLocal) {{
      const hydrateCmd = `${{cdPrefix}}head -c 1 "${{escTarget}}" > /dev/null 2>&1`;
      actionsMarkup += `
        <div>
          <div style="font-size: 0.68rem; color: #94a3b8; margin-bottom: 2px;">⚡ Hydrate this RAW from Cloud without downloading entire trip:</div>
          <div class="inspector-cmd-box">
            <span style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap;">${{escHtml(hydrateCmd)}}</span>
            <button class="btn-inspector-action" data-copy-text="${{escHtml(hydrateCmd)}}" data-copy-msg="Copied cloud hydration command!" onclick="copyTextToClipboard(this.dataset.copyText, this.dataset.copyMsg)">Copy</button>
          </div>
        </div>
      `;
    }}

    if (bodyEl) {{
      bodyEl.innerHTML = `
        <div class="inspector-section">
          <div class="inspector-section-label">Storage Health & Location</div>
          <div class="inspector-storage-badge ${{storageBadgeClass}}">${{storageBadgeText}}</div>
          <p class="inspector-desc">${{storageDescription}}</p>
        </div>

        <div class="inspector-section">
          <div class="inspector-section-label">
            <span>Primary Master Path</span>
            <button class="btn-inspector-action" data-copy-text="${{escHtml(targetPath)}}" data-copy-msg="Copied primary file path!" onclick="copyTextToClipboard(this.dataset.copyText, this.dataset.copyMsg)">Copy Path</button>
          </div>
          <div class="inspector-path-text">${{targetPath}}</div>
        </div>

        ${{companionSection}}

        <div class="inspector-section">
          <div class="inspector-section-label">One-Click Terminal / Finder Actions</div>
          ${{actionsMarkup}}
        </div>
      `;
    }}

    drawer.classList.add('open');
  }}

  function closeAssetInspector() {{
    activeInspectorItemId = null;
    const drawer = document.getElementById('assetInspectorDrawer');
    if (drawer) {{
      drawer.classList.remove('open');
    }}
  }}

  const AssetCategory = Object.freeze({{
    BIRD: 'Bird',
    MAMMALIA: 'Mammalia',
    INSECTA: 'Insecta',
    HERPETOFAUNA: 'Herpetofauna',
    REPTILIA: 'Reptilia',
    AMPHIBIA: 'Amphibia',
    SCENERY: 'Scenery',
    PORTRAIT: 'Portrait',
    ARCHITECTURE: 'Architecture',
    ABSTRACT: 'Abstract',
    NO_SUBJECT_DETECTED: 'No_Subject_Detected',
    UNKNOWN: 'Unknown'
  }});

  const RoutingTier = Object.freeze({{
    CONFIRMED_SPECIES: 'ConfirmedSpecies',
    NEEDS_REVIEW: 'NeedsReview',
    NO_BIRD_DETECTED: 'NoBirdDetected'
  }});
  function resolveLiveCatalogDir(fallbackDir, loc) {{
    try {{
      const locationObj = loc || (typeof window !== 'undefined' ? window.location : null);
      if (locationObj && locationObj.protocol === 'file:' && locationObj.pathname) {{
        let decodedPath = decodeURIComponent(locationObj.pathname);
        const slashIdx = decodedPath.lastIndexOf('/');
        if (slashIdx > 0) {{
          decodedPath = decodedPath.substring(0, slashIdx);
          if (/^\/[A-Za-z]:\//.test(decodedPath)) {{
            decodedPath = decodedPath.substring(1);
          }}
          if (decodedPath) return decodedPath;
        }}
      }}
    }} catch (_e) {{}}
    return fallbackDir || '';
  }}

  try {{
    const el = document.getElementById('catalog-data');
    if (el) {{
      CATALOG_DATA = JSON.parse(el.textContent);
      CATALOG_DATA.catalog_dir = resolveLiveCatalogDir(CATALOG_DATA.catalog_dir);
    }}
  }} catch (e) {{
    console.error("Failed to parse catalog-data:", e);
  }}

  const items = CATALOG_DATA.items || [];
  const speciesList = CATALOG_DATA.species_list || [];
  const multiTaxaList = (CATALOG_DATA.multi_taxa || []).concat(
    typeof window !== 'undefined' && Array.isArray(window.INAT_VERTEBRATES) ? window.INAT_VERTEBRATES : []
  );
  let currentFilter = 'all';
  let currentCategory = 'all';
  let searchQuery = '';
  let activeModalItem = null;
  let activeModalItems = [];
  let activeModalCategory = 'Bird';
  let batchCommands = [];
  let selectedIds = new Set();
  let lastSelectedId = null;

  let currentPage = 1;
  let pageSize = 60;
  let thumbnailBatchToken = 0;
  let highResUpgradeQueue = [];
  let highResActiveWorkers = 0;
  const MAX_HIGH_RES_CONCURRENCY = 2;

  const RAW_EXTENSIONS = new Set(['cr2', 'cr3', 'nef', 'arw', 'dng', 'orf', 'rw2', 'pef', 'raf', 'sr2', 'srf']);

  function isRawFormat(path) {{
    if (!path) return false;
    const clean = String(path).split('?')[0].split('#')[0];
    const parts = clean.split('.');
    if (parts.length <= 1) return false;
    const ext = parts[parts.length - 1].toLowerCase();
    return RAW_EXTENSIONS.has(ext);
  }}

  function normalizeSearchText(str) {{
    if (!str) return '';
    return String(str)
      .toLowerCase()
      .replace(/['’]/g, '')
      .replace(/[-_,/\s]+/g, ' ')
      .trim();
  }}

  function refreshItemSearchIndex(item) {{
    const itemCat = item.category || AssetCategory.NO_SUBJECT_DETECTED;
    const topPredTerms = Array.isArray(item.top_predictions)
      ? item.top_predictions.flatMap(p => [p && p.common_name, p && p.scientific_name])
      : [];
    const searchFields = [...new Set([
      item.assigned_species,
      item.scientific_name,
      itemCat,
      item.location_name,
      item.capture_date,
      item.primary_filename,
      item.original_stem,
      ...topPredTerms
    ].filter(Boolean))];
    item._searchIndex = searchFields.join(' ').toLowerCase();
    item._searchNormalizedIndex = searchFields.map(normalizeSearchText).filter(Boolean).join(' ');
  }}

  // Pre-index search tokens on items for instant sub-millisecond filtering without memory pressure
  items.forEach(refreshItemSearchIndex);

  function escHtml(str) {{
    if (!str) return '';
    return String(str)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }}

  function escapeShellArg(str) {{
    if (!str) return '';
    return String(str)
      .replace(/\\/g, '\\\\')
      .replace(/"/g, '\\"')
      .replace(/\$/g, '\\$')
      .replace(/`/g, '\\`');
  }}

  function updateBatchUI() {{
    const count = batchCommands.length;
    const batchCountEl = document.getElementById('batchCount');
    if (batchCountEl) batchCountEl.textContent = count;
    const batchCountCopyEl = document.getElementById('batchCountCopy');
    if (batchCountCopyEl) batchCountCopyEl.textContent = count;
  }}

  function sanitizeMediaUri(uri) {{
    if (!uri) return "";
    const trimmed = String(uri).trim();
    // Allow safe data URIs, local file URLs, or relative paths
    if (trimmed.startsWith('data:image/') || trimmed.startsWith('file://') || trimmed.startsWith('/') || trimmed.startsWith('./') || !trimmed.includes(':')) {{
      return trimmed;
    }}
    return "";
  }}

  function sanitizeSlug(name) {{
    if (!name) return "";
    return name
      .replace(/'/g, '')
      .replace(/\s+/g, '_')
      .replace(/[^a-zA-Z0-9_-]/g, '_')
      .replace(/_+/g, '_')
      .replace(/^_+|_+$/g, '');
  }}

  function attemptHighResSwap(img, item) {{
    if (!img || !item) return;
    const isLocal = item.is_local !== false;
    const localSrc = item.local_src || item.preview_url;
    if (!isLocal || !localSrc) return;
    // Skip camera RAW formats that browsers cannot display, preventing wasteful multi-megabyte transfers over NFS
    if (isRawFormat(localSrc)) return;

    const probe = new Image();
    probe.onload = () => {{
      img.src = localSrc;
    }};
    probe.onerror = () => {{
      // Gracefully keep embedded thumbnail baseline; tag card as cloud/evicted
      const card = img.closest ? img.closest('.card') : document.getElementById('card-' + item.id);
      if (card) {{
        card.classList.add('evicted');
      }}
    }};
    probe.src = localSrc;
  }}

  function handleImageError(img, itemId) {{
    const item = items.find(i => i.id === itemId);
    const embeddedUri = item ? item.embedded_thumb_data_uri : null;
    const fallbackThumb = (item ? item.thumb_src : null) || img.dataset.thumbSrc;

    // First attempt to fall back to embedded data URI if high-res failed
    if (embeddedUri && img.src !== embeddedUri) {{
      img.onerror = function() {{
        if (fallbackThumb && img.src !== fallbackThumb) {{
          img.onerror = function() {{ handleFinalImageFallback(img, itemId); }};
          img.src = fallbackThumb;
        }} else {{
          handleFinalImageFallback(img, itemId);
        }}
      }};
      img.src = embeddedUri;
      const card = img.closest ? img.closest('.card') : null;
      if (card) {{
        card.classList.add('evicted');
      }}
      return;
    }}

    // Secondary fallback to thumbSrc
    if (fallbackThumb && img.src !== fallbackThumb) {{
      img.onerror = function() {{ handleFinalImageFallback(img, itemId); }};
      img.src = fallbackThumb;
      const card = img.closest ? img.closest('.card') : null;
      if (card) {{
        card.classList.add('evicted');
      }}
      return;
    }}

    handleFinalImageFallback(img, itemId);
  }}

  function handleFinalImageFallback(img, itemId) {{
    const parent = img.parentElement;
    if (!parent) return;
    const item = items.find(i => i.id === itemId);
    const filename = item ? item.primary_filename : "File";
    const isEvicted = item && item.is_local === false;
    const subMsg = isEvicted
      ? "Preview Unavailable (Cloud Evicted or Unsupported RAW)"
      : "Preview Unavailable (Preview Missing or Unsupported RAW)";
    const cmdBtn = isEvicted
      ? `<button class="btn-evicted-cmd" onclick="copyEvictedMaterializeCmd('${{itemId}}', event)" title="Copy terminal command to download this photo locally">📥 Copy Download Command</button>`
      : `<button class="btn-evicted-cmd" onclick="copyRenderCatalogCmd(event)" title="Copy terminal command to render previews">⚙️ Copy Render Command</button>`;

    parent.innerHTML = `
      <div class="preview-fallback">
        <svg class="preview-fallback-icon" fill="none" stroke="currentColor" viewBox="0 0 24 24">
          <path stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5" d="M3 15a4 4 0 004 4h9a5 5 0 10-.1-9.999 5.002 5.002 0 00-9.78 2.096A4.001 4.001 0 003 15z"></path>
        </svg>
        <div class="preview-fallback-text">${{escHtml(filename)}}</div>
        <div class="preview-fallback-sub">${{subMsg}}</div>
        ${{cmdBtn}}
      </div>
    `;
  }}

  function matchesFilter(item, filter) {{
    if (filter === 'all') return true;
    if (filter === 'HumanValidated') return item.review_state === 'human_validated';
    if (filter === 'HumanCorrected') return item.review_state === 'human_corrected';
    return item.routing_tier === filter;
  }}

  function getFilteredItems() {{
    const q = searchQuery ? searchQuery.toLowerCase() : '';
    const normQ = q ? normalizeSearchText(q) : '';
    return items.filter(item => {{
      const matchFilter = matchesFilter(item, currentFilter);
      if (!matchFilter) return false;

      const itemCat = item.category || AssetCategory.NO_SUBJECT_DETECTED;
      const matchCategory = currentCategory === 'all' || itemCat.toLowerCase() === currentCategory.toLowerCase();
      if (!matchCategory) return false;

      if (!q) return true;

      const rawMatch = item._searchIndex ? item._searchIndex.includes(q) : true;
      const normTokens = normQ ? normQ.split(' ').filter(Boolean) : [];
      const normMatch = normQ && item._searchNormalizedIndex
        ? (item._searchNormalizedIndex.includes(normQ)
          || (normTokens.length > 1 && normTokens.every(tok => item._searchNormalizedIndex.includes(tok))))
        : false;
      return rawMatch || normMatch;
    }});
  }}

  function updateSelectionUI() {{
    const count = selectedIds.size;
    const bar = document.getElementById('selectionBar');
    const badge = document.getElementById('selectedCountBadge');
    const btnCount = document.getElementById('selectedCountBtn');

    if (badge) badge.textContent = count;
    if (btnCount) btnCount.textContent = count;

    if (bar) {{
      if (count > 0) {{
        bar.classList.add('visible');
      }} else {{
        bar.classList.remove('visible');
      }}
    }}

    // Update selection state on cards
    if (typeof document.querySelectorAll === 'function') {{
      document.querySelectorAll('.card').forEach(card => {{
        const id = card.id ? card.id.replace(/^card-/, '') : '';
        if (selectedIds.has(id)) {{
          card.classList.add('selected');
        }} else {{
          card.classList.remove('selected');
        }}
      }});
    }}
  }}

  function handleCardClick(itemId, event) {{
    const e = event || window.event || {{}};
    const isCmdOrCtrl = e.metaKey || e.ctrlKey;
    const isShift = e.shiftKey;

    if (isCmdOrCtrl) {{
      // Disjoint selection toggle
      if (selectedIds.has(itemId)) {{
        selectedIds.delete(itemId);
      }} else {{
        selectedIds.add(itemId);
        lastSelectedId = itemId;
      }}
    }} else if (isShift && lastSelectedId) {{
      // Contiguous range selection based on currently filtered cards
      const visible = getFilteredItems();
      const visibleIds = visible.map(i => i.id);
      const startIdx = visibleIds.indexOf(lastSelectedId);
      const targetIdx = visibleIds.indexOf(itemId);

      if (startIdx !== -1 && targetIdx !== -1) {{
        const [low, high] = startIdx < targetIdx ? [startIdx, targetIdx] : [targetIdx, startIdx];
        for (let i = low; i <= high; i++) {{
          selectedIds.add(visibleIds[i]);
        }}
      }} else {{
        selectedIds.add(itemId);
        lastSelectedId = itemId;
      }}
    }} else {{
      // Single selection: clear previous unless clicking on already single-selected
      selectedIds.clear();
      selectedIds.add(itemId);
      lastSelectedId = itemId;
    }}

    // If inspector drawer is currently open, live-update it to the clicked card
    if (activeInspectorItemId !== null) {{
      openAssetInspector(itemId);
    }}

    updateSelectionUI();
  }}

  function clearSelection() {{
    selectedIds.clear();
    lastSelectedId = null;
    updateSelectionUI();
  }}

  function selectAllVisible() {{
    const visible = getFilteredItems();
    visible.forEach(i => selectedIds.add(i.id));
    if (visible.length > 0) {{
      lastSelectedId = visible[visible.length - 1].id;
    }}
    updateSelectionUI();
  }}

  function openModalForSelection() {{
    if (selectedIds.size === 0) return;
    openModal(Array.from(selectedIds));
  }}

  function updatePaginationBar(totalItems, totalPages, startIndex, endIndex) {{
    const bar = document.getElementById('paginationBar');
    if (!bar) return;

    if (totalItems === 0) {{
      bar.style.display = 'none';
      return;
    }}
    bar.style.display = 'flex';

    const info = document.getElementById('paginationInfo');
    if (info) {{
      if (pageSize === 'all' || totalItems <= pageSize) {{
        info.textContent = `Showing all ${{totalItems}} photo${{totalItems === 1 ? '' : 's'}}`;
      }} else {{
        info.textContent = `Showing ${{startIndex + 1}}–${{endIndex}} of ${{totalItems}} photos`;
      }}
    }}

    const btnPrev = document.getElementById('btnPrevPage');
    if (btnPrev) {{
      btnPrev.disabled = (currentPage <= 1 || pageSize === 'all');
    }}

    const btnNext = document.getElementById('btnNextPage');
    if (btnNext) {{
      btnNext.disabled = (currentPage >= totalPages || pageSize === 'all');
    }}

    const pagesContainer = document.getElementById('paginationPages');
    if (pagesContainer) {{
      if (totalPages <= 1 || pageSize === 'all') {{
        pagesContainer.innerHTML = '';
      }} else {{
        const pages = [];
        if (totalPages <= 7) {{
          for (let p = 1; p <= totalPages; p++) pages.push(p);
        }} else {{
          pages.push(1);
          if (currentPage > 3) pages.push('...');
          const start = Math.max(2, currentPage - 1);
          const end = Math.min(totalPages - 1, currentPage + 1);
          for (let p = start; p <= end; p++) pages.push(p);
          if (currentPage < totalPages - 2) pages.push('...');
          pages.push(totalPages);
        }}

        pagesContainer.innerHTML = pages.map(p => {{
          if (p === '...') {{
            return `<span class="pagination-ellipsis">&hellip;</span>`;
          }}
          const activeClass = p === currentPage ? ' active' : '';
          return `<button class="pagination-page-btn${{activeClass}}" onclick="setPage(${{p}})">${{p}}</button>`;
        }}).join('');
      }}
    }}
  }}

  function goToPrevPage() {{
    if (currentPage > 1) {{
      currentPage--;
      renderGallery();
      if (typeof window !== 'undefined' && typeof window.scrollTo === 'function') {{
        window.scrollTo({{ top: 0, behavior: 'smooth' }});
      }}
    }}
  }}

  function goToNextPage() {{
    const filtered = getFilteredItems();
    const totalPages = pageSize === 'all' ? 1 : Math.max(1, Math.ceil(filtered.length / pageSize));
    if (currentPage < totalPages) {{
      currentPage++;
      renderGallery();
      if (typeof window !== 'undefined' && typeof window.scrollTo === 'function') {{
        window.scrollTo({{ top: 0, behavior: 'smooth' }});
      }}
    }}
  }}

  function setPage(p) {{
    const pageNum = parseInt(p, 10);
    currentPage = isNaN(pageNum) ? 1 : Math.max(1, pageNum);
    renderGallery();
    if (typeof window !== 'undefined' && typeof window.scrollTo === 'function') {{
      window.scrollTo({{ top: 0, behavior: 'smooth' }});
    }}
  }}

  function handlePageSizeChange(val) {{
    pageSize = val === 'all' ? 'all' : (parseInt(val, 10) || 60);
    const sel = document.getElementById('pageSizeSelect');
    if (sel && sel.value !== String(val)) {{
      sel.value = String(val);
    }}
    currentPage = 1;
    renderGallery();
  }}

  function onAllThumbnailsRendered(token, pageItems) {{
    if (token !== thumbnailBatchToken) return;

    // Build the queue of eligible cards for high-res upgrade:
    // Only upgrade cards whose local high-res source is available, decodable (not RAW),
    // and distinct from the thumbnail.
    const queue = [];
    pageItems.forEach(item => {{
      if (item.is_local === false) return;
      const localSrc = item.local_src || item.preview_url;
      if (!localSrc || isRawFormat(localSrc)) return;
      const card = document.getElementById('card-' + item.id);
      if (!card) return;
      if (!card || typeof card.querySelector !== 'function') return;
      const img = card.querySelector('img');
      if (!img || img.src.endsWith(localSrc)) return;
      queue.push({{ item, card, img, localSrc }});
    }});

    highResUpgradeQueue = queue;

    function pumpQueue() {{
      if (token !== thumbnailBatchToken) return;
      while (highResActiveWorkers < MAX_HIGH_RES_CONCURRENCY && highResUpgradeQueue.length > 0) {{
        const job = highResUpgradeQueue.shift();
        highResActiveWorkers++;

        const probe = new Image();
        probe.onload = () => {{
          if (token !== thumbnailBatchToken) return;
          highResActiveWorkers--;
          const isAttached = (typeof document !== 'undefined' && document.body && typeof document.body.contains === 'function')
            ? document.body.contains(job.img)
            : true;
          if (isAttached) {{
            job.img.src = job.localSrc;
          }}
          pumpQueue();
        }};
        probe.onerror = () => {{
          if (token !== thumbnailBatchToken) return;
          highResActiveWorkers--;
          if (job.card && job.card.classList && typeof job.card.classList.add === 'function') {{
            job.card.classList.add('evicted');
          }}
          pumpQueue();
        }};
        probe.src = job.localSrc;
      }}
    }}

    pumpQueue();
  }}

  function renderGallery() {{
    const grid = document.getElementById('galleryGrid');
    if (!grid) return;

    const filtered = getFilteredItems();
    const totalItems = filtered.length;
    const paginationBar = document.getElementById('paginationBar');

    if (totalItems === 0) {{
      grid.innerHTML = `<div class="empty-state"><h3>No photos matched your filter or search query.</h3></div>`;
      if (paginationBar) paginationBar.style.display = 'none';
      return;
    }}
    if (paginationBar) paginationBar.style.display = 'flex';

    const totalPages = pageSize === 'all' ? 1 : Math.max(1, Math.ceil(totalItems / pageSize));
    if (currentPage > totalPages) currentPage = totalPages;
    if (currentPage < 1) currentPage = 1;

    const startIndex = pageSize === 'all' ? 0 : (currentPage - 1) * pageSize;
    const endIndex = pageSize === 'all' ? totalItems : Math.min(startIndex + pageSize, totalItems);
    const pageItems = filtered.slice(startIndex, endIndex);

    updatePaginationBar(totalItems, totalPages, startIndex, endIndex);

    grid.innerHTML = pageItems.map(item => {{
      const confPct = Math.round(item.confidence * 100);
      let tierBadgeClass = "badge-confirmed";
      let tierLabel = `${{confPct}}%`;

      if (item.routing_tier === RoutingTier.NEEDS_REVIEW) {{
        tierBadgeClass = "badge-review";
        tierLabel = `Review (${{confPct}}%)`;
      }} else if (item.routing_tier === RoutingTier.NO_BIRD_DETECTED) {{
        tierBadgeClass = "badge-nobird";
        tierLabel = "No Subject";
      }}

      const locationMarkup = item.location_name ? `
        <div class="card-location">
          <svg width="12" height="12" fill="currentColor" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M5.05 4.05a7 7 0 119.9 9.9L10 18.9l-4.95-4.95a7 7 0 010-9.9zM10 11a2 2 0 100-4 2 2 0 000 4z" clip-rule="evenodd"/></svg>
          ${{item.location_name}}
        </div>
      ` : '';

      const dateMarkup = item.capture_date ? `
        <div class="card-date">
          <svg width="12" height="12" fill="currentColor" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M6 2a1 1 0 00-1 1v1H4a2 2 0 00-2 2v10a2 2 0 002 2h12a2 2 0 002-2V6a2 2 0 00-2-2h-1V3a1 1 0 10-2 0v1H7V3a1 1 0 00-1-1zm0 5a1 1 0 000 2h8a1 1 0 100-2H6z" clip-rule="evenodd"/></svg>
          ${{item.capture_date}}
        </div>
      ` : '';

      const scientificMarkup = item.scientific_name ? `
        <div class="card-scientific">${{item.scientific_name}}</div>
      ` : '';

      const isLocal = item.is_local !== false;
      const initialSrc = (item.embedded_thumb_data_uri && item.embedded_thumb_data_uri.startsWith('data:image/'))
        ? item.embedded_thumb_data_uri
        : (item.thumb_src && !item.thumb_src.startsWith('data:'))
        ? item.thumb_src
        : (item.preview_url && !item.preview_url.startsWith('data:'))
        ? item.preview_url
        : (item.embedded_thumb_data_uri || "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='300' height='200'></svg>");
      const evictedClass = isLocal ? '' : ' evicted';
      const isSelected = selectedIds.has(item.id);
      const selectedClass = isSelected ? ' selected' : '';

      const category = item.category || AssetCategory.NO_SUBJECT_DETECTED;
      const catLower = category.toLowerCase();
      const categoryBadgeMarkup = `<span class="badge-category badge-cat-${{catLower}}">${{category}}</span>`;
      let reviewBadgeMarkup = '';
      if (item.review_state === 'human_validated') {{
        reviewBadgeMarkup = `<span class="badge-review-state badge-validated">✓ Human-Validated</span>`;
      }} else if (item.review_state === 'human_corrected') {{
        reviewBadgeMarkup = `<span class="badge-review-state badge-corrected">✎ Human-Corrected</span>`;
      }}
      const validateBtnMarkup = item.routing_tier === RoutingTier.NEEDS_REVIEW
        ? `<button class="btn-validate" onclick="event.stopPropagation(); validateItem('${{item.id}}')">✓ Validate</button>`
        : '';

      return `
        <div class="card${{evictedClass}}${{selectedClass}}" id="card-${{item.id}}" onclick="handleCardClick('${{item.id}}', event)" data-local-src="${{item.local_src || item.current_path}}" data-thumb-src="${{item.thumb_src || item.preview_url}}" data-embedded-src="${{item.embedded_thumb_data_uri || ''}}" data-is-local="${{isLocal}}">
          <div class="card-select-badge">
            <svg width="12" height="12" fill="none" stroke="currentColor" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="3" d="M5 13l4 4L19 7"/></svg>
          </div>
          <div class="card-media">
            <img src="${{initialSrc}}" alt="${{item.assigned_species}}" loading="lazy" decoding="async" data-local-src="${{item.local_src || item.current_path}}" data-thumb-src="${{item.thumb_src || item.preview_url}}" data-embedded-src="${{item.embedded_thumb_data_uri || ''}}" data-is-local="${{isLocal}}" onerror="handleImageError(this, '${{item.id}}')"/>
            <span class="badge-cloud">☁️ Cloud</span>
            <span class="badge-tier ${{tierBadgeClass}}">${{tierLabel}}</span>
          </div>
          <div class="card-body">
            <div class="card-species-title">
              ${{categoryBadgeMarkup}}${{item.assigned_species ? ` • <span>${{item.assigned_species}}</span>` : ''}}${{reviewBadgeMarkup}}
            </div>
            ${{scientificMarkup}}
            ${{dateMarkup}}
            ${{locationMarkup}}
            <div class="card-path" title="Click to inspect asset access details&#10;${{item.current_path}}" onclick="event.stopPropagation(); openAssetInspector('${{item.id}}')">
              <span style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap;">${{item.current_path}}</span>
              <span class="path-icon" title="Inspect Asset Access Details">🔍</span>
            </div>
            <div class="card-actions">
              ${{validateBtnMarkup}}
              <button class="btn-correct" onclick="event.stopPropagation(); handleCorrectButtonClick('${{item.id}}')">
                <svg width="14" height="14" fill="currentColor" viewBox="0 0 20 20"><path d="M13.586 3.586a2 2 0 112.828 2.828l-.793.793-2.828-2.828.793-.793zM11.379 5.793L3 14.172V17h2.828l8.38-8.379-2.83-2.828z"/></svg>
                Correct Species
              </button>
            </div>
          </div>
        </div>
      `;
    }}).join('');

    // Cancel any previous high-res upgrade queue
    const currentToken = ++thumbnailBatchToken;
    highResUpgradeQueue = [];
    highResActiveWorkers = 0;

    // Two-Phase Loading:
    // Only thumbnails render first. High-res replacement begins ONLY when all
    // thumbnails in the currently active page batch have finished rendering.
    const cardImages = (grid && typeof grid.querySelectorAll === 'function')
      ? Array.from(grid.querySelectorAll('.card-media img'))
      : [];
    let settledCount = 0;
    const totalToSettle = cardImages.length;

    function checkAllThumbnailsSettled() {{
      if (currentToken !== thumbnailBatchToken) return;
      if (settledCount >= totalToSettle) {{
        onAllThumbnailsRendered(currentToken, pageItems);
      }}
    }}

    if (totalToSettle === 0) {{
      onAllThumbnailsRendered(currentToken, pageItems);
    }} else {{
      cardImages.forEach(img => {{
        if (img.complete) {{
          settledCount++;
        }} else {{
          const onSettled = () => {{
            img.removeEventListener('load', onSettled);
            img.removeEventListener('error', onSettled);
            settledCount++;
            checkAllThumbnailsSettled();
          }};
          img.addEventListener('load', onSettled);
          img.addEventListener('error', onSettled);
        }}
      }});
      checkAllThumbnailsSettled();
    }}

    // IntersectionObserver hook for lazy-loading offscreen cards in virtual grid
    if (typeof IntersectionObserver !== 'undefined' && grid && typeof grid.querySelectorAll === 'function') {{
      try {{
        if (typeof window !== 'undefined') {{
          if (window._catalogCardObserver && typeof window._catalogCardObserver.disconnect === 'function') {{
            window._catalogCardObserver.disconnect();
          }}
          window._catalogCardObserver = new IntersectionObserver((entries, observer) => {{
            entries.forEach(entry => {{
              if (entry.isIntersecting) {{
                const card = entry.target;
                const img = card.querySelector('.card-media img');
                if (img && img.dataset.lazySrc) {{
                  img.src = img.dataset.lazySrc;
                  delete img.dataset.lazySrc;
                }}
                observer.unobserve(card);
              }}
            }});
          }}, {{ rootMargin: '200px 0px' }});
          const cards = grid.querySelectorAll('.card');
          cards.forEach(card => window._catalogCardObserver.observe(card));
        }}
      }} catch (e) {{
        // Safe fallback for minimal headless or restricted DOM environments
      }}
    }}
  }}

  function setCategoryFilter(category, btn) {{
    currentCategory = category;
    currentPage = 1;
    document.querySelectorAll('.category-pills .pill').forEach(p => p.classList.remove('active'));
    if (btn) btn.classList.add('active');
    renderGallery();
  }}

  function setFilter(tier, btn) {{
    currentFilter = tier;
    currentPage = 1;
    document.querySelectorAll('.filter-pills .pill').forEach(p => p.classList.remove('active'));
    if (btn) btn.classList.add('active');

    // Toggle category sub-pills row visibility for No Subject tier
    const subPillsRow = document.getElementById('categorySubPillsRow');
    if (subPillsRow) {{
      if (tier === RoutingTier.NO_BIRD_DETECTED) {{
        subPillsRow.classList.add('hidden');
      }} else {{
        subPillsRow.classList.remove('hidden');
      }}
    }}

    // When changing status tier, update category sub-pill counts dynamically
    updateCategoryCounts();
    renderGallery();
  }}

  function updateCategoryCounts() {{
    const scopeItems = items.filter(i => matchesFilter(i, currentFilter));

    const counts = {{ all: scopeItems.length, Bird: 0, Mammalia: 0, Insecta: 0, Reptilia: 0, Amphibia: 0, Scenery: 0, Architecture: 0, Portrait: 0, Abstract: 0, No_Subject_Detected: 0 }};
    scopeItems.forEach(i => {{
      const c = i.category || AssetCategory.NO_SUBJECT_DETECTED;
      if (counts[c] !== undefined) {{
        counts[c]++;
      }} else {{
        counts[c] = (counts[c] || 0) + 1;
      }}
    }});
    const elAll = document.getElementById('catCountAll');
    if (elAll) elAll.textContent = counts.all;
    const elBird = document.getElementById('catCountBird');
    if (elBird) elBird.textContent = counts.Bird;
    const elMam = document.getElementById('catCountMammalia');
    if (elMam) elMam.textContent = counts.Mammalia;
    const elIns = document.getElementById('catCountInsecta');
    if (elIns) elIns.textContent = counts.Insecta;
    const elRep = document.getElementById('catCountReptilia');
    if (elRep) elRep.textContent = counts.Reptilia;
    const elAmp = document.getElementById('catCountAmphibia');
    if (elAmp) elAmp.textContent = counts.Amphibia;
    const elScn = document.getElementById('catCountScenery');
    if (elScn) elScn.textContent = counts.Scenery;
    const elArch = document.getElementById('catCountArchitecture');
    if (elArch) elArch.textContent = counts.Architecture;
    const elPort = document.getElementById('catCountPortrait');
    if (elPort) elPort.textContent = counts.Portrait;
    const elAbst = document.getElementById('catCountAbstract');
    if (elAbst) elAbst.textContent = counts.Abstract;
    const elNoSub = document.getElementById('catCountNoSubject');
    if (elNoSub) elNoSub.textContent = counts.No_Subject_Detected;
  }}

  let searchDebounceTimer = null;
  function handleSearch(immediate = false) {{
    if (searchDebounceTimer) {{
      clearTimeout(searchDebounceTimer);
      searchDebounceTimer = null;
    }}
    const execute = () => {{
      const el = document.getElementById('searchInput');
      searchQuery = el ? el.value.trim() : '';
      currentPage = 1;
      renderGallery();
    }};
    if (immediate) {{
      execute();
    }} else {{
      searchDebounceTimer = setTimeout(execute, 100);
    }}
  }}

  function handleCorrectButtonClick(itemId) {{
    // If the clicked card is already in the selected set, keep selection and open for all
    if (selectedIds.has(itemId) && selectedIds.size > 1) {{
      openModal(Array.from(selectedIds));
    }} else {{
      selectedIds.clear();
      selectedIds.add(itemId);
      lastSelectedId = itemId;
      updateSelectionUI();
      openModal([itemId]);
    }}
  }}

  function openModal(itemIds) {{
    const ids = Array.isArray(itemIds) ? itemIds : [itemIds];
    activeModalItems = items.filter(i => ids.includes(i.id));
    if (activeModalItems.length === 0) return;
    for (const t of activeModalItems) {{
      t._pendingCommands = null;
      t._pendingAction = null;
    }}
    activeModalItem = activeModalItems[0];

    const isMulti = activeModalItems.length > 1;
    const thumb = document.getElementById('modalPhotoThumb');
    const speciesEl = document.getElementById('modalCurrentSpecies');
    const pathEl = document.getElementById('modalCurrentPath');

    if (isMulti) {{
      if (speciesEl) {{
        speciesEl.textContent = `${{activeModalItems.length}} Photos Selected`;
      }}
      if (pathEl) {{
        const stems = activeModalItems.map(i => i.original_stem).slice(0, 5).join(', ');
        const more = activeModalItems.length > 5 ? ` +${{activeModalItems.length - 5}} more` : '';
        pathEl.textContent = stems + more;
      }}
    }} else {{
      if (speciesEl) {{
        let badge = '';
        if (activeModalItem.review_state === 'human_validated') {{
          badge = ' <span class="badge-review-state badge-validated">✓ Human-Validated</span>';
        }} else if (activeModalItem.review_state === 'human_corrected') {{
          badge = ' <span class="badge-review-state badge-corrected">✎ Human-Corrected</span>';
        }}
        speciesEl.innerHTML = `${{escHtml(activeModalItem.assigned_species || 'No Subject')}}${{badge}}`;
      }}
      if (pathEl) pathEl.textContent = activeModalItem.current_path;
    }}

    if (thumb) {{
      const embeddedUri = activeModalItem.embedded_thumb_data_uri;
      const fallbackThumb = activeModalItem.thumb_src || activeModalItem.preview_url;
      const initialThumb = embeddedUri || fallbackThumb;
      thumb.src = initialThumb;
      thumb.dataset.embeddedSrc = embeddedUri || '';
      thumb.dataset.thumbSrc = fallbackThumb;
      thumb.onerror = () => {{
        if (embeddedUri && thumb.src !== embeddedUri) {{
          thumb.src = embeddedUri;
        }} else if (fallbackThumb && thumb.src !== fallbackThumb) {{
          thumb.src = fallbackThumb;
        }} else {{
          thumb.style.display = 'none';
        }}
      }};
      thumb.style.display = 'block';

      // Upgrade modal thumb to high-res if available locally (skip RAW formats browsers cannot decode)
      if (activeModalItem.is_local !== false) {{
        const modalLocalSrc = activeModalItem.local_src || activeModalItem.preview_url;
        if (modalLocalSrc && !isRawFormat(modalLocalSrc)) {{
          const modalProbe = new Image();
          modalProbe.onload = () => {{
            if (activeModalItem && activeModalItem.id === activeModalItems[0].id) {{
              thumb.src = modalLocalSrc;
            }}
          }};
          modalProbe.onerror = () => {{
            // Leave thumbnail in place
          }};
          modalProbe.src = modalLocalSrc;
        }}
      }}
    }}

    const input = document.getElementById('speciesSearchInput');
    if (input) input.value = '';
    const suggestions = document.getElementById('speciesSuggestions');
    if (suggestions) suggestions.classList.remove('open');

    let initCat = 'Bird';
    if (activeModalItem && activeModalItem.category) {{
      const cat = activeModalItem.category;
      if (cat === 'No_Subject_Detected' || cat === 'NoSubjectDetected' || cat === 'No_Bird_Detected') {{
        initCat = 'No_Subject_Detected';
      }} else {{
        initCat = cat;
      }}
    }}
    selectModalCategory(initCat);

    const btnValidateModal = document.getElementById('btnValidateModal');
    if (btnValidateModal) {{
      btnValidateModal.style.display = activeModalItems.some(t => t.routing_tier === RoutingTier.NEEDS_REVIEW) ? '' : 'none';
    }}

    const modal = document.getElementById('correctionModal');
    if (modal) modal.classList.add('open');
  }}

  function selectModalCategory(cat) {{
    activeModalCategory = cat;
    if (typeof document !== 'undefined' && typeof document.querySelectorAll === 'function') {{
      const pills = document.querySelectorAll('#modalCategoryPills .cat-pill');
      pills.forEach(p => {{
        if (p.getAttribute('data-modal-category') === cat) {{
          p.classList.add('active');
        }} else {{
          p.classList.remove('active');
        }}
      }});
    }}

    const input = document.getElementById('speciesSearchInput');
    const suggestionsEl = document.getElementById('speciesSuggestions');
    const label = document.getElementById('modalSpeciesLabel');
    if (suggestionsEl) suggestionsEl.classList.remove('open');

    if (!input) return;

    if (cat === 'No_Subject_Detected') {{
      input.value = '';
      input.disabled = true;
      input.placeholder = 'No subject detected in photo';
      if (label) label.textContent = 'Classification: No Subject';
      selectSpecies("No Subject Detected", "No_Subject_Detected");
      return;
    }}

    input.disabled = false;
    const placeholders = {{
      'Bird': 'Start typing bird name (e.g. Painted Stork)...',
      'Mammalia': 'Start typing mammal name (e.g. Snow Leopard, Tiger)...',
      'Reptilia': 'Start typing reptile name (e.g. Indian Cobra)...',
      'Amphibia': 'Start typing amphibian name (e.g. Indian Bullfrog)...',
      'Insecta': 'Start typing insect name (e.g. Monarch Butterfly)...',
      'Scenery': 'Optional scene description (or leave blank for top-level Scenery)...',
      'Portrait': 'Optional portrait description (or leave blank for top-level Portrait)...',
      'Architecture': 'Optional architecture description (or leave blank for top-level Architecture)...',
      'Abstract': 'Optional abstract motif (or leave blank for top-level Abstract)...'
    }};
    input.placeholder = placeholders[cat] || `Start typing ${{cat}} subject name...`;
    if (label) {{
      label.textContent = (cat === 'Bird' || cat === 'Mammalia' || cat === 'Reptilia' || cat === 'Amphibia' || cat === 'Insecta')
        ? `Select Correct ${{cat}} Species:`
        : `Select Correct ${{cat}} Subject (Optional):`;
    }}

    if (!input.value.trim()) {{
      if (cat === 'Scenery' || cat === 'Portrait' || cat === 'Architecture' || cat === 'Abstract' || cat === 'Mammalia' || cat === 'Reptilia' || cat === 'Amphibia' || cat === 'Insecta') {{
        selectSpecies('', cat);
      }} else {{
        const cmdOutput = document.getElementById('commandOutput');
        if (cmdOutput) {{
          cmdOutput.textContent = activeModalItems.length > 1
            ? `Select a species from autocomplete above to generate commands for all ${{activeModalItems.length}} photos...`
            : "Select a species from the autocomplete search above to generate avicull correct commands...";
        }}
      }}
    }} else {{
      handleSpeciesAutocomplete();
    }}
  }}

  function closeModal() {{
    const modal = document.getElementById('correctionModal');
    if (modal) modal.classList.remove('open');
    activeModalItem = null;
    activeModalItems = [];
  }}

  function normalizeAutocompleteString(str) {{
    return normalizeSearchText(str)
      .replace(/[^a-z0-9\s]+/g, ' ')
      .replace(/\s+/g, ' ')
      .trim();
  }}

  function normalizeAutocompleteTokens(str) {{
    const normalized = normalizeAutocompleteString(str);
    return normalized ? normalized.split(/\s+/) : [];
  }}

  function searchSpeciesAutocomplete(query, candidates) {{
    if (!query || !candidates) return [];
    const normQueryStr = normalizeAutocompleteString(query);
    const queryTokens = normalizeAutocompleteTokens(query);
    if (queryTokens.length === 0) return [];

    let scored = [];

    for (const cand of candidates) {{
      const normCandStr = normalizeAutocompleteString(cand);
      const candTokens = normalizeAutocompleteTokens(cand);
      if (candTokens.length === 0) continue;

      const allTokensMatch = queryTokens.every(qTok =>
        candTokens.some(cTok => cTok.includes(qTok))
      );
      if (!allTokensMatch) continue;

      let rank = 3;
      if (normCandStr.startsWith(normQueryStr)) {{
        rank = 1;
      }} else {{
        const allPrefixes = queryTokens.every(qTok =>
          candTokens.some(cTok => cTok.startsWith(qTok))
        );
        if (allPrefixes) {{
          rank = 2;
        }}
      }}

      scored.push({{ species: cand, rank: rank, length: cand.length }});
    }}

    scored.sort((a, b) => {{
      if (a.rank !== b.rank) return a.rank - b.rank;
      return a.species.localeCompare(b.species);
    }});

    return scored.map(item => item.species);
  }}

  function handleSpeciesAutocomplete() {{
    const input = document.getElementById('speciesSearchInput');
    const suggestionsEl = document.getElementById('speciesSuggestions');
    if (!input || !suggestionsEl) return;

    const val = input.value.trim();
    if (!val) {{
      suggestionsEl.classList.remove('open');
      if (activeModalCategory === 'Scenery' || activeModalCategory === 'Portrait' || activeModalCategory === 'Architecture' || activeModalCategory === 'Abstract' || activeModalCategory === 'Mammalia' || activeModalCategory === 'Reptilia' || activeModalCategory === 'Amphibia' || activeModalCategory === 'Insecta') {{
        selectSpecies('', activeModalCategory, false);
      }}
      return;
    }}

    // Real-time update of command preview as the user types without mutating input.value
    selectSpecies(val, activeModalCategory, false);

    if (val.length < 2) {{
      suggestionsEl.classList.remove('open');
      return;
    }}

    let matches = [];
    if (activeModalCategory === 'Bird') {{
      const birdMatches = searchSpeciesAutocomplete(val, speciesList).slice(0, 15);
      matches = birdMatches.map(s => ({{
        name: s,
        category: 'Bird',
        sub: 'Bird'
      }}));
    }} else {{
      const normVal = normalizeAutocompleteString(val);
      const queryTokens = normalizeAutocompleteTokens(val);
      const candidates = multiTaxaList.filter(t => t.category.toLowerCase() === activeModalCategory.toLowerCase());

      let scored = [];
      for (const cand of candidates) {{
        const cName = cand.common_name;
        const normCandStr = normalizeAutocompleteString(cName);
        const candTokens = normalizeAutocompleteTokens(cName);
        const aliases = cand.aliases || [];
        const normAliases = aliases.map(a => normalizeAutocompleteString(a));

        const matchInName = queryTokens.every(qTok =>
          candTokens.some(cTok => cTok.includes(qTok))
        );
        const matchInAlias = aliases.length > 0 && queryTokens.every(qTok =>
          normAliases.some(a => a.includes(qTok))
        );
        const matchInSci = cand.scientific_name && normalizeAutocompleteString(cand.scientific_name).includes(normVal);

        if (!matchInName && !matchInAlias && !matchInSci) continue;

        let rank = 3;
        if (normCandStr.startsWith(normVal)) {{
          rank = 1;
        }} else if (matchInName) {{
          rank = 2;
        }}

        scored.push({{
          name: cName,
          category: cand.category,
          sub: cand.scientific_name || cand.category,
          rank: rank,
          length: cName.length
        }});
      }}

      scored.sort((a, b) => {{
        if (a.rank !== b.rank) return a.rank - b.rank;
        return a.name.localeCompare(b.name);
      }});

      matches = scored.slice(0, 15);
    }}

    if (matches.length === 0) {{
      suggestionsEl.classList.remove('open');
      return;
    }}

    suggestionsEl.innerHTML = matches.map(item => {{
      const sub = (item.category !== 'Bird' && item.sub && item.sub !== item.category)
        ? `<span style="font-size: 0.75rem; color: var(--text-muted); margin-left: 8px;">(${{item.sub}})</span>`
        : '';
      return `<div class="suggestion-item" onclick="selectSpecies('${{item.name.replace(/'/g, "\\'")}}', '${{item.category}}')">${{item.name}}${{sub}}</div>`;
    }}).join('');
    suggestionsEl.classList.add('open');
  }}

  function findAvicullCmd() {{
    return `
# Locate avicull binary
AVICULL_CMD=""
if command -v avicull >/dev/null 2>&1; then
  AVICULL_CMD="avicull"
elif [ -x "/usr/local/bin/avicull" ]; then
  AVICULL_CMD="/usr/local/bin/avicull"
elif [ -x "/opt/homebrew/bin/avicull" ]; then
  AVICULL_CMD="/opt/homebrew/bin/avicull"
elif [ -x "$HOME/.cargo/bin/avicull" ]; then
  AVICULL_CMD="$HOME/.cargo/bin/avicull"
elif [ -f "./target/release/avicull" ]; then
  AVICULL_CMD="./target/release/avicull"
elif [ -f "../target/release/avicull" ]; then
  AVICULL_CMD="../target/release/avicull"
elif [ -f "../../target/release/avicull" ]; then
  AVICULL_CMD="../../target/release/avicull"
elif [ -f "../../../target/release/avicull" ]; then
  AVICULL_CMD="../../../target/release/avicull"
elif [ -f "$HOME/.cargo/bin/avicull" ]; then
  AVICULL_CMD="$HOME/.cargo/bin/avicull"
else
  # Upward search loop for Cargo.toml or target/release/avicull
  SEARCH_DIR="."
  for _ in 1 2 3 4 5; do
    if [ -f "$SEARCH_DIR/target/release/avicull" ]; then
      AVICULL_CMD="$SEARCH_DIR/target/release/avicull"
      break
    elif [ -f "$SEARCH_DIR/Cargo.toml" ] && command -v cargo >/dev/null 2>&1; then
      AVICULL_CMD="cargo run --manifest-path $SEARCH_DIR/Cargo.toml --release --bin avicull --"
      break
    fi
    SEARCH_DIR="$SEARCH_DIR/.."
  done
  if [ -z "$AVICULL_CMD" ] && command -v cargo >/dev/null 2>&1 && [ -f "Cargo.toml" -o -f "../Cargo.toml" -o -f "../../Cargo.toml" ]; then
    AVICULL_CMD="cargo run --release --bin avicull --"
  fi
fi
`;
  }}

  function resolveTargetCategory(species, fallbackCategory) {{
    if (!species) return fallbackCategory || AssetCategory.NO_SUBJECT_DETECTED;
    const s = species.toLowerCase().trim().replace(/^_+/, '');
    if (s.includes('no_bird_detected') || s.includes('no bird detected') || s.includes('no_subject_detected') || s.includes('no subject detected') || s.includes('nobird') || s.includes('nosubject')) return AssetCategory.NO_SUBJECT_DETECTED;

    // Direct match against known category prefixes
    if (s.startsWith('mammalia') || s.startsWith('mammal')) return AssetCategory.MAMMALIA;
    if (s.startsWith('insecta') || s.startsWith('insect')) return AssetCategory.INSECTA;
    if (s.startsWith('reptilia') || s.startsWith('reptile')) return AssetCategory.REPTILIA;
    if (s.startsWith('amphibia') || s.startsWith('amphibian')) return AssetCategory.AMPHIBIA;
    if (s.startsWith('scenery') || s.startsWith('landscape')) return AssetCategory.SCENERY;
    if (s.startsWith('architecture') || s.startsWith('building')) return AssetCategory.ARCHITECTURE;
    if (s.startsWith('portrait')) return AssetCategory.PORTRAIT;
    if (s.startsWith('abstract')) return AssetCategory.ABSTRACT;

    // Exact matches in non-avian curated categories
    const exactMultiTaxa = {curated_multi_taxa_json};
    if (exactMultiTaxa[s]) return exactMultiTaxa[s];
    const withSpaces = s.replace(/_/g, ' ');
    if (exactMultiTaxa[withSpaces]) return exactMultiTaxa[withSpaces];
    const withUnderscores = s.replace(/ /g, '_');
    if (exactMultiTaxa[withUnderscores]) return exactMultiTaxa[withUnderscores];

    // If fallbackCategory is already a specific non-avian category, respect it
    if (fallbackCategory && fallbackCategory !== AssetCategory.NO_SUBJECT_DETECTED && fallbackCategory !== AssetCategory.BIRD) {{
      return fallbackCategory;
    }}

    // Check if species is in the curated autocomplete taxonomy of birds (excluding sentinels)
    const isKnownBird = Array.isArray(CATALOG_DATA.species_list) && CATALOG_DATA.species_list.some(b => {{
      const lowerB = b.toLowerCase();
      if (lowerB.includes('no bird detected') || lowerB.includes('no_bird_detected') || lowerB.includes('no subject detected') || lowerB.includes('no_subject_detected')) return false;
      return lowerB === s || lowerB === withSpaces || lowerB.replace(/ /g, '_') === s;
    }});

    if (isKnownBird) {{
      return AssetCategory.BIRD;
    }}

    // Unrecognized or unclassified entity: Invariant: NEVER assume unknown entities are birds!
    return AssetCategory.NO_SUBJECT_DETECTED;
  }}

  function stripShellComments(scriptOrLines) {{
    const lines = Array.isArray(scriptOrLines)
      ? scriptOrLines
      : String(scriptOrLines).split('\n');
    return lines.filter(line => !line.trim().startsWith('#')).join('\n');
  }}

  function copyCommandTextWithFeedback(text, btnId, fallbackTitle, options = {{}}) {{
    // Filter comment lines before copying to clipboard to prevent 'zsh: command not found: #'
    const cleanText = stripShellComments(text);
    navigator.clipboard.writeText(cleanText).then(() => {{
      const btn = btnId ? document.getElementById(btnId) : null;
      if (btn) {{
        const useHtml = Boolean(options.preserveHtml);
        const orig = useHtml ? btn.innerHTML : btn.textContent;
        btn.textContent = options.copiedLabel || "Copied!";
        setTimeout(() => {{
          if (useHtml) btn.innerHTML = orig;
          else btn.textContent = orig;
          if (typeof options.onRestore === 'function') options.onRestore();
        }}, 1500);
      }} else if (options.toastMessage) {{
        showToast(options.toastMessage);
      }}
    }}).catch(() => {{
      alert(`${{fallbackTitle}}: \n\n` + cleanText);
    }});
  }}

  function buildAvicullInvocation(subcommandArgs) {{
    return `avicull ${{subcommandArgs}} 2>/dev/null || $AVICULL_CMD ${{subcommandArgs}}`;
  }}

  function getOrganizeModeFlag() {{
    if (CATALOG_DATA.mode === 'hierarchy') return '--mode hierarchy';
    if (CATALOG_DATA.mode === 'in-place-rename') return '--mode in-place-rename';
    return '--mode in-place';
  }}

  function renderCatalogRefreshBlock(indent = "", condition = '[ -n "$AVICULL_CMD" ]') {{
    return [
      `${{indent}}if ${{condition}}; then`,
      `${{indent}}  $AVICULL_CMD render-catalog --input "." || echo "[WARN] Failed to refresh catalog.html"`,
      `${{indent}}fi`
    ];
  }}

  function buildCorrectionAction(item, species, category) {{
    const targetItem = item || activeModalItem;
    if (!targetItem) return {{ avicullLines: [], fallbackLines: [] }};

    const isNoBird = species === 'No Bird Detected' || species === '_No_Bird_Detected' || species.toLowerCase() === 'no bird detected' || species.toLowerCase() === 'no_bird_detected';
    const isNoSubject = species === 'No Subject Detected' || species === '_No_Subject_Detected' || species.toLowerCase() === 'no subject detected' || species.toLowerCase() === 'no_subject_detected';
    const isAnyNoSubject = isNoBird || isNoSubject || category === 'No_Subject_Detected';
    const newSlug = isNoBird ? '_No_Bird_Detected' : (isNoSubject || category === 'No_Subject_Detected' ? '_No_Subject_Detected' : (species ? sanitizeSlug(species) : ''));

    const stem = targetItem.original_stem || '';
    const targetFile = targetItem.relative_path || stem;
    const escTargetFile = escapeShellArg(targetFile);
    const itemCat = targetItem.category || AssetCategory.NO_SUBJECT_DETECTED;
    const cat = isAnyNoSubject ? 'No_Subject_Detected' : (category || resolveTargetCategory(species, itemCat));

    const args = newSlug
      ? `correct --category "${{cat}}" --species "${{newSlug}}" --file "${{escTargetFile}}"`
      : `correct --category "${{cat}}" --file "${{escTargetFile}}"`;
    const avicullLines = [`  ${{buildAvicullInvocation(args)}}`];

    const commands = [];
    const currentPath = targetItem.current_path;
    const lastSlash = currentPath.lastIndexOf('/');
    const dir = lastSlash >= 0 ? currentPath.substring(0, lastSlash) : '';
    const allSidecars = [...(targetItem.sidecar_files || []), ...(targetItem.companion_files || [])];
    const isLocal = targetItem.is_local !== false;
    const isHierarchy = CATALOG_DATA.mode === 'hierarchy';

    if (isHierarchy) {{
      const targetDir = isNoBird
        ? `birds_hierarchy/_No_Bird_Detected`
        : (isNoSubject || category === 'No_Subject_Detected'
          ? `birds_hierarchy/_No_Subject_Detected`
          : (newSlug ? `birds_hierarchy/${{cat}}/${{newSlug}}` : `birds_hierarchy/${{cat}}`));
      commands.push(`  mkdir -p "${{targetDir}}"`);
      const filename = lastSlash >= 0 ? currentPath.substring(lastSlash + 1) : currentPath;
      const newPath = `${{targetDir}}/${{filename}}`;
      commands.push(`  mv "${{currentPath}}" "${{newPath}}"`);

      for (const sc of allSidecars) {{
        const scSlash = sc.lastIndexOf('/');
        const scFilename = scSlash >= 0 ? sc.substring(scSlash + 1) : sc;
        commands.push(`mv "${{sc}}" "${{targetDir}}/${{scFilename}}"`);
      }}
      if (!isLocal) {{
        commands.push(`  if command -v fileproviderctl >/dev/null 2>&1; then`);
        commands.push(`    fileproviderctl evict "${{newPath}}" >/dev/null 2>&1 || true`);
        commands.push(`  fi`);
      }}
    }} else if (CATALOG_DATA.mode === 'in-place-rename') {{
      // In-place rename format: <stem>_<Category>_<Species>[_<Date>][_<Location>].<ext>
      const originalStem = targetItem.original_stem;
      const datePart = targetItem.capture_date ? targetItem.capture_date.replace(/[-:/]/g, '') : '';
      const locPart = targetItem.location_name ? sanitizeSlug(targetItem.location_name) : '';

      let tags = [];
      const isUnclassified = !newSlug || newSlug.startsWith('_No_') || cat === 'No_Subject_Detected' || cat === 'No_Bird_Detected';
      if (isUnclassified) {{
        tags.push(newSlug || '_No_Subject_Detected');
      }} else {{
        if (cat) tags.push(cat);
        if (newSlug && newSlug.toLowerCase() !== cat.toLowerCase()) tags.push(newSlug);
      }}
      if (datePart && datePart.toLowerCase() !== 'unknown') tags.push(datePart);
      if (locPart && locPart.toLowerCase() !== 'unknown') tags.push(locPart);

      // Avoid double underscore if newSlug starts with '_' (e.g. _No_Bird_Detected)
      let targetStem = originalStem;
      if (tags.length > 0) {{
        if (tags[0].startsWith('_')) {{
          const first = tags[0];
          const rest = tags.slice(1);
          targetStem = rest.length > 0 ? `${{originalStem}}${{first}}_${{rest.join('_')}}` : `${{originalStem}}${{first}}`;
        }} else {{
          targetStem = `${{originalStem}}_${{tags.join('_')}}`;
        }}
      }}

      // Primary file extension
      const primaryExt = getExtension(targetItem.primary_filename);
      const searchDir = dir || '.';
      const newPrimary = (dir ? dir + '/' : '') + targetStem + primaryExt;
      commands.push(`  PRIMARY_SRC="${{currentPath}}"`);
      commands.push(`  if [ ! -f "$PRIMARY_SRC" ]; then`);
      commands.push(`    PRIMARY_CANDIDATE=$(find "${{searchDir}}" -maxdepth 1 -name "${{originalStem}}*${{primaryExt}}" 2>/dev/null | head -n 1)`);
      commands.push(`    if [ -n "$PRIMARY_CANDIDATE" ] && [ -f "$PRIMARY_CANDIDATE" ]; then`);
      commands.push(`      PRIMARY_SRC="$PRIMARY_CANDIDATE"`);
      commands.push(`    fi`);
      commands.push(`  fi`);
      commands.push(`  if [ -f "$PRIMARY_SRC" ] && [ "$PRIMARY_SRC" != "${{newPrimary}}" ]; then`);
      commands.push(`    mv "$PRIMARY_SRC" "${{newPrimary}}"`);
      commands.push(`  fi`);

      // Companion and sidecar files
      for (const sc of allSidecars) {{
        const scSlash = sc.lastIndexOf('/');
        const scDir = scSlash >= 0 ? sc.substring(0, scSlash) : dir;
        const scFilename = scSlash >= 0 ? sc.substring(scSlash + 1) : sc;
        const scExt = getCompoundExtension(scFilename);
        const newSc = (scDir ? scDir + '/' : '') + targetStem + scExt;
        const scSearchDir = scDir || '.';
        commands.push(`  SC_SRC="${{sc}}"`);
        commands.push(`  if [ ! -f "$SC_SRC" ]; then`);
        commands.push(`    SC_CANDIDATE=$(find "${{scSearchDir}}" -maxdepth 1 -name "${{originalStem}}*${{scExt}}" 2>/dev/null | head -n 1)`);
        commands.push(`    if [ -n "$SC_CANDIDATE" ] && [ -f "$SC_CANDIDATE" ]; then`);
        commands.push(`      SC_SRC="$SC_CANDIDATE"`);
        commands.push(`    fi`);
        commands.push(`  fi`);
        commands.push(`  if [ -f "$SC_SRC" ] && [ "$SC_SRC" != "${{newSc}}" ]; then`);
        commands.push(`    mv "$SC_SRC" "${{newSc}}"`);
        commands.push(`  fi`);
      }}
      if (!isLocal) {{
        commands.push(`  if command -v fileproviderctl >/dev/null 2>&1; then`);
        commands.push(`    fileproviderctl evict "${{newPrimary}}" >/dev/null 2>&1 || true`);
        commands.push(`  fi`);
      }}
    }} else {{
      commands.push(`  echo "[WARN] avicull executable not found. In default in-place mode, files on disk are strictly read-only; run avicull directly to record corrections in manifest.sqlite."`);
    }}

    return {{ avicullLines, fallbackLines: commands }};
  }}

  function buildValidationAction(item) {{
    const targetFile = item.relative_path || item.original_stem;
    const escTargetFile = escapeShellArg(targetFile);
    return {{
      avicullLines: [`  ${{buildAvicullInvocation(`correct --validate --file "${{escTargetFile}}"`)}}`],
      fallbackLines: []
    }};
  }}

  function buildBatchItemCommands(actions, afterAvicullLines = []) {{
    const avicullLines = actions.flatMap(a => a.avicullLines || []);
    const fallbackLines = actions.flatMap(a => a.fallbackLines || []);
    if (avicullLines.length === 0 && afterAvicullLines.length === 0 && fallbackLines.length === 0) {{
      return [];
    }}
    const commands = [];
    commands.push(`if [ -n "$AVICULL_CMD" ]; then`);
    commands.push(...avicullLines);
    commands.push(...afterAvicullLines);
    if (fallbackLines.length > 0) {{
      commands.push(`else`);
      commands.push(...fallbackLines);
    }}
    commands.push(`fi`);
    return commands;
  }}

  function buildAvicullScriptBlock({{ actions = [], afterAvicullLines = [], refreshCatalog = false }}) {{
    const avicullLines = actions.flatMap(a => a.avicullLines || []);
    const fallbackLines = actions.flatMap(a => a.fallbackLines || []);
    if (avicullLines.length === 0 && afterAvicullLines.length === 0 && fallbackLines.length === 0) {{
      return [];
    }}

    const commands = [];
    if (CATALOG_DATA.catalog_dir) {{
      commands.push(`cd "${{escapeShellArg(CATALOG_DATA.catalog_dir)}}"`);
    }}
    commands.push(findAvicullCmd().trim());

    commands.push(`if [ -n "$AVICULL_CMD" ]; then`);
    if (refreshCatalog && avicullLines.length > 0) {{
      commands.push(`  AVICULL_UPDATED=0`);
      commands.push(`  AVICULL_FAILED=0`);
      for (const line of avicullLines) {{
        const trimmedLine = line.trim();
        commands.push(`  if ${{trimmedLine}}; then`);
        commands.push(`    AVICULL_UPDATED=$((AVICULL_UPDATED + 1))`);
        commands.push(`  else`);
        commands.push(`    AVICULL_FAILED=1`);
        commands.push(`  fi`);
      }}
      commands.push(...afterAvicullLines);
      commands.push(...renderCatalogRefreshBlock("  ", '[ "$AVICULL_UPDATED" -gt 0 ]'));
      commands.push(`  [ "$AVICULL_FAILED" -eq 0 ]`);
    }} else {{
      commands.push(...avicullLines);
      commands.push(...afterAvicullLines);
    }}
    if (fallbackLines.length > 0) {{
      commands.push(`else`);
      commands.push(...fallbackLines);
    }}
    commands.push(`fi`);
    return commands;
  }}

  function buildMoveCommandsForItem(item, species, category) {{
    if (!item) return [];
    const action = buildCorrectionAction(item, species, category);
    return buildAvicullScriptBlock({{ actions: [action], refreshCatalog: true }});
  }}

  function buildMoveCommands(species, category) {{
    const targets = activeModalItems.length > 0 ? activeModalItems : (activeModalItem ? [activeModalItem] : []);
    if (targets.length === 0) return [];
    const cat = category || activeModalCategory;
    const actions = targets.map(it => buildCorrectionAction(it, species, cat));
    return buildAvicullScriptBlock({{ actions, refreshCatalog: true }});
  }}

  function selectSpecies(species, category, syncInput = true) {{
    const input = document.getElementById('speciesSearchInput');
    if (syncInput && input && species !== undefined && input.value !== species) input.value = species;
    const suggestions = document.getElementById('speciesSuggestions');
    if (suggestions) suggestions.classList.remove('open');

    const cat = category || activeModalCategory;

    const targets = activeModalItems.length > 0 ? activeModalItems : (activeModalItem ? [activeModalItem] : []);
    if (targets.length === 0) return;

    const actions = targets.map(it => {{
      const action = buildCorrectionAction(it, species, cat);
      it._pendingAction = action;
      it._pendingCommands = buildBatchItemCommands([action]);
      return action;
    }});

    const commands = buildAvicullScriptBlock({{ actions, refreshCatalog: true }});
    const cmdOutput = document.getElementById('commandOutput');
    if (cmdOutput) cmdOutput.textContent = commands.join('\n');
  }}

  function getExtension(filename) {{
    const idx = filename.indexOf('.');
    return idx >= 0 ? filename.substring(idx) : '';
  }}

  function getCompoundExtension(filename) {{
    const m = filename.match(/(\.[a-zA-Z0-9]+(?:\.xmp)?)$/i);
    return m ? m[1] : '';
  }}

  function copyCurrentCommand() {{
    const text = document.getElementById('commandOutput').textContent;
    if (!text || text.startsWith("Select a species")) return;
    copyCommandTextWithFeedback(text, 'btnCopyCommand', 'Command');
  }}

  function recomputeStatsAndPills() {{
    let confirmed = 0, needsReview = 0, noBird = 0, validated = 0, corrected = 0;
    const speciesSet = new Set();
    for (const it of items) {{
      if (it.routing_tier !== RoutingTier.NO_BIRD_DETECTED && it.assigned_species && it.assigned_species !== 'No Subject Detected' && it.assigned_species !== 'No Bird Detected') {{
        speciesSet.add(it.assigned_species);
      }}
      if (it.routing_tier === RoutingTier.CONFIRMED_SPECIES) confirmed++;
      else if (it.routing_tier === RoutingTier.NEEDS_REVIEW) needsReview++;
      else if (it.routing_tier === RoutingTier.NO_BIRD_DETECTED) noBird++;
      if (it.review_state === 'human_validated') validated++;
      else if (it.review_state === 'human_corrected') corrected++;
    }}
    const setTxt = (id, val) => {{ const el = document.getElementById(id); if (el) el.textContent = val; }};
    setTxt('statSpecies', speciesSet.size);
    setTxt('statConfirmed', confirmed);
    setTxt('statReview', needsReview);
    setTxt('pillConfirmedCount', confirmed);
    setTxt('pillNeedsReviewCount', needsReview);
    setTxt('pillNoBirdCount', noBird);
    setTxt('pillValidatedCount', validated);
    setTxt('pillCorrectedCount', corrected);
  }}

  function upsertBatchEntry(it, commands) {{
    const itemKey = it.relative_path || it.id || it.original_stem;
    const existingIdx = batchCommands.findIndex(b => (typeof b === 'object' && b && (b.key ? b.key === itemKey : b.stem === it.original_stem)));
    const entry = {{ key: itemKey, stem: it.original_stem, commands: [...commands] }};
    if (existingIdx >= 0) batchCommands[existingIdx] = entry;
    else batchCommands.push(entry);
  }}

  function validateItems(ids) {{
    if (!ids || ids.length === 0) return;
    for (const id of ids) {{
      const it = items.find(x => x.id === id);
      if (!it || it.routing_tier !== RoutingTier.NEEDS_REVIEW) continue;
      it.routing_tier = RoutingTier.CONFIRMED_SPECIES;
      it.review_state = 'human_validated';
      const action = buildValidationAction(it);
      upsertBatchEntry(it, buildBatchItemCommands([action]));
      const cmdOut = document.getElementById('commandOutput');
      if (cmdOut && activeModalItems.some(m => m.id === id)) {{
        cmdOut.textContent = buildAvicullScriptBlock({{ actions: [action], refreshCatalog: true }}).join('\n');
      }}
    }}
    updateBatchUI();
    recomputeStatsAndPills();
    updateCategoryCounts();
    renderGallery();
  }}

  function validateItem(id) {{
    validateItems([id]);
  }}

  function validateSelectedItems() {{
    if (selectedIds.size === 0) return;
    validateItems(Array.from(selectedIds));
    clearSelection();
  }}

  function validateActiveModalItems() {{
    const targets = activeModalItems.length > 0 ? activeModalItems : (activeModalItem ? [activeModalItem] : []);
    if (targets.length === 0) return;
    validateItems(targets.map(t => t.id));
    closeModal();
  }}

  function addActiveModalToBatch() {{
    const targets = activeModalItems.length > 0 ? activeModalItems : (activeModalItem ? [activeModalItem] : []);
    if (targets.length === 0) return;

    const newSpeciesVal = (document.getElementById('speciesSearchInput')?.value || '').trim();
    if (activeModalCategory === 'Bird' && !newSpeciesVal && !targets.some(t => t._pendingCommands)) {{
      return;
    }}
    for (const it of targets) {{
      if (activeModalCategory === 'Bird' && !newSpeciesVal && !it._pendingCommands && !it._pendingAction) continue;
      const cmds = it._pendingAction
        ? buildBatchItemCommands([it._pendingAction])
        : (it._pendingCommands || buildBatchItemCommands([buildCorrectionAction(it, newSpeciesVal, activeModalCategory)]));
      if (cmds && cmds.length > 0) {{
        const isNoBird = newSpeciesVal === 'No Bird Detected' || newSpeciesVal === '_No_Bird_Detected' || newSpeciesVal.toLowerCase() === 'no bird detected' || newSpeciesVal.toLowerCase() === 'no_bird_detected';
        const isNoSubject = newSpeciesVal === 'No Subject Detected' || newSpeciesVal === '_No_Subject_Detected' || newSpeciesVal.toLowerCase() === 'no subject detected' || newSpeciesVal.toLowerCase() === 'no_subject_detected';
        const isAnyNoSubject = isNoBird || isNoSubject || activeModalCategory === 'No_Subject_Detected';
        if (isAnyNoSubject) {{
          it.routing_tier = RoutingTier.NO_BIRD_DETECTED;
          it.category = 'No_Subject_Detected';
          it.assigned_species = 'No Subject Detected';
          it.scientific_name = null;
        }} else {{
          it.routing_tier = RoutingTier.CONFIRMED_SPECIES;
          if (newSpeciesVal) {{
            it.assigned_species = newSpeciesVal;
            it.scientific_name = null;
          }} else if (activeModalCategory && activeModalCategory !== 'Bird') {{
            it.assigned_species = activeModalCategory.replace(/_/g, ' ');
            it.scientific_name = null;
          }}
        }}
        it.review_state = 'human_corrected';
        if (activeModalCategory && !isAnyNoSubject) it.category = activeModalCategory;
        refreshItemSearchIndex(it);
        upsertBatchEntry(it, cmds);
      }}
    }}

    updateBatchUI();
    recomputeStatsAndPills();
    updateCategoryCounts();
    renderGallery();
    closeModal();
  }}

  function addToBatch() {{
    addActiveModalToBatch();
  }}

  function normalizeBatchEntries(entries) {{
    let items = [];
    let currentLines = [];
    let currentStem = "";
    let ifDepth = 0;

    for (const entry of entries) {{
      if (typeof entry === 'object' && entry && entry.commands) {{
        if (currentLines.length > 0) {{
          items.push({{ stem: currentStem || 'item', commands: currentLines }});
          currentLines = [];
          currentStem = '';
          ifDepth = 0;
        }}
        items.push(entry);
        continue;
      }}

      const str = String(entry);
      const m = str.match(/--file\s+"([^"]+)"/) || str.match(/mv\s+"[^"]*?([^\/"]+)\.[a-zA-Z0-9]+"/);
      if (m && !currentStem) currentStem = m[1];

      for (const l of str.split('\n')) {{
        const trimmed = l.trim();
        if (/^if\b/.test(trimmed)) ifDepth++;
        if (/^fi\b/.test(trimmed)) ifDepth--;
      }}

      currentLines.push(str);

      if (ifDepth <= 0 && currentStem && currentLines.length > 0) {{
        items.push({{ stem: currentStem, commands: currentLines }});
        currentLines = [];
        currentStem = '';
        ifDepth = 0;
      }}
    }}

    if (currentLines.length > 0) {{
      items.push({{ stem: currentStem || 'item', commands: currentLines }});
    }}

    return items;
  }}

  function stripWrapperLinesForBatchItem(rawLines) {{
    const cleanCmds = [];
    let inDiscovery = false;
    let discoverySawIf = false;
    let discoveryDepth = 0;
    let inRefreshBlock = false;
    let refreshDepth = 0;

    for (let i = 0; i < rawLines.length; i++) {{
      const trimmed = rawLines[i].trim();
      if (!trimmed || trimmed.startsWith('#') || trimmed.startsWith('cd ')) continue;

      if (trimmed === 'AVICULL_CMD=""') {{
        inDiscovery = true;
        discoverySawIf = false;
        discoveryDepth = 0;
        continue;
      }}
      if (inDiscovery) {{
        if (/^if\b/.test(trimmed)) {{
          discoverySawIf = true;
          discoveryDepth++;
        }} else if (/^fi\b/.test(trimmed)) {{
          discoveryDepth--;
          if (discoverySawIf && discoveryDepth <= 0) inDiscovery = false;
        }}
        continue;
      }}

      if (trimmed === 'AVICULL_UPDATED=0' || trimmed === 'AVICULL_FAILED=0' || trimmed === '[ "$AVICULL_FAILED" -eq 0 ]') {{
        continue;
      }}
      if (trimmed === 'if [ "$AVICULL_UPDATED" -gt 0 ]; then') {{
        inRefreshBlock = true;
        refreshDepth = 1;
        continue;
      }}
      if (inRefreshBlock) {{
        if (/^if\b/.test(trimmed)) refreshDepth++;
        else if (/^fi\b/.test(trimmed)) refreshDepth--;
        if (refreshDepth <= 0) inRefreshBlock = false;
        continue;
      }}

      if (
        trimmed.startsWith('if ') &&
        trimmed.endsWith('; then') &&
        i + 4 < rawLines.length &&
        rawLines[i + 1].trim() === 'AVICULL_UPDATED=$((AVICULL_UPDATED + 1))' &&
        rawLines[i + 2].trim() === 'else' &&
        rawLines[i + 3].trim() === 'AVICULL_FAILED=1' &&
        rawLines[i + 4].trim() === 'fi'
      ) {{
        cleanCmds.push(`  ${{trimmed.slice(3, -6).trim()}}`);
        i += 4;
        continue;
      }}

      if (trimmed.includes('render-catalog --input')) continue;
      cleanCmds.push(rawLines[i]);
    }}
    return cleanCmds;
  }}

  function renderBatchItemBlock(entry, indent) {{
    const stem = entry.stem || 'item';
    const rawLines = (entry.commands || []).flatMap(cmd => String(cmd).split('\n'));
    const cleanCmds = stripWrapperLinesForBatchItem(rawLines).map(cmd => `${{indent}}    ${{cmd}}`);
    return [
      `${{indent}}  if run_correction "${{stem}}" <<'AVICULL_ITEM_EOF'`,
      ...cleanCmds,
      `AVICULL_ITEM_EOF`,
      `${{indent}}  then`,
      `${{indent}}    SUCCESS_COUNT=$((SUCCESS_COUNT + 1))`,
      `${{indent}}  else`,
      `${{indent}}    echo "[WARN] Correction failed or file missing for: ${{stem}} (skipping)"`,
      `${{indent}}    FAILED_COUNT=$((FAILED_COUNT + 1))`,
      `${{indent}}  fi`
    ];
  }}

  function generateBatchScriptContent(forDownload) {{
    const normalizedItems = normalizeBatchEntries(batchCommands);
    const indent = forDownload ? "" : "  ";
    let bodyLines = [];
    if (forDownload) {{
      bodyLines.push("#!/usr/bin/env bash");
      bodyLines.push("# Avicull Mislabel Corrections Batch Script");
      bodyLines.push("# Generated automatically by avicull standalone catalog");
      bodyLines.push("set -u");
      bodyLines.push("");
      bodyLines.push('SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"');
      bodyLines.push('if [ -d "$SCRIPT_DIR/avicull_catalog_files" ] || [ -d "$SCRIPT_DIR/.avicull" ]; then');
      bodyLines.push('  cd "$SCRIPT_DIR"');
      bodyLines.push('else');
      bodyLines.push(`  cd "${{escapeShellArg(CATALOG_DATA.catalog_dir || '.')}}"`);
      bodyLines.push('fi');
      bodyLines.push("");
      bodyLines.push(findAvicullCmd().trim());
    }} else {{
      bodyLines.push("(");
      bodyLines.push(`  cd "${{escapeShellArg(CATALOG_DATA.catalog_dir || '.')}}"`);
      bodyLines.push("");
      const cleanFindCmds = stripShellComments(findAvicullCmd().trim())
        .split('\n')
        .map(line => "  " + line);
      bodyLines.push(...cleanFindCmds);
    }}

    bodyLines.push(`${{indent}}export AVICULL_CMD`);
    if (forDownload) bodyLines.push("");
    bodyLines.push(`${{indent}}SUCCESS_COUNT=0`);
    bodyLines.push(`${{indent}}FAILED_COUNT=0`);
    bodyLines.push("");
    bodyLines.push(`${{indent}}run_correction() {{`);
    bodyLines.push(`${{indent}}  local item_label="$1"`);
    bodyLines.push(`${{indent}}  bash -e`);
    bodyLines.push(`${{indent}}}}`);
    bodyLines.push("");

    for (const item of normalizedItems) {{
      bodyLines.push(...renderBatchItemBlock(item, indent));
      bodyLines.push("");
    }}

    bodyLines.push(...renderCatalogRefreshBlock(indent, '[ -n "$AVICULL_CMD" ] && [ "$SUCCESS_COUNT" -gt 0 ]'), "");

    bodyLines.push(`${{indent}}echo ""`);
    bodyLines.push(`${{indent}}if [ "$FAILED_COUNT" -gt 0 ]; then`);
    bodyLines.push(`${{indent}}  echo "⚠️ Completed with $SUCCESS_COUNT succeeded, $FAILED_COUNT failed/skipped."`);
    bodyLines.push(forDownload ? `  exit 1` : `    return 1 2>/dev/null || exit 1`);
    bodyLines.push(`${{indent}}else`);
    bodyLines.push(`${{indent}}  echo '✓ All avicull mislabel corrections applied successfully!'`);
    bodyLines.push(`${{indent}}fi`);
    if (!forDownload) bodyLines.push(")");
    bodyLines.push("");

    return bodyLines.join('\n');
  }}

  function copyBatchScript() {{
    if (batchCommands.length === 0) {{
      alert("No mislabel corrections have been added to the batch yet. Click 'Correct Species' on any photo and select 'Add to Batch Script'.");
      return;
    }}
    const scriptContent = generateBatchScriptContent(false);
    copyCommandTextWithFeedback(scriptContent, 'btnCopyBatchScript', 'Batch Script', {{
      preserveHtml: true,
      copiedLabel: 'Copied! Run in terminal',
      onRestore: updateBatchUI
    }});
  }}

  function downloadBatchScript() {{
    if (batchCommands.length === 0) {{
      alert("No mislabel corrections have been added to the batch yet. Click 'Correct Species' on any photo and select 'Add to Batch Script'.");
      return;
    }}

    const scriptContent = generateBatchScriptContent(true);

    const blob = new Blob([scriptContent], {{ type: 'text/x-sh' }});
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'apply_corrections.sh';
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
  }}

  function getAllSubdirectories() {{
    let dirSet = new Set();
    if (Array.isArray(CATALOG_DATA.directories)) {{
      CATALOG_DATA.directories.forEach(d => dirSet.add(d));
    }}
    items.forEach(item => {{
      if (item.subdirectory) {{
        let parts = item.subdirectory.split('/');
        let accum = '';
        parts.forEach(p => {{
          accum = accum ? accum + '/' + p : p;
          dirSet.add(accum);
        }});
      }}
    }});
    return Array.from(dirSet).sort();
  }}

  function populateSubdirectories() {{
    const select = document.getElementById('locationSubdirSelect');
    if (!select) return;

    // Preserve existing selection if possible
    const currentVal = select.value;
    select.innerHTML = '<option value="">-- Choose Subdirectory --</option>';

    const sortedDirs = getAllSubdirectories();
    sortedDirs.forEach(dir => {{
      const opt = document.createElement('option');
      opt.value = dir;
      // Indent based on nesting level for visual hierarchy
      const depth = (dir.match(/\//g) || []).length;
      const indent = '\u00A0\u00A0\u00A0\u00A0'.repeat(depth);
      const prefix = depth > 0 ? '\u2514\u2500 ' : '\uD83D\uDCC1 ';
      opt.textContent = indent + prefix + dir;
      select.appendChild(opt);
    }});

    if (currentVal && sortedDirs.includes(currentVal)) {{
      select.value = currentVal;
    }}
  }}

  function handleLocationScopeChange() {{
    const scopeSelect = document.getElementById('locationScopeSelect');
    const subdirRow = document.getElementById('locationSubdirRow');
    if (!scopeSelect || !subdirRow) return;

    if (scopeSelect.value === 'directory') {{
      subdirRow.style.display = 'block';
      populateSubdirectories();
    }} else {{
      subdirRow.style.display = 'none';
    }}
    handleLocationInput();
  }}

  function openLocationModal() {{
    const modal = document.getElementById('locationModal');
    if (modal) modal.classList.add('open');
    switchLocationTab('single');
    const input = document.getElementById('locationInput');
    const scopeSelect = document.getElementById('locationScopeSelect');
    if (scopeSelect) {{
      scopeSelect.value = selectedIds.size > 0 ? 'selection' : 'trip';
      handleLocationScopeChange();
    }}
    if (input) {{
      input.value = CATALOG_DATA.trip_location_name || '';
      handleLocationInput();
    }}
  }}

  function closeLocationModal() {{
    const modal = document.getElementById('locationModal');
    if (modal) modal.classList.remove('open');
  }}

  // --- Bulk Location Override by Subdirectory ---

  let bulkLocationRowsData = [];
  let activeLocationTab = 'single';

  function switchLocationTab(tab) {{
    activeLocationTab = tab;
    const singlePanel = document.getElementById('locationSinglePanel');
    const bulkPanel = document.getElementById('bulkLocationPanel');
    const tabSingle = document.getElementById('tabSingle');
    const tabBulk = document.getElementById('tabBulk');
    const modalFooter = document.getElementById('locationModalFooter');
    if (tab === 'bulk') {{
      if (singlePanel) singlePanel.style.display = 'none';
      if (bulkPanel) bulkPanel.style.display = 'block';
      if (tabBulk) tabBulk.style.background = 'var(--accent-blue)';
      if (tabSingle) tabSingle.style.background = '';
      if (modalFooter) modalFooter.style.display = 'none';
      if (bulkLocationRowsData.length === 0) addBulkLocationRow();
    }} else {{
      if (singlePanel) singlePanel.style.display = 'block';
      if (bulkPanel) bulkPanel.style.display = 'none';
      if (tabSingle) tabSingle.style.background = 'var(--accent-blue)';
      if (tabBulk) tabBulk.style.background = '';
      if (modalFooter) modalFooter.style.display = 'flex';
    }}
  }}

  function addBulkLocationRow() {{
    bulkLocationRowsData.push({{ subdir: '', location: '' }});
    renderBulkLocationRows();
  }}

  function removeBulkLocationRow(idx) {{
    bulkLocationRowsData.splice(idx, 1);
    renderBulkLocationRows();
  }}

  function updateBulkRow(idx, field, value) {{
    if (bulkLocationRowsData[idx]) {{
      bulkLocationRowsData[idx][field] = value;
      renderBulkLocationPreview();
    }}
  }}

  function renderBulkLocationRows() {{
    const container = document.getElementById('bulkLocationRows');
    if (!container) return;

    const sortedDirs = getAllSubdirectories();

    container.innerHTML = bulkLocationRowsData.map((row, idx) => {{
      const opts = sortedDirs.map(d => {{
        const depth = (d.match(/\//g) || []).length;
        const indent = '\u00A0\u00A0'.repeat(depth);
        const prefix = depth > 0 ? '\u2514\u2500 ' : '\uD83D\uDCC1 ';
        const sel = row.subdir === d ? ' selected' : '';
        return `<option value="${{escHtml(d)}}"${{sel}}>${{indent}}${{prefix}}${{escHtml(d)}}</option>`;
      }}).join('');

      return `
        <div class="bulk-loc-row" style="display:flex;gap:8px;align-items:center;margin-bottom:8px;">
          <select style="flex:0 0 200px;" onchange="updateBulkRow(${{idx}},'subdir',this.value)">
            <option value="">-- Subdirectory --</option>
            ${{opts}}
          </select>
          <input type="text" style="flex:1;" placeholder="Location (place name or lat,lon)"
                 value="${{escHtml(row.location)}}" oninput="updateBulkRow(${{idx}},'location',this.value)"/>
          <button class="btn btn-secondary" style="padding:4px 8px;font-size:0.8rem;"
                  onclick="removeBulkLocationRow(${{idx}})">&#x2715;</button>
        </div>
      `;
    }}).join('');

    renderBulkLocationPreview();
  }}

  function buildBulkLocationActionLines() {{
    const validRows = bulkLocationRowsData.filter(r => r.subdir && r.location.trim());
    if (validRows.length === 0) return null;

    const bulkReclassToggle = document.getElementById('bulkReclassifyOnLocationChange');
    const isReclass = !bulkReclassToggle || bulkReclassToggle.checked;
    const reclassFlag = isReclass ? ' --reclassify' : '';

    const modeFlag = getOrganizeModeFlag();

    const avicullLines = validRows.map(r => {{
      const safeDir = escapeShellArg(r.subdir);
      const safeLoc = escapeShellArg(r.location.trim());
      return `  ${{buildAvicullInvocation(`location --dir "${{safeDir}}" --location "${{safeLoc}}"${{reclassFlag}}`)}}`;
    }});
    const afterAvicullLines = isReclass
      ? [`  $AVICULL_CMD organize --input "." ${{modeFlag}} --no-prompt || true`]
      : [];
    return {{ avicullLines, afterAvicullLines, refreshCatalog: !isReclass }};
  }}

  function buildBulkLocationCommands() {{
    const plan = buildBulkLocationActionLines();
    if (!plan) return [];
    return buildAvicullScriptBlock({{
      actions: [{{ avicullLines: plan.avicullLines, fallbackLines: [] }}],
      afterAvicullLines: plan.afterAvicullLines,
      refreshCatalog: plan.refreshCatalog
    }});
  }}

  function renderBulkLocationPreview() {{
    const box = document.getElementById('bulkLocationCommandOutput');
    if (!box) return;

    const lines = buildBulkLocationCommands();
    if (lines.length === 0) {{
      box.textContent = 'Add rows above to generate commands\u2026';
      return;
    }}
    box.textContent = lines.join('\n');
  }}

  function copyBulkLocationCommands() {{
    const box = document.getElementById('bulkLocationCommandOutput');
    if (!box || !box.textContent || box.textContent.startsWith("Add rows above")) return;
    copyCommandTextWithFeedback(box.textContent, null, 'Commands', {{
      toastMessage: 'Copied location commands to clipboard!'
    }});
  }}

  function applyBulkLocationBatch() {{
    const plan = buildBulkLocationActionLines();
    if (!plan) return;
    const cmds = buildBatchItemCommands([{{ avicullLines: plan.avicullLines, fallbackLines: [] }}], plan.afterAvicullLines);
    batchCommands.push({{
      stem: 'bulk_location_overrides',
      commands: cmds
    }});
    updateBatchUI();
    closeLocationModal();
  }}

  function buildLocationActionLines(locStr) {{
    const reclassToggle = document.getElementById('reclassifyOnLocationChange');
    const isReclass = !reclassToggle || reclassToggle.checked;
    const reclassFlag = isReclass ? ' --reclassify' : '';

    const modeFlag = getOrganizeModeFlag();

    const escLoc = escapeShellArg(locStr);
    const scope = document.getElementById('locationScopeSelect') ? document.getElementById('locationScopeSelect').value : 'trip';
    const avicullLines = [];
    if (scope === 'selection' && selectedIds.size > 0) {{
      for (const id of selectedIds) {{
        const item = items.find(i => i.id === id);
        if (item) {{
          const targetFile = item.relative_path || item.original_stem;
          const escTargetFile = escapeShellArg(targetFile);
          avicullLines.push(`  ${{buildAvicullInvocation(`location --file "${{escTargetFile}}" --location "${{escLoc}}"${{reclassFlag}}`)}}`);
        }}
      }}
    }} else if (scope === 'directory') {{
      const subdirSelect = document.getElementById('locationSubdirSelect');
      const chosenDir = subdirSelect ? subdirSelect.value.trim() : '';
      if (chosenDir) {{
        const escDir = escapeShellArg(chosenDir);
        avicullLines.push(`  ${{buildAvicullInvocation(`location --dir "${{escDir}}" --location "${{escLoc}}"${{reclassFlag}}`)}}`);
      }} else {{
        avicullLines.push(`  ${{buildAvicullInvocation(`location --location "${{escLoc}}"${{reclassFlag}}`)}}`);
      }}
    }} else {{
      avicullLines.push(`  ${{buildAvicullInvocation(`location --location "${{escLoc}}"${{reclassFlag}}`)}}`);
    }}
    const afterAvicullLines = isReclass
      ? [`  $AVICULL_CMD organize --input "." ${{modeFlag}} --no-prompt || true`]
      : [];
    return {{ avicullLines, afterAvicullLines, refreshCatalog: !isReclass }};
  }}

  function buildLocationCommands(locStr) {{
    const plan = buildLocationActionLines(locStr);
    return buildAvicullScriptBlock({{
      actions: [{{ avicullLines: plan.avicullLines, fallbackLines: [] }}],
      afterAvicullLines: plan.afterAvicullLines,
      refreshCatalog: plan.refreshCatalog
    }});
  }}

  // Reclassification Review & Diff State
  let reclassifyDiffItems = [];
  let reclassifyScopeContext = {{ scope: 'trip', location: '', dir: '' }};

  function openReclassifyReviewModal() {{
    closeLocationModal();
    const modal = document.getElementById('reclassifyModal');
    if (!modal) return;

    // Detect scope from location modal:
    const isBulkTab = (activeLocationTab === 'bulk');
    let targetItems = [];
    let locValue = '';
    let chosenDir = '';
    let scopeDesc = '';

    if (isBulkTab) {{
      const activeRows = bulkLocationRowsData.filter(r => r.subdir && r.location && r.location.trim());
      if (activeRows.length > 0) {{
        const subdirsSet = new Set(activeRows.map(r => r.subdir));
        targetItems = items.filter(i => {{
          if (!i.subdirectory) return false;
          for (const s of subdirsSet) {{
            if (i.subdirectory === s || i.subdirectory.startsWith(s + '/')) return true;
          }}
          return false;
        }});
        reclassifyScopeContext = {{ scope: 'bulk', rows: activeRows }};
        scopeDesc = `Directory Overrides (${{activeRows.length}} directories)`;
      }} else {{
        targetItems = [];
        reclassifyScopeContext = {{ scope: 'bulk', rows: [] }};
        scopeDesc = 'Directory Overrides';
      }}
    }} else {{
      const scopeSelect = document.getElementById('locationScopeSelect');
      const scope = scopeSelect ? scopeSelect.value : 'trip';
      const locInput = document.getElementById('locationInput');
      locValue = locInput ? locInput.value.trim() : '';

      if (scope === 'selection' && selectedIds.size > 0) {{
        targetItems = items.filter(i => selectedIds.has(i.id));
        reclassifyScopeContext = {{ scope: 'selection', location: locValue, selectedIds: Array.from(selectedIds) }};
        scopeDesc = `Selected Photos (${{targetItems.length}})`;
      }} else if (scope === 'directory') {{
        const subdirSelect = document.getElementById('locationSubdirSelect');
        chosenDir = subdirSelect ? subdirSelect.value.trim() : '';
        if (chosenDir) {{
          targetItems = items.filter(i => i.subdirectory && (i.subdirectory === chosenDir || i.subdirectory.startsWith(chosenDir + '/')));
        }} else {{
          targetItems = items;
        }}
        reclassifyScopeContext = {{ scope: 'directory', dir: chosenDir, location: locValue }};
        scopeDesc = chosenDir ? `Subdirectory "${{chosenDir}}"` : 'All Subdirectories';
      }} else {{
        targetItems = items;
        reclassifyScopeContext = {{ scope: 'trip', location: locValue }};
        scopeDesc = 'Entire Trip';
      }}
    }}

    const scopeDescEl = document.getElementById('reclassifyScopeDesc');
    if (scopeDescEl) {{
      scopeDescEl.textContent = scopeDesc ? ` (${{scopeDesc}})` : '';
    }}

    // Look for top predictions or alternative candidates
    reclassifyDiffItems = targetItems.map(item => {{
      let altSpecies = item.assigned_species;
      let altConf = item.confidence;
      if (item.top_predictions && item.top_predictions.length > 1) {{
        const firstPred = item.top_predictions[0];
        const secondPred = item.top_predictions[1];
        const firstScore = firstPred.score || firstPred.combined_score || 0;
        const secondScore = secondPred.score || secondPred.combined_score || 0;

        if (item.assigned_species === firstPred.common_name && firstScore >= 0.85) {{
          altSpecies = firstPred.common_name;
        }} else {{
          altSpecies = (item.assigned_species === firstPred.common_name) ? secondPred.common_name : firstPred.common_name;
          altConf = secondScore;
        }}
      }} else if (item.routing_tier === RoutingTier.NEEDS_REVIEW) {{
        altSpecies = item.assigned_species;
      }}

      const willChange = altSpecies !== item.assigned_species;
      return {{
        item,
        currentSpecies: item.assigned_species,
        proposedSpecies: altSpecies,
        choice: willChange ? 'take' : 'keep',
        customSpecies: altSpecies,
      }};
    }});

    renderReclassifyDiffTable();
    modal.classList.add('open');
  }}

  function closeReclassifyModal() {{
    const modal = document.getElementById('reclassifyModal');
    if (modal) modal.classList.remove('open');
  }}

  function setAllReclassifyChoices(choice) {{
    for (const d of reclassifyDiffItems) {{
      d.choice = choice;
    }}
    renderReclassifyDiffTable();
  }}

  function setReclassifyChoice(idx, choice) {{
    if (reclassifyDiffItems[idx]) {{
      reclassifyDiffItems[idx].choice = choice;
      renderReclassifyDiffTable();
    }}
  }}

  function renderReclassifyDiffTable() {{
    const tbody = document.getElementById('reclassifyDiffTableBody');
    if (!tbody) return;

    const countEl = document.getElementById('reclassifyChangeCount');
    const takeCount = reclassifyDiffItems.filter(d => d.choice === 'take' && d.currentSpecies !== d.proposedSpecies).length;
    if (countEl) countEl.textContent = takeCount;

    tbody.textContent = '';

    if (reclassifyDiffItems.length === 0) {{
      const tr = document.createElement('tr');
      const td = document.createElement('td');
      td.colSpan = 4;
      td.style.textAlign = 'center';
      td.style.padding = '36px 16px';
      td.style.color = 'var(--text-muted)';
      td.textContent = 'No photos found matching the selected location scope.';
      tr.appendChild(td);
      tbody.appendChild(tr);
      updateReclassifyCommandOutput();
      return;
    }}

    reclassifyDiffItems.forEach((d, idx) => {{
      const isTake = d.choice === 'take';
      const isKeep = d.choice === 'keep';
      const thumb = d.item.embedded_thumb_data_uri || d.item.thumb_src || d.item.preview_url;

      const tr = document.createElement('tr');

      // Col 1: Thumbnail
      const tdThumb = document.createElement('td');
      const safeThumb = sanitizeMediaUri(thumb);
      if (safeThumb) {{
        const img = document.createElement('img');
        img.src = safeThumb;
        img.className = 'diff-thumb';
        img.alt = d.item.original_stem || '';
        img.loading = 'lazy';
        img.decoding = 'async';
        tdThumb.appendChild(img);
      }} else {{
        const placeholder = document.createElement('div');
        placeholder.className = 'diff-thumb';
        placeholder.style.background = 'var(--border-color)';
        tdThumb.appendChild(placeholder);
      }}
      tr.appendChild(tdThumb);

      // Col 2: Current Species & filename
      const tdCurr = document.createElement('td');
      const currSpeciesDiv = document.createElement('div');
      currSpeciesDiv.style.fontWeight = '600';
      currSpeciesDiv.textContent = d.currentSpecies || '';
      const currFileDiv = document.createElement('div');
      currFileDiv.style.fontSize = '0.75rem';
      currFileDiv.style.color = 'var(--text-muted)';
      currFileDiv.textContent = d.item.primary_filename || '';
      tdCurr.appendChild(currSpeciesDiv);
      tdCurr.appendChild(currFileDiv);
      tr.appendChild(tdCurr);

      // Col 3: Proposed Species
      const tdProp = document.createElement('td');
      const propSpeciesDiv = document.createElement('div');
      propSpeciesDiv.style.fontWeight = '600';
      propSpeciesDiv.style.color = '#38bdf8';
      propSpeciesDiv.textContent = d.proposedSpecies || '';
      const propDescDiv = document.createElement('div');
      propDescDiv.style.fontSize = '0.75rem';
      propDescDiv.style.color = 'var(--text-muted)';
      propDescDiv.textContent = 'Recalculated with updated location';
      tdProp.appendChild(propSpeciesDiv);
      tdProp.appendChild(propDescDiv);
      tr.appendChild(tdProp);

      // Col 4: Action pills
      const tdAction = document.createElement('td');
      tdAction.style.textAlign = 'right';
      const pillGroup = document.createElement('div');
      pillGroup.className = 'choice-pill-group';

      const btnTake = document.createElement('button');
      btnTake.type = 'button';
      btnTake.className = `choice-pill ${{isTake ? 'active-take' : ''}}`;
      btnTake.textContent = 'Take';
      btnTake.onclick = (e) => {{
        e.stopPropagation();
        setReclassifyChoice(idx, 'take');
      }};

      const btnKeep = document.createElement('button');
      btnKeep.type = 'button';
      btnKeep.className = `choice-pill ${{isKeep ? 'active-keep' : ''}}`;
      btnKeep.textContent = 'Keep';
      btnKeep.onclick = (e) => {{
        e.stopPropagation();
        setReclassifyChoice(idx, 'keep');
      }};

      pillGroup.appendChild(btnTake);
      pillGroup.appendChild(btnKeep);
      tdAction.appendChild(pillGroup);
      tr.appendChild(tdAction);

      tbody.appendChild(tr);
    }});

    updateReclassifyCommandOutput();
  }}

  function buildReclassifyActionLines() {{
    const avicullLines = [];
    if (reclassifyScopeContext.scope === 'bulk' && reclassifyScopeContext.rows) {{
      for (const row of reclassifyScopeContext.rows) {{
        if (row.subdir && row.location && row.location.trim()) {{
          const escSub = escapeShellArg(row.subdir);
          const escLoc = escapeShellArg(row.location.trim());
          avicullLines.push(`  ${{buildAvicullInvocation(`location --dir "${{escSub}}" --location "${{escLoc}}" --reclassify`)}}`);
        }}
      }}
    }} else if (reclassifyScopeContext.scope === 'directory' && reclassifyScopeContext.dir) {{
      const escDir = escapeShellArg(reclassifyScopeContext.dir);
      const escLoc = escapeShellArg(reclassifyScopeContext.location || '');
      const locArg = escLoc ? ` --location "${{escLoc}}"` : '';
      avicullLines.push(`  ${{buildAvicullInvocation(`location --dir "${{escDir}}"${{locArg}} --reclassify`)}}`);
    }} else if (reclassifyScopeContext.scope === 'selection') {{
      const escLoc = escapeShellArg(reclassifyScopeContext.location || '');
      for (const id of (reclassifyScopeContext.selectedIds || [])) {{
        const item = items.find(i => i.id === id);
        if (item) {{
          const targetFile = item.relative_path || item.original_stem;
          const escTargetFile = escapeShellArg(targetFile);
          if (escLoc) {{
            avicullLines.push(`  ${{buildAvicullInvocation(`location --file "${{escTargetFile}}" --location "${{escLoc}}" --reclassify`)}}`);
          }}
        }}
      }}
    }} else {{
      const escLoc = escapeShellArg(reclassifyScopeContext.location || '');
      const locArg = escLoc ? ` --location "${{escLoc}}"` : '';
      avicullLines.push(`  ${{buildAvicullInvocation(`location${{locArg}} --reclassify`)}}`);
    }}

    for (const d of reclassifyDiffItems) {{
      if (d.choice === 'take' && d.currentSpecies !== d.proposedSpecies) {{
        const targetFile = d.item.relative_path || d.item.original_stem;
        const escTargetFile = escapeShellArg(targetFile);
        const escSpec = escapeShellArg(d.proposedSpecies);
        const cat = d.item.category || AssetCategory.NO_SUBJECT_DETECTED;
        avicullLines.push(`  ${{buildAvicullInvocation(`correct --category "${{cat}}" --species "${{escSpec}}" --file "${{escTargetFile}}"`)}}`);
      }}
    }}
    return {{ avicullLines, fallbackLines: [] }};
  }}

  function buildReclassifyCommands() {{
    const action = buildReclassifyActionLines();
    return buildAvicullScriptBlock({{ actions: [action], refreshCatalog: true }});
  }}

  function updateReclassifyCommandOutput() {{
    const out = document.getElementById('reclassifyCommandOutput');
    if (!out) return;
    const cmds = buildReclassifyCommands();
    out.textContent = cmds.join('\n');
  }}

  function copyReclassifyCommand() {{
    const text = document.getElementById('reclassifyCommandOutput').textContent;
    if (!text) return;
    copyCommandTextWithFeedback(text, 'btnCopyReclassifyCommand', 'Commands');
  }}

  function applyReclassifyBatch() {{
    const action = buildReclassifyActionLines();
    const cmds = buildBatchItemCommands([action]);
    batchCommands.push({{
      stem: 'reclassify_updates',
      commands: cmds
    }});
    updateBatchUI();
    closeReclassifyModal();
  }}

  function handleLocationInput() {{
    const input = document.getElementById('locationInput');
    const out = document.getElementById('locationCommandOutput');
    if (!input || !out) return;
    const val = input.value.trim();
    if (!val) {{
      out.textContent = "Enter a location name or coordinates above to generate location command...";
      return;
    }}
    const cmds = buildLocationCommands(val);
    out.textContent = cmds.join('\n');
  }}

  function copyLocationCommand() {{
    const text = document.getElementById('locationCommandOutput').textContent;
    if (!text || text.startsWith("Enter a location")) return;
    copyCommandTextWithFeedback(text, 'btnCopyLocationCommand', 'Command');
  }}

  function addLocationToBatch() {{
    const input = document.getElementById('locationInput');
    const val = input ? input.value.trim() : '';
    if (!val) return;
    const plan = buildLocationActionLines(val);
    const cmds = buildBatchItemCommands([{{ avicullLines: plan.avicullLines, fallbackLines: [] }}], plan.afterAvicullLines);
    batchCommands.push({{
      stem: 'location_update',
      commands: cmds
    }});
    updateBatchUI();
    closeLocationModal();
  }}

  // Keyboard shortcuts for selection
  document.addEventListener('keydown', (e) => {{
    // Escape clears selection, closes inspector, or closes modal
    if (e.key === 'Escape') {{
      const drawer = document.getElementById('assetInspectorDrawer');
      if (drawer && drawer.classList.contains('open')) {{
        closeAssetInspector();
        return;
      }}
      const locModal = document.getElementById('locationModal');
      if (locModal && locModal.classList.contains('open')) {{
        closeLocationModal();
        return;
      }}
      const modal = document.getElementById('correctionModal');
      if (modal && modal.classList.contains('open')) {{
        closeModal();
      }} else if (selectedIds.size > 0) {{
        clearSelection();
      }}
    }}
    // Cmd+A or Ctrl+A (when not typing in an input) selects all visible photos
    if ((e.metaKey || e.ctrlKey) && (e.key === 'a' || e.key === 'A')) {{
      const tag = document.activeElement ? document.activeElement.tagName.toLowerCase() : '';
      if (tag !== 'input' && tag !== 'textarea') {{
        e.preventDefault();
        selectAllVisible();
      }}
    }}
  }});

  function updateEvictedButton() {{
    const evictedCount = items.filter(i => i.is_local === false).length;
    const btn = document.getElementById('btnEvictedFiles');
    if (btn) {{
      if (evictedCount > 0) {{
        btn.style.display = 'inline-flex';
        const span = document.getElementById('evictedFilesCount');
        if (span) span.textContent = String(evictedCount);
      }} else {{
        btn.style.display = 'none';
      }}
    }}
  }}

  function openEvictedModal() {{
    const modal = document.getElementById('evictedModal');
    if (!modal) return;
    const evictedItems = items.filter(i => i.is_local === false);
    const countSpan = document.getElementById('evictedModalCount');
    if (countSpan) countSpan.textContent = String(evictedItems.length);

    const container = document.getElementById('evictedListContainer');
    if (container) {{
      if (evictedItems.length === 0) {{
        container.innerHTML = '<div style="color:var(--text-secondary);padding:12px;">All photos are fully downloaded and locally available!</div>';
      }} else {{
        container.innerHTML = evictedItems.map(i => {{
          const path = i.current_path || i.primary_filename;
          return `<div style="padding:4px 0;border-bottom:1px solid rgba(0,0,0,0.05);display:flex;justify-content:space-between;align-items:center;">
            <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:540px;" title="${{escHtml(path)}}">${{escHtml(path)}}</span>
            <button class="btn-evicted-cmd" style="margin-top:0;" onclick="copyEvictedMaterializeCmd('${{i.id}}', event)">Copy</button>
          </div>`;
        }}).join('');
      }}
    }}

    const outputBox = document.getElementById('evictedCommandOutput');
    if (outputBox) {{
      outputBox.textContent = generateEvictedBatchScriptContent(evictedItems);
    }}
    modal.classList.add('active');
  }}

  function closeEvictedModal() {{
    const modal = document.getElementById('evictedModal');
    if (modal) modal.classList.remove('active');
  }}

  let speciesDeepDiveIndex = [];
  let speciesDeepDiveSort = 'count';
  let speciesDeepDiveCategory = 'all';
  let selectedDeepDiveSpecies = null;

  function parentFolderPath(filePath) {{
    if (!filePath) return '(Unknown Folder)';
    const normalized = String(filePath).replace(/\\/g, '/');
    const idx = normalized.lastIndexOf('/');
    if (idx <= 0) return idx === 0 ? '/' : '.';
    return normalized.slice(0, idx);
  }}

  function buildSpeciesDeepDiveIndex() {{
    const map = new Map();
    for (const item of items) {{
      const sp = item.assigned_species;
      if (!sp || sp.startsWith('_')) continue;
      let entry = map.get(sp);
      if (!entry) {{
        entry = {{
          species: sp,
          scientificName: item.scientific_name || '',
          total: 0,
          confirmed: 0,
          needsReview: 0,
          minDate: null,
          maxDate: null,
          locations: new Map(),
          folders: new Map(),
          categories: new Set()
        }};
        map.set(sp, entry);
      }}
      if (item.category) {{
        entry.categories.add(item.category);
      }}
      if (!entry.scientificName && item.scientific_name) {{
        entry.scientificName = item.scientific_name;
      }}
      entry.total += 1;
      if (item.routing_tier === 'ConfirmedSpecies') entry.confirmed += 1;
      else if (item.routing_tier === 'NeedsReview') entry.needsReview += 1;

      if (item.capture_date) {{
        const d = String(item.capture_date).slice(0, 10);
        if (!entry.minDate || d < entry.minDate) entry.minDate = d;
        if (!entry.maxDate || d > entry.maxDate) entry.maxDate = d;
      }}

      const loc = item.location_name || 'Unknown Location';
      entry.locations.set(loc, (entry.locations.get(loc) || 0) + 1);

      const filePath = item.current_path || item.primary_filename || '';
      const folder = parentFolderPath(filePath);
      if (!entry.folders.has(folder)) entry.folders.set(folder, []);
      entry.folders.get(folder).push(filePath);
    }}
    return Array.from(map.values());
  }}

  function openSpeciesDeepDiveModal() {{
    const modal = document.getElementById('speciesDeepDiveModal');
    if (!modal) return;
    speciesDeepDiveIndex = buildSpeciesDeepDiveIndex();
    speciesDeepDiveCategory = 'all';
    const totalEl = document.getElementById('speciesDdTotalCount');
    if (totalEl) totalEl.textContent = speciesDeepDiveIndex.length;
    const searchEl = document.getElementById('speciesDdSearchInput');
    if (searchEl) searchEl.value = '';
    if (!selectedDeepDiveSpecies || !speciesDeepDiveIndex.some(e => e.species === selectedDeepDiveSpecies)) {{
      selectedDeepDiveSpecies = speciesDeepDiveIndex.length > 0 ? speciesDeepDiveIndex[0].species : null;
    }}
    renderSpeciesDeepDiveCategoryPills();
    renderSpeciesDeepDiveList();
    modal.classList.add('open');
  }}

  function renderSpeciesDeepDiveCategoryPills() {{
    const container = document.getElementById('speciesDdCategoryPills');
    if (!container) return;
    const counts = new Map();
    for (const entry of speciesDeepDiveIndex) {{
      for (const cat of entry.categories) {{
        counts.set(cat, (counts.get(cat) || 0) + 1);
      }}
    }}
    const order = ['Bird', 'Mammalia', 'Insecta', 'Reptilia', 'Amphibia'];
    const cats = Array.from(counts.keys()).sort((a, b) => {{
      const ia = order.indexOf(a);
      const ib = order.indexOf(b);
      if (ia !== -1 && ib !== -1) return ia - ib;
      if (ia !== -1) return -1;
      if (ib !== -1) return 1;
      return a.localeCompare(b);
    }});

    container.innerHTML = '';
    const allBtn = document.createElement('button');
    allBtn.type = 'button';
    allBtn.className = 'pill' + (speciesDeepDiveCategory === 'all' ? ' active' : '');
    allBtn.textContent = `All (${{speciesDeepDiveIndex.length}})`;
    allBtn.addEventListener('click', () => setSpeciesDeepDiveCategory('all'));
    container.appendChild(allBtn);

    for (const cat of cats) {{
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'pill' + (speciesDeepDiveCategory === cat ? ' active' : '');
      btn.textContent = `${{cat}} (${{counts.get(cat)}})`;
      btn.addEventListener('click', () => setSpeciesDeepDiveCategory(cat));
      container.appendChild(btn);
    }}
  }}

  function setSpeciesDeepDiveCategory(cat) {{
    speciesDeepDiveCategory = cat;
    renderSpeciesDeepDiveCategoryPills();
    renderSpeciesDeepDiveList();
  }}

  function closeSpeciesDeepDiveModal() {{
    const modal = document.getElementById('speciesDeepDiveModal');
    if (modal) modal.classList.remove('open');
  }}

  function toggleSpeciesDeepDiveSort() {{
    speciesDeepDiveSort = speciesDeepDiveSort === 'count' ? 'name' : 'count';
    const btn = document.getElementById('speciesDdSortBtn');
    if (btn) btn.textContent = speciesDeepDiveSort === 'count' ? 'Count ↓' : 'Name A–Z';
    renderSpeciesDeepDiveList();
  }}

  function renderSpeciesDeepDiveList() {{
    const listEl = document.getElementById('speciesDdList');
    if (!listEl) return;
    const q = (document.getElementById('speciesDdSearchInput')?.value || '').trim().toLowerCase();
    const filtered = speciesDeepDiveIndex
      .filter(e => (speciesDeepDiveCategory === 'all' || e.categories.has(speciesDeepDiveCategory)) && (!q || e.species.toLowerCase().includes(q) || (e.scientificName && e.scientificName.toLowerCase().includes(q))))
      .sort((a, b) => {{
        if (speciesDeepDiveSort === 'name') return a.species.localeCompare(b.species);
        return (b.total - a.total) || a.species.localeCompare(b.species);
      }});

    if (filtered.length === 0) {{
      listEl.innerHTML = '<div style="color: var(--text-secondary); font-size: 0.85rem; padding: 12px;">No species match your filter.</div>';
      renderSpeciesDeepDiveDetail(null);
      return;
    }}

    if (!selectedDeepDiveSpecies || !filtered.some(e => e.species === selectedDeepDiveSpecies)) {{
      selectedDeepDiveSpecies = filtered[0].species;
    }}

    listEl.innerHTML = '';
    for (const entry of filtered) {{
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'species-dd-item' + (entry.species === selectedDeepDiveSpecies ? ' active' : '');
      btn.innerHTML = `
        <span class="species-dd-item-names">
          <span class="species-dd-item-common">${{escHtml(entry.species)}}</span>
          ${{entry.scientificName ? `<span class="species-dd-item-sci">${{escHtml(entry.scientificName)}}</span>` : ''}}
        </span>
        <span class="species-dd-item-count">${{entry.total}}</span>
      `;
      btn.addEventListener('click', () => selectSpeciesDeepDive(entry.species));
      listEl.appendChild(btn);
    }}

    const activeEntry = filtered.find(e => e.species === selectedDeepDiveSpecies) || filtered[0];
    renderSpeciesDeepDiveDetail(activeEntry);
  }}

  function selectSpeciesDeepDive(speciesName) {{
    selectedDeepDiveSpecies = speciesName;
    renderSpeciesDeepDiveList();
  }}

  function renderSpeciesDeepDiveDetail(entry) {{
    const detailEl = document.getElementById('speciesDdDetail');
    if (!detailEl) return;
    if (!entry) {{
      detailEl.innerHTML = '<div style="color: var(--text-secondary); font-size: 0.9rem; padding: 24px 0;">Select a species to view image stats, locations, and file paths.</div>';
      return;
    }}

    const dateRange = entry.minDate
      ? (entry.minDate === entry.maxDate ? entry.minDate : `${{entry.minDate}} – ${{entry.maxDate}}`)
      : 'Unknown';

    const locationsSorted = Array.from(entry.locations.entries()).sort((a, b) => (b[1] - a[1]) || a[0].localeCompare(b[0]));
    const foldersSorted = Array.from(entry.folders.entries()).sort((a, b) => (b[1].length - a[1].length) || a[0].localeCompare(b[0]));

    const locationsHtml = locationsSorted.map(([loc, count]) =>
      `<span class="species-dd-chip">${{escHtml(loc)}} <strong>(${{count}})</strong></span>`
    ).join('');

    const foldersHtml = foldersSorted.map(([folder, files], idx) => {{
      const fileItems = files.map(f => `<div class="species-dd-file-item">${{escHtml(f)}}</div>`).join('');
      return `
        <details class="species-dd-folder"${{idx === 0 ? ' open' : ''}}>
          <summary>
            <span>${{escHtml(folder)}}</span>
            <span class="species-dd-item-count">${{files.length}}</span>
          </summary>
          <div class="species-dd-file-list">${{fileItems}}</div>
        </details>
      `;
    }}).join('');

    detailEl.innerHTML = `
      <div class="species-dd-detail-header">
        <div>
          <h3 style="margin: 0; font-size: 1.15rem;">${{escHtml(entry.species)}}</h3>
          ${{entry.scientificName ? `<div style="font-style: italic; font-size: 0.85rem; color: var(--text-secondary); margin-top: 2px;">${{escHtml(entry.scientificName)}}</div>` : ''}}
        </div>
        <button type="button" class="btn btn-primary" id="btnSpeciesDdSearchGallery">Search in Gallery</button>
      </div>
      <div class="species-dd-stats-row">
        <div class="species-dd-stat"><span class="species-dd-stat-label">Total Photos</span><span class="species-dd-stat-val">${{entry.total}}</span></div>
        <div class="species-dd-stat"><span class="species-dd-stat-label">Confirmed</span><span class="species-dd-stat-val">${{entry.confirmed}}</span></div>
        <div class="species-dd-stat"><span class="species-dd-stat-label">Needs Review</span><span class="species-dd-stat-val">${{entry.needsReview}}</span></div>
        <div class="species-dd-stat"><span class="species-dd-stat-label">Date Range</span><span class="species-dd-stat-val" style="font-size: 0.85rem;">${{escHtml(dateRange)}}</span></div>
      </div>
      <div class="species-dd-section">
        <h4>Locations Seen (${{locationsSorted.length}})</h4>
        <div class="species-dd-chip-list">${{locationsHtml}}</div>
      </div>
      <div class="species-dd-section">
        <h4>Folders &amp; File Paths (${{foldersSorted.length}} folders, ${{entry.total}} files)</h4>
        ${{foldersHtml}}
      </div>
    `;

    const searchBtn = document.getElementById('btnSpeciesDdSearchGallery');
    if (searchBtn) {{
      searchBtn.addEventListener('click', () => searchSpeciesInGallery(entry.species));
    }}
  }}

  function searchSpeciesInGallery(speciesName) {{
    closeSpeciesDeepDiveModal();
    currentFilter = 'all';
    document.querySelectorAll('.filter-pills .pill').forEach(p => {{
      p.classList.toggle('active', p.dataset.filter === 'all');
    }});
    currentCategory = 'all';
    document.querySelectorAll('.category-pills .pill').forEach(p => {{
      p.classList.toggle('active', p.dataset.category === 'all');
    }});
    const searchInput = document.getElementById('searchInput');
    if (searchInput) {{
      searchInput.value = speciesName;
    }}
    handleSearch(true);
  }}

  function generateEvictedBatchScriptContent(evictedItems) {{
    if (!evictedItems) evictedItems = items.filter(i => i.is_local === false);
    const lines = [
      '#!/usr/bin/env bash',
      '# Avicull Cloud-Evicted / Dataless Photos Download Script',
      '# Triggers macOS FileProvider / iCloud to download and materialize full payloads',
      'set -euo pipefail',
      ''
    ];
    lines.push('SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"');
    lines.push('if [ -d "$SCRIPT_DIR/avicull_catalog_files" ] || [ -d "$SCRIPT_DIR/.avicull" ]; then');
    lines.push('  cd "$SCRIPT_DIR"');
    if (CATALOG_DATA.catalog_dir) {{
      lines.push('else');
      lines.push(`  cd "${{escapeShellArg(CATALOG_DATA.catalog_dir)}}"`);
    }}
    lines.push('fi');
    lines.push('echo "Materializing cloud-evicted photos..."');
    lines.push('while IFS= read -r file; do');
    lines.push('  if [ -n "$file" ] && [ -e "$file" ]; then');
    lines.push('    echo "Downloading: $file"');
    lines.push('    head -c 1 "$file" > /dev/null 2>&1 || true');
    lines.push('  fi');
    lines.push('done << "EOF"');
    for (const item of evictedItems) {{
      const p = item.current_path || item.primary_filename;
      lines.push(p);
    }}
    lines.push('EOF');
    lines.push('echo "Done! Run: cargo run -- render-catalog to refresh catalog."');
    return lines.join('\\n');
  }}

  function copyEvictedBatchScript() {{
    const script = generateEvictedBatchScriptContent();
    navigator.clipboard.writeText(script).then(() => {{
      showToast('Copied download script to clipboard!');
    }}).catch(() => {{
      showToast('Failed to copy to clipboard.');
    }});
  }}

  function downloadEvictedBatchScript() {{
    const script = generateEvictedBatchScriptContent();
    const blob = new Blob([script], {{ type: 'text/x-shellscript;charset=utf-8' }});
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'materialize_evicted.sh';
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
    showToast('Downloaded materialize_evicted.sh');
  }}

  function copyEvictedMaterializeCmd(itemId, event) {{
    if (event) event.stopPropagation();
    const item = items.find(i => i.id === itemId);
    if (!item) return;
    const targetPath = item.current_path || item.primary_filename;
    const escDir = CATALOG_DATA.catalog_dir ? escapeShellArg(CATALOG_DATA.catalog_dir) : '';
    const cdPrefix = escDir ? `cd "${{escDir}}" && ` : '';
    // On macOS, reading the first byte triggers Apple FileProvider / iCloud to download/materialize the dataless file
    const cmd = `${{cdPrefix}}head -c 1 "${{escapeShellArg(targetPath)}}" > /dev/null 2>&1`;
    navigator.clipboard.writeText(cmd).then(() => {{
      showToast(`Copied download command for ${{item.primary_filename}} to clipboard!`);
    }}).catch(() => {{
      showToast(`Command: ${{cmd}}`);
    }});
  }}

  function copyRenderCatalogCmd(event) {{
    if (event) event.stopPropagation();
    const cmd = "cargo run -- render-catalog";
    navigator.clipboard.writeText(cmd).then(() => {{
      showToast("Copied 'cargo run -- render-catalog' to clipboard!");
    }}).catch(() => {{
      showToast(`Command: ${{cmd}}`);
    }});
  }}

  if (typeof window !== 'undefined') {{
    window.selectSpecies = selectSpecies;
    window.setCategoryFilter = setCategoryFilter;
    window.setFilter = setFilter;
    window.validateItem = validateItem;
    window.validateSelectedItems = validateSelectedItems;
    window.validateActiveModalItems = validateActiveModalItems;
    window.goToPrevPage = goToPrevPage;
    window.goToNextPage = goToNextPage;
    window.setPage = setPage;
    window.handlePageSizeChange = handlePageSizeChange;
    window.openEvictedModal = openEvictedModal;
    window.closeEvictedModal = closeEvictedModal;
    window.copyEvictedBatchScript = copyEvictedBatchScript;
    window.downloadEvictedBatchScript = downloadEvictedBatchScript;
    window.copyEvictedMaterializeCmd = copyEvictedMaterializeCmd;
    window.copyRenderCatalogCmd = copyRenderCatalogCmd;
    window.openAssetInspector = openAssetInspector;
    window.closeAssetInspector = closeAssetInspector;
    window.copyTextToClipboard = copyTextToClipboard;
    window.showToast = showToast;
  }}

  // Initialize on load
  document.addEventListener('DOMContentLoaded', () => {{
    updateCategoryCounts();
    updateEvictedButton();
    renderGallery();
  }});
</script>

</body>
</html>
"##,
        trip_name = trip_name_escaped,
        mode_display = mode_display,
        total_photos = payload.stats.total_photos,
        species_count = payload.stats.species_count,
        confirmed_count = payload.stats.confirmed_count,
        needs_review_count = payload.stats.needs_review_count,
        no_bird_count = payload.stats.no_bird_count,
        bird_count = payload.stats.bird_count,
        mammalia_count = payload.stats.mammalia_count,
        insecta_count = payload.stats.insecta_count,
        reptilia_count = payload.stats.reptilia_count,
        amphibia_count = payload.stats.amphibia_count,
        scenery_count = payload.stats.scenery_count,
        architecture_count = payload.stats.architecture_count,
        portrait_count = payload.stats.portrait_count,
        abstract_count = payload.stats.abstract_count,
        no_subject_count = payload.stats.no_subject_count,
        human_validated_count = payload.stats.human_validated_count,
        human_corrected_count = payload.stats.human_corrected_count,
        trip_location_display = trip_location_display,
        json_data = json_data,
        curated_multi_taxa_json = CURATED_MULTI_TAXA_JS_OBJ.as_str()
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
