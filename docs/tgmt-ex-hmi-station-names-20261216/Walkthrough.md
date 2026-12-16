# TGMT-EX Next Station Atlas — Photo-Derived Glyphs, Geometry Fit and Alignment — Walkthrough

**Date:** 2026-12-16  
**Train:** `MTR R-Train EMU 2023 - TGMT-EX`  
**Route context:** `港鐵東鐵線 MTR East Rail Line ver2024 - TGMT-EX`  
**Scope:** Train HMI only — `exterior/cab/Sta2.png`, `exterior/cab/Sta2.csv`, with final state after user Paint.NET edits. No plugin, route, `.pdn`, or `.sta` files were changed.

---

## 1. Result

`Sta2.png` is now a **294 × 1200, 20-band (60 px each)** station-name atlas built from the supplied real-cab HMI photos:

- **15 rows are photo-derived full lines**: the photographed letters, `|` and platform number are extracted as a unit — no re-typing.
- **3 rows are composed from photographed glyphs** (no fallback font): `FAN | 2`, `LMC | 1`, `ETS`.
- The station-name strip was fitted to the original, uncompressed `Next Station:` background label:
  - `|` centre is at canvas **x = 1001.98**, inside the second `t` of `Station:` (x **998–1006**, centre 1002).
  - left ink begins at canvas x ≈ **883.1**, next to the label start at x ≈ 882.
- The row was scaled uniformly (**×1.1441**) to align horizontally while preserving the photographed aspect ratio.
- The row content is now **6 texture px lower** than the unshifted layout (two steps: 4 px + 2 px), which renders as ≈ **6.87 canvas px** at the scaled quad height.
- `Sta2.png` uses the user's Paint.NET **transparent background** (palette mode P, transparency index 147).

Final files:

| File | Bytes | SHA-256 |
| --- | ---: | --- |
| `Sta2.png` | 27,556 | `E1CBAB33255C5872671E9B7D9CFCF75B81D721C513861B93193491CB84F6BC88` |
| `Sta2.csv` | 437 | `B946EDF0BF58AC760FEA1D09A8234E8C9FABC014EF0FF3E91EFFE85F7369FBEB` |
| `TGMT.png` | 315,831 | `F19F9DF5946253A8A3C7FB3180854C6460E448ED98F108100A6AA8B03583CA37` |
| `Sta2.pdn` (untouched) | 46,439 | `FCA88EA045CE286F9FDD139704C7D51A4C8DF034AA3998918CE0A363E43E5FF4` |
| `TGMT.Animated` (untouched) | 18,288 | `C2F13A15A0E18DF6BD498AE4197CF7D398833CE4CF223AEC69559CA229D71911` |

`TGMT.png` is the **user-edited original-label version**. Relative to the original pre-task backup it differs in only 41 pixels at `(725,152)–(733,162)`; both the label width and its second `t` position are unchanged. `Sta2.png` also includes a later user refinement of row 18 (`ADM | 8`).

The user's final in-game review was positive ("Good job"). The preview images in [README.md](README.md) and this folder are composites rendered from the final CSV rectangle and final assets.

---

## 2. Final layout and alignment measurements

The HMI coordinate system is the unchanged `TGMT.csv` right-hand quad:

```text
TGMT quad: x ∈ [-0.245609, 0], y ∈ [0, 0.182676]  →  1600 × 1200 canvas
x_px = (x + 0.245609) / 0.245609 * 1600
y_px = (1 - y / 0.182676) * 1200
```

`Sta2.csv` after the uniform fit:

| Property | Original | Final |
| --- | ---: | ---: |
| Left x | `-0.111138` | `-0.111282` |
| Right x | `-0.066046` | `-0.059690` |
| Bottom y | `0.148881` | `0.147564` |
| Top y | `0.158015` | `0.158015` |
| Width | 0.045092 (293.748 px) | 0.051592 (336.092 px) |
| Height | 0.009134 (60.001 px) | 0.010451 (68.653 px) |
| Quad rectangle on canvas | x 876.000–1169.749, y 161.998–222.000 | x 875.062–1211.154, y 161.998–230.651 |

