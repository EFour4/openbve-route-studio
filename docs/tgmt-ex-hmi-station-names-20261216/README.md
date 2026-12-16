# TGMT-EX HMI Next-Station Atlas — v7 (another 2 px lower)

**Date:** 2026-12-16  
**Train:** MTR R-Train EMU 2023 - TGMT-EX  
**Changed this pass:** [Sta2.png](../../UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/exterior/cab/Sta2.png) (transparent content shifted 2 more texture px lower)

**Deep dive:** [Walkthrough.md](Walkthrough.md) · [learning_proposal.md](learning_proposal.md)

## What changed in this pass

- The transparent, Paint.NET-edited `Sta2.png` from the previous round was kept as the base.
- Every populated 60 px band was shifted **2 texture px lower**.
- Rendered offset: **2.29 screen px** at the current quad scale (68.653 / 60 = 1.1442).
- Total lowering from the unshifted v5 layout: **6 texture px ≈ 6.87 screen px**.
- Row 0's alpha ink rows changed from y 5–40 to **y 7–42**; the deepest band (row 19) ends at y 44, so nothing is clipped and the separator clearance is unchanged.
- No geometry or horizontal position was changed: the quad stays at x 875.062–1211.154 / y 161.998–230.651, and `|` remains centred at **x 1002**, under the second `t` of `Next Station:`.
- The background transparency and palette from the previous pass were preserved (mode P, transparency index 147).
- After the 2 px move, the user refined the **row 18 `ADM | 8`** glyphs in Paint.NET. That final user edit is included in the current hashes below; all measurements on this page still apply.

![Actual photo, previous transparent state, current 2px lower state](photo_vs_previous_vs_new.png)

![Pipe alignment guide at x=1002](pipe_alignment_detail.png)

All 20 rows at 2× on the dark HMI background: [atlas_all_rows.png](atlas_all_rows.png)

## State kept from previous passes

- **`Next Station:` label**: original width, not compressed. The label region is unchanged.
  Note: the current [TGMT.png](../../UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/exterior/cab/TGMT.png) is the **user-edited** version (`F19F9D…CA37`), which differs from the original backup in only 41 pixels at `(725,152)–(733,162)`. That edit was kept intact.
- **Sta2 geometry** ([Sta2.csv](../../UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/exterior/cab/Sta2.csv)): unchanged from v5, uniformly scaled ×1.1441:
  - width 336.092 px, height 68.653 px, top 161.998, bottom 230.651;
  - current alpha left ink starts at texture x 7 → canvas x ≈ 883.1 (≈1.1 px inside the label start x 882); `|` centroid x ≈ 1002.0; original second `t` spans x 998–1006.
- **Glyph content**: 15 photo-derived rows + `FAN`/`LMC`/`ETS` composed from photographed glyphs; the `1` for LMC comes from `IMG_6120.JPEG` (`NHUH | 1`); no substitute font.
- Transparent-background edit from the user: preserved.

## Backups

| Backup | State saved |
| --- | --- |
| `F:\openBVE\Backups\TGMT-EX_HMI_station_names_before_photo_update_20261216` | original pre-task files |
| `F:\openBVE\Backups\TGMT-EX_HMI_station_names_before_photo_extraction_20261216` | first-pass Arial Bold version |
| `F:\openBVE\Backups\TGMT-EX_HMI_station_names_before_rac_alignment_fix_20261216` | photo-extraction v1 |
| `F:\openBVE\Backups\TGMT-EX_HMI_pipe_alignment_before_20261216` | v6: vertical gap fixed, original `TGMT.png` |
| `F:\openBVE\Backups\TGMT-EX_HMI_station_names_before_sta2_geometry_fit_20261216` | v7 compressed-label attempt |
| `F:\openBVE\Backups\TGMT-EX_HMI_station_names_before_uniform_scale_20261216` | width-only geometry pass |
| `F:\openBVE\Backups\TGMT-EX_HMI_station_names_before_down_shift_20261216` | 4px-lowered opaque state before user's transparency edit |
| `F:\openBVE\Backups\TGMT-EX_HMI_station_names_before_down_shift_6px_20261216` | **user-edited transparent state before this extra 2 px move** (+ previous docs) |

The last backup is the rollback point for this pass.

**Current hashes**

