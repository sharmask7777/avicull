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
Stdlib-only guardrail run in the `avicull-gui` CI job to verify that `avicull_gui/Cargo.toml` declares only pure-UI normal dependencies (allowing `anyhow`, `avicull`, `gpui`, `gpui_platform`, `image`, `serde`, `serde_json`; ignoring `dev`/`build` dependencies). Functional, archive, SQLite, EXIF, hashing, ML, and async runtime crates must remain in the `avicull` core library.
```bash
python3 scripts/assert_gui_ui_only.py [--manifest-path avicull_gui/Cargo.toml]
```

### `bundle_gui_app.sh`
Builds `avicull_gui` and packages it as a macOS `.app` bundle (defaulting to `target/Avicull.app` with `CFBundleIdentifier` `com.avicull.desktop`, version read from root `Cargo.toml`, and optional `AppIcon.icns`). Validates the generated `Info.plist` with `plutil -lint`.
```bash
./scripts/bundle_gui_app.sh [--icon /path/to/AppIcon.icns] [--output /path/to/Avicull.app] [--debug]
```
