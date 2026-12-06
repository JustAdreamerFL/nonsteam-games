#!/usr/bin/env python3
"""Check that the Slovak catalogue and the Rust UI strings stay in sync."""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CATALOGUE = ROOT / "crates" / "app" / "locales" / "sk.json"
SOURCES = sorted((ROOT / "crates" / "app" / "src").glob("*.rs"))
STRING = re.compile(r'tr(?:_args)?\(\s*("(?:[^"\\]|\\.)*")', re.S)
PLACEHOLDER = re.compile(r"\{([a-zA-Z_][a-zA-Z0-9_]*)\}")


def rust_string(literal: str) -> str:
    # JSON string escapes and Rust string escapes overlap for the UI strings
    # used here (\", \\, \n, \t).
    return json.loads(literal)


def placeholders(text: str) -> set[str]:
    return set(PLACEHOLDER.findall(text))


def main() -> int:
    catalogue = json.loads(CATALOGUE.read_text(encoding="utf-8"))
    used: dict[str, list[str]] = {}
    for source in SOURCES:
        text = source.read_text(encoding="utf-8")
        for match in STRING.finditer(text):
            key = rust_string(match.group(1))
            used.setdefault(key, []).append(source.name)

    missing = sorted(key for key in used if key not in catalogue)
    unused = sorted(key for key in catalogue if key not in used)
    bad_placeholders = sorted(
        key
        for key, value in catalogue.items()
        if key in used and placeholders(key) != placeholders(value)
    )

    if missing:
        print("Missing translations in crates/app/locales/sk.json:")
        for key in missing:
            print(f"  - {key!r} ({', '.join(sorted(set(used[key])))})")
    if bad_placeholders:
        print("Placeholder mismatch:")
        for key in bad_placeholders:
            print(f"  - {key!r}: {placeholders(key)} != {placeholders(catalogue[key])}")
    if unused:
        print(f"Note: {len(unused)} catalogue entries are not literal tr() calls.")
        print("They may be used through style_label() or kept for upcoming UI.")
        for key in unused:
            print(f"  - {key!r}")

    if missing or bad_placeholders:
        return 1
    print(f"i18n ok: {len(catalogue)} Slovak strings, all literal keys translated")
    return 0


if __name__ == "__main__":
    sys.exit(main())
