#!/usr/bin/env bash
set -euo pipefail
# Build both release layouts. Portable has no launcher, updater or state.
HERE=$(cd "$(dirname "$0")/.." && pwd)
VERSION=${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$HERE/Cargo.toml" | head -1)}
OUT=${2:-$HERE/dist}
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}

cd "$HERE"
cargo build --release -p nonsteam-games -p launcher -p updater

rm -rf "$OUT"
mkdir -p "$OUT/installable-app" "$OUT/portable-app"
cp "$CARGO_TARGET_DIR/release/nonsteam-games" "$OUT/installable-app/nonsteam-games"
cp "$CARGO_TARGET_DIR/release/nonsteam-games" "$OUT/portable-app/nonsteam-games"

"$HERE/packaging/linux-installed-layout.sh" "$OUT/installable-app" "$VERSION" "$OUT/installable-linux"
cp "$HERE/packaging/linux-install-user.sh" "$OUT/installable-linux/install.sh"
chmod 755 "$OUT/installable-linux/install.sh"

# gettext catalogs: the installed app looks at <root>/share/locale and the
# portable app looks next to its own binary.
LOCALE_SRC="$CARGO_TARGET_DIR/release/share/locale/sk/LC_MESSAGES/nonsteam-games.mo"
if [ -f "$LOCALE_SRC" ]; then
    install -Dm644 "$LOCALE_SRC" "$OUT/installable-linux/share/locale/sk/LC_MESSAGES/nonsteam-games.mo"
    install -Dm644 "$LOCALE_SRC" "$OUT/portable-app/share/locale/sk/LC_MESSAGES/nonsteam-games.mo"
fi

# The installable artifact is a self-extracting installer with a bundled
# uninstaller. The portable artifact remains a ZIP because it has no updater,
# launcher or state and is meant to be run from any directory.
INSTALLER="$OUT/NonSteamGames-$VERSION-linux-installer.run"
cat "$HERE/packaging/linux-installer-payload.sh" > "$INSTALLER"
tar -C "$OUT/installable-linux" -czf - . >> "$INSTALLER"
chmod 755 "$INSTALLER"
"$HERE/packaging/linux-portable.sh" "$OUT/portable-app" "$OUT/NonSteamGames-$VERSION-linux-portable.zip"

echo "version: $VERSION"
echo "installable layout: $OUT/installable-linux"
echo "installer: $INSTALLER"
echo "portable: $OUT/NonSteamGames-$VERSION-linux-portable.zip"
