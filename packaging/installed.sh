#!/usr/bin/env bash
set -euo pipefail
# Build an installed layout. This is the only layout with auto update.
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
printf '%s\n' "$VERSION" > "$OUT/current.txt"
echo "installed layout: $OUT"
