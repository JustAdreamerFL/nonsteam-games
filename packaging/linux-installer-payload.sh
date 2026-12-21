#!/usr/bin/env bash
set -euo pipefail

APP_NAME="nonsteam games"
APP_ID="io.github.justadreamerfl.NonSteamGamesRs"
APP_SLUG="nonsteam-games"
INSTALL_TMP=""
UI_MODE="text"
UI_BIN=""
UI_PROGRESS_FILE=""
UI_PROGRESS_PID=""
UI_STARTED=0

usage() {
    cat <<EOF
Usage: $0 [--yes] [--uninstall] [--purge]

  --yes        accept the install or uninstall prompt
  --uninstall  run the installed uninstaller
  --purge      with --uninstall, also remove app settings and cache

The installer is per-user. It does not use sudo and does not modify the
Steam library. Files are installed below XDG_DATA_HOME and XDG_BIN_HOME.
EOF
}

say() {
    printf '%s\n' "$*"
}

detect_ui() {
    if [ "${NONSTEAM_INSTALLER_GUI:-1}" = 0 ]; then
        return
    fi
    if [ -t 0 ] && [ -t 1 ]; then
        return
    fi
    if [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
        return
    fi
    if command -v zenity >/dev/null 2>&1; then
        UI_BIN="zenity"
        UI_MODE="gui"
    elif command -v xenity >/dev/null 2>&1; then
        UI_BIN="xenity"
        UI_MODE="gui"
    fi
}

ui_error() {
    if [ "$UI_MODE" = "gui" ]; then
        "$UI_BIN" --error --title="$APP_NAME installer" --text="$*" --width=420 || true
    fi
}

ui_info() {
    if [ "$UI_MODE" = "gui" ]; then
        "$UI_BIN" --info --title="$APP_NAME installer" --text="$*" \
            --ok-label="Close" --width=460 || true
    else
        say "$*"
    fi
}

die() {
    abort_progress
    printf 'error: %s\n' "$*" >&2
    ui_error "$*"
    exit 1
}

start_progress() {
    if [ "$UI_MODE" != "gui" ]; then
        return
    fi
    UI_PROGRESS_FILE=$(mktemp "${TMPDIR:-/tmp}/nonsteam-games-progress.XXXXXX")
    : > "$UI_PROGRESS_FILE"
    (
        tail -n +1 -f "$UI_PROGRESS_FILE" |
            "$UI_BIN" --progress --title="$APP_NAME installer" --text="Starting..." \
                --percentage=0 --auto-close --no-cancel --width=420
    ) &
    UI_PROGRESS_PID=$!
    UI_STARTED=1
    progress 0 "Starting..."
}

progress() {
    local percent=$1
    shift
    if [ "$UI_MODE" = "gui" ] && [ "$UI_STARTED" = 1 ]; then
        printf '%s\n# %s\n' "$percent" "$*" >> "$UI_PROGRESS_FILE"
    else
        say "$*"
    fi
}

finish_progress() {
    if [ "$UI_MODE" != "gui" ] || [ "$UI_STARTED" != 1 ]; then
        return
    fi
    printf '100\n# Installation complete.\n' >> "$UI_PROGRESS_FILE" || true
    sleep 0.4
    kill "$UI_PROGRESS_PID" 2>/dev/null || true
    wait "$UI_PROGRESS_PID" 2>/dev/null || true
    rm -f "$UI_PROGRESS_FILE"
    UI_PROGRESS_FILE=""
    UI_PROGRESS_PID=""
    UI_STARTED=0
}

abort_progress() {
    if [ -n "${UI_PROGRESS_PID:-}" ]; then
        kill "$UI_PROGRESS_PID" 2>/dev/null || true
        wait "$UI_PROGRESS_PID" 2>/dev/null || true
    fi
    if [ -n "${UI_PROGRESS_FILE:-}" ]; then
        rm -f "$UI_PROGRESS_FILE"
    fi
    UI_PROGRESS_FILE=""
    UI_PROGRESS_PID=""
    UI_STARTED=0
}

confirm() {
    local prompt=$1
    local answer
    if [ "${ASSUME_YES:-0}" = 1 ]; then
        return 0
    fi
    if [ "$UI_MODE" = "gui" ]; then
        "$UI_BIN" --question --title="$APP_NAME installer" --text="$prompt" \
            --ok-label="Install" --cancel-label="Cancel" --width=420
        return $?
    fi
    printf '%s [Y/n] ' "$prompt"
    IFS= read -r answer || answer=""
    case "${answer:-y}" in
        y|Y|yes|YES) return 0 ;;
        *) return 1 ;;
    esac
}

