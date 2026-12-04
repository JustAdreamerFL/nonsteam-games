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
echo "Installed to $DEST"
echo "Launcher: $BIN_HOME/nonsteam-games"
