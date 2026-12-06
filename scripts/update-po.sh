#!/usr/bin/env bash
# Refresh the gettext template and merge new strings into the Slovak catalog.
set -euo pipefail
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
POT="$ROOT/po/nonsteam-games.pot"
PO="$ROOT/po/sk.po"

python3 "$ROOT/scripts/extract-i18n.py" > "$POT"
msgmerge --update --backup=none "$PO" "$POT"
msgfmt --check --check-format -o /dev/null "$PO"
echo "updated $PO"
