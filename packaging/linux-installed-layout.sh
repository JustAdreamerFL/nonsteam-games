#!/usr/bin/env bash
set -euo pipefail
# Build an installable layout. This is the only layout with auto update.
# Usage: installed.sh APP_DIR VERSION OUT_DIR [LAUNCHER] [UPDATER]
APP_DIR=${1:?app dir}
VERSION=${2:?version}
OUT=${3:?out dir}
HERE=$(cd "$(dirname "$0")/.." && pwd)
LAUNCHER=${4:-$HERE/target/release/launcher}
UPDATER=${5:-$HERE/target/release/updater}
install -d "$OUT/versions/$VERSION" "$OUT/staging" "$OUT/state"
cp -a "$APP_DIR"/. "$OUT/versions/$VERSION"/
cp "$LAUNCHER" "$OUT/launcher"
cp "$UPDATER" "$OUT/updater"
chmod 755 "$OUT/launcher" "$OUT/updater"
cat > "$OUT/nonsteam-games" <<'WRAPPER'
#!/bin/sh
set -eu
SELF=$(readlink -f -- "$0")
DIR=$(CDPATH= cd -- "$(dirname -- "$SELF")" && pwd)
exec "$DIR/launcher" --root "$DIR" --updater "$DIR/updater" "$@"
WRAPPER
chmod 755 "$OUT/nonsteam-games"
cat > "$OUT/nonsteam-games.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=nonsteam games
Comment=Add non-Steam games to your Steam library with artwork
Exec=nonsteam-games
Icon=nonsteam-games
Terminal=false
Categories=Game;Utility;
Keywords=nsg;nonsteam;steam;artwork;game;
StartupNotify=true
StartupWMClass=nonsteam-games
DESKTOP
install -Dm644 "$HERE/crates/app/icons/nonsteam-games.svg" \
    "$OUT/share/icons/hicolor/scalable/apps/nonsteam-games.svg"
cat > "$OUT/update.json" <<UPDATE
{
  "manifest_url": "https://justadreamerfl.github.io/nonsteam-games/updates/latest.json",
  "public_key": "9c918c1354075dea92575e3d49c7a67dcfab252ce7220c6478d9c70d93a18a30"
}
UPDATE
printf '%s\n' "$VERSION" > "$OUT/current.txt"
echo "installed layout: $OUT"
