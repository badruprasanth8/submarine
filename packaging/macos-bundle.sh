#!/bin/bash
# Assemble Submarine.app + a distributable .dmg on the macOS CI runner.
# Runs on macOS — uses iconutil/hdiutil which do not exist elsewhere.
# Usage: packaging/macos-bundle.sh <stage-dir> <version>
#   <stage-dir> contains submarine-ui, submarine-live, dylibs, models/
# Produces submarine-macos-arm64.dmg in the current directory.
set -euo pipefail
STAGE="$1"
VERSION="${2:-0.0.0-dev}"
APP="Submarine.app"

rm -rf "$APP" submarine-macos-arm64.dmg staging-dmg
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

# The .app binary story: submarine-ui is the launcher the user opens; the
# engine + models + runtime travel inside Resources so the bundle is
# self-contained. Gatekeeper note: unsigned for now (developer signing is a
# paid-apple-account item, tracked in the backlog) — users right-click Open.
# Everything travels in MacOS/ next to the launcher: the engine resolution
# is exe-adjacent by design, and co-locating keeps it working with zero
# product-code changes (unconventional for a native bundle, standard for
# ported cross-platform apps).
cp "$STAGE/submarine-ui" "$APP/Contents/MacOS/Submarine"
cp "$STAGE/submarine-live" "$APP/Contents/MacOS/"
cp "$STAGE/"*.dylib "$APP/Contents/MacOS/" 2>/dev/null || true
cp -r "$STAGE/models" "$APP/Contents/MacOS/" 2>/dev/null || true

# .icns via the iconset + iconutil native path
ICONSET="submarine.iconset"
rm -rf "$ICONSET"; mkdir -p "$ICONSET"
SRC="packaging/submarine-512.png"
sips -z 16 16     "$SRC" --out "$ICONSET/icon_16x16.png"      >/dev/null
sips -z 32 32     "$SRC" --out "$ICONSET/icon_16x16@2x.png"   >/dev/null
sips -z 32 32     "$SRC" --out "$ICONSET/icon_32x32.png"      >/dev/null
sips -z 64 64     "$SRC" --out "$ICONSET/icon_32x32@2x.png"   >/dev/null
sips -z 128 128   "$SRC" --out "$ICONSET/icon_128x128.png"    >/dev/null
sips -z 256 256   "$SRC" --out "$ICONSET/icon_128x128@2x.png" >/dev/null
sips -z 256 256   "$SRC" --out "$ICONSET/icon_256x256.png"    >/dev/null
sips -z 512 512   "$SRC" --out "$ICONSET/icon_256x256@2x.png" >/dev/null
sips -z 512 512   "$SRC" --out "$ICONSET/icon_512x512.png"    >/dev/null
cp "$SRC" "$ICONSET/icon_512x512@2x.png"
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Submarine.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Submarine</string>
  <key>CFBundleDisplayName</key><string>Submarine</string>
  <key>CFBundleIdentifier</key><string>com.submarine.app</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleExecutable</key><string>Submarine</string>
  <key>CFBundleIconFile</key><string>Submarine.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSMicrophoneUsageDescription</key><string>Submarine processes your microphone locally to isolate your voice in calls. Audio never leaves the device.</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# dmg with the classic drag-to-Applications layout
mkdir -p staging-dmg
cp -r "$APP" staging-dmg/
ln -sfn /Applications staging-dmg/Applications
hdiutil create -volname "Submarine" -srcfolder staging-dmg -ov -format UDZO submarine-macos-arm64.dmg >/dev/null
rm -rf staging-dmg "$ICONSET"
echo "dmg-built: $(ls -la submarine-macos-arm64.dmg | awk '{print $5}') bytes"
