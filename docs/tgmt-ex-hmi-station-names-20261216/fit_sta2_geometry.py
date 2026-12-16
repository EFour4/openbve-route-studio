"""Scale the Sta2 quad uniformly so its "|" sits under the second t of Next Station:.

The Next Station: label in TGMT.png stays at its original width. The Sta2 quad is scaled
by x1.1441 in both axes:

  * x: 0.045092 m -> 0.051592 m; the left edge moves left by 0.000144 model units (~0.94
    canvas px), so the visible left ink edge stays at x = 882.49. The pipe centroid moves
    from x = 986.94 to 1002.00, which is the centre of the original second "t" (x 998..1006).
  * y: the top edge stays fixed at y = 0.158015 (canvas y = 162.00); the bottom edge moves
    from 0.148881 to 0.147564 (canvas 222.00 -> 230.65). Height grows 60.00 -> 68.65 px,
    preserving the glyph aspect ratio (so the text is no longer horizontally flattened).

Only the four vertex rows are rewritten; UVs, face winding and all other lines are
untouched. The bottom edge stays above the separator rule (which starts around canvas
y = 232).
"""

from __future__ import annotations

import argparse
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CAB = (
    ROOT
    / "UserData"
    / "LegacyContent"
    / "Train"
    / "MTR R-Train EMU 2023 - TGMT-EX"
    / "exterior"
    / "cab"
)
ORIGINAL = (
    ROOT
    / "Backups"
    / "TGMT-EX_HMI_station_names_before_photo_update_20261216"
    / "Sta2.csv"
)
TARGET = CAB / "Sta2.csv"

# Byte-for-byte substitutions preserve the CRLF layout and everything except the four
# AddVertex x coordinates.
REPLACEMENTS = [
    (b"AddVertex,-0.066046,0.148881", b"AddVertex,-0.059690,0.147564"),
    (b"AddVertex,-0.066046,0.158015", b"AddVertex,-0.059690,0.158015"),
    (b"AddVertex,-0.111138,0.148881", b"AddVertex,-0.111282,0.147564"),
    (b"AddVertex,-0.111138,0.158015", b"AddVertex,-0.111282,0.158015"),
]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, default=ORIGINAL,
                        help="Original Sta2.csv (default: pre-task backup)")
    parser.add_argument("--output", type=Path, default=TARGET)
    args = parser.parse_args()
    data = args.input.read_bytes()
    for old, new in REPLACEMENTS:
        if data.count(old) != 1:
            raise RuntimeError(f"expected exactly one {old!r} in {args.input}")
        data = data.replace(old, new)
    args.output.write_bytes(data)
    print(f"Wrote {args.output} ({len(data)} bytes)")


if __name__ == "__main__":
    main()
