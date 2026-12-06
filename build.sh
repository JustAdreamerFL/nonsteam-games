#!/usr/bin/env bash
#
# One entry point for the common nonsteam-games builds.
# Run ./build.sh help to see the options.
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
DEFAULT_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)

usage() {
    cat <<EOF
Usage: ./build.sh <command> [version]

Commands:
  dev              Run the app from source (cargo run)
  test             Run the i18n check and the Rust test suite
  i18n             Check the Slovak catalogue against Rust UI strings
  po               Extract new strings and merge them into po/sk.po
  ui               Regenerate crates/app/ui/generated/*.ui from the .blp files
  linux [version]  Build the Linux portable ZIP and installer (default $DEFAULT_VERSION)
  help             Show this help

Windows packaging is driven from MSYS2 or PowerShell; see packaging/README.md.
EOF
}

command=${1:-help}
case "$command" in
    dev)
        cd "$ROOT"
        exec cargo run -p nonsteam-games
        ;;
    test)
        "$ROOT/scripts/check-i18n.py"
        msgfmt --check --check-format -o /dev/null "$ROOT/po/sk.po"
        cd "$ROOT"
        exec cargo test --workspace
        ;;
    i18n)
        "$ROOT/scripts/check-i18n.py"
        exec msgfmt --check --check-format -o /dev/null "$ROOT/po/sk.po"
        ;;
    po)
        exec "$ROOT/scripts/update-po.sh"
        ;;
    ui)
        exec "$ROOT/scripts/regen-ui.sh"
        ;;
    linux)
        version=${2:-$DEFAULT_VERSION}
        exec "$ROOT/packaging/linux-build.sh" "$version"
        ;;
    help|-h|--help)
        usage
        ;;
    *)
        echo "Unknown command: $command" >&2
        echo >&2
        usage >&2
        exit 2
        ;;
esac
