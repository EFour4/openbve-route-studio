"""Rebuild the TGMT-EX Next Station atlas (Sta2.png) from the supplied HMI photos.

15 photographed labels (including the added RAC photo) are extracted as real glyphs,
deskewed, normalised to a common cap height/baseline, and rendered into 60 px bands.
The three remaining labels are composed from photographed glyphs (not a substitute font):

  * FAN | 2 = F from FOT, A from TAP, N from UNI, plus | and 2 taken from photographed
              rows (| from TAP, 2 from KOT)
  * LMC | 1 = L from LOW, M from ADM | AAC, C from EXC, plus | from TAP and the digit
              1 from the photographed NHUH | 1 row (IMG_6120.JPEG)
  * ETS     = E from EXC, T from TAW, S from SHS

The 20-row layout follows the existing HMI contract:
  * 294 x 1200 RGB PNG, 20 rows x 60 px.
  * TGMT.Animated selects a row with TextureShiftYFunction = 0.05 * pluginstate[45].
  * Rows 13 and 15 are intentional blank states.
  * The row was anchored 10 px higher than the previous photo-extraction pass so the gap
    below "Next Station:" matched the real cab photos; the photographed proportions
    (including the vertical extent and spacing of "|") are retained.
  * Finally, the content of every populated row is shifted 6 px down inside its 60 px band
    (the quad geometry then scales that to ~6.9 screen px). This is the total lowering
    requested in two steps (4 px + 2 px). The shipped final PNG additionally has the user's
    Paint.NET transparent-background conversion; this script builds the opaque source layer.
"""

from __future__ import annotations

import argparse
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter, ImageOps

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
PHOTO_DIR = CAB / "sample" / "HMI"
TARGET = CAB / "Sta2.png"

WIDTH, ROW_HEIGHT = 294, 60
BACKGROUND = (25, 25, 25)
TEXT = (242, 245, 248)
TARGET_CAP = 29.0
TARGET_BASELINE = 31.0
LEFT = 7
SHIFT_DOWN_PX = 6

# panel[45] -> 60 px row. Empty strings are intentional blank states.
STATIONS = [
    "NHUH | 4",   # 0
    "MKK | 3",    # 1
    "KOT | 2",    # 2
    "TAW | 2",    # 3
    "SHT | 3",    # 4
    "FOT | 4",    # 5
    "RAC | 2",    # 6  (new 0C33...JPEG photo)
    "UNI | 2",    # 7
    "TAP | 4",    # 8
    "TWO | 2",    # 9
    "FAN | 2",    # 10 (composed from FOT F + TAP A + UNI N)
    "SHS | 2",    # 11
    "LOW | 3-4",  # 12
    "",           # 13 blank
    "LMC | 1",    # 14 (composed from LOW L + ADM M + EXC C)
    "",           # 15 blank
    "ETS",        # 16 (composed from EXC E + TAW T + SHS S)
    "EXC | 2",    # 17
    "ADM | 8",    # 18
    "ADM | AAC",  # 19
]

# source photo, panel[45] row, string, ROI (x0,y0,x1,y1), baseline skew in degrees.
# ROI coordinates were chosen from connected-component bounds, excluding the Next Station
# label and the separator rule. Skew was measured from the photographed glyph baselines.
PHOTO_SPECS = [
    ("IMG_6135.JPEG", 11, "SHS | 2",   (445, 688, 640, 754),  0.84),
    ("IMG_6138.JPEG",  9, "TWO | 2",   (328, 368, 546, 438),  0.40),
    ("IMG_6139.JPEG",  8, "TAP | 4",   (315, 414, 510, 481),  0.57),
    ("IMG_6140.JPEG",  7, "UNI | 2",   (454, 324, 653, 403), -0.42),
    ("IMG_6142.JPEG",  5, "FOT | 4",   (400, 637, 583, 701),  0.35),
    ("IMG_6143.JPEG",  4, "SHT | 3",   (387, 527, 571, 594), -1.05),
    ("IMG_6144.JPEG",  3, "TAW | 2",   (424, 637, 634, 704), -0.94),
    ("IMG_6149.JPEG",  2, "KOT | 2",   (439, 695, 624, 758),  0.00),
    ("IMG_6152.JPEG",  1, "MKK | 3",   (542, 462, 708, 524),  1.83),
    ("IMG_6154.JPEG",  0, "NHUH | 4",  (421, 436, 618, 499),  0.00),
    ("IMG_6156.JPEG", 17, "EXC | 2",   (444, 376, 660, 453),  1.42),
    ("IMG_6157.JPEG", 19, "ADM | AAC", (368, 884, 724, 963),  0.56),
    ("IMG_6162.JPEG", 12, "LOW | 3-4", (452, 478, 725, 552),  0.72),
    ("IMG_6166.JPEG", 18, "ADM | 8",   (1204, 365, 1379, 424), -1.80),
    ("0C33C6A2-9CD4-4564-82D3-8E4C99F0BDB5.JPEG", 6, "RAC | 2",
     (1220, 1348, 1420, 1432), -2.41),
]


