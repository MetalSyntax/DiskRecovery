#!/usr/bin/env bash
# Empaqueta el binario de release de DiskRecovery como un .app de macOS y lo
# comprime en un .zip listo para adjuntar a un GitHub Release.
#
# DiskRecovery es una TUI: el binario necesita una terminal real (TTY) para
# funcionar. Por eso Contents/MacOS/DiskRecovery no es el binario Rust
# directamente, sino un lanzador que abre Terminal.app y lo ejecuta ahí.
#
# Uso: ./scripts/build-macos-app.sh
# Salida: dist/DiskRecovery.app y dist/DiskRecovery-<version>-macos.zip

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

APP_NAME="DiskRecovery"
BUNDLE_ID="com.diskrecovery.app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"

if [[ -z "$VERSION" ]]; then
  echo "error: no se pudo leer la versión de Cargo.toml" >&2
  exit 1
fi

echo "==> Compilando en modo release (v${VERSION})"
cargo build --release

DIST_DIR="$ROOT_DIR/dist"
APP_DIR="$DIST_DIR/${APP_NAME}.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"

echo "==> Armando el bundle .app en $APP_DIR"
rm -rf "$APP_DIR"
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"

cp "$ROOT_DIR/target/release/diskrecovery" "$RESOURCES_DIR/diskrecovery"
chmod +x "$RESOURCES_DIR/diskrecovery"

cat > "$CONTENTS_DIR/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleDisplayName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleIdentifier</key>
    <string>${BUNDLE_ID}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleExecutable</key>
    <string>${APP_NAME}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.utilities</string>
    <key>NSHumanReadableCopyright</key>
    <string>Copyright (c) 2026 Wonder Diaz. MIT License.</string>
</dict>
</plist>
PLIST

cat > "$MACOS_DIR/${APP_NAME}" <<'LAUNCHER'
#!/bin/bash
# DiskRecovery es una TUI: necesita una terminal real (TTY), así que este
# lanzador abre Terminal.app y ejecuta el binario ahí dentro en vez de
# correrlo directamente (lo que no tendría stdin/stdout interactivos).
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../Resources" && pwd)"
BIN="$DIR/diskrecovery"

osascript <<APPLESCRIPT
tell application "Terminal"
    activate
    do script "\"$BIN\""
end tell
APPLESCRIPT
LAUNCHER
chmod +x "$MACOS_DIR/${APP_NAME}"

ZIP_NAME="${APP_NAME}-${VERSION}-macos.zip"
echo "==> Comprimiendo como dist/${ZIP_NAME}"
(cd "$DIST_DIR" && rm -f "$ZIP_NAME" && zip -qr "$ZIP_NAME" "${APP_NAME}.app")

echo "==> Checksum SHA-256"
shasum -a 256 "$DIST_DIR/${ZIP_NAME}" | tee "$DIST_DIR/${ZIP_NAME}.sha256"

echo "==> Listo: $DIST_DIR/${ZIP_NAME}"
