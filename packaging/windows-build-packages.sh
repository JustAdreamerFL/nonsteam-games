#!/usr/bin/env bash
# Build Windows installable and portable packages under MSYS2 CLANG64.
# Requires: gtk4, libadwaita, pkgconf, clang, lld, rust gnullvm, ldd, zip.
set -euo pipefail
VERSION=${1:?version}
OUT=${2:-dist}
TARGET=${CARGO_TARGET_DIR:-target}/x86_64-pc-windows-gnullvm/release
APP=$TARGET/nonsteam-games.exe
LAUNCHER=$TARGET/launcher.exe
UPDATER=$TARGET/updater.exe
PREFIX=${MINGW_PREFIX:-/clang64}
rm -rf "$OUT/win-installable" "$OUT/win-portable"
mkdir -p "$OUT/win-installable/versions/$VERSION" "$OUT/win-portable"

say() { printf '[%3ss] %s\n' "$SECONDS" "$*"; }

# Both trees ship the same executable, so the runtime DLL closure only has to
# be walked once. ldd runs once per module and is the slowest part of staging.
RUNTIME_DLLS=()
collect_runtime_dlls() {
  local exe=$1
  local -a queue=("$exe")
  local -A seen=()
  while [ ${#queue[@]} -gt 0 ]; do
    local item=${queue[0]}
    queue=("${queue[@]:1}")
    while IFS= read -r line; do
      local dll
      dll=$(printf '%s\n' "$line" | awk '{for(i=1;i<=NF;i++) if($i ~ /\/(ucrt64|clang64)\/bin\/.*\.dll$/) print $i}')
      [ -z "$dll" ] && continue
      local base
      base=$(basename "$dll")
      [ -n "${seen[$base]:-}" ] && continue
      seen[$base]=1
      RUNTIME_DLLS+=("$dll")
      queue+=("$dll")
    done < <(ldd "$item" 2>/dev/null || true)
  done
}

copy_runtime() {
  local dir=$1 exe=$2
  mkdir -p "$dir/share" "$dir/lib/gdk-pixbuf-2.0/2.10.0"
  local dest="$dir/$(basename "$exe")"
  [ "$exe" = "$dest" ] || cp "$exe" "$dest"
  local dll
  for dll in "${RUNTIME_DLLS[@]}"; do
    cp "$dll" "$dir/"
  done
  cp -a "$PREFIX/share/glib-2.0" "$dir/share/" 2>/dev/null || true
  cp -a "$PREFIX/share/icons" "$dir/share/" 2>/dev/null || true
  cp -a "$PREFIX/share/mime" "$dir/share/" 2>/dev/null || true
  cp -a "$PREFIX/lib/gdk-pixbuf-2.0/2.10.0/loaders" "$dir/lib/gdk-pixbuf-2.0/2.10.0/" 2>/dev/null || true
  if command -v gdk-pixbuf-query-loaders.exe >/dev/null 2>&1; then
    gdk-pixbuf-query-loaders.exe "$dir/lib/gdk-pixbuf-2.0/2.10.0/loaders/"*.dll > "$dir/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache" 2>/dev/null || true
  fi
}

copy_locales() {
  local dir=$1
  local src="$TARGET/share/locale"
  if [ -d "$src" ]; then
    mkdir -p "$dir/share/locale"
    cp -a "$src/." "$dir/share/locale/"
  fi
}

collect_runtime_dlls "$APP"
say "runtime DLLs: ${#RUNTIME_DLLS[@]}"

INSTALLED="$OUT/win-installable"
mkdir -p "$INSTALLED/versions/$VERSION"
cp "$APP" "$INSTALLED/versions/$VERSION/nonsteam-games.exe"
copy_runtime "$INSTALLED/versions/$VERSION" "$INSTALLED/versions/$VERSION/nonsteam-games.exe"
say "installable runtime staged"
copy_locales "$INSTALLED"
cp "$LAUNCHER" "$INSTALLED/launcher.exe"
cp "$UPDATER" "$INSTALLED/updater.exe"
echo "$VERSION" > "$INSTALLED/current.txt"
cat > "$INSTALLED/update.json" <<'UPDATE'
{
  "manifest_url": "https://justadreamerfl.github.io/nonsteam-games/updates/latest.json",
  "public_key": "9c918c1354075dea92575e3d49c7a67dcfab252ce7220c6478d9c70d93a18a30"
}
UPDATE
# The launcher and updater need the same CRT DLLs as the app.
cp "$INSTALLED/versions/$VERSION"/*.dll "$INSTALLED/" 2>/dev/null || true
cat > "$INSTALLED/nonsteam-games.cmd" <<'CMD'
@echo off
set ROOT=%~dp0
if "%ROOT:~-1%"=="\" set ROOT=%ROOT:~0,-1%
set VDIR=%ROOT%\versions\@@VERSION@@
set PATH=%VDIR%;%ROOT%;%PATH%
set XDG_DATA_DIRS=%VDIR%\share
set GDK_PIXBUF_MODULE_FILE=%VDIR%\lib\gdk-pixbuf-2.0\2.10.0\loaders.cache
start "" "%ROOT%\launcher.exe" --root "%ROOT%" --updater "%ROOT%\updater.exe" %*
CMD
sed -i "s/@@VERSION@@/$VERSION/" "$INSTALLED/nonsteam-games.cmd"
say "installable tree ready"

PORTABLE="$OUT/win-portable"
copy_runtime "$PORTABLE" "$APP"
copy_locales "$PORTABLE"
cat > "$PORTABLE/nonsteam-games.cmd" <<'CMD'
@echo off
set DIR=%~dp0
set PATH=%DIR%;%PATH%
set XDG_DATA_DIRS=%DIR%\share
set GDK_PIXBUF_MODULE_FILE=%DIR%\lib\gdk-pixbuf-2.0\2.10.0\loaders.cache
start "" "%DIR%\nonsteam-games.exe" %*
CMD
say "portable tree ready"

# The installable tree is packed by Inno Setup; only the portable layout is a
# ZIP here.
(cd "$OUT/win-portable" && zip -qr "../NonSteamGames-$VERSION-win64-portable.zip" .)
say "portable zip written"
if [ "${KEEP_WIN_STAGING:-0}" != "1" ]; then
  rm -rf "$OUT/win-installable" "$OUT/win-portable"
fi
echo "Windows packages in $OUT"