fail_without_ui() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

# A double-clicked .run has no terminal and no visible stdout. If no GUI dialog
# helper is installed, reopen the installer inside a terminal so the text UI is
# actually usable.
relaunch_in_terminal() {
    [ "${NONSTEAM_INSTALLER_TERMINAL:-0}" = "1" ] && return 1
    [ "${NONSTEAM_INSTALLER_GUI:-1}" = "0" ] && return 1
    if [ -t 0 ] && [ -t 1 ]; then
        return 1
    fi
    [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] || return 1
    if command -v zenity >/dev/null 2>&1 || command -v xenity >/dev/null 2>&1; then
        return 1
    fi

    local self wrapper
    self=$(readlink -f "$0" 2>/dev/null || printf '%s' "$0")
    wrapper=$(mktemp "${TMPDIR:-/tmp}/nonsteam-games-terminal.XXXXXX") || return 1
    {
        printf '#!/bin/bash\n'
        printf '%q ' "$self" "$@"
        printf '\nstatus=$?\n'
        printf 'printf "\\nPress Enter to close this window..."\n'
        printf 'read -r _\n'
        printf 'exit "$status"\n'
    } > "$wrapper"
    chmod 700 "$wrapper"

    local -a cmd
    if command -v x-terminal-emulator >/dev/null 2>&1; then
        cmd=(x-terminal-emulator -e bash "$wrapper")
    elif command -v gnome-terminal >/dev/null 2>&1; then
        cmd=(gnome-terminal -- bash "$wrapper")
    elif command -v konsole >/dev/null 2>&1; then
        cmd=(konsole -e bash "$wrapper")
    elif command -v xfce4-terminal >/dev/null 2>&1; then
        cmd=(xfce4-terminal -e "bash $wrapper")
    elif command -v mate-terminal >/dev/null 2>&1; then
        cmd=(mate-terminal -e "bash $wrapper")
    elif command -v kitty >/dev/null 2>&1; then
        cmd=(kitty bash "$wrapper")
    elif command -v foot >/dev/null 2>&1; then
        cmd=(foot bash "$wrapper")
    elif command -v alacritty >/dev/null 2>&1; then
        cmd=(alacritty -e bash "$wrapper")
    elif command -v xterm >/dev/null 2>&1; then
        cmd=(xterm -e bash "$wrapper")
    else
        rm -f "$wrapper"
        fail_without_ui "No GUI dialog helper and no terminal emulator found. Run this installer from a terminal with --yes."
    fi

    NONSTEAM_INSTALLER_TERMINAL=1 nohup "${cmd[@]}" >/dev/null 2>&1 &
    return 0
}

