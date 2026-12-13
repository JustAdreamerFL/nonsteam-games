#!/usr/bin/env python3
"""Check that the gettext catalogue and the Rust UI strings stay in sync."""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PO = ROOT / "po" / "sk.po"
SOURCES = sorted((ROOT / "crates" / "app" / "src").glob("*.rs"))
STRING = re.compile(r'\btr(?:_args)?\(\s*("(?:[^"\\]|\\.)*")', re.S)
PLACEHOLDER = re.compile(r"\{([a-zA-Z_][a-zA-Z0-9_]*)\}")


def unquote(line: str) -> str:
    line = line.strip()
    if not line.startswith('"') or not line.endswith('"'):
        raise ValueError(f"not a PO string: {line!r}")
    return json.loads(line)


def parse_po(path: Path) -> dict[str, str]:
    entries: dict[str, str] = {}
    msgid: str | None = None
    msgstr: str | None = None
    current = None

    def flush():
        nonlocal msgid, msgstr, current
        if msgid is not None and msgstr is not None:
            entries[msgid] = msgstr
        msgid = msgstr = current = None

    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            flush()
            continue
        if line.startswith("#"):
            continue
        if line.startswith("msgid "):
            if msgid is not None and msgstr is not None:
                flush()
            msgid = unquote(line[6:])
            current = "id"
        elif line.startswith("msgstr "):
            msgstr = unquote(line[7:])
            current = "str"
        elif line.startswith('"'):
            if current == "id" and msgid is not None:
                msgid += unquote(line)
            elif current == "str" and msgstr is not None:
                msgstr += unquote(line)
    flush()
    return entries


def rust_string(literal: str) -> str:
    return json.loads(literal)


def placeholders(text: str) -> set[str]:
    return set(PLACEHOLDER.findall(text))


def main() -> int:
    catalogue = parse_po(PO)
    catalogue.pop("", None)
    used: dict[str, list[str]] = {}
    for source in SOURCES:
        text = source.read_text(encoding="utf-8")
        for match in STRING.finditer(text):
            used.setdefault(rust_string(match.group(1)), []).append(source.name)

    missing = sorted(key for key in used if key not in catalogue)
    empty = sorted(key for key, value in catalogue.items() if key in used and not value)
    unused = sorted(key for key in catalogue if key not in used)
    bad_placeholders = sorted(
        key
        for key, value in catalogue.items()
        if key in used and placeholders(key) != placeholders(value)
    )

    if missing:
        print("Missing translations in po/sk.po:")
        for key in missing:
            print(f"  - {key!r} ({', '.join(sorted(set(used[key])))})")
    if empty:
        print("Untranslated entries:")
        for key in empty:
            print(f"  - {key!r}")
    if bad_placeholders:
        print("Placeholder mismatch:")
        for key in bad_placeholders:
            print(f"  - {key!r}: {placeholders(key)} != {placeholders(catalogue[key])}")
    if unused:
        print(f"Note: {len(unused)} catalogue entries are not literal tr() calls.")
        print("They may be used through style_label() or kept for upcoming UI.")

    if missing or empty or bad_placeholders:
        return 1
    print(f"i18n ok: {len(catalogue)} Slovak strings, all literal keys translated")
    return 0


if __name__ == "__main__":
    sys.exit(main())
