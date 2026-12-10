#!/usr/bin/env python3
"""Report whether the workspace version has a release tag and a matching feed.

Exit code 0 means the version, the tag and (when asked) the published feed
agree. Exit code 1 lists every mismatch.
"""

import argparse
import json
import re
import subprocess
import sys
import time
from pathlib import Path


def git(repo: str, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["git", "-C", repo, *args], capture_output=True, text=True, check=False
    )


def workspace_version(repo: str) -> str:
    text = Path(repo, "Cargo.toml").read_text(encoding="utf-8")
    in_section = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("["):
            in_section = stripped == "[workspace.package]"
            continue
        if in_section:
            match = re.match(r'version\s*=\s*"([^"]+)"', stripped)
            if match:
                return match.group(1)
    sys.exit("error: Cargo.toml has no [workspace.package] version")


def fetch_tags(repo: str) -> None:
    # A tag pushed a moment ago is not in the clone until it is fetched.
    git(repo, "fetch", "--tags", "--force", "origin")


def tag_exists(repo: str, tag: str) -> bool:
    return git(repo, "rev-parse", "-q", "--verify", f"refs/tags/{tag}").returncode == 0


def feed_version(path: str) -> str:
    return json.loads(Path(path).read_text(encoding="utf-8"))["version"]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", default=".", help="repository root")
    parser.add_argument(
        "--tag-wait",
        type=int,
        default=0,
        help="seconds to wait for the release tag, 0 checks once",
    )
    parser.add_argument(
        "--feed", help="path to a saved updates/latest.json to compare against"
    )
    parser.add_argument(
        "--warn-only",
        action="store_true",
        help="print mismatches as warnings and still exit 0",
    )
    args = parser.parse_args()

    version = workspace_version(args.repo)
    tag = f"v{version}"
    problems = []

    print(f"workspace version: {version}", flush=True)

    if tag_exists(args.repo, tag):
        print(f"release tag: {tag} present", flush=True)
    else:
        deadline = time.monotonic() + max(args.tag_wait, 0)
        while not tag_exists(args.repo, tag) and time.monotonic() < deadline:
            print(f"release tag: {tag} missing, waiting for the tag push", flush=True)
            time.sleep(10)
            fetch_tags(args.repo)
        if tag_exists(args.repo, tag):
            print(f"release tag: {tag} appeared", flush=True)
        else:
            print(f"release tag: {tag} missing", flush=True)
            problems.append(f"tag {tag} does not exist")

    if args.feed:
        published = feed_version(args.feed)
        print(f"published feed: {published}", flush=True)
        if published != version:
            problems.append(f"feed says {published}, workspace says {version}")

    if not problems:
        print("result: in sync", flush=True)
        return 0

    for problem in problems:
        label = "warning" if args.warn_only else "error"
        print(f"{label}: {problem}", file=sys.stderr, flush=True)
    print("result: drift", flush=True)
    return 0 if args.warn_only else 1


if __name__ == "__main__":
    sys.exit(main())
