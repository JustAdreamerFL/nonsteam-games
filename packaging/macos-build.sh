#!/usr/bin/env bash
# Build a macOS application bundle: dist/nonsteam games.app
#
#   ./packaging/macos-build.sh            build the bundle
#   ./packaging/macos-build.sh --install  build, then copy it to /Applications
#
# Local build only. macOS is deliberately outside the release pipeline: no CI
# job, no artifact and no entry in the update feed, so `./build.sh release`
# never touches it.
#
# Needs Homebrew gtk4, libadwaita and adwaita-icon-theme, plus librsvg for
# rsvg-convert (a gtk4 dependency, so it is already there).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BUNDLE_NAME="nonsteam games"
APP="$ROOT/dist/$BUNDLE_NAME.app"
INSTALL=0
for arg in "$@"; do
    case "$arg" in
        --install) INSTALL=1 ;;
        *) echo "unknown argument: $arg" >&2; exit 2 ;;
    esac
done

if [[ -d /opt/homebrew ]]; then
    export PATH="/opt/homebrew/bin:/opt/homebrew/opt/gettext/bin:$PATH"
    export PKG_CONFIG_PATH="/opt/homebrew/lib/pkgconfig:/opt/homebrew/opt/gettext/lib/pkgconfig:${PKG_CONFIG_PATH:-}"
    export XDG_DATA_DIRS="/opt/homebrew/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
fi
export GSETTINGS_BACKEND="${GSETTINGS_BACKEND:-keyfile}"

for tool in cargo rsvg-convert iconutil sips codesign; do
    command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 1; }
done

VERSION="$(awk '/^\[workspace.package\]/{section=1} section && /^version *=/{gsub(/[" ]/, "", $3); print $3; exit}' "$ROOT/Cargo.toml")"
if [[ -z "$VERSION" ]]; then
    echo "cannot read the workspace version from Cargo.toml" >&2
    exit 1
fi
echo "building nonsteam games $VERSION for macOS"

cargo build --release -p nonsteam-games

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$ROOT/target/release/nonsteam-games" "$APP/Contents/MacOS/nonsteam-games"
chmod 755 "$APP/Contents/MacOS/nonsteam-games"

sed "s/@VERSION@/$VERSION/g" "$ROOT/packaging/macos-Info.plist.in" > "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist" >/dev/null
printf 'APPL????' > "$APP/Contents/PkgInfo"

if [[ -d "$ROOT/target/release/share/locale" ]]; then
    mkdir -p "$APP/Contents/Resources/share"
    cp -R "$ROOT/target/release/share/locale" "$APP/Contents/Resources/share/locale"
    find "$APP/Contents/Resources/share/locale" -name '*.mo' | sed 's|.*/locale/||; s|/LC_MESSAGES/.*||' | sort -u | sed 's/^/  locale /'
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

python3 - "$ROOT/crates/app/icons/nonsteam-games.svg" "$WORK/canvas.svg" <<'PY'
import sys

source, target = sys.argv[1], sys.argv[2]
text = open(source, encoding="utf-8").read()
body = text.split(">", 1)[1].rsplit("</svg>", 1)[0]
# Apple's grid wants roughly a tenth of the canvas as margin around the artwork.
canvas = (
    '<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" '
    'viewBox="0 0 1024 1024">\n'
    '<g transform="translate(84 84) scale(6.6875)">' + body + "</g>\n</svg>\n"
)
open(target, "w", encoding="utf-8").write(canvas)
PY

rsvg-convert -w 1024 -h 1024 "$WORK/canvas.svg" -o "$WORK/icon_1024.png"
mkdir "$WORK/AppIcon.iconset"
while read -r size name; do
    sips -z "$size" "$size" "$WORK/icon_1024.png" --out "$WORK/AppIcon.iconset/$name" >/dev/null
done <<'SIZES'
16 icon_16x16.png
32 icon_16x16@2x.png
32 icon_32x32.png
64 icon_32x32@2x.png
128 icon_128x128.png
256 icon_128x128@2x.png
256 icon_256x256.png
512 icon_256x256@2x.png
512 icon_512x512.png
1024 icon_512x512@2x.png
SIZES
iconutil -c icns "$WORK/AppIcon.iconset" -o "$APP/Contents/Resources/nonsteam-games.icns"

# Apple Silicon refuses to run arm64 binaries without at least an ad-hoc seal.
codesign --force --sign - --timestamp=none "$APP" >/dev/null

echo "built $APP"
du -sh "$APP"

if [[ "$INSTALL" == "1" ]]; then
    # Install into /Applications, not ~/Applications: macOS only keeps a
    # "recent applications" Dock tile for bundles in /Applications and
    # /System/Applications, so a bundle under ~/Applications loses its tile the
    # moment it quits. The folder is group "admin" writable, so no sudo for a
    # normal user account.
    TARGET="/Applications/$BUNDLE_NAME.app"
    if pgrep -f "$TARGET/Contents/MacOS/" >/dev/null 2>&1; then
        echo "warning: $BUNDLE_NAME.app is running, quit it and open the app again later" >&2
    fi
    rm -rf "$TARGET" 2>/dev/null || true
    if ! cp -R "$APP" "$TARGET" 2>/dev/null; then
        echo "cannot write to /Applications, run the same command with sudo" >&2
        exit 1
    fi
    # Refresh the LaunchServices cache so Finder and Spotlight see the icon.
    /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister \
        -f "$TARGET" >/dev/null
    # A bundle left in the old per-user location shadows this one.
    OLD="$HOME/Applications/$BUNDLE_NAME.app"
    if [[ -d "$OLD" ]]; then
        /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister \
            -u "$OLD" >/dev/null 2>&1 || true
        rm -rf "$OLD"
        echo "removed the old bundle at $OLD"
    fi
    echo "installed $TARGET"
fi
