# Route viewport on the RTX 5070 Ti

**For this machine, start with Vulkan, DLSS Quality and frame generation off.** Native was a little faster at Sha Tin. DLSS gave the closest match to the high-resolution reference there and the highest throughput near Lo Wu. Frame generation slowed both scenes.

## Throughput

Windows, GeForce RTX 5070 Ti 16 GB, NVIDIA 621.40, Vulkan, optimized build. East Rail CBTC southbound from Lo Wu to Admiralty, rail 0, cab view. Output was 1911 × 1236. All three upscalers used Quality at 1274 × 824.

| Mode | Lo Wu 4165 m rendered FPS | Output FPS | Sha Tin 27000 m rendered FPS | Output FPS |
|---|---:|---:|---:|---:|
| Native | 411.52 | 411.52 | 108.29 | **108.29** |
| FSR 1.0 | 399.72 | 399.72 | 106.50 | 106.50 |
| FSR 3.1 | 246.76 | 246.76 | 99.35 | 99.35 |
| DLSS SR, M requested | 492.76 | **492.76** | 101.90 | 101.90 |
| Native + FG | 69.29 | 138.58 | 43.95 | 87.91 |
| FSR 3.1 + FG | 72.43 | 144.86 | 42.93 | 85.87 |
| DLSS SR + FG | 72.34 | 144.68 | 42.09 | 84.18 |

These are **offscreen viewport rates**. The timer includes camera evaluation, scene submission, rendering and post-processing. It excludes initial loading, shader warmup, GPU readback, file I/O, UI, presentation and display refresh. The median covers three batches of 120 outputs over 18 m at 0.15 m per output. Each batch starts and ends with a GPU wait. The short runs show relative throughput on this PC. Small differences can vary between runs.

- **DLSS** uses the [NVIDIA 310.5.3 SDK](https://github.com/NVIDIA/DLSS/releases/tag/v310.5.3). The optional build sets and reads back the [DLSS 4.5 Preset M](https://www.nvidia.com/en-us/geforce/forums/geforce-graphics-cards/5/584406/nvidia-dlss-45-faq/) hint before creating Super Resolution. The driver can override it. The test cannot identify the final model inside the driver.
- **FG** uses the [FSR 3.1 optical flow and interpolation port](https://github.com/stevepryde/sp-fidelity) for every combination, including DLSS. Studio displays the midpoint between two rendered views and shows the second view on the next repaint. This adds latency. The test checks that a sampled midpoint differs from both endpoints and counts 60 rendered views and 60 generated midpoints per batch. Optical flow and interpolation cost more here than the rendering they saved. Studio handles presentation itself. NVIDIA Multi Frame Generation and vendor swapchain pacing are outside this test and are unavailable in Studio.

## Image quality at Sha Tin

The reference for each pose is a native 3822 × 2472 render averaged over 2 × 2 pixels in display space. Higher scores indicate a closer match. PSNR covers RGB channels. SSIM averages non-overlapping 8 × 8 BT.709 luma blocks, dropping incomplete edge blocks.

| Sample | Camera position (m) | PSNR (dB) | SSIM |
|---|---:|---:|---:|
| Native | 27000.00 | 29.67 | 0.9349 |
| FSR 1.0 | 27000.00 | 27.94 | 0.8991 |
| FSR 3.1 | 27000.00 | 29.30 | 0.9274 |
| DLSS SR | 27000.00 | **31.20** | **0.9540** |
| Native + FG midpoint | 27000.15 | **30.73** | **0.9441** |
| FSR 3.1 + FG midpoint | 27000.15 | 28.65 | 0.9061 |
| DLSS SR + FG midpoint | 27000.15 | 29.47 | 0.9301 |

Compare rows at the same position. The first group uses rendered frames and the second uses interpolated frames. Inspect the fences, wires and edges of poles at actual size. These stills cannot measure shimmer in motion, input latency or frame pacing.

## Reproduce on Windows

Follow the [DLSS build instructions](../README.md#graphics-settings) first. Set the route path to your own copy. The historical variable `BVE_KCR_RW` accepts a CSV as well. Choose a starting point with at least 6 m behind and 18 m ahead.

```powershell
$env:BVE_KCR_RW = 'C:\Routes\Railway\Route\EastRail-CBTC.csv'
$env:BVE_GRAPHICS_BENCH_M = '27000'
New-Item -ItemType Directory -Force target/release/deps
Copy-Item -LiteralPath "$env:DLSS_SDK/lib/Windows_x86_64/rel/nvngx_dlss.dll" -Destination target/release/deps
python tools/dlss45.py test --release --locked -p bve-editor --features dlss --lib capture_graphics -- --ignored --nocapture
python tools/viewport_quality.py
```

The scoring script requires NumPy and Pillow. Open [the comparison viewer](../tools/viewport-compare.html) locally after running the benchmark. Drag the divider, swap modes, or select **Generated midpoint** to compare with the matching reference. The viewer uses browser scaling for the reference. Each run replaces `target/compare-*.png`. Use `4165` for the Lo Wu run. Remove the benchmark variable to run the separate stationary-camera, preset switching and resize regression test with KCR East Rail v2.5.