main() {
    local assume_yes=0
    local uninstall=0
    local purge=0
    local -a original_args=("$@")

    while [ "$#" -gt 0 ]; do
        case "$1" in
            --yes|-y) assume_yes=1 ;;
            --uninstall) uninstall=1 ;;
            --purge) purge=1 ;;
            --help|-h) usage; return 0 ;;
            *) die "unknown option: $1" ;;
        esac
        shift
    done

    if relaunch_in_terminal "${original_args[@]}"; then
        exit 0
    fi

    ASSUME_YES=$assume_yes
    detect_ui
    local data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
    local bin_home="${XDG_BIN_HOME:-$HOME/.local/bin}"
    local dest="$data_home/$APP_SLUG"

    if [ "$uninstall" = 1 ]; then
        [ -x "$dest/uninstall" ] || die "uninstaller not found at $dest/uninstall"
        if [ "$purge" = 1 ]; then
            exec "$dest/uninstall" --yes --purge
        elif [ "$assume_yes" = 1 ]; then
            exec "$dest/uninstall" --yes
        fi
        exec "$dest/uninstall"
    fi

    command -v tar >/dev/null 2>&1 || die "tar is required"
    [ -n "${HOME:-}" ] || die "HOME is not set"

    local payload_line
    payload_line=$(awk '/^__NONSTEAM_GAMES_PAYLOAD__$/ { print NR + 1; exit }' "$0")
    [ -n "$payload_line" ] || die "installer payload is missing"

    local tmp
    INSTALL_TMP=$(mktemp -d "${TMPDIR:-/tmp}/nonsteam-games-install.XXXXXX")
    tmp=$INSTALL_TMP
    trap 'abort_progress; rm -rf "${INSTALL_TMP:-}"' EXIT HUP INT TERM

    mkdir -p "$tmp/payload"
    if ! tail -n +"$payload_line" "$0" | tar -xzf - -C "$tmp/payload"; then
        die "installer payload is corrupted"
    fi

    # A multiplatform installer keeps one payload per architecture and picks
    # the one this machine can run. Older single architecture installers have
    # the payload at the root.
    local machine payload_root arch_list
    machine=$(uname -m)
    payload_root="$tmp/payload"
    if [ -d "$tmp/payload/x86_64" ] || [ -d "$tmp/payload/aarch64" ]; then
        payload_root="$tmp/payload/$machine"
        if [ ! -d "$payload_root" ]; then
            arch_list=$(cd "$tmp/payload" && ls -1 | tr '\n' ' ')
            die "this installer ships payloads for ${arch_list% }, but this machine is $machine. Build the app from source on this machine instead."
        fi
    fi

    local version
    version=$(cat "$payload_root/current.txt" 2>/dev/null || true)
    [ -n "$version" ] || die "installer payload has no version"
    [ -x "$payload_root/launcher" ] || die "installer payload has no launcher"
    [ -x "$payload_root/updater" ] || die "installer payload has no updater"
    [ -x "$payload_root/versions/$version/nonsteam-games" ] ||
        die "installer payload has no application binary"

    local payload_arch
    payload_arch=$(cat "$payload_root/.arch" 2>/dev/null || true)
    if [ -n "$payload_arch" ] && [ "$payload_arch" != "$machine" ]; then
        die "this installer is built for $payload_arch, but this machine is $machine."
    fi
    progress 25 "Checking installation..."

    local existing_kind="none"
    if [ -d "$dest" ]; then
        if [ -f "$dest/current.txt" ] && [ -x "$dest/launcher" ]; then
            existing_kind="rust"
        else
            existing_kind="foreign"
        fi
    fi

    case "$existing_kind" in
        rust)
            confirm "Upgrade $APP_NAME $version in $dest?" ||
                die "installation cancelled"
            ;;
        foreign)
            confirm "Replace the existing data in $dest with $APP_NAME $version?" ||
                die "installation cancelled"
            ;;
        *)
            confirm "Install $APP_NAME $version to $dest?" ||
                die "installation cancelled"
            ;;
    esac

    if pgrep -f "$dest/launcher" >/dev/null 2>&1 ||
        pgrep -f "$dest/versions/" >/dev/null 2>&1; then
        say "Closing nonsteam games..."
        pkill -TERM -f -- "$dest/launcher" 2>/dev/null || true
        pkill -TERM -f -- "$dest/versions/" 2>/dev/null || true
        i=0
        while [ "$i" -lt 50 ]; do
            pgrep -f "$dest/launcher" >/dev/null 2>&1 ||
                pgrep -f "$dest/versions/" >/dev/null 2>&1 || break
            sleep 0.1
            i=$((i + 1))
        done
        pkill -KILL -f -- "$dest/launcher" 2>/dev/null || true
        pkill -KILL -f -- "$dest/versions/" 2>/dev/null || true
        sleep 0.2
    fi
    start_progress
    progress 35 "Preparing files..."

    local backup=""
    local old_state=""
    if [ -d "$dest" ]; then
        backup="$data_home/$APP_SLUG.backup-$(date +%Y%m%d-%H%M%S)"
        mv "$dest" "$backup"
        if [ "$existing_kind" = "rust" ] && [ -d "$backup/state" ]; then
            old_state="$backup/state"
        fi
        say "Existing files moved to $backup"
    fi

    mkdir -p "$dest" "$bin_home" "$data_home/applications"
    progress 50 "Installing application..."

    local legacy_launcher=""
    if [ -e "$bin_home/$APP_SLUG" ] && [ ! -L "$bin_home/$APP_SLUG" ]; then
        legacy_launcher="$bin_home/$APP_SLUG"
    fi

    local legacy_desktop=""
    if [ -f "$data_home/applications/$APP_SLUG.desktop" ]; then
        legacy_desktop="$data_home/applications/$APP_SLUG.desktop"
    fi

    cp -a "$payload_root/." "$dest/"
    chmod 755 "$dest/install.sh" 2>/dev/null || true
    if [ -n "$old_state" ] && [ -d "$old_state" ]; then
        mkdir -p "$dest/state"
        cp -a "$old_state/." "$dest/state/"
    fi

    if [ -n "$legacy_launcher" ]; then
        mkdir -p "$dest/legacy"
        cp -a "$legacy_launcher" "$dest/legacy/nonsteam-games"
    fi
    if [ -n "$legacy_desktop" ]; then
        mkdir -p "$dest/legacy"
        cp -a "$legacy_desktop" "$dest/legacy/nonsteam-games.desktop"
        rm -f "$legacy_desktop"
    fi

    ln -sfn "$dest/nonsteam-games" "$bin_home/$APP_SLUG"
    ln -sfn "$dest/uninstall" "$bin_home/nonsteam-games-uninstall"
    icondir="$data_home/icons/hicolor/scalable/apps"
    mkdir -p "$icondir"
    if [ -f "$dest/share/icons/hicolor/scalable/apps/$APP_SLUG.svg" ]; then
        cp -a "$dest/share/icons/hicolor/scalable/apps/$APP_SLUG.svg" "$icondir/$APP_SLUG.svg"
    fi
    # GTK icon themes ignore a user hicolor directory that has no index.theme,
    # which leaves the launcher icon missing on machines where the app is the
    # first program to install a user icon.
    if [ ! -f "$data_home/icons/hicolor/index.theme" ] &&
        [ -f /usr/share/icons/hicolor/index.theme ]; then
        cp /usr/share/icons/hicolor/index.theme "$data_home/icons/hicolor/index.theme"
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t "$data_home/icons/hicolor" >/dev/null 2>&1 || true
    fi
    progress 75 "Adding desktop integration..."

    cat > "$data_home/applications/$APP_ID.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=$APP_NAME
