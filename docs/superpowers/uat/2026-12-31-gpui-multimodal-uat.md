# GPUI Desktop App (`Avicull.app`) — Verification & Multimodal UAT Report

- **Date:** 2026-12-31
- **Branch:** `feat/gpui-desktop-app`
- **App Bundle:** `target/Avicull.app` (`com.avicull.desktop`, version `0.2.82`, Mach-O 64-bit `arm64`, 39,083,440 bytes)
- **CI Job Added:** `avicull-gui` in `.github/workflows/pr_checks.yml` (`macos-15`)
- **Bundler Script:** `scripts/bundle_gui_app.sh`

## 1. Automated Verification Gates Executed

| Check | Command | Result |
|---|---|---|
| Pure-UI dependency boundary | `python3 scripts/assert_gui_ui_only.py` | **PASS** (exit 0) |
| Frozen crate module edge graph | `python3 scripts/assert_crate_module_edges.py` | **PASS** (exit 0) |
| GUI format, clippy & `#[gpui::test]` suite | `(cd avicull_gui && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test)` | **PASS** (31 passed, 0 failed) |
| Root crate clippy | `cargo clippy --all-targets -- -D warnings` | **PASS** (exit 0) |
| Targeted root integration tests | `cargo test --test test_suite -- test_gui_core_hooks test_preview_reclassify test_rollup_write_through test_shared_app_services` | **PASS** (32 passed, 0 failed) |
| Release bundle & plist validation | `./scripts/bundle_gui_app.sh` + `plutil -lint target/Avicull.app/Contents/Info.plist` | **PASS** (`Info.plist: OK`, `arm64` Mach-O) |
| Fixture generation & HTML parity | `cargo run --quiet --example generate_fixture_catalog && cargo test --quiet --test test_suite -- test_e2e_fixture_generation --include-ignored && python3 scripts/validate_archive_parity.py --input target/e2e-fixtures/parity_archive` | **PASS** (`8 bundles`, `0 findings`, `PARITY OK`) |

### `avicull_gui` Test Breakdown (31 passing)

- `tests/action_sheets.rs` (6/6): every active command descriptor opens & renders CLI preview; Organize mode cards & reset defaults; Scan & Render HTML execution; Clean requires explicit confirmation; Update Check never self-replaces; malformed numeric fields return validation errors.
- `tests/rapid_curation.rs` (6/6): search/status/category filters & multi-select; Loupe open/step/Escape; parent-rollup write-through & dual dirty marking; multi-select species correction; synchronous HTML flush on Open HTML; rapid curation (`V`, `1`, `C`, `B`, undo).
- `tests/secondary_views.rs` (4/4): Evicted Files hydration progress & cancel; Species Tally filter/jump; Location single & bulk write-through; Review Diff non-mutating until Apply & preserves human overrides.
- `tests/shell_navigation.rs` (8/8): window size sanitization; empty launch prompt; `⌘K` palette filtering/ranking (no body fuzzy subsequence); corrupt manifest toast without panic; stale archive load discard; sidebar collapse & view switching; keystroke dispatch (`⌘K`, typing, `Escape`, `⌘B`).
- `tests/texture_cache_and_prefs.rs` (7/7): URL scheme rejection; distinct Light/Dark palettes; LRU byte-budget eviction; stale viewport generation cancellation/pruning; prefs roundtrip & corrupt fallback; preview decode on worker pool via `resolve_preview_bytes`.

## 2. Live Launch & Resource Measurements

- **Launch test:** Launched `target/Avicull.app/Contents/MacOS/avicull-gui` with `AVICULL_NO_UPDATE_CHECK=1` under macOS `Aqua` session manager.
- **Stability:** Process remained alive cleanly after 3 s with no crash or error output (`ALIVE PID=82780`).
- **Measured empty-state RSS:** `128,624 KB` (~125.6 MiB) via `ps -o pid,rss,vsz,comm`.
- **10k-item synthetic archive RSS (before/after scroll):** *Not captured in this session* — no 10k-item visual scroll driver available without display capture permission.

## 3. Multimodal Screenshot Capture Status

- `screencapture -x /tmp/avicull_uat_empty.png` exited with code `1`: `could not create image from display`.
- Because this shell session lacks macOS Screen Recording permission / display framebuffer capture, **no screenshots were captured or visually inspected**. No visual claims are fabricated below.

### Pending Interactive Visual UAT Checklist

Run these checks manually on a macOS desktop session with Screen Recording enabled (or via an interactive GUI session):

1. **Shell & Themes:** Empty state, single-trip archive, parent rollup archive at `1280×800` & `1728×1117`, collapsed sidebar/inspector combos, **Light Mode & Dark Mode**.
2. **Grid & Rapid Curation:** WebP thumbnail rendering, search + status/category pills, multi-select bar, Inspector (AI candidates, burst badge, companion/sidecar chips, fuzzy autocomplete + typo suggestion), post-`V` validate toast, post-edit + `⌘Z` undo, Loupe overlay.
3. **Secondary Views:** Species Tally, Review Diff (`Take`/`Keep`), Evicted Files, Locations (Single + Bulk).
4. **Parent Rollup Parity:** Edit a child bundle from parent rollup view, confirm child + parent + `catalog.html` parity via `python3 scripts/validate_archive_parity.py`.
5. **Action Sheets (all 14 active commands + `⌘K`):** `Organize`, `Organize All`, `Reclassify`, `Scan`, `Locations`, `Render HTML`, `Relink`, `Clean` confirmation, `Report` table/JSON/CSV + raw preview/Save, `Compact Previews`, `Models`, `Update Check`, `Create Mock Dataset`, `Help Guide`, `⌘K` Palette.
6. **Live States & Performance:** Active progress bar + Cancel + live log drawer; invalid-input error banner; 10k-item synthetic archive RSS before/after rapid scrolling.

## 4. Known Gaps / Deferred Notes

- Full `./scripts/verify.sh` was not re-run in this task (targeted root clippy, root GUI/core integration tests, `avicull_gui` suite, module edge assertions, UI boundary assertion, fixture parity, and release app bundle were all executed and passed).
- Final concurrent review crew (`correctness-safety-reviewer`, `rust-readability-reviewer`, `spec-conformance-reviewer`) is scheduled by the controller immediately following Task 11 completion.
- Visual screenshots require an interactive macOS display session with Screen Recording permission.
