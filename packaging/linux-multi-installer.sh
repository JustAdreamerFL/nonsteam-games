#!/usr/bin/env bash
set -euo pipefail
# Assemble one self-extracting Linux installer from installed payloads. Every
# payload is stored under its own architecture directory and the installer
# header picks the directory that matches `uname -m` on the machine that runs
# it, so a single .run serves x86_64 and aarch64. The argument order does not
# matter; the architecture comes from the `.arch` stamp linux-build.sh writes.
# Usage: linux-multi-installer.sh VERSION OUT_RUN PAYLOAD_DIR...
HERE=$(cd "$(dirname "$0")/.." && pwd)
VERSION=${1:?version}
INSTALLER=${2:?output installer}
shift 2
if [ $# -lt 1 ]; then
    echo "error: no payload directories given" >&2
    exit 1
fi

STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
ARCHES=""
for payload in "$@"; do
    if [ ! -d "$payload" ]; then
        echo "error: payload directory not found: $payload" >&2
        exit 1
    fi
    arch=$(tr -d '[:space:]' < "$payload/.arch" 2>/dev/null || true)
    if [ -z "$arch" ]; then
        echo "error: $payload has no .arch stamp; rebuild it with linux-build.sh" >&2
        exit 1
    fi
    case "$arch" in
        x86_64 | aarch64) ;;
        *)
            echo "error: unsupported payload architecture '$arch' in $payload" >&2
            exit 1
            ;;
    esac
    if [ -d "$STAGE/$arch" ]; then
        echo "error: two payloads for $arch" >&2
        exit 1
    fi
    install -d "$STAGE/$arch"
    cp -a "$payload"/. "$STAGE/$arch"/
    ARCHES="$ARCHES $arch"
done

mkdir -p "$(dirname "$INSTALLER")"
cat "$HERE/packaging/linux-installer-payload.sh" > "$INSTALLER"
tar -C "$STAGE" -czf - . >> "$INSTALLER"
chmod 755 "$INSTALLER"
echo "installer architectures:$ARCHES"
