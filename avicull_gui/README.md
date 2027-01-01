# `avicull_gui` — Pure-UI GPUI Desktop Shell

Standalone Cargo workspace implementing the native macOS desktop app (`Avicull.app`) for `avicull` on top of **GPUI** (`0.3.0`).

## Architecture Boundary

`avicull_gui` is strictly a **pure-UI shell** over the shared `avicull` core library (`path = ".."`). All SQLite access, filesystem mutations, hard links, EXIF parsing, hashing, ML inference, preview decoding, taxonomy search, and descriptor-driven CLI execution live in `avicull`.

### Static Enforcement
1. **Dependency allowlist**: [`scripts/assert_gui_ui_only.py`](../scripts/assert_gui_ui_only.py) verifies via `cargo metadata` that normal/build dependencies stay within `{anyhow, avicull, gpui, gpui_platform, image, serde, serde_json}` (forbidding functional crates such as `rusqlite`, `walkdir`, `blake3`, `nom-exif`, `kamadak-exif`, `rayon`, `opendal`, `dav-server`, `webp`, `toml`, `clap`, and `tokio` in every dependency kind). Dev dependencies may additionally use `tempfile`; `avicull` must be a path dependency on the repository root crate, every other dependency (normal, build, or dev) must come from crates.io, and `[patch]`/`[replace]` overrides are rejected.
2. **Clippy rules**: [`clippy.toml`](clippy.toml) combined with `[lints.clippy]` (`disallowed_methods = "deny"`, `disallowed_types = "deny"`) forbids `std::fs::{rename, hard_link, remove_file, remove_dir, remove_dir_all, copy, write, create_dir, create_dir_all, set_permissions, OpenOptions::open, File::create}`, `std::os::unix::fs::{symlink, hard_link}`, `std::process::Command::new`, and `rusqlite::Connection`; crate lints also deny `unsafe_code`, `unwrap_used`, `expect_used`, `panic`, and `todo` (narrow allows exist only in the macOS OS-open helper and the prefs persistence helper; integration tests allow fixture file mutations).
3. **CI gate**: The `avicull-gui` job in [`.github/workflows/pr_checks.yml`](../.github/workflows/pr_checks.yml) runs `assert_gui_ui_only.py`, `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, a debug app-bundle/plist/codesign smoke check, deterministic fixture HTML parity, and GUI-edited HTML parity through `scripts/validate_archive_parity.py`.

## Scope Notes
- **`mount` / `unmount` deferred (`#115`)**: Hidden/disabled in the desktop UI in v1 and tracked under issue `#115`.
- **`update` is check-only (`#116`)**: The **Update Check** action sheet unconditionally passes `--check` and never self-replaces the running binary.
- **Instant implicit curation**: Edits write directly to `manifest.sqlite` (with child-first parent-rollup write-through, rollback, and undo) while `HtmlSyncCoordinator` keeps `catalog.html` synchronized in the background (flushing synchronously when opening HTML).

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `⌘K` | Open/close command palette |
| `⌘B` / `⌘\` | Toggle left sidebar |
| `I` | Toggle right-hand inspector |
| `J` / `K` or `←` / `→` / `↑` / `↓` | Navigate grid (or `←`/`→`/`J`/`K` to step in Loupe) |
| `Space` / `Enter` | Open Loupe for active photo |
| `V` | Validate active photo |
| `1` / `2` / `3` | Apply AI candidate 1, 2, or 3 |
| `C` | Focus species correction autocomplete |
| `B` | Toggle burst propagation |
| `L` | Switch to Locations view |
| `⌘A` | Select all visible photos |
| `⌘Z` | Undo last edit |
| `Escape` | Close palette, action sheet, Loupe, or unfocus search/input |

## Build, Test & Bundle

Run commands from the repository root:

```bash
# Enforce pure-UI dependency boundary
python3 scripts/assert_gui_ui_only.py

# Format, lint, and run all #[gpui::test] suites
(cd avicull_gui && cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked)

# Run the desktop app directly
(cd avicull_gui && cargo run --release --locked)

# Package target/Avicull.app (locked build; reads version from root Cargo.toml; lints Info.plist; ad-hoc signs + verifies)
./scripts/bundle_gui_app.sh [--icon /path/to/AppIcon.icns] [--output /path/to/Avicull.app] [--debug] [--target <triple>]
# Developer ID signing + optional notarization:
AVICULL_CODESIGN_IDENTITY="Developer ID Application: ..." AVICULL_NOTARIZATION_PROFILE="avicull-notary" ./scripts/bundle_gui_app.sh
```
