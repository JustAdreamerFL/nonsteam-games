#!/usr/bin/env python3
"""Convert the repository LICENSE text into the RTF WiX shows as licence.

Usage:
  make-license-rtf.py LICENSE out.rtf
"""
from __future__ import annotations

import sys


def escape(text: str) -> str:
    out = []
    for char in text:
        if char in "\\{}":
            out.append("\\" + char)
        elif char == "\t":
            out.append("\\tab ")
        elif ord(char) < 128:
            out.append(char)
        else:
            # RTF wants signed 16-bit code points.
            code = ord(char)
            out.append("\\u%d?" % (code if code < 32768 else code - 65536))
    return "".join(out)


def main() -> int:
    if len(sys.argv) != 3:
        raise SystemExit("usage: make-license-rtf.py LICENSE out.rtf")
    source, target = sys.argv[1], sys.argv[2]
    with open(source, encoding="utf-8") as handle:
        lines = handle.read().replace("\r\n", "\n").split("\n")

    body = "\\par\n".join(escape(line) for line in lines)
    rtf = (
        "{\\rtf1\\ansi\\ansicpg1252\\deff0\\deflang1033"
        "{\\fonttbl{\\f0\\fswiss\\fcharset0 Segoe UI;}}"
        "\\viewkind4\\uc1\\pard\\f0\\fs16 " + body + "\\par\n}\n"
    )
    with open(target, "w", encoding="ascii", newline="\r\n") as handle:
        handle.write(rtf)
    print("wrote %s (%d bytes)" % (target, len(rtf)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
