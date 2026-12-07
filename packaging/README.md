# Packaging map

Use the top-level `./build.sh` for everyday work. The scripts in this directory
are the individual steps it calls and are grouped by prefix.

## I want to...

| Goal | Command |
| --- | --- |
| Run the app from source | `./build.sh dev` |
| Run all Rust tests | `./build.sh test` |
| Regenerate the committed Blueprint `.ui` files | `./build.sh ui` |
| Build the Linux portable ZIP and `.run` installer | `./build.sh linux [version]` |
| Build the Windows staged tree and portable ZIP | `packaging/windows-build-packages.sh <version> dist` (MSYS2) |
| Build the Windows EXE installer from the staged tree | `packaging/windows-build-installer.ps1 -Version <version> -StagingDir dist/win-installable -OutDir dist` (PowerShell) |
| Build the Windows MSI from the staged tree | `packaging/windows-build-msi.ps1 -Version <version> -StagingDir dist/win-installable -OutDir dist` (PowerShell) |

## File roles

| File | Role |
| --- | --- |
| `linux-build.sh` | Entry point for all Linux artifacts; builds the release binary once, then calls the layout, installer and portable steps. |
| `linux-installed-layout.sh` | Turns the built binary into the versioned install tree (`versions/<v>/`, `current.txt`, updater manifest). |
| `linux-install-user.sh` | The `install.sh` that ships inside the Linux installable layout. |
| `linux-installer-payload.sh` | Header and logic of the self-extracting Linux `.run` installer. |
| `linux-portable.sh` | Builds the portable Linux ZIP. |
| `make-manifest.py` | Creates the signed update manifest for GitHub Pages. |
| `windows-build-packages.sh` | Cross-builds the Windows binaries and stages `dist/win-installable` and `dist/win-portable`. |
| `windows-build-msi.ps1` | Builds the per-user WiX MSI from the staged tree. |
| `windows-build-installer.ps1` | Builds the Inno Setup `.exe` installer from the staged tree. |
| `windows-installer.iss` | Inno Setup script for the per-user EXE installer. |
| `windows-build-portable.ps1` | Assembles the Windows portable ZIP. |
| `windows-build-installed.ps1` | Assembles the Windows versioned install tree. |
| `windows-sign.ps1` | Signs EXEs or the MSI when a certificate is configured. |
| `msi/` | WiX authoring and payload generator used by `windows-build-msi.ps1`. |
| `aur/` | PKGBUILD and `.SRCINFO` files for an AUR package. |
| `github-pages.md` | Notes for publishing `updates/latest.json`. |

## Conventions

- Linux scripts use the `linux-` prefix, Windows scripts use `windows-`.
- Build entry points live at the top of `packaging/`; helpers live next to them.
- `build-linux.sh`, `installed.sh`, `portable.sh`, `windows-build.sh`,
  `build-windows-msi.ps1` and similar old names are gone. Use the names above.
- The release workflow calls `packaging/linux-build.sh`,
  `packaging/windows-build-packages.sh` and `packaging/windows-build-msi.ps1`.
