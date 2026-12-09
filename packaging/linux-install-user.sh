#!/bin/sh
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
DATA_HOME=${XDG_DATA_HOME:-$HOME/.local/share}
BIN_HOME=${XDG_BIN_HOME:-$HOME/.local/bin}
DEST="$DATA_HOME/nonsteam-games"

mkdir -p "$DEST" "$BIN_HOME" "$DATA_HOME/applications"
cp -a "$ROOT/launcher" "$ROOT/updater" "$ROOT/nonsteam-games" "$DEST/"
cp -a "$ROOT/versions" "$ROOT/staging" "$ROOT/state" "$ROOT/current.txt" "$DEST/"
ln -sf "$DEST/nonsteam-games" "$BIN_HOME/nonsteam-games"
sed "s|^Exec=.*|Exec=$BIN_HOME/nonsteam-games|" "$ROOT/nonsteam-games.desktop" > "$DATA_HOME/applications/nonsteam-games.desktop"
if [ -f "$ROOT/share/icons/hicolor/scalable/apps/nonsteam-games.svg" ]; then
    mkdir -p "$DATA_HOME/icons/hicolor/scalable/apps"
    cp -a "$ROOT/share/icons/hicolor/scalable/apps/nonsteam-games.svg" \
        "$DATA_HOME/icons/hicolor/scalable/apps/nonsteam-games.svg"
fi
# GTK ignores a user hicolor directory without index.theme, so the launcher
# icon would be missing when this is the first user icon on the account.
if [ ! -f "$DATA_HOME/icons/hicolor/index.theme" ] && [ -f /usr/share/icons/hicolor/index.theme ]; then
    cp /usr/share/icons/hicolor/index.theme "$DATA_HOME/icons/hicolor/index.theme"
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
fi
echo "Installed to $DEST"
echo "Launcher: $BIN_HOME/nonsteam-games"
