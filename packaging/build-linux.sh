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

"$HERE/packaging/installed.sh" "$OUT/installable-app" "$VERSION" "$OUT/installable-linux"
cp "$HERE/packaging/install-user.sh" "$OUT/installable-linux/install.sh"
chmod 755 "$OUT/installable-linux/install.sh"

# A zip is the portable artifact on Linux. It deliberately contains only the
# executable: GTK/libadwaita are host libraries, and a portable AppImage would
# duplicate the distribution's GTK stack and theme data.
"$HERE/packaging/portable.sh" "$OUT/portable-app" "$OUT/NonSteamGames-$VERSION-linux-portable.zip"

echo "version: $VERSION"
echo "installable: $OUT/installable-linux"
echo "portable: $OUT/NonSteamGames-$VERSION-linux-portable.zip"
