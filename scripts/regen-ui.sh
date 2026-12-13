#!/usr/bin/env bash
# Compile every .blp in crates/app/ui into crates/app/ui/generated.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ui="$root/crates/app/ui"
compiler="${BLUEPRINT_COMPILER:-blueprint-compiler}"

if ! command -v "$compiler" >/dev/null 2>&1; then
  if [ -x "$HOME/.hermes/bin/blueprint-compiler" ]; then
    compiler="$HOME/.hermes/bin/blueprint-compiler"
  else
    echo "blueprint-compiler not found" >&2
    exit 1
  fi
fi

# blueprint-compiler reads the libadwaita introspection data of whatever
# typelib it finds, so a host on libadwaita 1.5 cannot compile widgets that
# arrived later (Adw.Spinner is 1.6). Point it at the newest GNOME runtime
# typelib on the machine instead of forcing every .blp down to the host version.
if [ -z "${GI_TYPELIB_PATH:-}" ] && [ -z "${BLUEPRINT_TYPELIB_PATH:-}" ]; then
  best=""
  while IFS= read -r dir; do
    [ -f "$dir/Adw-1.typelib" ] || continue
    # grep exits on the first match, which SIGPIPEs strings, so under pipefail
    # a plain `strings | grep -q` reads as a failure even when it matched.
    hits=$(strings "$dir/Adw-1.typelib" | grep -cx "Spinner" || true)
    if [ "${hits:-0}" -gt 0 ]; then
      best="$dir"
    fi
  done < <(find "$HOME/.local/share/flatpak/runtime/org.gnome.Platform" \
                /var/lib/flatpak/runtime/org.gnome.Platform \
                -type d -name "girepository-1.0" 2>/dev/null | sort -V)
  if [ -n "$best" ]; then
    export GI_TYPELIB_PATH="$best"
    echo "using libadwaita typelibs from $best"
  else
    echo "warning: no libadwaita 1.6+ typelib found, Adw.Spinner cannot be compiled" >&2
  fi
fi
if [ -n "${BLUEPRINT_TYPELIB_PATH:-}" ]; then
  export GI_TYPELIB_PATH="$BLUEPRINT_TYPELIB_PATH"
fi

mkdir -p "$ui/generated"
shopt -s nullglob
for file in "$ui"/*.blp; do
  name="$(basename "$file" .blp)"
  "$compiler" compile "$file" --output "$ui/generated/$name.ui"
  echo "compiled $name.blp"
done
