#!/bin/bash
# Assemble a Submarine AppImage on the Linux CI runner.
# Usage: packaging/linux-appimage.sh <stage-dir> <output-name>
#   <stage-dir> contains submarine-ui, submarine-live, libs, models/
# AppImage = single-file no-install executable: download, chmod +x, run —
# matches the no-admin product constraint exactly.
set -euo pipefail
STAGE="$1"
OUT="${2:-submarine-linux-x64.AppImage}"
DIR="Submarine.AppDir"

rm -rf "$DIR" "$OUT"
mkdir -p "$DIR/usr/bin" "$DIR/usr/share/icons/hicolor/256x256/apps"
cp "$STAGE/"* "$DIR/usr/bin/" -r
cp packaging/submarine-256.png "$DIR/usr/share/icons/hicolor/256x256/apps/submarine.png"
cp packaging/submarine.desktop "$DIR/submarine.desktop"
cp packaging/submarine-256.png "$DIR/submarine.png"

cat > "$DIR/AppRun" <<'RUN'
#!/bin/bash
# Resolve the real payload dir — AppImages are mounted read-only at a
# random path, so everything is relative to the AppRun location.
HERE="$(dirname "$(readlink -f "$0")")"
export ORT_DYLIB_PATH="${ORT_DYLIB_PATH:-$HERE/usr/bin/libonnxruntime.so}"
export MODEL_DIR="${MODEL_DIR:-$HERE/usr/bin/models/x7-longcall}"
exec "$HERE/usr/bin/submarine-ui" "$@"
RUN
chmod +x "$DIR/AppRun"

# appimagetool itself ships as an AppImage — the canonical distribution
curl -fL --retry 3 -o appimagetool "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
chmod +x appimagetool
./appimagetool "$DIR" "$OUT" >/dev/null 2>&1 || {
  # appimagetool needs FUSE which CI containers lack — extract-and-run is
  # the documented fallback
  ./appimagetool --appimage-extract >/dev/null 2>&1
  squashfs-root/AppRun "$DIR" "$OUT" >/dev/null
}
test -f "$OUT" && echo "appimage-built: $(stat -c%s "$OUT") bytes"
