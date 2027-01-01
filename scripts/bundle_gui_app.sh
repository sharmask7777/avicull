#!/usr/bin/env bash
set -euo pipefail
# Package the pure-UI GPUI desktop shell as a macOS app bundle at target/Avicull.app.
# Usage: ./scripts/bundle_gui_app.sh [--icon /path/to/AppIcon.icns] [--output /path/to/Avicull.app] [--debug] [--target <triple>]
# Env: AVICULL_CODESIGN_IDENTITY (default: "-" ad-hoc), AVICULL_NOTARIZATION_PROFILE (optional notarytool keychain profile)
# Target: explicit --target <triple> or CARGO_BUILD_TARGET (build.target in .cargo/config.toml is not read)

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
GUI_DIR="${ROOT_DIR}/avicull_gui"
PROFILE="release"
CARGO_FLAG="--release"
OUTPUT_APP="${ROOT_DIR}/target/Avicull.app"
ICON_PATH=""
TARGET_TRIPLE=""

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
    --target)
      if [[ $# -lt 2 || -z "$2" ]]; then
        echo "error: --target requires a target triple argument" >&2
        exit 2
      fi
      TARGET_TRIPLE="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '3,6p' "$0" | sed 's/^# \{0,1\}//'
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

echo "Building avicull_gui (${PROFILE}${TARGET_TRIPLE:+, target ${TARGET_TRIPLE}})..."
BUILD_ARGS=(build --locked)
if [[ -n "${CARGO_FLAG}" ]]; then
  BUILD_ARGS+=("${CARGO_FLAG}")
fi
if [[ -n "${TARGET_TRIPLE}" ]]; then
  BUILD_ARGS+=(--target "${TARGET_TRIPLE}")
fi
(cd "${GUI_DIR}" && cargo "${BUILD_ARGS[@]}")

TARGET_DIR="$(cd "${GUI_DIR}" && cargo metadata --format-version 1 --no-deps --locked | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
if [[ -z "${TARGET_DIR}" || ! -d "${TARGET_DIR}" ]]; then
  echo "error: failed to resolve cargo target directory from avicull_gui metadata" >&2
  exit 1
fi
EFFECTIVE_TARGET="${TARGET_TRIPLE:-${CARGO_BUILD_TARGET:-}}"
BIN_DIR="${TARGET_DIR}"
if [[ -n "${EFFECTIVE_TARGET}" ]]; then
  BIN_DIR="${BIN_DIR}/${EFFECTIVE_TARGET}"
fi
BIN_SRC="${BIN_DIR}/${PROFILE}/avicull_gui"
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

if ! command -v plutil >/dev/null 2>&1; then
  echo "error: plutil is required to validate ${CONTENTS_DIR}/Info.plist" >&2
  exit 1
fi
plutil -lint "${CONTENTS_DIR}/Info.plist"

if ! command -v codesign >/dev/null 2>&1; then
  echo "error: codesign is required to sign ${OUTPUT_APP}" >&2
  exit 1
fi
SIGN_IDENTITY="${AVICULL_CODESIGN_IDENTITY:--}"
SIGN_ARGS=(--force --deep --sign "${SIGN_IDENTITY}")
if [[ "${SIGN_IDENTITY}" != "-" ]]; then
  SIGN_ARGS+=(--options runtime --timestamp)
fi
echo "Signing ${OUTPUT_APP} with identity '${SIGN_IDENTITY}'..."
codesign "${SIGN_ARGS[@]}" "${OUTPUT_APP}"
codesign --verify --deep --strict --verbose=2 "${OUTPUT_APP}"

if [[ -n "${AVICULL_NOTARIZATION_PROFILE:-}" ]]; then
  if [[ "${SIGN_IDENTITY}" == "-" ]]; then
    echo "error: AVICULL_NOTARIZATION_PROFILE requires a Developer ID identity via AVICULL_CODESIGN_IDENTITY" >&2
    exit 1
  fi
  if ! command -v xcrun >/dev/null 2>&1; then
    echo "error: xcrun is required for notarization" >&2
    exit 1
  fi
  NOTARIZE_DIR="$(mktemp -d)"
  trap 'rm -rf "${NOTARIZE_DIR}"' EXIT
  ZIP_PATH="${NOTARIZE_DIR}/Avicull.zip"
  ditto -c -k --keepParent "${OUTPUT_APP}" "${ZIP_PATH}"
  echo "Submitting ${OUTPUT_APP} for notarization (profile: ${AVICULL_NOTARIZATION_PROFILE})..."
  xcrun notarytool submit "${ZIP_PATH}" --keychain-profile "${AVICULL_NOTARIZATION_PROFILE}" --wait
  xcrun stapler staple "${OUTPUT_APP}"
  codesign --verify --deep --strict --verbose=2 "${OUTPUT_APP}"
fi

echo "Bundled ${OUTPUT_APP} (version ${APP_VERSION}, profile ${PROFILE})"