| File | SHA-256 |
| --- | --- |
| `Sta2.png` | `E1CBAB33255C5872671E9B7D9CFCF75B81D721C513861B93193491CB84F6BC88` (includes user's final `ADM \| 8` tweak) |
| `Sta2.csv` | `B946EDF0BF58AC760FEA1D09A8234E8C9FABC014EF0FF3E91EFFE85F7369FBEB` |
| `TGMT.png` | `F19F9DF5946253A8A3C7FB3180854C6460E448ED98F108100A6AA8B03583CA37` (user-edited, untouched) |
| `Sta2.pdn` | `FCA88EA045CE286F9FDD139704C7D51A4C8DF034AA3998918CE0A363E43E5FF4` (untouched) |
| `TGMT.Animated` | `C2F13A15A0E18DF6BD498AE4197CF7D398833CE4CF223AEC69559CA229D71911` (untouched) |

Only `Sta2.png` changed in this pass. `Sta2.csv`, `TGMT.png`, `Sta2.pdn`, `TGMT.Animated`, source photos and route files are unchanged.

## Row sources

| Row | Label | Source |
| ---: | --- | --- |
| 0 | `NHUH \| 4` | `IMG_6154.JPEG` |
| 1 | `MKK \| 3` | `IMG_6152.JPEG` |
| 2 | `KOT \| 2` | `IMG_6149.JPEG` |
| 3 | `TAW \| 2` | `IMG_6144.JPEG` |
| 4 | `SHT \| 3` | `IMG_6143.JPEG` |
| 5 | `FOT \| 4` | `IMG_6142.JPEG` |
| 6 | `RAC \| 2` | `0C33C6A2-9CD4-4564-82D3-8E4C99F0BDB5.JPEG` |
| 7 | `UNI \| 2` | `IMG_6140.JPEG` |
| 8 | `TAP \| 4` | `IMG_6139.JPEG` |
| 9 | `TWO \| 2` | `IMG_6138.JPEG` |
| 10 | `FAN \| 2` | `F` FOT + `A` TAP + `N` UNI; `\|` TAP; `2` KOT |
| 11 | `SHS \| 2` | `IMG_6135.JPEG` |
| 12 | `LOW \| 3-4` | `IMG_6162.JPEG` |
| 13 | blank | intentional |
| 14 | `LMC \| 1` | `L` LOW + `M` ADM \| AAC + `C` EXC; `\|` TAP; `1` IMG_6120 (`NHUH \| 1`) |
| 15 | blank | intentional |
| 16 | `ETS` | `E` EXC + `T` TAW + `S` SHS |
| 17 | `EXC \| 2` | `IMG_6156.JPEG` |
| 18 | `ADM \| 8` | `IMG_6166.JPEG` |
| 19 | `ADM \| AAC` | `IMG_6157.JPEG` |

## Verification

- `Sta2.png`: PNG palette (P), **294 × 1200 px**, 27,556 bytes, transparency index 147; 20 bands; all ink inside its band; equal +2 px shift in every populated band.
- `Sta2.csv` geometry unchanged (336.092 × 68.653 px); pipe centroid from the actual transparent alpha is x **1001.98**; original second `t` is x 998–1006 (centre 1002).
- `TGMT.png` untouched this pass; label alignment intact.
- `lower_sta2_by_2px.py` applied to the backup `...before_down_shift_6px_20261216\\Sta2.png` reproduces the 2px-shifted state **before** the user's final `ADM | 8` refinement (`C5B5CC51…22E37D`); the current final file has hash `E1CBAB33…F6BC88`.
- `fit_sta2_geometry.py` still reproduces `Sta2.csv` byte-for-byte from the original backup CSV.
- `regenerate_sta2.py` rebuilds the opaque photo-derived source layer with the total 6 px lowering (before the user's Paint.NET transparency conversion); it is a source-reconstruction script, not a byte-identical copy of the shipped transparent PNG.

Preview composites use the CSV geometry (x 875.06–1211.15, y 162.00–230.65) over the current `TGMT.png`:

- [NHUH | 4](hmi_preview_NHUH.png), [RAC | 2](hmi_preview_RAC.png), [FAN | 2](hmi_preview_FAN.png)
- [LMC | 1](hmi_preview_LMC.png), [ETS](hmi_preview_ETS.png), [LOW | 3-4](hmi_preview_LOW.png)
- [EXC | 2](hmi_preview_EXC.png), [ADM | 8](hmi_preview_ADM_8.png), [ADM | AAC](hmi_preview_ADM_AAC.png)

## Reproduce

```powershell
# Reproduce the 2px-shifted state before the user's final ADM | 8 tweak (starts from the
# backup of the user's Paint.NET-edited file):
python .\docs\tgmt-ex-hmi-station-names-20261216\lower_sta2_by_2px.py --output .\Sta2_test.png

# Uniform geometry (unchanged from v5; starts from original backup CSV):
python .\docs\tgmt-ex-hmi-station-names-20261216\fit_sta2_geometry.py --output .\Sta2_test.csv

# Photo-derived opaque source layer with the total 6 px lowering:
python .\docs\tgmt-ex-hmi-station-names-20261216\regenerate_sta2.py --output .\Sta2_opaque_test.png
```