def connected_components(mask: np.ndarray, min_area: int = 8) -> list[dict]:
    """8-connected components; return area and integer bbox (right/bottom exclusive)."""
    h, w = mask.shape
    seen = np.zeros_like(mask, dtype=bool)
    comps: list[dict] = []
    for yy in range(h):
        for xx in range(w):
            if not mask[yy, xx] or seen[yy, xx]:
                continue
            stack = [(yy, xx)]
            seen[yy, xx] = True
            pts = []
            while stack:
                y, x = stack.pop()
                pts.append((y, x))
                for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1),
                               (1, 1), (1, -1), (-1, 1), (-1, -1)):
                    ny, nx = y + dy, x + dx
                    if 0 <= ny < h and 0 <= nx < w and mask[ny, nx] and not seen[ny, nx]:
                        seen[ny, nx] = True
                        stack.append((ny, nx))
            if len(pts) >= min_area:
                ys = [p[0] for p in pts]
                xs = [p[1] for p in pts]
                comps.append(dict(area=len(pts), l=min(xs), t=min(ys),
                                  r=max(xs) + 1, b=max(ys) + 1))
    return sorted(comps, key=lambda c: c["l"])


def group_components(cs: list[dict]) -> list[dict]:
    """Join detached pieces of one glyph (e.g. a glare-broken digit) by x proximity."""
    groups: list[dict] = []
    for c in cs:
        if groups and c["l"] <= groups[-1]["r"] + 2:
            g = groups[-1]
            g["r"] = max(g["r"], c["r"])
            g["t"] = min(g["t"], c["t"])
            g["b"] = max(g["b"], c["b"])
        else:
            groups.append(dict(c))
    return groups


