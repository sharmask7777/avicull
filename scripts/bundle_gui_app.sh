#!/usr/bin/env bash
set -euo pipefail

# Package the pure-UI GPUI desktop shell as a macOS app bundle at target/Avicull.app.
# Usage: ./scripts/bundle_gui_app.sh [--icon /path/to/AppIcon.icns] [--output /path/to/Avicull.app] [--debug]

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
GUI_DIR="${ROOT_DIR}/avicull_gui"
PROFILE="release"
CARGO_FLAG="--release"
OUTPUT_APP="${ROOT_DIR}/target/Avicull.app"
ICON_PATH=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --icon)
      if [[ $# -lt 2 ]]; then
        echo "error: --icon requires a path argument" >&2
        exit 2
      fi
      ICON_PATH="$2"
      shift 2
      ;;
    --output)
      if [[ $# -lt 2 ]]; then
        echo "error: --output requires a path argument" >&2
        exit 2
      fi
      OUTPUT_APP="$2"
      shift 2
      ;;
    --debug)
      PROFILE="debug"
      CARGO_FLAG=""
      shift
      ;;
    -h|--help)
      sed -n '3,5p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

# Validate output bundle path before running cargo build.
if [[ -z "${OUTPUT_APP}" || "$(basename "${OUTPUT_APP}")" != ?*.app || "${OUTPUT_APP}" == "/" ]]; then
  echo "error: refusing to remove invalid --output app bundle path: '${OUTPUT_APP}' (must be a non-empty path ending in .app with a non-empty name)" >&2
  exit 1
fi

# Optional default icon slot inside avicull_gui/assets/AppIcon.icns
if [[ -z "${ICON_PATH}" && -f "${GUI_DIR}/assets/AppIcon.icns" ]]; then
  ICON_PATH="${GUI_DIR}/assets/AppIcon.icns"
fi

if [[ -n "${ICON_PATH}" && ! -f "${ICON_PATH}" ]]; then
  echo "error: icon file not found: ${ICON_PATH}" >&2
  exit 1
fi

APP_VERSION="$(sed -En 's/^version[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p' "${ROOT_DIR}/Cargo.toml" | head -n 1)"
if [[ -z "${APP_VERSION}" ]]; then
  echo "error: failed to read package version from ${ROOT_DIR}/Cargo.toml" >&2
  exit 1
fi

echo "Building avicull_gui (${PROFILE})..."
if [[ -n "${CARGO_FLAG}" ]]; then
  (cd "${GUI_DIR}" && cargo build "${CARGO_FLAG}")
else
  (cd "${GUI_DIR}" && cargo build)
fi

BIN_SRC="${GUI_DIR}/target/${PROFILE}/avicull_gui"
if [[ ! -f "${BIN_SRC}" ]]; then
  echo "error: built binary not found at ${BIN_SRC}" >&2
  exit 1
fi

CONTENTS_DIR="${OUTPUT_APP}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"
RESOURCES_DIR="${CONTENTS_DIR}/Resources"

rm -rf "${OUTPUT_APP}"
mkdir -p "${MACOS_DIR}" "${RESOURCES_DIR}"

cp "${BIN_SRC}" "${MACOS_DIR}/avicull-gui"
chmod +x "${MACOS_DIR}/avicull-gui"

ICON_PLIST_ENTRY=""
if [[ -n "${ICON_PATH}" ]]; then
  cp "${ICON_PATH}" "${RESOURCES_DIR}/AppIcon.icns"
  ICON_PLIST_ENTRY=$'  <key>CFBundleIconFile</key>\n  <string>AppIcon</string>\n'
fi

cat > "${CONTENTS_DIR}/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Avicull</string>
  <key>CFBundleExecutable</key>
  <string>avicull-gui</string>
  <key>CFBundleIdentifier</key>
  <string>com.avicull.desktop</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Avicull</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${APP_VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${APP_VERSION}</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.photography</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
${ICON_PLIST_ENTRY}</dict>
</plist>
EOF

if command -v plutil >/dev/null 2>&1; then
  plutil -lint "${CONTENTS_DIR}/Info.plist"
fi

echo "Bundled ${OUTPUT_APP} (version ${APP_VERSION}, profile ${PROFILE})"
