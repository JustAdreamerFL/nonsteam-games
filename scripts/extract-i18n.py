#!/usr/bin/env python3
"""Extract tr()/tr_args() literals from the Rust UI into a gettext .pot."""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = sorted((ROOT / "crates" / "app" / "src").glob("*.rs"))
STRING = re.compile(r'tr(?:_args)?\(\s*("(?:[^"\\]|\\.)*")', re.S)
TRANSLATOR = re.compile(r"//\s*Translators:\s*(.+)")

HEADER = """msgid ""
msgstr ""
"Project-Id-Version: nonsteam-games\\n"
"Report-Msgid-Bugs-To: \\n"
"POT-Creation-Date: \\n"
"PO-Revision-Date: YEAR-MO-DA HO:MI+ZONE\\n"
"Last-Translator: Automatically generated\\n"
"Language-Team: Slovak\\n"
"MIME-Version: 1.0\\n"
"Content-Type: text/plain; charset=UTF-8\\n"
"Content-Transfer-Encoding: 8bit\\n"
"Plural-Forms: nplurals=3; plural=(n==1) ? 0 : (n>=2 && n<=4) ? 1 : 2;\\n"
"""


def escape(value: str) -> str:
    return (
        value.replace("\\", "\\\\")
        .replace('"', '\\"')
        .replace("\n", "\\n")
        .replace("\t", "\\t")
    )


def main() -> int:
    found: dict[str, dict[str, object]] = {}
    for source in SOURCES:
        text = source.read_text(encoding="utf-8")
        for match in STRING.finditer(text):
            key = json.loads(match.group(1))
            line = text.count("\n", 0, match.start()) + 1
            entry = found.setdefault(key, {"refs": [], "comment": ""})
            refs = entry["refs"]
            assert isinstance(refs, list)
            refs.append(f"{source.relative_to(ROOT)}:{line}")
            if not entry["comment"]:
                prefix = text[: match.start()].rsplit("\n", 1)[-2:]
                for candidate in reversed(prefix):
                    comment = TRANSLATOR.search(candidate)
                    if comment:
                        entry["comment"] = comment.group(1).strip()
                        break

    # Artwork style labels are translated dynamically through tr(style_label()).
    artwork = ROOT / "crates" / "core" / "src" / "artwork.rs"
    if artwork.is_file():
        text = artwork.read_text(encoding="utf-8")
        section = text[text.find("pub fn style_label"):]
        section = section[: section.find("\n}")]
        for match in re.finditer(r'=>\s*"([^"]+)"\.to_string\(\)', section):
            key = match.group(1)
            found.setdefault(key, {"refs": [], "comment": ""})
            entry = found[key]
            refs = entry["refs"]
            assert isinstance(refs, list)
            refs.append(f"{artwork.relative_to(ROOT)}:style_label")

    parts = [HEADER]
    for key in sorted(found):
        entry = found[key]
        refs = entry["refs"]
        assert isinstance(refs, list)
        parts.append("#: " + " ".join(refs))
        if entry["comment"]:
            parts.append("#. " + str(entry["comment"]))
        parts.append(f'msgid "{escape(key)}"')
        parts.append('msgstr ""')
        parts.append("")
    sys.stdout.write("\n".join(parts))
    return 0


if __name__ == "__main__":
    sys.exit(main())
