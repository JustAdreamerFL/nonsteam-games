#!/usr/bin/env bash
set -euo pipefail
# Build a portable artifact. It deliberately contains no launcher, updater,
# current.txt, versions/ or state/. No auto update is possible.
# Usage: portable.sh APP_DIR OUT_ZIP
APP_DIR=${1:?app dir}
OUT=${2:?out zip}
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
cp -a "$APP_DIR"/. "$TMP"/
if command -v bsdtar >/dev/null 2>&1; then
  ( cd "$TMP" && bsdtar -a -cf "$OUT" . )
elif command -v 7z >/dev/null 2>&1; then
  ( cd "$TMP" && 7z a -tzip "$OUT" . >/dev/null )
elif command -v zip >/dev/null 2>&1; then
  ( cd "$TMP" && zip -qr "$OUT" . )
else
  python3 - "$TMP" "$OUT" <<'PY'
import os, sys, zipfile
root, out = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for base, _dirs, files in os.walk(root):
        for name in files:
            full = os.path.join(base, name)
            z.write(full, os.path.relpath(full, root))
PY
fi
echo "portable artifact: $OUT"
