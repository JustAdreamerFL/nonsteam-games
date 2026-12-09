#!/usr/bin/env bash
set -euo pipefail
# Build the Linux release for this machine: the installed payload, the portable
# ZIP and the multi-architecture installer assembled from every payload in
# dist/payloads. Portable has no launcher, updater or state.
HERE=$(cd "$(dirname "$0")/.." && pwd)
VERSION=${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$HERE/Cargo.toml" | head -1)}
OUT=${2:-$HERE/dist}
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}
# Everything here is built natively, never cross compiled: the same script runs
# on x86_64 and on aarch64 (for example a Fedora Asahi MacBook) and each machine
# contributes the payload for its own architecture.
ARCH=${ARCH:-$(uname -m)}
case "$ARCH" in
    x86_64 | aarch64) ;;
    *)
        echo "error: unsupported architecture '$ARCH' (expected x86_64 or aarch64)" >&2
        exit 1
        ;;
esac
PORTABLE="$OUT/NonSteamGames-$VERSION-linux-$ARCH-portable.zip"
PAYLOAD="$OUT/payloads/$ARCH"

cd "$HERE"
cargo build --release -p nonsteam-games -p launcher -p updater

# Keep payloads for other architectures: they are what makes the installer
# multiplatform and they arrive from the other build machine or from CI.
rm -rf "$OUT/installable-app" "$OUT/portable-app" "$OUT/installable-linux" "$PAYLOAD"
mkdir -p "$OUT/installable-app" "$OUT/portable-app" "$OUT/payloads"
cp "$CARGO_TARGET_DIR/release/nonsteam-games" "$OUT/installable-app/nonsteam-games"
cp "$CARGO_TARGET_DIR/release/nonsteam-games" "$OUT/portable-app/nonsteam-games"

"$HERE/packaging/linux-installed-layout.sh" "$OUT/installable-app" "$VERSION" "$PAYLOAD" \
    "$CARGO_TARGET_DIR/release/launcher" "$CARGO_TARGET_DIR/release/updater"
printf '%s\n' "$ARCH" > "$PAYLOAD/.arch"
printf '%s\n' "$ARCH" > "$OUT/portable-app/.arch"
cp "$HERE/packaging/linux-install-user.sh" "$PAYLOAD/install.sh"
chmod 755 "$PAYLOAD/install.sh"

# gettext catalogs: the installed app looks at <root>/share/locale and the
# portable app looks next to its own binary.
LOCALE_SRC="$CARGO_TARGET_DIR/release/share/locale/sk/LC_MESSAGES/nonsteam-games.mo"
if [ -f "$LOCALE_SRC" ]; then
    install -Dm644 "$LOCALE_SRC" "$PAYLOAD/share/locale/sk/LC_MESSAGES/nonsteam-games.mo"
    install -Dm644 "$LOCALE_SRC" "$OUT/portable-app/share/locale/sk/LC_MESSAGES/nonsteam-games.mo"
fi

"$HERE/packaging/linux-portable.sh" "$OUT/portable-app" "$PORTABLE"

# One installer for every architecture that has a payload here. CI builds each
# architecture on its own runner, so it skips this step and assembles the
# installer once both payloads are available.
INSTALLER="$OUT/NonSteamGames-$VERSION-linux-installer.run"
if [ "${LINUX_SKIP_INSTALLER:-0}" = 1 ]; then
    echo "installer: skipped (LINUX_SKIP_INSTALLER=1)"
else
    "$HERE/packaging/linux-multi-installer.sh" "$VERSION" "$INSTALLER" "$OUT"/payloads/*
    echo "installer: $INSTALLER"
fi

echo "version: $VERSION"
echo "architecture: $ARCH"
echo "payload: $PAYLOAD"
echo "portable: $PORTABLE"