Alignment facts measured from the final pixels:

- Original `Next Station:` label: visible x 882–1051 (unchanged).
- Original second `t` of `Station:`: x 998–1006 → centre **1002**.
- Final `Sta2` row 0 alpha runs: x 7–72, 74–94 (NHUH split by transparent anti-alias), **108–113 (`|`)**, 126–143 (`4`).
- Alpha-weighted `|` centroid: texture u = 111.025 → canvas **1001.98**.
- Left ink starts at texture x = 7 → canvas **883.1** (≈1.1 px inside label start x = 882).
- Vertical content (row 0 alpha bbox): y **7–42**; deepest populated band is row 19 ending at y **44**. The quad bottom is 230.651 and the separator rule starts at y ≈ 232, so the taller quad and the 6 px content shift do not cover or clip it.
- The 6 px total lowering = **+4 px** (opaque pass) and **+2 px** (transparent pass), i.e. `6 × 68.653 / 60 = 6.865 canvas px`.

The quad was widened from 293.748 to 336.092 px at the same time as its height was increased from 60.001 to 68.653 px; the x/y scale factors match (1.14414 / 1.14419), restoring the photographed glyph proportions instead of leaving a horizontally flattened row.

---

## 3. How the final atlas is built

### 3.1 Full photographed lines (15 rows)

The source JPEG is EXIF-transposed (the RAC image is a rotated phone photo), cropped to the tight station-line ROI, padded, then rotated by its glyph-baseline angle. Luminance becomes a soft alpha mask (`GaussianBlur(0.8)`, background/foreground percentiles, contrast window). Components not touching the real glyphs are removed; cap height and baseline are measured from the main connected components; the line is uniformly scaled to 29 px cap height and placed with baseline y = 31 inside its 60 px band. The photo-derived glyphs are then shifted by the final position offset.

| Row | Label | Photo | ROI (x0,y0,x1,y1) | Deskew |
| ---: | --- | --- | --- | ---: |
| 0 | `NHUH \| 4` | `IMG_6154.JPEG` | 421,436,618,499 | 0.00° |
| 1 | `MKK \| 3` | `IMG_6152.JPEG` | 542,462,708,524 | 1.83° |
| 2 | `KOT \| 2` | `IMG_6149.JPEG` | 439,695,624,758 | 0.00° |
| 3 | `TAW \| 2` | `IMG_6144.JPEG` | 424,637,634,704 | −0.94° |
| 4 | `SHT \| 3` | `IMG_6143.JPEG` | 387,527,571,594 | −1.05° |
| 5 | `FOT \| 4` | `IMG_6142.JPEG` | 400,637,583,701 | 0.35° |
| 6 | `RAC \| 2` | `0C33C6A2-9CD4-4564-82D3-8E4C99F0BDB5.JPEG` | 1220,1348,1420,1432 | −2.41° |
| 7 | `UNI \| 2` | `IMG_6140.JPEG` | 454,324,653,403 | −0.42° |
| 8 | `TAP \| 4` | `IMG_6139.JPEG` | 315,414,510,481 | 0.57° |
| 9 | `TWO \| 2` | `IMG_6138.JPEG` | 328,368,546,438 | 0.40° |
| 11 | `SHS \| 2` | `IMG_6135.JPEG` | 445,688,640,754 | 0.84° |
| 12 | `LOW \| 3-4` | `IMG_6162.JPEG` | 452,478,725,552 | 0.72° |
| 17 | `EXC \| 2` | `IMG_6156.JPEG` | 444,376,660,453 | 1.42° |
| 18 | `ADM \| 8` | `IMG_6166.JPEG` | 1204,365,1379,424 | −1.80° |
| 19 | `ADM \| AAC` | `IMG_6157.JPEG` | 368,884,724,963 | 0.56° |

