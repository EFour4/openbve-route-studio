"""Compare the viewport benchmark images (requires Pillow and NumPy)."""
from pathlib import Path

import numpy as np
from PIL import Image


def read(name):
    path = Path(__file__).resolve().parents[1] / "target" / f"compare-{name}.png"
    with Image.open(path) as im:
        return np.asarray(im.convert("RGB"), dtype=np.float32)


def blocks(image):
    # Non-overlapping 8x8 BT.709 luma blocks, ignoring incomplete right/bottom blocks.
    luma = image @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
    rows, cols = (n // 8 for n in luma.shape)
    return luma[:8*rows, :8*cols].reshape(rows, 8, cols, 8).transpose(0, 2, 1, 3).reshape(-1, 64)


def compare(reference, sample):
    if reference.shape != sample.shape:
        raise ValueError("Reference and sample have different sizes")
    mse = np.mean((reference - sample)**2, dtype=np.float64)
    psnr = 10 * np.log10(255**2 / mse) if mse else float("inf")
    x, y = blocks(reference), blocks(sample)
    a, b = x.mean(1), y.mean(1)
    cov = ((x - a[:, None]) * (y - b[:, None])).mean(1)
    c1, c2 = (255 * 0.01)**2, (255 * 0.03)**2
    ssim = ((2*a*b+c1) * (2*cov+c2) /
            ((a*a+b*b+c1) * (x.var(1)+y.var(1)+c2)))
    return psnr, ssim.mean()


if __name__ == "__main__":
    for index, names in enumerate((("native", "fsr1", "fsr31", "dlss"),
                                   ("native-fg-mid", "fsr31-fg-mid", "dlss-fg-mid"))):
        source = read(f"reference-{index}")
        h, w, _ = source.shape
        ref = source.reshape(h//2, 2, w//2, 2, 3).mean((1, 3))
        for name in names:
            psnr, ssim = compare(ref, read(name))
            print(f"{name:16}  RGB PSNR {psnr:.2f} dB    luma SSIM {ssim:.4f}")
