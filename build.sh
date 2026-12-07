#!/usr/bin/env bash
#
# One entry point for the common nonsteam-games tasks.
# Packaging is explicit: only `release` runs the whole quality gate first.
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
CARGO_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)

usage() {
    cat <<EOF
Usage: ./build.sh <command> [version]

Develop:
  dev                 Run the app from source
  ui                  Regenerate crates/app/ui/generated/*.ui from .blp
  po                  Extract new strings and merge them into po/sk.po
  bump <version>      Set the Cargo workspace version and refresh Cargo.lock

Check:
  fmt                 cargo fmt --check
  lint                cargo clippy --workspace --all-targets -- -D warnings
  i18n                Check po/sk.po against the Rust UI strings
  test                i18n, msgfmt check and cargo test
  check               fmt, lint and test (the release gate)

Package:
  linux [version]     Build the Linux portable ZIP and installer
  install [version]   Build Linux packages and install them for this user
  clean               cargo clean and remove dist/
  release [version]   check, build Linux, then push a tag for GitHub Actions

Version defaults to the Cargo.toml workspace version ($CARGO_VERSION).
linux and release require Cargo.toml to already match the requested version.
release asks for confirmation unless RELEASE_YES=1.
EOF
}

die() {
    echo "error: $*" >&2
    exit 1
}

version_arg() {
    local value=${1:-$CARGO_VERSION}
    value=${value#v}
    [[ $value =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version must look like 0.3.5, got '$1'"
    printf '%s\n' "$value"
}

require_matching_version() {
    local version=$1
    if [ "$version" != "$CARGO_VERSION" ]; then
        die "Cargo.toml says $CARGO_VERSION, requested $version; run './build.sh bump $version' first"
    fi
}

package_linux() {
    local version=$1
    require_matching_version "$version"
    "$ROOT/packaging/linux-build.sh" "$version"
}

command=${1:-help}
case "$command" in
    dev)
        cd "$ROOT"
        exec cargo run -p nonsteam-games
        ;;
    ui)
        exec "$ROOT/scripts/regen-ui.sh"
        ;;
    po)
        exec "$ROOT/scripts/update-po.sh"
        ;;
    bump)
        [ $# -ge 2 ] || die "usage: ./build.sh bump <version>"
        version=$(version_arg "$2")
        sed -i -E "0,/^version = \"[0-9]+\.[0-9]+\.[0-9]+\"/s//version = \"$version\"/" "$ROOT/Cargo.toml"
        cargo check --workspace --quiet --manifest-path "$ROOT/Cargo.toml"
        echo "workspace version -> $version"
        echo "Next: ./build.sh release $version"
        ;;
    fmt)
        cd "$ROOT"
        if ! cargo fmt --all -- --check; then
            echo "Formatting differs. Run: cargo fmt --all" >&2
            exit 1
        fi
        ;;
    lint)
        cd "$ROOT"
        cargo clippy --workspace --all-targets -- -D warnings
        ;;
    i18n)
        "$ROOT/scripts/check-i18n.py"
        msgfmt --check --check-format -o /dev/null "$ROOT/po/sk.po"
        ;;
    test)
        "$ROOT/scripts/check-i18n.py"
        msgfmt --check --check-format -o /dev/null "$ROOT/po/sk.po"
        cd "$ROOT"
        cargo test --workspace
        ;;
    check)
        "$ROOT/build.sh" fmt
        "$ROOT/build.sh" lint
        "$ROOT/build.sh" test
        ;;
    linux)
        version=$(version_arg "${2:-}")
        package_linux "$version"
        ;;
    install)
        version=$(version_arg "${2:-}")
        package_linux "$version"
        pkill -x launcher 2>/dev/null || true
        pkill -x nonsteam-games 2>/dev/null || true
        sleep 1
        NONSTEAM_INSTALLER_GUI=0 \
            "$ROOT/dist/NonSteamGames-$version-linux-$(uname -m)-installer.run" --yes
        ;;
    clean)
        cd "$ROOT"
        cargo clean
        rm -rf "$ROOT/dist"
        echo "removed target/ and dist/"
        ;;
    release)
        version=$(version_arg "${2:-}")
        require_matching_version "$version"
        [ -z "$(git -C "$ROOT" status --porcelain)" ] ||
            die "working tree is not clean; commit or stash first"
        git -C "$ROOT" rev-parse -q --verify "refs/tags/v$version" >/dev/null &&
            die "tag v$version already exists"
        "$ROOT/build.sh" check
        package_linux "$version"
        if [ "${RELEASE_YES:-0}" != "1" ]; then
            read -r -p "Push tag v$version and trigger the GitHub release? [y/N] " answer
            case "$answer" in
                y|Y|yes|YES) ;;
                *) die "release cancelled" ;;
            esac
        fi
        git -C "$ROOT" tag -a "v$version" -m "Release $version"
        git -C "$ROOT" push origin master
        git -C "$ROOT" push origin "v$version"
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
