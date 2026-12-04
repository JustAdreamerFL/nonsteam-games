# nonsteam games (Rust rewrite)

A single-purpose GTK4/libadwaita app that adds a non-Steam game to Steam with
high-quality library artwork and a Big Picture friendly cover.

The rewrite lives in one workspace:

```text
crates/core/       Steam paths, shortcuts.vdf, Steam Store artwork, detection
crates/app/        GTK4 + libadwaita UI
crates/updater/    signed manifest, stage/apply, 64 KiB capped log
crates/launcher/   installed-mode supervisor, applies update after exit
packaging/         installed and portable layouts for Linux and Windows
```

## Flow

1. Choose the game executable.
2. The app proposes a name from the executable/path.
3. Search Steam and select the correct match if the guess is wrong.
4. Steam Store artwork is previewed (portrait, wide, hero, icon, logo).
5. Approve; the shortcut and artwork are written to the active Steam user.
6. Restart Steam to see the game in the non-Steam section of the library and
   in Big Picture.

All artwork is fetched from Valve's public Steam CDN; no SteamGridDB key is
required. Missing art gets a deterministic generated placeholder.

## Build and test

```bash
cargo test --workspace
cargo test -p nonsteam-core -- --ignored --nocapture   # live Steam CDN e2e
cargo build --release
```

Linux packaging:

```bash
packaging/build-linux.sh
```

The installed layout is the only one with auto-update:

```text
NonSteamGames/
├── launcher
├── updater
├── current.txt
├── versions/<version>/app
├── staging/
└── state/
```

Portable is a separate artifact with no launcher, updater, `current.txt`,
`versions/`, or `state/`. It never auto-updates.

## Update configuration

The installed app reads these environment variables at startup:

```text
NONSTEAM_GAMES_ROOT             install root (also set by the launcher)
NONSTEAM_UPDATE_URL             https://.../updates/latest.json
NONSTEAM_UPDATE_SIGNATURE_URL   defaults to <url>.sig
NONSTEAM_UPDATE_KEY             32-byte Ed25519 public key, hex
```

A signed manifest is verified before anything is staged. The launcher applies
a pending update only after the app exits; the app's window closes immediately.
The update log is capped at 64 KiB total across `updater.log` and
`updater.log.1`.

## Windows

The same Rust GTK4 app builds for Windows with MSYS2 GTK4/libadwaita. The
updater and launcher already have Windows-specific removal and file URL paths,
verified in the Windows Server 2025 VM on Bob. Packaging helpers are
`packaging/windows-installed.ps1` and `packaging/windows-portable.ps1`.

The app itself currently builds and links on Windows, but running it in the
test VM hits a CRT mismatch: the VM has UCRT64 GTK while the Rust build used
w64devkit/MSVCRT, and a minimal GTK window reproduces the crash in
`libgtk-4-1.dll`. Use a Rust toolchain and GTK built for the same CRT before
shipping the Windows runtime.
