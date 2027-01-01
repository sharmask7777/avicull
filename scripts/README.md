# Model Exporter for avicull

This directory contains `export_models.py`, which is responsible for exporting pre-trained neural networks to static ONNX graphs and precomputing taxonomy embeddings for Apple Silicon hardware acceleration.

## Usage

### Fast Local Testing & CI
Generate lightweight mock models with verified schemas, safetensors, and manifest hashes:
```bash
python3 scripts/export_models.py --output-dir models/ --mock
```

### Full Production Export
Using `uv`:
```bash
uv run --project scripts python scripts/export_models.py --output-dir models/
```

### Exported Artifacts
- `models/yolo11m.onnx`: YOLO11 bird detector (COCO class 14)
- `models/bioclip_vision.onnx`: BioCLIP visual embedding tower
- `models/sinr_geoprior.onnx`: SINR spatio-temporal prior network
- `models/species_embeddings.safetensors`: Precomputed normalized text embeddings
- `models/taxonomy.json`: eBird/AviList species metadata mapping
- `models/manifest.json`: Cryptographic SHA-256 hashes of all exported files

## Desktop App Guardrail & Packaging Scripts

### `assert_gui_ui_only.py`
Stdlib-only guardrail run in the `avicull-gui` CI job to verify that `avicull_gui/Cargo.toml` declares only pure-UI dependencies across all kinds: normal/build deps must be in `{anyhow, avicull, gpui, gpui_platform, image, serde, serde_json}`, dev deps may additionally use `tempfile`, `avicull` must be a path dependency on the repository root crate, all other normal/build/dev deps must come from crates.io, and `[patch]`/`[replace]` overrides are rejected in the manifest and in adjacent `avicull_gui/.cargo/config.toml` / `avicull_gui/.cargo/config` files (including `[source.*] replace-with`). Functional, archive, SQLite, EXIF, hashing, ML, and async runtime crates must remain in the `avicull` core library.
```bash
python3 scripts/assert_gui_ui_only.py [--manifest-path avicull_gui/Cargo.toml]
```

### `bundle_gui_app.sh`
Builds `avicull_gui` with `--locked` and packages it as a macOS `.app` bundle (defaulting to `target/Avicull.app` with `CFBundleIdentifier` `com.avicull.desktop`, version read from root `Cargo.toml`, and optional `AppIcon.icns`). Resolves the built binary from `cargo metadata` `target_directory` (honoring `CARGO_TARGET_DIR` and explicit `--target`/`CARGO_BUILD_TARGET`; `build.target` in `.cargo/config.toml` is not read), validates the generated `Info.plist` with `plutil -lint`, ad-hoc signs with `codesign --force --deep --sign -` and verifies `codesign --verify --deep --strict --verbose=2`. Set `AVICULL_CODESIGN_IDENTITY` for Developer ID signing (adds hardened runtime/timestamp) and `AVICULL_NOTARIZATION_PROFILE` to submit with `xcrun notarytool ... --wait` and `xcrun stapler staple`.
```bash
./scripts/bundle_gui_app.sh [--icon /path/to/AppIcon.icns] [--output /path/to/Avicull.app] [--debug] [--target <triple>]
```
