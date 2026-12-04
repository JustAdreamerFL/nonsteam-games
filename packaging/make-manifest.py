#!/usr/bin/env python3
"""Create a signed-manifest JSON for the GitHub release artifacts.

Usage: make-manifest.py VERSION PUBLIC_KEY ASSET_DIR OUT
Artifacts are named NonSteamGames-<version>-linux-installable.zip,
NonSteamGames-<version>-linux-portable.zip,
NonSteamGames-<version>-win64-installable.exe and
NonSteamGames-<version>-win64-portable.zip.
"""
from __future__ import annotations

import hashlib
import json
import os
import sys
from datetime import datetime, timedelta, timezone

version, public_key, asset_dir, out = sys.argv[1:5]
artifacts = []
for name in sorted(os.listdir(asset_dir)):
    if not name.startswith("NonSteamGames-"):
        continue
    path = os.path.join(asset_dir, name)
    # The updater consumes a payload ZIP, not the user-facing installed ZIP.
    # Portable ZIPs contain the app binary and its runtime at the archive root.
    if name.endswith("-linux-portable.zip"):
        os_name, arch = "linux", "x86_64"
    elif name.endswith("-win64-portable.zip"):
        os_name, arch = "windows", "x86_64"
    else:
        continue
    data = open(path, "rb").read()
    artifacts.append(
        {
            "os": os_name,
            "arch": arch,
            "kind": "full",
            "url": f"https://github.com/JustAdreamerFL/nonsteam-games/releases/download/v{version}/{name}",
            "size": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
            "format": "zip",
        }
    )
if not artifacts:
    raise SystemExit("no release artifacts found")
manifest = {
    "schema": 1,
    "app": "nonsteam-games",
    "channel": "stable",
    "version": version,
    "released_at": datetime.now(timezone.utc).isoformat(timespec="seconds"),
    "expires": (datetime.now(timezone.utc) + timedelta(days=120)).isoformat(timespec="seconds"),
    "artifacts": artifacts,
}
with open(out, "w", encoding="utf-8") as handle:
    json.dump(manifest, handle, indent=2)
print(f"wrote {out} ({len(artifacts)} artifacts)")
