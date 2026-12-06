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

mkdir -p "$ui/generated"
shopt -s nullglob
for file in "$ui"/*.blp; do
  name="$(basename "$file" .blp)"
  "$compiler" compile "$file" --output "$ui/generated/$name.ui"
  echo "compiled $name.blp"
done
