# Learning Proposal: Photo-Derived HMI Textures, Layer-Scoped Alignment, and Iterative Visual Verification

**Context:** TGMT-EX HMI `Next Station` station-name atlas work on 2026-12-16.  
**Related walkthrough:** [Walkthrough.md](Walkthrough.md)  
**Status:** Proposal only — the rule/skill edits below have **not** been applied automatically.

---

## 1. Reusable lessons

### A. Measure every visual layer before blaming the asset you were asked to edit

**What happened:** The first photo-derived `Sta2` row correctly preserved the photo's own proportions (`|` offset was 0.752 of row width versus 0.758 in the source photo). The visible mismatch — `|` under `a` instead of the second `t` — came from the background `Next Station:` label being too wide for the original row geometry.

**Reusable rule:** For HMI alignment complaints, measure all layers first: label glyph positions, row glyph positions and the shared quad/UV mapping. State which layer is geometrically responsible before changing anything. Do not treat “the pipe is under the wrong letter” as proof that the pipe's own row is wrong.

### B. Respect the explicitly authorised edit surface, even when another layer is the real cause

**What happened:** Condensing `Next Station:` in `TGMT.png` made the pipe line up, but the user explicitly rejected changing the background label. The accepted solution restored `TGMT.png` and edited only `Sta2`. A later pass also changed only `Sta2.png`/`Sta2.csv` to fit the original label.

**Reusable rule:** Once the user says “revert X and only edit Y”, treat X as read-only. Solve the alignment within Y's geometry/texture; record the trade-off (here: a ×1.144 larger station row) and tell the user what was changed. Do not re-edit X opportunistically.

### C. A wider row must also be made taller to avoid looking flat

**What happened:** Aligning `|` by widening Sta2 only (×1.1441 in x) put the letters under the right `t`, but the user immediately noticed the station text looked **flatter than the real photo**. Applying the same factor in y restored the photo-derived aspect ratio. The y-scale fit required keeping the top edge fixed and raising the quad height 60.00 → 68.65 px.

**Reusable rule:** Whenever width is changed as a ratio to hit an alignment target, apply the same ratio to height unless there is a measured reason not to. Re-check the row against a real-photo crop after non-uniform scaling. Also check the taller quad against adjacent separator rules and texture-band limits.

### D. Use the photographed glyphs as the source of truth, not a lookalike font

**What happened:** An Arial Bold re-typeset pass looked “close” in concept but failed on stroke width, glyph proportions and `|` placement. Directly extracting each photographed line (deskew, uniform cap/baseline normalisation, soft alpha) gave a much better match and made the station atlas acceptable.

**Reusable rule:** When real HMI photos are available and the user prefers them, extract the actual text pixels for every photographed label. Use a substitute font only when no reference exists and the user has not forbidden it; here the final atlas has **zero** font-fallback rows.

### E. Compose missing labels from supplied photographed glyphs and keep the source mapping explicit

**What happened:** There was no photo for `FAN`, `LMC` or `ETS`. The user prescribed exact source glyphs (`L` in LOW, `M` in ADM, `C` in EXC; `F` in FOT, `A` in TAP, `N` in UNI), and added `IMG_6120.JPEG` for the digit `1` (`NHUH | 1`).

**Reusable rule:**
- Keep a row-by-row source map: one row of the texture = one station label; composed rows name each letter's donor row.
- Extract glyphs from the **already-normalized** photographed rows so cap height/baseline stay consistent.
- Use only real photographed glyphs for digits too: `1` from `IMG_6120.JPEG`; `2` from KOT; `|` from TAP.
- Record kerning/gap choices (`FAN` gaps `[1,1,13,12]`; `LMC` `[1,1,15,14]`; `ETS` `[1,1]`) so they can be reproduced.

### F. For small vertical nudges, move band content — not the quad — into a separator rule

