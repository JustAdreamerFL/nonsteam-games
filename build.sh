#!/usr/bin/env bash
#
# One entry point for the common nonsteam-games tasks.
# Packaging is explicit: only `release` runs the whole quality gate first.
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
read_version() {
    sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1
}
CARGO_VERSION=$(read_version)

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
  linux [version]     Build the portable ZIP and the multiplatform installer
  install [version]   Build Linux packages and install them for this user
  clean               cargo clean and remove dist/
  release [version]   Bump the version if needed, check, build Linux, tag and push
  status              Report the workspace version, release tag and published feed

Version defaults to the Cargo.toml workspace version ($CARGO_VERSION).
linux and install require Cargo.toml to already match the requested version.
release bumps Cargo.toml itself and commits it, so a version bump can never
sit on master without its tag. release asks for confirmation unless
RELEASE_YES=1.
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

# True when version $1 sorts above version $2.
version_is_newer() {
    [ "$1" = "$2" ] && return 1
    [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -1)" = "$1" ]
}

version_state() {
    local feed status=0
    feed=$(mktemp)
    git -C "$ROOT" fetch -q --tags origin 2>/dev/null || true
    git -C "$ROOT" fetch -q origin gh-pages:refs/remotes/origin/gh-pages 2>/dev/null || true
    if git -C "$ROOT" show origin/gh-pages:updates/latest.json >"$feed" 2>/dev/null; then
        python3 "$ROOT/scripts/check-version-sync.py" --repo "$ROOT" --feed "$feed" || status=$?
    else
        echo "note: the published feed is not reachable, checking the tag only"
        python3 "$ROOT/scripts/check-version-sync.py" --repo "$ROOT" || status=$?
    fi
    rm -f "$feed"
    exit "$status"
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
            "$ROOT/dist/NonSteamGames-$version-linux-installer.run" --yes
        ;;
    clean)
        cd "$ROOT"
        cargo clean
        rm -rf "$ROOT/dist"
        echo "removed target/ and dist/"
        ;;
    release)
        version=$(version_arg "${2:-}")
        git -C "$ROOT" rev-parse -q --verify "refs/tags/v$version" >/dev/null &&
            die "tag v$version already exists"
        [ -z "$(git -C "$ROOT" status --porcelain)" ] ||
            die "working tree is not clean; commit or stash first"
        if [ "$version" != "$CARGO_VERSION" ]; then
            version_is_newer "$version" "$CARGO_VERSION" ||
                die "version $version is older than the workspace version $CARGO_VERSION"
            "$ROOT/build.sh" bump "$version"
            git -C "$ROOT" add Cargo.toml Cargo.lock
            git -C "$ROOT" commit -q -m "Release $version"
            CARGO_VERSION=$(read_version)
            echo "committed the $version version bump"
        fi
        "$ROOT/build.sh" check
        package_linux "$version"
        if [ "${RELEASE_YES:-0}" != "1" ]; then
            read -r -p "Push master and tag v$version to trigger the GitHub release? [y/N] " answer
            case "$answer" in
                y|Y|yes|YES) ;;
                *) die "release cancelled" ;;
            esac
        fi
        git -C "$ROOT" tag -a "v$version" -m "Release $version"
        git -C "$ROOT" push origin master
        git -C "$ROOT" push origin "v$version"
        ;;
    status)
        version_state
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
