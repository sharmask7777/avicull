# GPUI Desktop App (`Avicull.app`) — Verification & Multimodal UAT Report

- **Date:** 2026-12-31 (metadata refreshed 2027-01-01 after PR #117 follow-up fixes)
- **Branch:** `fix/gpui-pr117-followups` (base `main` = `648543e` / PR #117)
- **App Bundle:** `target/Avicull.app` (`com.avicull.desktop`, version `0.2.85`, Mach-O 64-bit `arm64`, 40,150,000 bytes release build; debug smoke build recorded separately below)
- **CI Job:** `avicull-gui` in `.github/workflows/pr_checks.yml` (`macos-15`)
- **Bundler Script:** `scripts/bundle_gui_app.sh` (locked cargo build, `plutil -lint`, ad-hoc `codesign` + `--verify --deep --strict`, optional Developer ID/notarization env hooks)

## 1. Automated Verification Gates Executed (Task 8 refresh)

All results below are from the final worktree state after Tasks 1–8 (not carried over from the original PR #117 branch).

| Check | Command | Result |
|---|---|---|
| Nested GUI lockfile tracks root version | `cd avicull_gui && cargo tree --locked -p avicull --depth 0` | **PASS** (`avicull v0.2.85`) |
| Pure-UI dependency boundary | `python3 scripts/assert_gui_ui_only.py` | **PASS** (exit 0; all dependency kinds + provenance checked) |
| Guardrail Python tests + script coverage | `uv run --offline --with pytest --with pytest-cov pytest tests_python/test_assert_gui_ui_only.py tests_python/test_gui_guardrail_config.py --cov=scripts.assert_gui_ui_only --cov-report=term-missing -q` | **PASS** (38 passed; 100% coverage of `assert_gui_ui_only.py`) |
| Python lint/format/type gates for changed files | `uv run --offline --with ruff ruff check ... && uv run --offline --with ruff ruff format --check ... && uv run --offline --with mypy --with pytest mypy scripts/` | **PASS** (all checks passed; mypy clean) |
| GUI format, clippy & `#[gpui::test]` suite | `(cd avicull_gui && cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked)` | **PASS** (94 passed, 0 failed) |
| Release bundle + plist + codesign verification | `./scripts/bundle_gui_app.sh --output target/Avicull.app && plutil -lint target/Avicull.app/Contents/Info.plist && codesign --verify --deep --strict --verbose=2 target/Avicull.app` | **PASS** (`Info.plist: OK`, `valid on disk`, `satisfies its Designated Requirement`, `arm64`, `40,150,000` bytes) |
| Debug bundle smoke (CI command) | `./scripts/bundle_gui_app.sh --debug --output target/Avicull.app && plutil -lint target/Avicull.app/Contents/Info.plist && codesign --verify --deep --strict --verbose=2 target/Avicull.app` | **PASS** (`Info.plist: OK`, `valid on disk`, `satisfies its Designated Requirement`, `arm64`) |
| GUI-edited HTML parity | `AVICULL_GUI_PARITY_OUTPUT=target/e2e-fixtures/gui_parity_archive cargo test --manifest-path avicull_gui/Cargo.toml --locked --test html_parity && python3 scripts/validate_archive_parity.py --input target/e2e-fixtures/gui_parity_archive` | **PASS** (2 GUI tests; `Archive bundles: 2 (human overrides: 2)`, `Catalog items: 2`, `Catalog findings: 0`, `PARITY OK`) |
| Root targeted integration tests | `cargo test --locked --test test_suite -- test_gui_core_hooks test_preview_reclassify test_rollup_write_through test_shared_app_services` | **PASS** (60 passed, 0 failed; 629 filtered out) |
| Fixture generation & HTML parity | `cargo run --quiet --example generate_fixture_catalog && cargo test --quiet --test test_suite -- test_e2e_fixture_generation --include-ignored && python3 scripts/validate_archive_parity.py --input target/e2e-fixtures/parity_archive` | **PASS** (5 fixture tests; `Archive bundles: 8`, `Catalog items: 8`, `Catalog findings: 0`, `PARITY OK`) |
| Workflow YAML syntax | `ruby -ryaml -e 'ARGV.each { |f| YAML.load_file(f, aliases: true) }' .github/workflows/pr_checks.yml .github/workflows/release_on_merge.yml` | **PASS** (both files parse) |

### `avicull_gui` Test Breakdown (94 passing)

- `src/app.rs` unit tests (2/2): quit-time prefs flush survives a DB barrier consuming the shutdown budget; tracked/retired workers remain observable for quit.
- `tests/action_sheets.rs` (17/17): every active command descriptor opens & renders CLI preview; organize mode cards & reset defaults; Scan & Render HTML execution; Clean confirmation; Update Check never self-replaces; malformed numeric validation; blocked open while running (including Help via palette); dry-run reload skip; GUI commands force `--no-prompt` (including Correct); non-cancellable/cancel/close-sheet lifecycle; retired-worker tracking; invalid URL scheme; Clean bool reset.
- `tests/html_parity.rs` (2/2): `AVICULL_GUI_PARITY_OUTPUT` guard allows only `target/` or temp descendants (rejects unrelated/exact roots); deterministic GUI fixture (validate + apply top AI candidate via GUI keystrokes), synchronous HTML flush, manifest state assertions, and parity-valid `catalog.html` consumed by `validate_archive_parity.py`.
- `tests/rapid_curation.rs` (10/10): search/status/category filters & multi-select; rapid curation (`V`, `1`, `C`, `B`, undo); parent-rollup write-through with both roots dirty; synchronous HTML flush on Open HTML; Loupe open/step/Escape; multi-select species correction; batch validate/undo/cmd-key blocking behind sheet; stale archive completion drop; immediate flush regeneration; needs-review `V` shortcut.
- `tests/secondary_views.rs` (17/17): Species Tally filter/jump; Review Diff non-mutating until Apply, stale/conflict handling, failed apply cleanliness, human override preservation; location single/bulk/whole-trip write-through, undo (including failure, partial multi-trip, and parent rollup), EXIF-GPS respect, nested/empty/error cases; Evicted Files hydration progress/cancel.
- `tests/shell_navigation.rs` (11/11): empty launch prompt; corrupt manifest toast without panic; sidebar collapse/view switching; `⌘K` palette filtering/ranking (no body fuzzy subsequence); stale archive load discard; keystroke dispatch (`⌘K`, typing, `Escape`, `⌘B`); failed load flag reset; sticky flags after archive switch; window-size sanitization; Needs Review filter.
- `tests/state_regressions.rs` (23/23): in-place-rename/hierarchy snapshot path truth; edit-completion locality flag refresh; search focus clearing; filtered validate/advance; filtered active row recompute; hidden-grid inspector preview request; pending dirty roots bounded/no replay; partial undo failure; failed writes/undo cleanliness; HTML render retry and open failure restore; viewport generation/loupe preservation; archive-switch flush & non-cancellable refusal; quit behavior (non-cancellable neutral log, tracked/retired live worker wait, cancel + flush, prefs flush under DB-blocked budget); prefs background persistence; sticky flags; missing HTML warning.
- `tests/texture_cache_and_prefs.rs` (12/12): URL scheme rejection; Light/Dark palettes; LRU byte-budget eviction; stale viewport generation cancellation/pruning; decode via `resolve_preview_bytes` worker pool; prefs roundtrip/corrupt fallback; background writer coalescing/flush; negative cache suppression/clear; generation monotonicity; Loupe hi-res after reset; over-budget negative cache.

## 2. Live Launch & Resource Measurements

- **Launch test (refreshed release bundle):** Launched `target/Avicull.app/Contents/MacOS/avicull-gui` with `AVICULL_NO_UPDATE_CHECK=1`; process stayed alive cleanly after 3 s with no stdout/stderr error output (`ALIVE PID=13365`).
- **Measured empty-state RSS:** `130,368 KB` (~127.3 MiB) via `ps -o pid,rss,vsz,comm= -p 13365` (VSZ `489,136,496`).
- **10k-item synthetic archive RSS (before/after scroll):** *Not captured in this session* — no GUI scroll driver / display capture available.

## 3. Multimodal Screenshot Capture Status

- `screencapture -x .../avicull_uat_probe.png` exited with code `1`: `could not create image from display`.
- Because this automation shell lacks macOS Screen Recording permission / display framebuffer capture, **no screenshots were captured or visually inspected**. No visual claims are fabricated; **visual sign-off remains PENDING manual verification**.

### Pending Interactive Visual UAT Checklist

Run these checks manually on a macOS desktop session with Screen Recording enabled (or via an interactive GUI session):

1. **Shell & Themes:** Empty state, single-trip archive, parent rollup archive at `1280×800` & `1728×1117`, collapsed sidebar/inspector combos, **Light Mode & Dark Mode**.
2. **Grid & Rapid Curation:** WebP thumbnail rendering, search + status/category pills, multi-select bar, Inspector (AI candidates, burst badge, companion/sidecar chips, fuzzy autocomplete + typo suggestion), post-`V` validate toast, post-edit + `⌘Z` undo, Loupe overlay.
3. **Secondary Views:** Species Tally, Review Diff (`Take`/`Keep`), Evicted Files, Locations (Single + Bulk).
4. **Parent Rollup Parity:** Edit a child bundle from parent rollup view, confirm child + parent + `catalog.html` parity via `python3 scripts/validate_archive_parity.py`.
5. **Action Sheets (all 15 active commands: 14 action sheets + Help Guide, plus `⌘K`):** `Organize`, `Organize All`, `Reclassify`, `Scan`, `Correct…` (species edit + burst propagation + parent rollup write-through), `Locations`, `Render HTML`, `Relink`, `Clean` confirmation, `Report` table/JSON/CSV + raw preview/Save, `Compact Previews`, `Models`, `Update Check`, `Create Mock Dataset`, `Help Guide`, `⌘K` Palette.
6. **Live States & Performance:** Active progress bar + Cancel + live log drawer; invalid-input error banner; 10k-item synthetic archive RSS before/after rapid scrolling.

## 4. Known Gaps / Deferred Notes

- **Visual sign-off is still pending** because no screenshots could be captured in this automation environment; see Section 3 checklist.
- Full `./scripts/verify.sh` and `./.githooks/pre-push` were not re-run inside Task 8 (focused gates above passed); the controller runs final whole-branch gates before merge.
- Optional Developer ID notarization (`AVICULL_CODESIGN_IDENTITY` + `AVICULL_NOTARIZATION_PROFILE`) is implemented and documented, but was not exercised locally because no Developer ID credentials are available; local validation covers ad-hoc signing + `codesign --verify --deep --strict`.
- 10k-item scroll/RSS measurement requires an interactive macOS session and remains open.