**What happened:** The uniformly scaled quad ends at canvas y 230.65 and the separator rule starts at y ≈ 232. Moving the quad itself down would eventually cover the rule or clip the row. The requested 4 px + 2 px lowerings were therefore applied to the row content inside each 60 px texture band. The quad stays fixed and the separator remains clear.

**Reusable rule:** After the quad reaches its layout constraint, translate the content inside the band. Always compute both `content bbox` and `quad bbox`; “move the text down” can mean either, and only one may be safe.

### G. Preserve user-made Paint.NET edits and transparency while applying later shifts

**What happened:** After the agent's 4 px lowering, the user converted `Sta2.png` to a palette PNG (P mode) with transparent background (transparency index 147) and made a tiny `TGMT.png` edit plus a final `ADM | 8` glyph refinement. The extra 2 px lowering had to work on that state, not on an older opaque rebuild.

**Reusable rule:**
- Before each small adjustment, hash the live files and compare with the last backup; assume the user may have edited them between turns.
- If the image is palette-transparent, shift **palette indices** per band and refill the top rows with the transparent index; do not flatten to RGB or overwrite with a regenerated opaque PNG.
- Keep the user's tiny non-target edits (here: 41 pixels in TGMT at `(725,152)–(733,162)` and the row-18 tweak); do not silently revert them when doing “only a texture shift”.

### H. Keep “reproducible by script” and “final user-edited state” as separate facts

**What happened:** `regenerate_sta2.py` can rebuild the opaque photo-derived source layer (with the total 6 px lowering), and `lower_sta2_by_2px.py` reproduces the transparent pre-row-18-tweak PNG. The final shipped `Sta2.png` additionally includes the user's final `ADM | 8` edit, so none of the scripts alone is a byte-identical source for the final file.

**Reusable rule:** Hash every state; state exactly what a regeneration script reproduces and what was manually edited afterwards. Never claim “byte-for-byte reproducible” after the user has made manual changes to the output. Preserve the exact predecessor file in a backup so the last automated step remains reproducible.

### I. Use numerical alignment evidence alongside visual previews

**What happened:** The labels looked close but were off by one glyph; a single rendered preview could not prove alignment. The accepted final state is backed by explicit geometry:

- `Next Station:` second `t`: x 998–1006, centre 1002.
- `Sta2` alpha-weighted pipe centroid: x 1001.98.
- geometry: width 336.092 px, height 68.653 px, left 875.062, top 161.998.

**Reusable rule:** For HMI alignment work, compute from the actual CSV/alpha pixels: label bbox, pipe centroid, left ink edge, quad bounds and separator clearance. Use a blue-guide crop as the human-readable check, and keep the exact numbers in the walkthrough.

---

## 2. Proposed rule additions (not yet applied)

### 2.1 `GEMINI.md` — TGMT HMI section

Suggested compact additions under the existing “TGMT HMI, TMS & Signaling Invariants”:

```markdown
- **HMI Next Station label:** Keep the original `Next Station:` background width; do not condense `TGMT.png` to chase `|` alignment unless the user explicitly requests it. Align `Sta2` geometry instead.
- **Sta2 geometry (final 2026-12-16):** `Sta2.csv` is uniformly ×1.1441: x -0.111282..-0.059690, y 0.147564..0.158015 → 336.092×68.653 px, top 161.998, bottom 230.651. `|` centroid 1001.98 sits inside the original second `t` (998–1006). Do not change one pair of coordinates without re-checking both alignment and aspect.
- **Sta2 vertical placement:** content is lowered 6 texture px (4+2) inside each 60 px band; alpha rows run 7..42 for row 0 and max 44 for row 19. To move it further, shift texture content (not the quad) until separator clearance is verified.
- **Sta2.png is user-edited transparent P-mode (index 147);** preserve P mode/alpha and any user Paint.NET edits (including the row-18 `ADM | 8` tweak) with the same care as source. Do not overwrite it with the opaque regeneration output.
- **Station names are photo-derived:** 15 photographed lines + FAN/LMC/ETS glyph compositions; `1` from `IMG_6120.JPEG`, `2` from KOT, `|` from TAP. No system font may replace photographed glyphs without user consent.
```