Rows 13 and 15 are intentional blank bands.

### 3.2 Composed labels (3 rows)

Glyphs were cut from already-normalized photographed rows and re-laid out with small measured gaps. No system font was used for the final atlas.

| Row | Label | Glyph-source map |
| ---: | --- | --- |
| 10 | `FAN \| 2` | `F` from FOT, `A` from TAP, `N` from UNI; `|` from TAP; `2` from KOT. Placement gaps `[1, 1, 13, 12]`. |
| 14 | `LMC \| 1` | `L` from LOW, `M` from ADM \| AAC, `C` from EXC; `|` from TAP; `1` from the photographed `NHUH \| 1` row `IMG_6120.JPEG`. Placement gaps `[1, 1, 15, 14]`. |
| 16 | `ETS` | `E` from EXC, `T` from TAW, `S` from SHS. Placement gaps `[1, 1]`. |

`IMG_6120.JPEG` was used only as the source of the digit `1`; it was normalized through the same deskew/baseline pipeline (ROI `1060,278,1300,348`, −0.74°). The former temporary `1` from `1150 m` was discarded.

---

## 4. Iteration log — what was tried and why it changed

| Round | Change | Outcome |
| --- | --- | --- |
| 1 | Re-typeset all station names in Arial Bold at 40 px. | Rejected by user: width, glyph shape and `|` alignment still looked unlike the photos. |
| 2 | Extracted the first 14 photographed rows directly; filled 4 unphotographed labels with a narrow font; baseline at y 41. | Better, but user still saw the `|` under `a` of `Next Station:` and supplied RAC + glyph-composition instructions. |
| 3 | Added RAC photo; composed FAN/LMC/ETS from photographed glyphs; raised station row 10 px (baseline 41→31) to match the photo's label→name gap; added `IMG_6120` as `1` source. | Vertical spacing and glyph source fixed. |
| 4 | Tried shrinking the fixed `Next Station:` background label horizontally (×0.8757) so the existing Sta2 pipe would line up under `t`. | User explicitly asked to **revert `Next Station:` back** and only edit Sta2. Label restored byte-for-byte; approach abandoned. `fit_sta2_geometry.py` superseded this. |
| 5 | Restored original label; widened Sta2 horizontally ×1.1441 so the pipe centre moved 986.94→1002. | `|` aligned with `t`, but user said Sta2 looked **too flat** — only x scaling had been applied. |
| 6 | Applied the same ×1.1441 scale vertically; kept top edge fixed (height 60→68.653 px). | Aspect ratio restored; pipe alignment preserved. |
| 7 | Lowered content by 4 texture px, then by another 2 px (total 6). | User requested each lowering. The user then converted the atlas to a transparent palette PNG in Paint.NET and refined row 18 (`ADM \| 8`). |

The rejected compressed-label attempt remains only in backups/docs snapshots; the final `TGMT.png` is the user-edited original-label version (`F19F9D…CA37`), and the final `Sta2` alignment uses only its original label geometry.

---

## 5. User edits preserved in the final state

After the agent-produced passes, the user made three local changes which were intentionally not overwritten:

1. **Transparent background on `Sta2.png`**: converted to palette PNG (mode P), transparent index 147, opaque text pixels with their grayscale antialias levels retained. Subsequent 2 px lowering was applied by shifting palette indices per band and keeping the transparent index.
2. **Small `TGMT.png` correction**: 41 pixels at `(725,152)–(733,162)`; all label geometry remains the original width/position.
3. **Row 18 `ADM | 8` refinement**: small changes to the A/D/M glyph edges at x 7–86, y 1088–1117. Final `Sta2.png` hash `E1CBAB…F6BC88` includes this edit.

