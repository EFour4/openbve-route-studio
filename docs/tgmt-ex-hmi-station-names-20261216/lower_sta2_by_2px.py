"""Shift the user-edited transparent Sta2.png down by exactly 2 texture pixels.

Input is the Paint.NET-edited palette PNG saved before this final 2 px move (kept in the
latest backup). The transparent palette index (147) is preserved; each 60 px station band
is shifted down 2 px and the top 2 px are filled with the transparent index. Only the
shipped Sta2.png content position changes; the quad geometry is untouched.

Default input:  Backups\\TGMT-EX_HMI_station_names_before_down_shift_6px_20261216\\Sta2.png
Default output: the TGMT-EX cab Sta2.png.
"""

from __future__ import annotations

import argparse
from pathlib import Path

import numpy as np
from PIL import Image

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
DEFAULT_INPUT = (
    ROOT
    / "Backups"
    / "TGMT-EX_HMI_station_names_before_down_shift_6px_20261216"
    / "Sta2.png"
)
TARGET = CAB / "Sta2.png"
SHIFT_DOWN_PX = 2


def shift_down_2px(source: Path, output: Path) -> None:
    image = Image.open(source)
    if image.mode != "P":
        raise RuntimeError(f"expected the user's palette PNG (mode P), got {image.mode}")
    alpha_index = image.info["transparency"]
    indices = np.asarray(image)
    shifted = np.empty_like(indices)
    for row in range(20):
        band = indices[row * 60:(row + 1) * 60]
        out_band = np.full_like(band, alpha_index)
        out_band[SHIFT_DOWN_PX:] = band[:-SHIFT_DOWN_PX]
        shifted[row * 60:(row + 1) * 60] = out_band
    result = image.copy()
    result.putdata(shifted.ravel().tolist())
    result.save(output, "PNG", optimize=True, transparency=alpha_index,
                dpi=image.info.get("dpi"))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, default=DEFAULT_INPUT)
    parser.add_argument("--output", type=Path, default=TARGET)
    args = parser.parse_args()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    shift_down_2px(args.input, args.output)
    print(f"Wrote {args.output}")


if __name__ == "__main__":
    main()
