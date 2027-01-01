# `avicull` GPUI Desktop App & Native Catalog — Design Spec

**Date:** 2026-12-31  
**Status:** Approved  
**Target Platform:** macOS Apple Silicon (same primary target as `avicull` CLI)  
**Tracked Follow-Up Issues:** [#115](https://github.com/sharmask7777/avicull/issues/115) (`mount`/`unmount` WebDAV backend), [#116](https://github.com/sharmask7777/avicull/issues/116) (`Avicull.app` vs. CLI self-update strategy)

## 1. Intent & Why

Users frequently forget `avicull` CLI subcommands, flag names, and mode combinations, and end up running `avicull help` repeatedly. Reviewing and fixing photo classifications in `catalog.html` also forces a terminal detour (`apply_corrections.sh` and `materialize_evicted.sh`) because a standalone browser page cannot write to SQLite or the filesystem.

This project adds a native macOS desktop application built with **GPUI** that:
1. Covers **every active CLI workflow** with plain-English explanations directly alongside every action, mode, and setting (`mount`/`unmount` deferred per [#115](https://github.com/sharmask7777/avicull/issues/115); `update` check-only per [#116](https://github.com/sharmask7777/avicull/issues/116)).
2. Provides a **fast, native catalog view** alongside the existing standalone `catalog.html`, where every confirmation writes directly to SQLite and disk immediately — zero terminal scripts, zero batch queueing.

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- **Complete active CLI parity (15 active subcommands: 14 action sheets plus the Help Guide for `help`):** `scan`, `organize`, `organize-all`, `render-catalog`, `compact-previews`, `reclassify`, `relink`, `clean`, `report`, `models`, `update` (check-only in v1), `correct`, `location`, `help`, and `create-mock-dataset`.
- **Zero-memorization UX:** Every action card, mode selector, and flag carries a concise plain-English explanation; every action sheet shows a read-only equivalent CLI command preview for transparency and learning.
- **Native catalog alongside `catalog.html`:** Reads `manifest.sqlite` and on-disk previews directly while keeping `catalog.html` working and synchronized.
- **Instant implicit writes:** Confirming a species correction, validation, or location change writes straight to SQLite and performs the active mode's disk operation (`in-place` = DB only; `in-place-rename` = transactional rename; `hierarchy` = hard-link relocation) immediately.
- **Consistent parent rollup write-through:** Editing a photo or location while viewing a parent `organize-all` rollup archive writes through to the owning child manifest, child disk state (renames/hard links), child `catalog.html` dirty queue, **and** the parent manifest/rollup view — preserving human overrides (`is_human_reviewed()`) across subsequent `organize-all` runs.
- **Rapid curation workflow:** Right-side collapsible Inspector with one-click AI candidate picks, keyboard-driven navigation/validation/correction, burst propagation toggle, multi-select bulk actions, and Undo (`⌘Z`).
- **In-app cloud hydration:** Replace `materialize_evicted.sh` with a direct in-app hydrate action (with progress and cancel) for `SF_DATALESS` files.
- **Shared business logic invariant (CLI & GUI use one core):** Every functional operation — including parent rollup write-through (`correct`, `validate`, `location`), `preview_reclassify`, `scan`, `organize`, `organize-all`, `render-catalog`, `relink`, `clean`, `report`, `compact-previews`, `models`, `update` check, `hydrate_dataless_files`, taxonomy search, undo snapshot reversal, and preview resolution — lives exclusively in the `avicull` library crate. Both `avicull` CLI (`src/cli_runtime.rs`) and `avicull_gui` call the exact same functions, so fixing parent rollup write-through fixes CLI flows too.
- **Pure-UI shell invariant (`avicull_gui/`):** `avicull_gui/` implements **strictly UI-specific logic only** (GPUI views, layout, theme tokens, keyboard/mouse handling, scroll virtualization, decoded GPU texture/LRU cache, window/sidebar preferences persistence, and invoking `avicull::*`). Zero functional/domain logic, zero SQL, and zero archive filesystem mutation live in `avicull_gui/`.
- **Static enforcement in CI:** Enforce the pure-UI boundary automatically via:
  1. A **GUI dependency firewall** (`scripts/assert_gui_ui_only.py`, mirroring `scripts/assert_crate_module_edges.py`) forbidding `avicull_gui/Cargo.toml` from depending on functional crates (`rusqlite`, `walkdir`, `blake3`, `nom-exif`, `kamadak-exif`, `rayon`, `opendal`, `dav-server`, `webp`, `toml`, `clap`, `tokio`, etc.) in every dependency kind (normal, dev, build), while rejecting path/git sources except the repository-root `avicull` path dependency and `[patch]`/`[replace]` overrides.
  2. **`avicull_gui/clippy.toml` `disallowed-methods` / `disallowed-types`** denying direct archive filesystem mutations (`std::fs::rename`, `std::fs::hard_link`, `std::fs::remove_file`, `std::fs::remove_dir`, `std::fs::remove_dir_all`, `std::fs::copy`, `std::fs::write`, `std::fs::create_dir`, `std::fs::create_dir_all`, `std::fs::set_permissions`, `std::fs::OpenOptions::open`, `std::fs::File::create`, `std::os::unix::fs::symlink`, `std::os::unix::fs::hard_link`), SQLite access, and arbitrary `std::process::Command::new` calls (with Finder/browser reveal delegated via a single tiny OS-open helper or `avicull` utility), plus crate-level `unsafe_code`, `unwrap_used`, `expect_used`, `panic`, and `todo` denials for production code.
  3. **Single-source-of-truth command registry test:** A compile/unit check tying every active `avicull::cli::Commands` variant and `clap::CommandFactory` flag metadata directly to the GUI's command descriptors so CLI flags and UI forms can never silently drift.
- **Shift-left automated UI & integration tests in CI + final multimodal UAT:** Exercise UI interactions, state transitions, write-through consistency, and visual rendering continuously in CI, ending development with a comprehensive multimodal UAT across every interaction and UX state.

### Non-Goals
- Removing, replacing, or breaking the `avicull` CLI binary.
- Replacing `catalog.html` (the portable zero-dependency HTML view stays supported and synchronized).
- Completing the stubbed WebDAV `mount`/`unmount` server backend in v1 (deferred to [#115](https://github.com/sharmask7777/avicull/issues/115)).
- Replacing the running GUI binary via `perform_self_update(false)` (check-only in v1; tracked in [#116](https://github.com/sharmask7777/avicull/issues/116)).
- Cross-platform Linux/Windows GUI support in v1 (macOS Apple Silicon first; keep shared view models platform-neutral where clean).
- Editing image pixels, RAW development, or adding non-CLI DAM features (ratings, albums, face tagging, cloud sync accounts).
- Rewriting Python ML inference (YOLO11/BioCLIP) in Rust — continue using the existing `avicull` engine runner.

### Anti-Goals (Explicit Failure Modes — from User)
1. **Too many bugs:** No duplicated business logic or CLI-vs-GUI drift; strict error surfacing, consistent write-through, and shift-left automated tests in CI.
2. **Memory heavy / intensive:** Never load giant `catalog.html` files or decode all thumbnails upfront; keep RAM flat on 50k–100k+ photo archives via virtualized rendering and a bounded image cache.
3. **Lack of polish:** Cohesive native macOS typography/spacing, crisp dark/light theme fidelity, responsive resize/collapse behavior, clear empty/error/loading states, and full keyboard navigation — verified by final multimodal UAT.
4. **Slow image loading:** Instant preview display from persistent `avicull_catalog_files/previews/` WebP/JPEG files on background decode threads; never block the UI thread or trigger eager `SF_DATALESS` cloud faults.
5. **Too many indirections:** Direct in-process Rust library calls (no subprocess/JSON-RPC layer for normal commands), no queued bash scripts, no nested multi-page wizards.

## 3. Decisions Attribution

### Decided by the User
- **Instant apply on confirm:** Confirming a correction, validation, or location edit writes to SQLite and disk immediately (no queued "Apply" step).
- **Keep `catalog.html`:** Native catalog exists *in addition to* the HTML version.
- **Hybrid A + C layout:** Unified Archive Workspace (left collapsible sidebar with archives, views, and CLI actions opening focused sheets) combined with a right collapsible Inspector & Instant Curation pane alongside the center virtualized photo grid.
- **Rapid curation is a first-class workflow:** Keyboard-first navigation, quick validate/correct, burst propagation, and inline right-pane editing without modal popups.
- **`mount` / `unmount` deferred:** Do not build out the stubbed WebDAV server in v1; tracked in [#115](https://github.com/sharmask7777/avicull/issues/115).
- **Shared-core & pure-UI invariant:** All functional/business logic (including parent rollup write-through for **both** CLI and GUI) lives in `avicull`. `avicull_gui/` holds strictly UI-specific logic only, statically enforced in CI (dependency firewall + `clippy` disallowed methods + CLI descriptor exhaustiveness check).
- **Parent rollup write-through:** Edits inside an `organize-all` parent archive write through to the owning child manifest + child files + parent manifest, maintaining consistency and human overrides — fixing both CLI and GUI flows.
- **`update` check-only in v1:** Never self-replace the GUI binary with the CLI tarball; tracked in [#116](https://github.com/sharmask7777/avicull/issues/116).
- **Shift-left UI/integration tests in CI:** Move UI and integration verification into automated CI checks as early as possible.
- **Detailed multimodal UAT at end of development:** Visually and interactively verify every interaction and every UX state before completion.
- **Anti-goals above:** Low bugs, low memory, high polish, fast image loading, minimal indirection.
- **Foundation approved:** Separate `avicull_gui` crate linking `avicull` directly, minimal library hooks for progress/cancel/write-through, virtual grid + bounded cache.

### Designer/Builder Calls (Check While Reading)
- **`Review Diff` view (non-mutating preview):** Make `Review Diff` a non-mutating **preview** before committing location-triggered or manual reclassifications (fixing `reclassify_from_cached_embeddings` writing to SQLite when `dry_run == true` and exposing `preview_reclassify`). Users see Current vs. Proposed species with `Take All`, `Keep All`, and per-row toggles; clicking `Take` applies immediately to SQLite + disk (and preserves `is_human_reviewed()` overrides unless the user explicitly overrides a row).
- **Workspace isolation (`avicull_gui/`):** Standalone Cargo workspace under `avicull_gui/` (mirroring `avicull_lints/`) with `avicull = { path = ".." }`. Keeps the root CLI binary lean, avoids compiling Metal/Cocoa/GPUI during CLI builds, and avoids mutating `scripts/assert_crate_module_edges.py`'s `FROZEN` set or root `deny.toml` — while holding strictly UI-specific code only.
- **HTML sync policy (debounced background refresh):** Rapid curation MUST NOT synchronously re-render a huge `catalog.html` on every keystroke/click. After any instant SQLite edit (child or parent), mark affected archive(s) dirty and run a debounced background `render-catalog` refresh (2s idle after last edit, or immediately on `Open HTML ↗`, archive switch, or app quit).
- **Read-only equivalent CLI preview:** Each Action Sheet displays a subtle read-only `avicull ...` line reflecting current form values (with a Copy button).
- **Deferred `mount` visibility:** Show no broken mount button; optionally include a subtle disabled note under *Storage* pointing to issue `#115` (or omit from sidebar until `#115` lands — builder's choice, verified in UAT).
- **Niche/dev commands inside the app:** Include `create-mock-dataset`, `models`, `update` (check-only), and `compact-previews` tucked under **Utilities** so the primary sidebar stays calm while covering every active CLI command.
- **Undo (`⌘Z`) scope:** In-session undo stack for catalog edits (`correct`, `validate`, `location`, including parent-to-child write-through edits!) storing prior DB decision + previous disk paths for `in-place-rename` / `hierarchy`. Batch/destructive runs (`organize`, `reclassify`) continue using SQLite `clean` rollback.

## 4. Hard Repository Constraints

- **Root crate lints (`Cargo.toml`):** `unsafe_code = "deny"`, `clippy::all/pedantic = "deny"`, `unwrap_used = "deny"`, `panic = "deny"`, `todo = "deny"`, `redundant_clone = "deny"`, `cognitive_complexity = "deny"`.
- **Root crate frozen dependencies (`scripts/assert_crate_module_edges.py`):** Putting GPUI in `avicull_gui/` leaves `FROZEN` untouched.
- **Public API baseline (`ci/lint/public-api/lib.public-api.txt`):** Any deliberate additions to `avicull`'s public library API MUST regenerate `ci/lint/public-api/lib.public-api.txt` in the same commit with the pinned nightly documented in `ci/lint/README.md`.
- **Human-review contract (`avicull_hir`):** All human-review checks in `src/organizer/` use `BundleDecision::is_human_reviewed()`.
- **Filesystem safety invariants:**
  - Default `--mode in-place` never modifies, moves, renames, or unlinks source files.
  - Skip `birds_hierarchy`, `avicull_catalog_files`, `.avicull`, `*.photoslibrary`, `@eaDir`, and `.*`.
  - Never eagerly open Darwin `SF_DATALESS` (`0x40000000`) files during scans or thumbnail loading.
- **Existing `reclassify --db` caveat (`AGENTS.md`):** `ReclassifyArgs::into::<OrganizeArgs>()` drops `--db`. Fix or resolve explicitly so the GUI never silently ignores a chosen manifest.
- **Existing `correct.rs` interactive prompt check:** Suppress stdin prompting on all GUI calls (pass explicit `propagate_burst` + `no_prompt`) so a GUI worker never blocks on terminal input.
- **Existing `update.rs` self-replace hazard:** Never invoke `avicull::update::perform_self_update(false)` from `avicull_gui`; call check-only (`check_for_update_notice` / read-only release check helper).

## 5. High-Level Architecture

```
┌───────────────────────────────────────────────────────────────────┐
│              avicull_gui (Pure-UI GPUI Shell Only)                │
│  Separate Cargo workspace at avicull_gui/ — macOS Apple Silicon   │
│  NO rusqlite · NO archive std::fs mutations · NO business logic   │
│                                                                   │
│  ┌──────────────┐  ┌───────────────────┐  ┌────────────────────┐  │
│  │  App Shell   │  │   UI View State   │  │   Texture Cache    │  │
│  │  (Hybrid A+C)│  │  scroll/selection │  │  GPUI decoded LRU  │  │
│  │              │  │  form bindings    │  │  viewport cancel   │  │
│  │ Left Sidebar │  │  panel widths     │  │  (fetches bytes    │  │
│  │ Center Grid  │  │  toasts/modals    │  │   from avicull)    │  │
│  │ Right Insp.  │  │  keybindings      │  │                    │  │
│  │ Sheets/Loupe │  │  prefs JSON       │  │                    │  │
│  └──────┬───────┘  └─────────┬─────────┘  └─────────┬──────────┘  │
└─────────┼────────────────────┼──────────────────────┼─────────────┘
          │                    │ thin calls only      │
┌─────────▼────────────────────▼──────────────────────▼─────────────┐
│        avicull (Single Shared Functional Core — CLI + GUI)        │
│  CLI (src/cli_runtime.rs) and avicull_gui share 100% of logic:    │
│  • Rollup write-through correct/validate/location + undo stack    │
│  • Catalog projection, filtering, sorting, burst groups, stats    │
│  • Debounced HTML sync coordinator & render-catalog               │
│  • Command descriptor metadata & CLI preview formatter (from clap)│
│  • Taxonomy fuzzy search & typo suggestions                       │
│  • Preview byte resolution (WebP/JPG/RAW) + SF_DATALESS guard     │
│  • Action execution: ProgressSink, CancelToken, run history       │
│  • preview_reclassify (dry_run fix), hydrate_dataless_files       │
│  • update check-only helper & existing scan/organize/relink/clean │
└───────────────────────────────────────────────────────────────────┘
```

### Parent Rollup Write-Through Contract (`organize-all` Consistency)
When editing a bundle or location inside a **parent rollup archive** (`parent_child_sync` table populated):
1. **Resolve owning child:** Look up the owning child trip directory and child `manifest.sqlite` via `parent_child_sync` + bundle relative path/ID (handling nested subdirectories cleanly).
2. **Apply child first (authoritative source of truth):** Execute correction/validation/location on the **child** `ManifestDb`, child operating root, and child active mode (so child files rename/relink accurately and child `is_user_override = 1` / `review_state` is recorded first). If the child DB/disk write fails, abort immediately — parent stays untouched and UI rolls back with a clear error toast.
3. **Apply parent sync atomically:** Mirror the exact updated decision, `is_user_override`, `review_state`, `final_confidence`, location override, and rebased path (plus parent hierarchy link relocation if parent uses `hierarchy` mode) into the **parent** `ManifestDb`. If the parent write fails after the child succeeded, attempt rollback of the child edit using the captured undo snapshot; if rollback also fails, surface an explicit reconciliation error naming both paths so drift is never silent.
4. **Refresh dirty HTML queues:** Mark **both** the affected child directory and the parent rollup directory dirty for debounced background `render-catalog`.
5. **Preserve across future `organize-all`:** Because the child manifest carries the authoritative `HumanValidated`/`HumanCorrected` override (`is_human_reviewed() == true`), subsequent `organize-all` / `run_parent_rollup` passes naturally preserve the human edit in both child and parent!
6. **Undo (`⌘Z`) symmetry:** Reversing a write-through edit restores both child and parent DB/disk state in reverse order (child first, then parent sync) and marks both HTML catalogs dirty.

### Responsibility Split: `avicull` (Functional Core) vs. `avicull_gui` (Pure-UI Shell)

Everything functional lives in **`avicull`** (reused identically by `src/cli_runtime.rs` and `avicull_gui`):
1. **Shared catalog service (`avicull::catalog` / `avicull::organizer`):** Loads lightweight `ManifestDb` snapshots (no 512-d embeddings, no HTML parsing, no base64 strings), computes filter/sort/species tally/category/status/eviction/burst/directory views, manages single-writer mutation serialization, dirty-HTML tracking + debounced `render-catalog` flush, and the undo snapshot/reversal engine.
2. **Parent rollup write-through (shared by CLI & GUI):** Inside `avicull::organizer::correct` and `avicull::cli_runtime::apply_location` — so running `avicull correct` or `avicull location` from the terminal against an `organize-all` parent directory now behaves identically to the GUI!
3. **Command descriptors & CLI preview formatter (`avicull::cli` / `avicull::help`):** Metadata for every active command, safety badges, plain-English descriptions, defaults derived from `clap::CommandFactory`, and `format_cli_preview` so the GUI never duplicates flag names or defaults.
4. **Taxonomy search service (`avicull::organizer::correct`):** Loaded eBird (`11,167` birds) + curated multi-taxa/genre index, prefix/fuzzy matching, and `find_species_typo_suggestion`.
5. **Preview resolver (`avicull::catalog::previews`):** Priority resolution (`avicull_catalog_files/previews/{stem}.webp` → legacy `.avicull/previews/` / `.jpg` → local companion JPEG → on-demand embedded RAW preview) with strict `SF_DATALESS` guard returning raw encoded bytes or `CloudEvicted` status — zero OS-fault downloads during browsing.
6. **Job runner & control primitives (`avicull::types` / `avicull::organizer`):** `ProgressEvent`, `ProgressSink`, `CancelToken`, `hydrate_dataless_files`, `preview_reclassify`, `run_id` listing, `reclassify --db` fix, and read-only update check helper.

Only pure UI lives in **`avicull_gui/`**:
1. **`workspace_ui`:** Window layout, sidebar collapse/widths, theme tokens (Light/Dark), and tiny GUI-only preferences (`~/Library/Application Support/avicull/gui_state.json`: recent folder paths, window rect, density, collapsed flags).
2. **`catalog_view`:** Virtualized GPUI grid, selection/focus cursor, keybindings (`←→↑↓`, `Space`, `V`, `C`, `1/2/3`, `B`, `L`, `I`, `⌘Z`, `⌘K`), floating multi-select bar, Loupe overlay, Inspector widgets, Species Deep Dive view, Evicted Files list, Review Diff table.
3. **`action_sheets`:** Generic form renderer consuming `avicull`'s command descriptors — binds inputs/toggles/mode cards, displays plain-English help + safety badges + CLI preview line, renders live progress bar + bounded log ring buffer + Cancel button.
4. **`texture_cache`:** GPUI decoded GPU texture/image LRU cache (default 256 MB grid + small loupe cap) with background worker dispatch and viewport-generation cancellation; asks `avicull` for preview bytes only.

### Static Enforcement of the Pure-UI Boundary
1. **`scripts/assert_gui_ui_only.py` (CI gate, mirroring `scripts/assert_crate_module_edges.py`):** Pins `avicull_gui/Cargo.toml` dependencies to an explicit UI/runtime allowlist (`gpui`, `avicull`, `serde`, `serde_json`, `anyhow`, `image` only if needed for RGBA decode of bytes from `avicull`, etc.) across normal and build dependencies, allows `tempfile` as a dev-only utility, requires the `avicull` dependency to be a path dependency on the repository root crate, requires every other dependency (normal, build, or dev) to come from crates.io, and fails CI immediately if any functional crate (`rusqlite`, `walkdir`, `blake3`, `nom-exif`, `kamadak-exif`, `rayon`, `opendal`, `dav-server`, `webp`, `toml`, `clap`, etc.) is added in any dependency kind or hidden behind a `[patch]`/`[replace]` override.
2. **`avicull_gui/clippy.toml` (`disallowed-methods` / `disallowed-types`):** Denies `std::fs::rename`, `std::fs::hard_link`, `std::fs::remove_file`, `std::fs::remove_dir`, `std::fs::remove_dir_all`, `std::fs::copy`, `std::fs::write`, `std::fs::create_dir`, `std::fs::create_dir_all`, `std::fs::set_permissions`, `std::fs::OpenOptions::open`, `std::fs::File::create`, `std::os::unix::fs::symlink`, `std::os::unix::fs::hard_link` (with narrow function-level exceptions for the prefs helper), and `std::process::Command::new` outside the single macOS `open`/`open -R` helper — enforced with `cargo clippy --locked --all-targets -- -D warnings` in CI.
3. **Zero-duplication command contract:** Tests assert every active `avicull::cli::Commands` variant and its `clap` flags match `avicull`'s exported command descriptors 1:1, and `avicull_gui` renders strictly from those descriptors without hardcoding duplicate flag schemas.

## 6. Workspace Layout & UI Flows (Hybrid A + C)

### Main Window
- **Title bar:** App icon + active archive path + mode badge (`in-place`, `in-place-rename`, `hierarchy`, plus `Rollup` badge when viewing an `organize-all` parent) + clickable location pill (`📍 Leh, Ladakh`) + `Open HTML ↗` + `⌘K Actions`.
- **Left collapsible sidebar (`200–240 px`):**
  - **Archives:** Open/recent trip & parent rollup folders with counts + `+ Open Folder…` (plus child trip quick-jump when viewing a rollup).
  - **Views:** `Catalog Grid`, `Needs Review`, `Species Tally`, `Review Diff` (non-mutating reclassify preview), `Evicted Files` (shown with count when `is_local == false` exists).
  - **Actions:**
    - *Core:* `Organize…`, `Organize All…`, `Reclassify…`, `Scan…`
    - *Catalog & Safety:* `Locations…`, `Render HTML`, `Relink…`, `Clean / Rollback…`
    - *Utilities & Help:* `Report…`, `Compact Previews…`, `Models…`, `Update Check`, `Create Mock Dataset…`, `Help Guide`
- **Center canvas:**
  - Instant search, Status pills (`All`, `Confirmed`, `Needs Review`, `No Subject`, `Human-Validated`, `Human-Corrected`), Category filter, Subdirectory/Trip filter, Sort selector, thumbnail density slider.
  - Virtualized uniform-height photo grid (smooth scrolling over 100k+ items).
  - Floating bottom multi-selection bar (2+ selected): `Clear`, `Mark Validated`, `Correct Selected…`, `Set Location…`.
  - Subtle bottom key-hint strip (`←→↑↓ Move`, `Space Loupe`, `V Validate & Next`, `C Pick Species`, `B Toggle Burst`, `I Toggle Inspector`, `⌘Z Undo`, `⌘K Actions`).
- **Right collapsible Inspector & Instant Curation pane (`260–310 px`):**
  - Preview, filename, path (plus owning trip badge in parent rollup mode), companion/sidecar chips, capture date, location + source badge, burst badge (`Burst ×4`).
  - **One-click AI Candidates** (`1`/`2`/`3` keys or click → instant apply).
  - **Category pills** + **Fuzzy Species Autocomplete** + **Propagate to burst** checkbox.
  - **Primary buttons:** `✓ Validate (V)` and `Save & Next`.
  - **Secondary actions:** `Set Location…`, `Reveal in Finder`, `Open Owning Trip` (in rollup view), `Hydrate from Cloud` (when evicted), `Undo Last Edit (⌘Z)`.
- **Bottom slim status bar:** Instant-save toast (`✓ Saved: IMG_1043 → Eurasian Tree Sparrow · Child + Parent + HTML synced`), live job progress bar + Cancel button, and subtle RAM / preview cache indicator.

### Rapid Curation Keyboard Flow
| Key | Action |
|---|---|
| `←` `→` `↑` `↓` (or `J`/`K`) | Move focus through filtered grid |
| `Space` / `Enter` | Toggle high-res Loupe overlay (`←`/`→` step frames inside Loupe) |
| `V` | Instantly validate focused/selected photo(s) and advance to next |
| `C` | Focus species autocomplete in Inspector (auto-opens Inspector if collapsed) |
| `1` / `2` / `3` | Instantly apply top-1 / top-2 / top-3 AI candidate (when not typing) |
| `B` | Toggle `Propagate to burst` |
| `L` | Open inline Location picker scoped to focused/selected photo(s) |
| `I` | Toggle right Inspector pane |
| `⌘A` / `Shift+Click` / `⌘+Click` | Multi-select for bulk instant validate/correct/location |
| `⌘Z` | Undo last catalog curation edit (single or parent write-through) |
| `⌘K` | Fuzzy Command Palette across active CLI commands, views, and help topics |
| `Esc` | Close active overlay/sheet, or clear multi-selection |

## 7. CLI Parity Matrix

| CLI Command | GUI Location | Notes / Safety |
|---|---|---|
| `scan` | Actions → Core | Read-only audit: APFS, bundles, sidecars, GPS/gazetteer summary |
| `organize` | Actions → Core | Mode cards, dry-run, reclassify, force, view-only, location, region cache; collapsed Advanced thresholds; warns on `in-place-rename` / `forced-all` |
| `organize-all` | Actions → Core | Per-trip progress + parent rollup; `--no-parent-catalog`, mode cards, shared options |
| `reclassify` | Actions → Core | `fast` / `forced` / `forced-all` cards + `Preview Changes` (non-mutating `Review Diff`) |
| `render-catalog` (`catalog`) | Actions → Catalog & Safety + header shortcut | Instant ms SQLite → HTML export; `Open in Browser` button |
| `correct` | Right Inspector + Multi-select + `⌘K` | **Instant apply** (write-through in parent rollups) + debounced HTML sync |
| `location` | Header pill + Inspector + Views | Single/Selection/Whole-Trip + Bulk Subdirectory Overrides; optional `Preview Reclassify` diff |
| `relink` | Actions → Catalog & Safety | Dropdown `run_id` picker from manifest + `min-confidence` |
| `clean` | Actions → Catalog & Safety | Dropdown `run_id` picker + explicit confirmation modal showing op count |
| `report` | Actions → Utilities | Native sortable table + JSON/CSV export & Copy |
| `compact-previews` | Actions → Utilities | Dry-run preview of legacy JPG count & bytes saved + execute |
| `models` | Actions → Utilities | Status cards + `Update Models & Taxonomy` with live log |
| `update` | Actions → Utilities | **Check-only in v1** (links to GitHub Releases; never self-replaces GUI; tracked in [#116](https://github.com/sharmask7777/avicull/issues/116)) |
| `create-mock-dataset` | Actions → Utilities | Dev helper clearly labeled |
| `help` | Actions → Help Guide + inline `?` | All 9 `HelpTopic` guides, searchable, jump-to-action |
| `mount` / `unmount` | **Deferred ([#115](https://github.com/sharmask7777/avicull/issues/115))** | Blocked on real WebDAV server implementation in `avicull` |

## 8. Shared `avicull` Core Additions (Reused by CLI & GUI)

All functional additions go into `avicull` (never `avicull_gui`), remain backwards compatible, and update `ci/lint/public-api/lib.public-api.txt` in the same commit:

1. **Structured progress & cancellation (`src/types.rs` / `src/organizer/`):** `ProgressEvent`, `ProgressSink`, and `CancelToken` (`Arc<AtomicBool>`), threaded through `scan`, `organize`, `organize-all`, `reclassify`, `relink`, `compact-previews`, and `models update`.
2. **Non-interactive, deferred-HTML, undo-returning correction & location APIs (`src/organizer/correct.rs`, `src/cli_runtime.rs`):**
   - Explicit `no_prompt` and `refresh_catalog: bool` options.
   - Return structured undo snapshots (previous decision + previous renamed/linked paths) plus a shared undo-reversal function used by the GUI.
3. **Parent rollup write-through helper (`src/organizer/` + `src/db/rollup.rs`) — fixes CLI too:**
   - Wire into `apply_bundle_correction_with_category`, `apply_bundle_validation`, and `apply_location` so **both** `avicull correct`/`avicull location` CLI commands and the GUI automatically detect parent rollup archives, execute child-first transactional updates with parent sync, roll back on partial failure, mark affected child & parent catalogs dirty/refreshed, and preserve `is_human_reviewed()` overrides across future `organize-all` runs.
4. **Shared catalog service, preview byte resolver, taxonomy search, and command descriptors (`src/catalog/`, `src/organizer/`, `src/cli.rs`):**
   - Lightweight catalog snapshot + filter/sort/tally/burst queries (omitting 512-d embedding blobs).
   - Debounced HTML sync coordinator (`dirty` set + flush).
   - `resolve_preview_bytes` honoring `SF_DATALESS` (returns `CloudEvicted` without opening).
   - Taxonomy fuzzy search index (`11,167` eBird + curated multi-taxa) and typo suggestions.
   - Declarative command descriptors & CLI preview formatter derived directly from `avicull::cli::Commands` / `clap`.
5. **Non-mutating `preview_reclassify` + `dry_run` fix (`src/organizer/engine.rs`):**
   - Fix `reclassify_from_cached_embeddings` unconditionally writing to `bundles`/`bundle_decisions` when `dry_run == true`.
   - Return structured diff rows (`bundle_id`, current decision, proposed decision, `is_human_reviewed`) for the `Review Diff` view.
6. **Lightweight read APIs (`src/db/`):** Run history list (`run_id`, timestamp, mode, op count) and directory/bundle location overrides list.
7. **Cloud hydration helper (`src/storage/`):** Streaming `hydrate_dataless_files(paths, progress, cancel)` matching `materialize_evicted.sh` semantics.
8. **`reclassify --db` caveat fix (`src/cli.rs` / `src/cli_runtime.rs`):** Preserve explicit `--db` rather than silently dropping it.
9. **Read-only update check helper (`src/update.rs`):** Clean check-only API guaranteed never to call `atomic_replace_binary` on `current_exe()`.

## 9. Shift-Left Testing & CI Strategy

Most UI and integration verification runs **automatically in CI** before manual UAT ever starts:

1. **Root crate (`avicull`) tests (CI existing `./scripts/verify.sh`):**
   - Unit & integration tests for `ProgressSink`/`CancelToken` (including mid-flight cancel leaving consistent DB state).
   - Parent rollup write-through tests **invoked through both CLI (`avicull correct` / `avicull location`) and shared service APIs** across all 3 modes (`in-place`, `in-place-rename`, `hierarchy`), verifying child + parent DBs, disk filenames/inodes, failure rollback, undo symmetry, and override survival across a follow-up `organize-all`.
   - `preview_reclassify` / `dry_run == true` immutability test proving zero DB writes occur during preview.
   - Non-interactive `correct` & deferred HTML refresh tests, shared catalog service/filter/sort/burst tests, taxonomy search tests, preview byte resolver (`SF_DATALESS` never opened) tests, `hydrate_dataless_files`, `run_id` listing, `reclassify --db` resolution, and command descriptor exhaustiveness + `Cli::try_parse_from` round-trips.
   - `avicull_lints` + `lib.public-api.txt` baseline + `assert_crate_module_edges.py`.
2. **Shift-left `avicull_gui` static guardrails + headless GPUI tests (new CI job):**
   - **Pure-UI static enforcement:** Run `python3 scripts/assert_gui_ui_only.py` (dependency firewall forbidding functional crates) and `cargo clippy --locked --all-targets -- -D warnings` (enforcing `avicull_gui/clippy.toml` `disallowed-methods` / `disallowed-types`).
   - **GPUI headless UI tests (`#[gpui::test]` / `TestAppContext`):** Exercise real view entities & event dispatch on temporary fixture archives — no display server required:
     - Archive open, empty state, corrupt/missing manifest error state.
     - Search, status pills, category pills, sort order, multi-select (`Shift`/`⌘`), and `⌘K` palette filtering.
     - Rapid curation keyboard sequence (`↓`, `V`, `1`, `C` autocomplete, `B` burst propagation, `⌘Z` undo) asserting real SQLite + disk outcomes via `avicull`!
     - Parent rollup archive edit verifying write-through into child manifest, child files, parent manifest, and both dirty-HTML flags.
     - `Locations` single/bulk override + `Review Diff` preview immutability + `Take`/`Keep` selective apply.
     - Action sheet form state rendered from `avicull` command descriptors, validation errors, `Reset Defaults`, live progress bar updates, and cooperative cancellation.
     - Debounced `catalog.html` sync verifying edits appear in rendered HTML parity check (`validate_archive_parity.py`).
     - `texture_cache` tests: LRU byte-budget eviction and scroll-generation cancellation.
3. **CI gating:** Add a dedicated `avicull-gui` CI workflow/stage running `assert_gui_ui_only.py`, `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` (including `#[gpui::test]` suite), a debug app-bundle/plist/codesign smoke check, and headless fixture parity checks including a GUI-edited archive validated by `scripts/validate_archive_parity.py` (macOS Apple Silicon runner for Metal/GPUI compile & tests, keeping the core CLI CI fast and isolated).

## 10. Final Multimodal UAT Plan (End of Development)

Before declaring development complete, run a structured **multimodal UAT** capturing real screenshots (and short state sequences) of the live running `Avicull.app` across **every interaction and UX state**, inspecting every screenshot visually against explicit quality rubrics:

### Required UAT Capture Matrix
1. **Window & layout:** First-launch empty state; loaded single-trip archive; loaded parent rollup archive; narrow laptop width (`1280×800`); wide desktop width (`1728×1117`); left sidebar collapsed; right Inspector collapsed; both collapsed; **Light Mode** and **Dark Mode**.
2. **Catalog & rapid curation:** Initial grid with WebP previews loading cleanly (verify crisp aspect ratios, zero stretched/clipped thumbnails, readable confidence/tier badges); active search + status/category pill filtering; multi-selection bar with 3+ photos; right Inspector with one-click AI candidates + burst badge + companion/sidecar chips; fuzzy species autocomplete dropdown open (including typo suggestion); post-`V` validate confirmation toast; post-correction instant update + `⌘Z` undo; `Loupe` (`Space`) full-res view with navigation; `Species Tally` deep-dive view; `Evicted Files` view with cloud badge (zero stall); `Review Diff` preview table with `Take`/`Keep` toggles.
3. **Parent rollup write-through:** Edit inside `organize-all` root → confirm owning trip badge, status toast mentioning child + parent sync, and verify child trip view + `catalog.html` reflect the change.
4. **Every CLI Action Sheet & utility view:** `Organize`, `Organize All`, `Reclassify`, `Scan` (with result summary), `Locations` (both Single and Bulk Directory Overrides tabs), `Render HTML`, `Relink`, `Clean` (confirmation modal), `Report` (native table + JSON/CSV), `Compact Previews`, `Models` status, `Update Check` (check-only messaging), `Create Mock Dataset`, `Help Guide` (topics + search), and `⌘K` Command Palette.
5. **Runtime states:** Active long-running job progress bar + Cancel button + live log drawer; non-blocking error toast/details on invalid input or failed write; large-archive (10k+ synthetic/real fixture) memory & scroll-latency measurement (record RSS before/after scrolling!).

### Visual & UX Sign-Off Rubric
Every captured state is inspected for:
- No clipping, overlap, truncation of key labels, z-index bugs, or awkward whitespace.
- Legible contrast and typography hierarchy in both Light and Dark modes.
- Clear plain-English explanations on every command/mode/option (no raw unexplained flags).
- Instant visual feedback on every click/shortcut (zero dead clicks, zero ambiguous states).
- Verified image load latency and flat RSS memory profile on the large archive test.
- Zero blocking bugs; any visual or interaction defect found is fixed, covered by a shift-left test where practical, and re-captured before sign-off.

## 11. What's Left to the Builder (During Planning/Implementation)

- Exact `gpui` crate version / git rev compatible with the local toolchain (`rustc 1.100.0`).
- Exact visual theme tokens (colors, spacing, macOS system font scale) and custom primitives vs. a lightweight compatible GPUI component library.
- Exact byte budgets/worker counts for the thumbnail decode pool (starting defaults: 256 MB grid LRU, 2–4 decode workers).
- Exact `avicull_gui` internal module split and `Avicull.app` packaging/signing script details.
- Exact UX wording for the deferred `mount` pointer to `#115` (subtle disabled entry vs. omitted from sidebar).