The current final `Sta2.png` was produced by:
`lower_sta2_by_2px.py` on the backup `...before_down_shift_6px_20261216\Sta2.png` (which had transparent shift-4 state), followed by the user's row-18 edit.

---

## 6. Files in this change set

| File | Role |
| --- | --- |
| `exterior/cab/Sta2.png` | Final station-name atlas (P palette, transparent, 294×1200, 27,556 bytes). |
| `exterior/cab/Sta2.csv` | Uniform geometry fit: four vertex x/y changes only. |
| `exterior/cab/TGMT.png` | User-edited original-label background; untouched by later agent passes. |
| `docs/.../README.md` | Concise current-state overview and hash table. |
| `docs/.../Walkthrough.md` | This document. |
| `docs/.../learning_proposal.md` | Reusable lessons and proposed rule/skill updates. |
| `docs/.../regenerate_sta2.py` | Source reconstruction of the photo-derived glyph layer (total 6 px lowering, opaque). |
| `docs/.../fit_sta2_geometry.py` | Reproduces `Sta2.csv` from the original backup. |
| `docs/.../lower_sta2_by_2px.py` | Reproduces the +2 px transparent-content shift from the previous transparent state. |

`Sta2.pdn` remains the old layered source and was not edited. `TGMT.Animated`, plugins, route files and source photos were not modified by this work.

---

## 7. Verification

- `Sta2.png`: 294 × 1200, mode P, transparency index 147, 20 bands, 18 populated + 2 blank. All populated bands fit inside their 60 px bands after the +2 px shift; max row bottom = y 44.
- Geometry from final `Sta2.csv`: **336.092 × 68.653 px**, top 161.998, bottom 230.651. Pipe centroid = **1001.98**; second `t` = **998–1006** (centre 1002).
- Formally, no text pixel crosses a separator; the separator rule begins around y 232, quad bottom 230.651.
- `fit_sta2_geometry.py` reproduces final `Sta2.csv` (`B946…69FBEB`) byte-for-byte from `before_photo_update_20261216\Sta2.csv`.
- `lower_sta2_by_2px.py` reproduces the pre-row-18-tweak state `C5B5…22E37D` byte-for-byte from `before_down_shift_6px_20261216\Sta2.png`; the user's final row-18 edit changes the current hash to `E1CBAB…F6BC88`.
- `regenerate_sta2.py` produces the opaque photo-derived glyph layer with the total 6 px lowering (not byte-identical to the final transparent Paint.NET file).
- Full row-by-row verification results are in the task session; previews: [photo_vs_previous_vs_new.png](photo_vs_previous_vs_new.png), [pipe_alignment_detail.png](pipe_alignment_detail.png), [atlas_all_rows.png](atlas_all_rows.png).

---

## 8. Backups

The chain of rollback points is listed in [README.md](README.md#backups). The most relevant ones:

- Original pre-task: `F:\openBVE\Backups\TGMT-EX_HMI_station_names_before_photo_update_20261216`
- Before uniform geometry: `..._before_uniform_scale_20261216`
- Before the first 4 px lowering: `..._before_down_shift_20261216`
- User transparent state before the extra 2 px: `F:\openBVE\Backups\TGMT-EX_HMI_station_names_before_down_shift_6px_20261216`
- The rejected compressed-label state (for audit only; do not deploy): `..._before_sta2_geometry_fit_20261216`

All backups contain `Sta2.png`, `Sta2.csv`, `Sta2.pdn`, `TGMT.png`, `TGMT.Animated` and (where noted) superseded docs. They are not loaded by OpenBVE.

---

## 9. Runtime notes

- The agent did not launch or kill OpenBVE; final visual assessment was user-driven in the running train.
- Preview PNGs are 1600×1200 synthetic composites built from the final CSV rectangle over the current `TGMT.png`; they are documentation, not runtime assets.
- `TGMT.png`, `Sta2.png` and `Sta2.csv` must be kept in sync. Replacing only one may re-introduce the alignment/flatness mismatch.