Comment=Add non-Steam games to your Steam library with artwork
Exec=$bin_home/$APP_SLUG
Icon=$APP_SLUG
Terminal=false
Categories=Game;Utility;
Keywords=nsg;nonsteam;steam;artwork;game;
StartupNotify=true
StartupWMClass=nonsteam-games
DESKTOP

    cat > "$data_home/applications/nonsteam-games-uninstall.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Uninstall nonsteam games
Comment=Remove nonsteam games from this user account
Exec=$dest/uninstall
Icon=edit-delete-symbolic
Terminal=true
Categories=Utility;
StartupNotify=true
DESKTOP

    cat > "$dest/uninstall" <<'UNINSTALL'
#!/usr/bin/env bash
set -euo pipefail

APP_SLUG="nonsteam-games"
SELF=$(CDPATH= cd -- "$(dirname -- "$(readlink -f -- "$0")")" && pwd)
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
BIN_HOME="${XDG_BIN_HOME:-$HOME/.local/bin}"
DESKTOP_DIR="$DATA_HOME/applications"
ASSUME_YES=0
PURGE=0

usage() {
    cat <<EOF
Usage: $0 [--yes] [--purge]

  --yes    remove without asking
  --purge  also remove app settings and cache
EOF
}

confirm() {
    local answer
    if [ "$ASSUME_YES" = 1 ]; then
        return 0
    fi
    printf '%s [y/N] ' "$1"
    IFS= read -r answer || answer=""
    case "$answer" in
        y|Y|yes|YES) return 0 ;;
        *) return 1 ;;
    esac
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --yes|-y) ASSUME_YES=1 ;;
        --purge) PURGE=1 ;;
        --help|-h) usage; exit 0 ;;
        *) printf 'error: unknown option: %s\n' "$1" >&2; exit 1 ;;
    esac
    shift
