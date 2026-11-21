#!/usr/bin/env python3
"""Build an ICNS file from Glyphdex's supplied square PNG icon exports.

iconutil rejects the current iconset because it contains noncanonical sizes.
ICNS supports PNG chunks directly, so assemble the standard macOS size entries
from the checked-in brand exports without resampling or changing the artwork.
"""

from __future__ import annotations

import struct
import sys
from pathlib import Path


def main() -> int:
    if len(sys.argv) != 3:
        print("usage: png-to-icns.py <iconset-dir> <output.icns>", file=sys.stderr)
        return 2

    source = Path(sys.argv[1])
    output = Path(sys.argv[2])
    entries = [
        (b"icp4", "icon_16x16.png"),
        (b"icp5", "icon_32x32.png"),
        (b"icp6", "icon_64x64.png"),
        (b"ic07", "icon_128x128.png"),
        (b"ic08", "icon_256x256.png"),
        (b"ic09", "icon_512x512.png"),
        (b"ic10", "icon_1024x1024.png"),
    ]
    chunks: list[bytes] = []
    for kind, name in entries:
        data = (source / name).read_bytes()
        if not data.startswith(b"\x89PNG\r\n\x1a\n"):
            raise ValueError(f"{source / name} is not a PNG")
        chunks.append(kind + struct.pack(">I", len(data) + 8) + data)

    body = b"".join(chunks)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
