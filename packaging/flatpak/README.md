# Flatpak test rig

A local manifest pair, not a Flathub submission. It exists because the app
requires GTK 4.22 and libadwaita 1.10, which a Mint 22 or Ubuntu 24.04 host
does not have, so the sandbox is the only way to run the newest stack on the
server.

- `io.github.justadreamerfl.NonSteamGamesRs.json` builds the release binary.
- `io.github.justadreamerfl.NonSteamGamesRs.dev.json` builds the debug binary,
  which keeps the `NONSTEAM_TEST_*` hooks that `#[cfg(debug_assertions)]`
  removes from a release build. Use it to drive dialogs in screenshots.

Both use `org.gnome.Platform//51` (GTK 4.24, libadwaita 1.10) and the
`rust-stable` SDK extension. The build fetches crates from the network, which
`build-options.build-args: ["--share=network"]` allows. That is fine for a
local rig and must be replaced by vendored sources before any Flathub work.

## Build and install

```bash
flatpak-builder --user --force-clean --install-deps-from=flathub \
    --state-dir="$HOME/.hermes/cache/flatpak-nsg/state" \
    --repo="$HOME/.hermes/cache/flatpak-nsg/repo" \
    "$HOME/.hermes/cache/flatpak-nsg/build" \
    packaging/flatpak/io.github.justadreamerfl.NonSteamGamesRs.json
flatpak --user install -y --noninteractive \
    "$HOME/.hermes/cache/flatpak-nsg/repo" io.github.justadreamerfl.NonSteamGamesRs
```

## Running it headless

The sandbox sees only the X sockets that exist when it is created, so a fresh
`Xvfb` display needs the directory shared as well:

```bash
Xvfb :96 -screen 0 1500x1100x24 &
DISPLAY=:96 flatpak --user run --filesystem=/tmp/.X11-unix --env=GDK_BACKEND=x11 \
    --env=STEAM_ROOT=/path/to/fake/steam \
    io.github.justadreamerfl.NonSteamGamesRs
```

`STEAM_ROOT` points at a generated `shortcuts.vdf` when the host has no Steam
library. Store app IDs for the SGDB lookup live in
`~/.var/app/<id>/config/nonsteam-games/game-ids.json`, the API key in
`sgdb-key` next to it.