done

[ -n "$SELF" ] && [ "$SELF" != "/" ] || exit 1
[ -f "$SELF/.installer" ] || {
    printf 'error: this is not a nonsteam games installation\n' >&2
    exit 1
}

if pgrep -f "$SELF/launcher" >/dev/null 2>&1; then
    printf 'Close nonsteam games before uninstalling.\n' >&2
    exit 1
fi

confirm "Remove nonsteam games from $SELF?" || {
    printf 'Uninstall cancelled.\n'
    exit 0
}

rm -f "$BIN_HOME/nonsteam-games" "$BIN_HOME/nonsteam-games-uninstall"
rm -f "$DESKTOP_DIR/io.github.justadreamerfl.NonSteamGamesRs.desktop"
rm -f "$DESKTOP_DIR/nonsteam-games-uninstall.desktop"
rm -f "$DATA_HOME/icons/hicolor/scalable/apps/nonsteam-games.svg"

if [ -f "$SELF/legacy/nonsteam-games" ]; then
    cp -a "$SELF/legacy/nonsteam-games" "$BIN_HOME/nonsteam-games"
fi
if [ -f "$SELF/legacy/nonsteam-games.desktop" ]; then
    cp -a "$SELF/legacy/nonsteam-games.desktop" "$DESKTOP_DIR/nonsteam-games.desktop"
fi

if [ "$PURGE" = 1 ]; then
    rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/nonsteam-games"
    rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/nonsteam-games"
fi

cd /
rm -rf "$SELF"

printf 'nonsteam games was removed.\n'
if [ "$PURGE" != 1 ]; then
    printf 'Settings and cache were kept. Steam artwork and shortcuts were not changed.\n'
fi
UNINSTALL

    chmod 755 "$dest/uninstall"
    printf '%s\n' "$version" > "$dest/current.txt"
    printf 'installed-by=linux-installer\nversion=%s\n' "$version" > "$dest/.installer"

    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$data_home/applications" >/dev/null 2>&1 || true
    fi
    progress 90 "Finishing..."

    say ""
    say "Installed $APP_NAME $version"
    say "  Application: $dest"
    say "  Launcher:    $bin_home/$APP_SLUG"
    say "  Uninstall:   $bin_home/nonsteam-games-uninstall"
    say ""
    say "Open it from the application menu or run: $bin_home/$APP_SLUG"
    finish_progress
    if [ "$UI_MODE" = "gui" ]; then
        if "$UI_BIN" --question --title="$APP_NAME installer" \
            --text="Installed $APP_NAME $version.

Launcher: $bin_home/$APP_SLUG
Uninstall: $bin_home/nonsteam-games-uninstall

Launch it now?" \
            --ok-label="Launch" --cancel-label="Close" --width=460; then
            setsid "$bin_home/$APP_SLUG" >/dev/null 2>&1 &
        fi
    fi
}

main "$@"
exit 0
__NONSTEAM_GAMES_PAYLOAD__
