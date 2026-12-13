# Packaging map

Use the top-level `./build.sh` for everyday work. The scripts in this directory
are the individual steps it calls and are grouped by prefix.

## I want to...

| Goal | Command |
| --- | --- |
| Run the app from source | `./build.sh dev` |
| Run all Rust tests | `./build.sh test` |
| Regenerate the committed Blueprint `.ui` files | `./build.sh ui` |
| Build this machine's payload and portable ZIP, then assemble the multiplatform installer | `./build.sh linux [version]` |
| Build the Windows staged tree and portable ZIP | `packaging/windows-build-packages.sh <version> dist` (MSYS2) |
| Build the Windows EXE installer from the staged tree | `packaging/windows-build-installer.ps1 -Version <version> -StagingDir dist/win-installable -OutDir dist` (PowerShell) |
| Build the macOS bundle (local only, never released) | `packaging/macos-build.sh` (add `--install` to copy it to `/Applications`) |

## File roles

| File | Role |
| --- | --- |
| `linux-build.sh` | Entry point for all Linux artifacts; builds the release binary once, then calls the layout, portable and installer steps. |
| `linux-multi-installer.sh` | Packs every `dist/payloads/<arch>` into one self-extracting `.run`; it is what makes the installer multiplatform. |
| `linux-installed-layout.sh` | Turns the built binary into the versioned install tree (`versions/<v>/`, `current.txt`, updater manifest). |
| `linux-install-user.sh` | The `install.sh` that ships inside the Linux installable layout. |
| `linux-installer-payload.sh` | Header and logic of the self-extracting Linux `.run` installer. |
| `linux-portable.sh` | Builds the portable Linux ZIP. |
| `make-manifest.py` | Creates the signed update manifest for GitHub Pages. |
| `windows-build-packages.sh` | Cross-builds the Windows binaries and stages `dist/win-installable` and `dist/win-portable`. |
| `windows-build-installer.ps1` | Builds the Inno Setup `.exe` installer from the staged tree. |
| `windows-installer.iss` | Inno Setup script for the per-user EXE installer. |
| `macos-build.sh` | Builds `dist/NonSteamGames.app`: release binary, generated `Info.plist`, `PkgInfo`, `.icns` rendered from `crates/app/icons/nonsteam-games.svg` through `rsvg-convert`, `iconutil` and `sips`, compiled locales, then an ad-hoc `codesign`. `--install` copies it to `/Applications` (the only place where macOS keeps a "recent applications" Dock tile), refreshes LaunchServices and removes an older bundle left in `~/Applications`. |
| `macos-Info.plist.in` | The bundle plist, with `@VERSION@` filled from `[workspace.package]`. |
| `windows-build-portable.ps1` | Assembles the Windows portable ZIP. |
| `windows-build-installed.ps1` | Assembles the Windows versioned install tree. |
| `windows-sign.ps1` | Signs the EXE installer when a certificate is configured. |
| `aur/` | PKGBUILD and `.SRCINFO` files for an AUR package. |
| `github-pages.md` | Notes for publishing `updates/latest.json`. |

## Conventions

- Linux scripts use the `linux-` prefix, Windows scripts use `windows-`.
- Portable ZIPs carry the target architecture in the name, for example
  `NonSteamGames-0.3.4-linux-aarch64-portable.zip`. The build script reads
  `uname -m` (override with `ARCH=`) and refuses anything but `x86_64` and
  `aarch64`. There is no cross compilation: run it on the target, and the
  release workflow does this on `ubuntu-24.04` and `ubuntu-24.04-arm`.
- There is one installer for every architecture: `linux-build.sh` leaves each
  payload in `dist/payloads/<arch>` and `linux-multi-installer.sh` packs them
  all into `NonSteamGames-<version>-linux-installer.run`. CI builds each
  payload on its own runner, ships it as an artifact and assembles the
  installer in the `linux-installer` job.
- Build entry points live at the top of `packaging/`; helpers live next to them.
- The release workflow calls `packaging/linux-build.sh`,
  `packaging/windows-build-packages.sh` and
  `packaging/windows-build-installer.ps1`.
