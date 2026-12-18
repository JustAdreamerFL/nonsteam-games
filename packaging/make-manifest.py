#!/usr/bin/env python3
"""Create a signed-manifest JSON for the GitHub release artifacts.

Usage: make-manifest.py VERSION PUBLIC_KEY ASSET_DIR OUT
Artifacts are named NonSteamGames-<version>-linux-<arch>-installer.run,
NonSteamGames-<version>-linux-<arch>-portable.zip,
NonSteamGames-<version>-win64-installable.exe and
NonSteamGames-<version>-win64-x86_64-portable.zip.
<arch> is x86_64 or aarch64; a name without it predates arm builds and means
x86_64.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import sys
from datetime import datetime, timedelta, timezone

PORTABLE_NAME = re.compile(
    r"^NonSteamGames-(?P<version>[0-9][^-]*)-(?P<platform>linux|win64)"
    r"(?:-(?P<arch>x86_64|aarch64))?-portable\.zip$"
)

version, public_key, asset_dir, out = sys.argv[1:5]
artifacts = []
seen = {}
for name in sorted(os.listdir(asset_dir)):
    if not name.startswith("NonSteamGames-"):
        continue
    path = os.path.join(asset_dir, name)
    # The updater consumes a payload ZIP, not the user-facing installed ZIP.
    # Portable ZIPs contain the app binary and its runtime at the archive root.
    match = PORTABLE_NAME.match(name)
    if not match:
        continue
    os_name = "windows" if match.group("platform") == "win64" else "linux"
    arch = match.group("arch") or "x86_64"
    data = open(path, "rb").read()
    entry = {
        "os": os_name,
        "arch": arch,
        "kind": "full",
        "url": f"https://github.com/JustAdreamerFL/nonsteam-games/releases/download/v{version}/{name}",
        "size": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
        "format": "zip",
    }
    # One artifact per platform and architecture. A name with an explicit arch
    # wins over a legacy name that predates the suffix, so a release can carry
    # both spellings while the feed points at the current one.
    key = (os_name, arch)
    explicit = match.group("arch") is not None
    if key in seen:
        index, was_explicit = seen[key]
        if explicit == was_explicit:
            raise SystemExit(f"duplicate artifacts for {os_name}/{arch}")
        if explicit:
            artifacts[index] = entry
            seen[key] = (index, True)
        continue
    seen[key] = (len(artifacts), explicit)
    artifacts.append(entry)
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