def analyze_alpha(alpha: np.ndarray, threshold: float = 0.5):
    """Find cap height, baseline and solid components of the photo-derived text mask."""
    solid = alpha > threshold
    cs = [c for c in connected_components(solid, 8) if c["area"] >= 20]
    groups = group_components(cs)
    heights = sorted(g["b"] - g["t"] for g in groups)
    median_h = heights[len(heights) // 2]
    pipe = [g for g in groups
            if (g["b"] - g["t"]) > median_h * 1.12 and (g["r"] - g["l"]) < median_h * 0.6]
    no_pipe = [g for g in groups if g not in pipe]
    full = [g for g in no_pipe if g["b"] - g["t"] > median_h * 0.75]
    cap = float(np.median([g["b"] - g["t"] for g in full]))
    base = float(np.median([g["b"] for g in full]))
    return cap, base, cs


def make_photo_row(filename: str, text: str, roi: tuple[int, int, int, int],
                   angle: float) -> Image.Image:
    """Extract one photographed Next-Station line and rasterise it into a 294x60 row."""
    crop = ImageOps.exif_transpose(Image.open(PHOTO_DIR / filename)).convert("L").crop(roi)
    arr = np.asarray(crop)
    bg_med = float(np.median(arr))
    pad = 20
    padded = np.pad(arr, ((pad, pad), (pad, pad)), mode="constant", constant_values=bg_med)
    rotated = Image.fromarray(padded).rotate(
        angle, resample=Image.Resampling.BICUBIC, expand=True, fillcolor=int(bg_med)
    )
    gray = np.asarray(rotated).astype(np.float32)

    # Luminance -> soft alpha. Mild blur suppresses JPEG grain while preserving the
    # photographed glyph edges; the contrast window removes the dark dashboard glass.
    bg = float(np.median(gray))
    fg = float(np.percentile(gray, 99.5))
    blurred = np.asarray(rotated.filter(ImageFilter.GaussianBlur(0.8))).astype(np.float32)
    alpha = np.clip((blurred - bg) / (fg - bg), 0.0, 1.0)
    alpha = np.clip((alpha - 0.30) / 0.55, 0.0, 1.0)

    # Remove faint reflections/noise outside the connected solid glyphs.
    raw = gray > 160
    rawcs = [c for c in connected_components(raw, 10) if c["area"] >= 30]
    guard = np.zeros_like(raw, dtype=bool)
    for c in rawcs:
        guard[c["t"]:c["b"], c["l"]:c["r"]] = True
    guard = np.asarray(
        Image.fromarray(guard.astype(np.uint8) * 255).filter(ImageFilter.MaxFilter(5))
    ) > 0
    alpha = np.where(guard, alpha, 0.0)

    cap, baseline, solid_comps = analyze_alpha(alpha, 0.5)
    ys, xs = np.where(alpha > 0.12)
    l, t, r, b = int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1
    core_l = min(c["l"] for c in solid_comps)

    scale = TARGET_CAP / cap
    tw = max(1, round((r - l) * scale))
    th = max(1, round((b - t) * scale))
    ink = Image.fromarray(np.clip(alpha[t:b, l:r] * 255, 0, 255).astype(np.uint8))
    ink = ink.resize((tw, th), Image.Resampling.LANCZOS)
    a = np.asarray(ink).astype(np.float32) / 255.0

    x0 = round(LEFT - (core_l - l) * scale)
    y0 = round(TARGET_BASELINE - (baseline - t) * scale)
    row = np.zeros((ROW_HEIGHT, WIDTH, 3), dtype=np.float32)
    row[:] = BACKGROUND
    yy0, yy1 = max(0, y0), min(ROW_HEIGHT, y0 + th)
    xx0, xx1 = max(0, x0), min(WIDTH, x0 + tw)
    sub = a[yy0 - y0:yy1 - y0, xx0 - x0:xx1 - x0]
    row[yy0:yy1, xx0:xx1] = BACKGROUND + sub[..., None] * (
        np.array(TEXT, np.float32) - np.array(BACKGROUND, np.float32)
    )
    return Image.fromarray(np.clip(row + 0.5, 0, 255).astype(np.uint8))


def row_alpha(img: Image.Image) -> np.ndarray:
    """Recover the alpha mask from an atlas row composited on the known background."""
    a = np.asarray(img.convert("L")).astype(np.float32)
    return np.clip((a - 25.0) / 217.0, 0, 1)


def take_glyph(img: Image.Image, xlo: float, xhi: float):
    """Extract one connected glyph from a photo-derived row, aligned to its own baseline."""
    al = row_alpha(img)
    cs = [c for c in connected_components(al > 0.4, 8) if c["area"] >= 15]
    cand = [c for c in cs if xlo <= (c["l"] + c["r"]) / 2 <= xhi]
    if len(cand) != 1:
        raise RuntimeError(f"expected one glyph in x[{xlo},{xhi}], got {cand}; all={cs}")
    c = cand[0]
    return al[c["t"]:c["b"], c["l"]:c["r"]], c["t"], c["l"], c["r"], c["b"]


def compose_from_glyphs(items, gaps: list[int]) -> Image.Image:
    """Paste source-photo glyph patches on the baseline; gaps are in final pixels."""
    al = np.zeros((ROW_HEIGHT, WIDTH), dtype=np.float32)
    x = LEFT
    for i, (patch, y0, _, _, _) in enumerate(items):
        h, w = patch.shape
        al[y0:y0 + h, x:x + w] = np.maximum(al[y0:y0 + h, x:x + w], patch)
        x += w
        if i < len(gaps):
            x += gaps[i]
    arr = BACKGROUND + al[..., None] * (
        np.array(TEXT, np.float32) - np.array(BACKGROUND, np.float32)
    )
    return Image.fromarray(np.clip(arr + 0.5, 0, 255).astype(np.uint8))


def build_atlas() -> Image.Image:
    rows: dict[int, Image.Image] = {}
    for filename, idx, text, roi, angle in PHOTO_SPECS:
        rows[idx] = make_photo_row(filename, text, roi, angle)

    # Photographed glyph sources (x ranges target the solid connected component).
    F = take_glyph(rows[5], 10, 22)      # FOT: F
    A = take_glyph(rows[8], 36, 48)      # TAP: A
    N = take_glyph(rows[7], 33, 45)      # UNI: N
    L = take_glyph(rows[12], 10, 20)     # LOW: L
    M = take_glyph(rows[19], 67, 79)     # ADM | AAC: M
    C = take_glyph(rows[17], 59, 70)     # EXC: C
    E = take_glyph(rows[17], 12, 23)     # EXC: E
    T = take_glyph(rows[3], 14, 26)      # TAW: T
    S = take_glyph(rows[11], 12, 23)     # SHS: S
    PIPE = take_glyph(rows[8], 89, 95)   # TAP: |
    TWO = take_glyph(rows[2], 112, 128)  # KOT: 2
    digit_row = make_photo_row("IMG_6120.JPEG", "NHUH | 1", (1060, 278, 1300, 348), -0.74)
    ONE = take_glyph(digit_row, 130, 150)  # photographed digit 1 in NHUH | 1

    rows[10] = compose_from_glyphs([F, A, N, PIPE, TWO], [1, 1, 13, 12])
    rows[14] = compose_from_glyphs([L, M, C, PIPE, ONE], [1, 1, 15, 14])
    rows[16] = compose_from_glyphs([E, T, S], [1, 1])

    # Final position tweak: 4 px lower inside each texture band.
    for idx, row in list(rows.items()):
        band = np.asarray(row).copy()
        shifted = np.empty_like(band)
        shifted[...] = BACKGROUND
        shifted[SHIFT_DOWN_PX:] = band[:-SHIFT_DOWN_PX]
        rows[idx] = Image.fromarray(shifted)

    atlas = Image.new("RGB", (WIDTH, ROW_HEIGHT * len(STATIONS)), BACKGROUND)
    for idx, row in rows.items():
        atlas.paste(row, (0, idx * ROW_HEIGHT))
    return atlas


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=TARGET,
                        help="Output path (default: the TGMT-EX cab Sta2.png). Back it up first!")
    args = parser.parse_args()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    atlas = build_atlas()
    atlas.save(args.output, "PNG", optimize=True, dpi=(96, 96))
    print(f"Wrote {args.output} ({atlas.width}x{atlas.height})")


if __name__ == "__main__":
    main()
