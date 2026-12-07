# GitHub Pages update feed

Publish only the manifest and delta artifacts on Pages. Keep full installers
and portable ZIP/AppImage on the GitHub Release page so end users see the
complete packages first.

```text
gh-pages/
└── updates/
    ├── latest.json
    ├── latest.json.sig
    └── deltas/
        ├── 1.3.0-to-1.5.0.zip
        └── 1.4.0-to-1.5.0.zip
```

`latest.json` must be served from a stable URL, for example:

```text
https://<user>.github.io/nonsteam-games/updates/latest.json
```

The app never polls the GitHub API. It fetches this one manifest, validates
the Ed25519 signature over the exact bytes, checks `expires`, selects the
platform artifact, and then downloads either a direct delta from the current
version or the full package.

Build the Pages directory from CI:

```bash
cp release/latest.json gh-pages/updates/latest.json
cp release/latest.json.sig gh-pages/updates/latest.json.sig
mkdir -p gh-pages/updates/deltas
cp release/deltas/*.zip gh-pages/updates/deltas/
```

The signing key must be an environment secret in CI, never in the repository.

Full artifacts stay on the Release page:

```text
NonSteamGames-1.5.0-linux-x86_64-installer.run
NonSteamGames-1.5.0-linux-x86_64-portable.zip
NonSteamGames-1.5.0-linux-aarch64-installer.run
NonSteamGames-1.5.0-linux-aarch64-portable.zip
NonSteamGames-1.5.0-win64-installable.exe
NonSteamGames-1.5.0-win64-portable.zip
```

Deltas are intentionally not listed as release assets. The manifest points to
the Pages URL, keeping the user-facing release page clean.