### 2.2 `openbve-cbtc-plugin-dev` skill — HMI texture QA checklist

Add a short HMI-asset checklist (the skill already covers plugin chain work; this extends its HMI scope):

```markdown
### Next Station atlas / HMI text QA
1. Back up live `Sta2.png`, `Sta2.csv`, `TGMT.png`, then hash them — the user may have edited between turns.
2. Verify 294×1200, 20 bands of 60 px, blank rows 13/15; ensure every populated row fits inside its band.
3. Read label glyphs and pipe centroid from actual pixels; do not trust eyeballed alignment.
4. When widening by ratio, match the vertical ratio too; re-check `|` position under the desired label glyph.
5. Check quad bounds against separator rules before moving quads; prefer in-band content shifts.
6. Preserve Paint.NET palette transparency; never flatten user-edited files.
7. Record final hash, backup path, and what each regeneration script actually reproduces.
```

### 2.3 Optional helper reference

Keep the three small tools in this folder as reference examples:

- `regenerate_sta2.py` — source reconstruction (opaque, total 6 px lowering).
- `fit_sta2_geometry.py` — uniform quad geometry from the original CSV.
- `lower_sta2_by_2px.py` — transparent band-content shift preserving palette index 147.

---

## 3. Trade-off to remember

With the original `Next Station:` label kept unchanged, it is impossible to keep all of: (a) original label width, (b) station text at strict photo-native size/aspect, (c) left-edge alignment and (d) `|` under the second `t`. The user chose **original label + Sta2-only changes**; the accepted result therefore scales the station row uniformly ×1.1441 (about 14% larger than the source-photo baseline) and relies on the original label width. Do not “improve” this later by rescaling only one axis or by compressing the label; ask first.

---

## 4. Verification evidence summary

- `Sta2.csv` hash `B946EDF0BF58AC760FEA1D09A8234E8C9FABC014EF0FF3E91EFFE85F7369FBEB`.
- Final `Sta2.png` hash `E1CBAB33255C5872671E9B7D9CFCF75B81D721C513861B93193491CB84F6BC88` (includes user's row-18 edit); predecessor after the 2 px lowering but before that edit: `C5B5CC51C4AA9A4AEE02D337CC6A7D7D7A3D9A070D86439F12C6B5582522E37D`.
- `TGMT.png` is user-edited original-label state: `F19F9DF5946253A8A3C7FB3180854C6460E448ED98F108100A6AA8B03583CA37` (41-pixel diff vs original backup at 725,152–733,162; label unaffected).
- Shape/band checks: 20 bands, 18 populated; all ink inside band; row 0 alpha rows 7–42; row 19 ends at 44; quad bottom 230.651 vs separator ~232.
- Alignment: pipe centroid x 1001.98; second `t` 998–1006.
- All backups are listed in [README.md](README.md#backups); rejected compressed-label state is preserved only in `..._before_sta2_geometry_fit_20261216` and must not be deployed.

---

## 5. `/learn` summary

1. When an HMI alignment is wrong, measure every layer before editing — the row you were asked to edit may not be the source of the offset.
2. If the user says “revert X, edit only Y”, never edit X again to make the math easier; solve within Y and state the trade-off.
3. Photo-derived glyphs beat re-typesetting; missing labels come from real photographed glyphs (and real digit sources), not a fallback font.
4. Width scaling must be paired with matching vertical scaling or the text reads as “flat”.
5. Keep the quad fixed and shift band content for small vertical nudges; verify separator clearance numerically.
6. Preserve palette transparency and user Paint.NET edits between turns; hash before every edit.
7. Don't claim a regeneration script reproduces the final file after manual user edits; preserve the exact pre-edit backup and say which hash each script produces.

---

**Applied?** No. This is a proposal for future rule/skill updates only. The accepted HMI state and scripts are complete.
