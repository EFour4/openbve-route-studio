# TGMT-EX Signal-Hold, RM-R Recovery, Passed-Signal, EBPB Train-Loop, and EBPB-Preselect RM-to-CM Upgrade Fixes — Walkthrough

**Date:** 2026-12-16  
**Train:** `MTR R-Train EMU 2023 - TGMT-EX`  
**Route context:** `港鐵東鐵線 MTR East Rail Line ver2024 - TGMT-EX`  
**Scope:** TGMT-EX plugin source and runtime DLLs only. No route files, train definitions, textures, or original `.bak` files were changed.

---

## 1. Result

Six reported CBTC/HMI defects were fixed across incremental rounds:

1. A station-exit fixed signal showed **Blue** while the train was still approaching the platform. It now holds **Danger/Red** during the approach and until onward MA is released.
2. After an overshoot, an **RM-R** setback, a DOE door cycle, and selecting **AM**, the current mode stayed RM instead of upgrading to **CM**. It now upgrades through the same safety-gated path as RM-F.
3. After passing a CTC signal, the signal stayed **Blue** behind the train. It now returns to **Danger** once the leading axle is more than 3 m clear.
4. Pressing **EBPB in RM-F/RM-R** raised ATP EB Reason 8 (`panel[69] = 1`) as well as the electrical loop. While the current mode remains **RM**, EBPB now drives **only the Train EB electrical loop** (`panel[244] = 1`, Brake 9, Power 0) and leaves ATP EB/UI clear.
5. While EBPB is held in RM, **AM/CM preselection and ACK remain available**. ACK upgrades current mode RM→CM immediately. Once the mode is CM while EBPB is still held, normal CTC EBPB handling raises **ATP EB Reason 8 instantly** in the same transition. (An intermediate test build briefly rejected preselection during EBPB; that was reverted because it is not the desired behavior.)
6. A valid AM/CM preselection in RM did not take current mode out of RM until doors closed and onward MA existed. RM→CM is a **mode selection, not a movement-authority grant**: it now succeeds even with doors open and even before departure MA is granted (e.g. Lo Wu before 10:33:07), while ATO Start and train movement supervision still separately enforce MA and doors closed.

Final isolated verification:

| Suite | Passed | Failed |
| --- | ---: | ---: |
| Targeted signaling / station-exit / passed-signal | 16 | 0 |
| Targeted RM-R setback → AM preselection → CM, including doors-open upgrade | 18 | 0 |
| Targeted EBPB + AM/CM preselection + ACK + RM→CM + instant ATP EB transition | 24 | 0 |
| Targeted EBPB in CM: ATP EB Reason 8 retained | 6 | 0 |
| Targeted RM→CM at Lo Wu before onward MA exists (EBPB off and EBPB held) | 12 | 0 |
| Full existing bridge/native-chain regression | 69 | 0 |

---

## 2. Problem 1 — Station-exit signal Blue during platform approach

### Symptom

While the train was approaching a platform and doors were still closed, the fixed signal at the station exit was already Blue even though the service stopping target was the platform.

### Root cause

TGMT2's platform EOA extends beyond the stopping mark by the +65 m platform overlap, and the rolling WCU horizon extends still farther. In the WCU's CTC branch, the earlier condition

```csharp
if (hasCbtcMa && sPos <= grantedEoaLocM + 1.0) -> Blue
```

therefore included the station-exit fixed signal. The existing station-hold flag (`panel[233]`) only became active after stopping at the berth, and was not used by the CTC branch while approaching.

### Fix

- TGMT2 now computes a physical station-exit hold state in [tgmt2.cpp:1613](<file:///F:/openBVE/UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/plugin/decompiled/reconstructed_src/tgmt2.cpp#L1613>):
  - active while approaching the current stop target,
  - active while stopped at the berth before onward MA release,
  - active at terminus stops.
- TGMT2 exports the held stopping target as **`panel[250]`** in [tgmt2.cpp:2611](<file:///F:/openBVE/UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/plugin/decompiled/reconstructed_src/tgmt2.cpp#L2611>). `0` means no hold.
- [TGMTNetBridge.cs:767](<file:///F:/openBVE/UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/plugin/decompiled/reconstructed_src/TGMTNetBridge.cs#L767>) forwards the anchor to `UpdateSectionAspects`.
- The WCU in [PluginMain.cs:402](<file:///F:/openBVE/UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/plugin/decompiled/reconstructed_src/tgmt_cbtc_ex_src/WCU/PluginMain.cs#L402>) finds the first eligible fixed signal at or beyond that stopping anchor and holds it Red. Buffer sections and distant signals are ignored.
- The hold applies only in the **CTC branch**; conventional fixed-block RM aspect logic is unchanged.
- Once onward MA is released, `panel[250]` clears and the station-exit signal becomes Blue under normal CTC authority.

Observed result at Sheung Shui in the isolated harness:

- loc 7600 m, moving 30 km/h, valid MA, `panel[233] = 0`, `panel[250] = 7915`: exit signal **Red (0)**.
- stopped at 7915 m before release: exit signal **Red (0)**.
- after dwell release and onward MA to 9390 m: exit signal **Blue (4)**.

---

## 3. Problem 2 — RM-R did not auto-upgrade to CM after AM preselection

### Reported sequence

Overrun the stopping point → stop → switch from CM to RM-R → reverse back into the stopping window → follow DOE to open doors → preselect AM → current mode remains RM (and, with doors open, stayed RM until they closed).

### Root cause

The explicit `<ACK>` preselection path already handled both RM-F (`g_obcuMode == 2`) and RM-R (`g_obcuMode == 4`). The automatic recovery condition, however, was limited to:

```cpp
bool wantAutoCmAfterRecovery = (g_obcuMode == 2) && ...
```

It therefore could never trigger from RM-R, even though the subsequent upgrade block already accepted both modes.

### Fix

In [tgmt2.cpp:1555](<file:///F:/openBVE/UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/plugin/decompiled/reconstructed_src/tgmt2.cpp#L1555>):

```cpp
bool wantAutoCmAfterRecovery = (g_obcuMode == 2 || g_obcuMode == 4)
                            && (g_preselectMode == 0 || g_preselectMode == 1)
                            && !g_delocalized && g_sieved && g_radioAvailable
                            && !g_downgradedByRmBtn;
```

The upgrade remains gated through `canUpgradeToCm` and the surrounding guard by: valid localised CBTC state, TVS sieved, radio available, no restriction, no RM enforcement, and no permanent rollback/RM-R lockout.

**Door-state refinement (final):** `g_doorClosed` was removed from `canUpgradeToCm`. It was wrongly blocking routine RM→CM entry while stopped at a platform with doors open. Coded Manual is valid with doors open; **ATO Start remains separately gated by `g_doorClosed`/DOE in `allowAtoStart`**. EBPB is also not an upgrade blocker: if EBPB is held when ACK upgrades RM→CM, the now-CTC EBPB logic immediately raises ATP EB Reason 8.

**Onward-MA refinement (final):** `hasObcuMaAvailable` was also removed from `canUpgradeToCm`. In the latest Lo Wu run, `panel[243]=0` and `panel[245]=0` before the 10:33:07 departure authority time; ACK stored AM preselection (`pre=0`) but kept `mode=2`, so no upgrade and no ATP EB occurred even while EBPB was held. Entering CM is a mode selection independent of onward MA. ATO Start still requires MA and closed doors via `allowAtoStart`, and CTC speed/EOA supervision continues to use the real MA values. At Lo Wu pre-departure, ACK now gives `p70=1` with `p243=0`/`p245=0`; if EBPB is held, `p69=1` and Reason 8 appear in the same transition.

### Reproduction covered by the test

- Stop 3 m beyond the 7915 m stopping point → CM.
- Select RM-R on the HMI and confirm with ACK.
- Set MSS to REV, set back to 7915 m → DOE and green dock appear.
- With doors open and EBPB inactive, choose **AM** and ACK:
  - current mode becomes **CM (`panel[70] = 1`)** immediately, even though doors remain open,
  - preselection remains AM (`panel[71] = 0`), no ATP EB (`panel[69] = 0`).
- Before the door-state refinement, current mode stayed `4` while doors were open and only upgraded after `DoorClose`.
- Before the onward-MA refinement, the same ACK at Lo Wu before departure authority stayed at `mode=2`/`pre=0` with `ma=0` until MA was granted.

---

## 4. Problem 3 — Passed CTC signal stayed Blue

### Symptom reported after the first deployment

A station-exit signal stayed Blue after the train passed it; the signal should be Danger behind the train.

### Root cause

The CTC branch contained a blanket rule near the top of the section loop:

```csharp
if (sPos < playerFrontAxleM - 30.0) {
    // every passed signal was forced to the CTC Blue aspect
    ApplySectionAspectNoFalseSpad(sec, passedBlueIdx);
    continue;
}
```

That rule was added to avoid a false SPAD while crossing a proceed signal, but it never released the signal afterward. As a result, every passed CTC signal remained Blue for the rest of the run.

### Fix

In [PluginMain.cs:441](<file:///F:/openBVE/UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/plugin/decompiled/reconstructed_src/tgmt_cbtc_ex_src/WCU/PluginMain.cs#L441>), the CTC branch now mirrors the 3 m clearing margin already proven in the conventional fixed-block branch:

```csharp
if (playerFrontAxleM > sPos + 3.0) {
    int passedRedIdx = FindAspectIndex(sec.Aspects, 0, 0);
    ApplySectionAspectNoFalseSpad(sec, passedRedIdx);
    continue;
}
```

`ApplySectionAspectNoFalseSpad` sets the passed signal to the Red/Danger aspect, `Speed = 0.0`, and removes `SignallerPermission`.

### SPAD-safe clearing window

The signal deliberately remains Blue:

- at exact front-axle crossing,
- and while the leading axle is up to 3 m beyond the signal.

It becomes Red once `playerFrontAxleM > sPos + 3.0`. This prevents the signal from dropping Red while OpenBVE is still resolving the crossing, which would otherwise create a false SPAD at normal speed.

Targeted diagnostics at the transition:

```text
loc=8002.2  frontAxle=7998.35  signal=7995.0  aspect=0  speed=0  signaller=False
```

---

## 5. Problem 4 — EBPB triggered ATP EB in RM mode

### Symptom

While driving in **RM-F**, pressing the cab console EBPB lit the ATP HMI EB badge/variable window, showed the Emergency Brake Reason list with "Emergency push button", and latched ATP EB. The screenshot/log showed `mode=2`, `eb=0x100` (`EB_EBPB`), `p69=1`, and the ATP EB active banner.

### Required behavior

While current mode is **RM-F/RM-R**, the EBPB should not create an ATP EB reason. It should act only as a direct Train EB electrical-loop button: `panel[244] = 1`, `Brake = 9`, `Power = 0`, with the EBPB lamp `panel[78]` active.

**Preselection while EBPB is held is allowed:** Insert cycles through AM/CM and ACK confirms it. The upgrade is not blocked by EBPB. On ACK, current mode becomes CM; because EBPB is still pressed and the mode is now CTC, the next per-frame EBPB check raises ATP EB Reason 8 **immediately** and couples it one-way into the Train EB loop. After that, releasing EBPB leaves ATP EB latched through the 3 s cooldown until ACK clears it.

In AM/CM entered without EBPB, the existing behavior remains: pressing EBPB raises ATP EB Reason 8 and couples to the Train EB loop.

### Fix

All changes are in [tgmt2.cpp](<file:///F:/openBVE/UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/plugin/decompiled/reconstructed_src/tgmt2.cpp>):

- `toggleEbpb()` only sets `g_ebReasons |= EB_EBPB` when `g_obcuMode != 2 && != 4` ([tgmt2.cpp:440](<file:///F:/openBVE/UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/plugin/decompiled/reconstructed_src/tgmt2.cpp#L440>)).
- The per-frame EBPB reason latch has the same RM-mode guard ([tgmt2.cpp:1811](<file:///F:/openBVE/UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/plugin/decompiled/reconstructed_src/tgmt2.cpp#L1811>)).
- Train-loop energisation now includes the physical EBPB state: `g_tbcEbLoopLatched || g_ebReasons != EB_NONE || g_ebpbPressed` ([tgmt2.cpp:2446](<file:///F:/openBVE/UserData/LegacyContent/Train/MTR%20R-Train%20EMU%202023%20-%20TGMT-EX/plugin/decompiled/reconstructed_src/tgmt2.cpp#L2446>)).
- `canUpgradeToCm` does **not** check `g_ebpbPressed`; `cycleHmiPreselection()` and the ACK-confirm branch do not reject AM/CM while EBPB is held; and pressing EBPB does not clear a pending popup. This permits ACK to upgrade RM→CM while EBPB is still down.
- When that upgrade occurs, the per-frame EBPB rule sees the new CTC mode (`g_obcuMode == 1`) and sets `EB_EBPB` in the same Elapse. `panel[69]`, `panel[72..74]`, TX banner and `panel[244]` therefore activate immediately.
- `allowAtoStart` still retains `!g_ebpbPressed` as an additional guard; with the raised ATP EB it is already refused by `g_ebReasons`.
- With localised CBTC, TVS sieving and radio valid, RM→CM works regardless of passenger doors or whether onward MA has been granted. ATO Start still waits for doors closed **and** valid MA.

### Verified separation

In RM-F at 6.1 km/h with EBPB pressed:

```text
p70=2 (RM-F)  p78=1  p69=0  p66=0  p72/p73/p74=0/0/0
p244=1  Brake=9  Power=0
```

Before any upgrade, EBPB in RM-F remains loop-only (`p78=1`, `p244=1`, Brake 9, Power 0, `p69=0`).

While stopped in RM-F with EBPB still active, three Insert taps reach **CM preselection** (`p65=2`), then ACK produces:

```text
p65=0  p70=1 (CM)  p71=1 (CM preselected)  p69=1  reasons=8,0,0
p78=1  p66=1  p244=1  Brake=9  Power=0
```

The AM preselection path is also verified while EBPB is held: four Insert taps reach pending AM (`p65=3`), and ACK gives `p70=1`, `p71=0` (AM preselected), `p69=1` with Reason 8.

At Lo Wu pre-departure, with EBPB held and CM pending while `p243=0` and `p245=0`, ACK gives `p70=1`, `p71=1`, `p69=1`, Reason 8 and `p244=1`; ATP EB appears instantly even though no onward MA exists yet. With EBPB off, the same pre-MA preselection/ACK upgrades to CM with `p69=0`.

In CM after that upgrade, releasing EBPB deliberately leaves ATP EB latched through the 3 s cooldown:

```text
after release: p78=0  p69=1  p70=1  p244=1
after 3s + ACK: p69=0  p70=1  p71=1  p244=0  Brake=8
```

In CM with EBPB pressed directly, the pre-existing behavior is preserved:

```text
p70=1  p78=1  p69=1  p66=1  reasons=8,0,0  p244=1  Brake=9  Power=0
```

---

## 6. Files changed

| File | Change |
| --- | --- |
| `plugin/decompiled/reconstructed_src/tgmt2.cpp` | Station-exit hold state + `panel[250]` export; RM-R included in automatic CM recovery; loop-only EBPB while in RM; AM/CM preselection + ACK allowed while EBPB held, upgrading to CM and instantly raising ATP EB once CTC; `g_doorClosed` and onward-MA availability removed from `canUpgradeToCm` while both remain enforced in ATO Start |
| `plugin/decompiled/reconstructed_src/tgmt_shared.h` | Documented `panel[250]` |
| `plugin/decompiled/reconstructed_src/TGMTNetBridge.cs` | Forward `panel[250]` station-exit anchor to the WCU |
| `plugin/decompiled/reconstructed_src/tgmt_cbtc_ex_src/WCU/PluginMain.cs` | Station-exit CTC hold; passed CTC signals return to Danger after 3 m |
| `plugin/tgmt2.dll` | Rebuilt 32-bit native TGMT2 |
| `plugin/TGMTNetBridge.dll` | Rebuilt .NET 4.8 bridge including the updated WCU code |

`tgmt.dll`, `kcrwr_seltrac.dll`, `TGMTWin32Host.exe`, route files, and all original `.bak` files were left unchanged from the state before these fixes.

---

## 7. Verification

### Targeted harness

A dedicated 32-bit/native-host + .NET bridge harness exercised the real `TGMTNetBridge.dll` → `TGMTWin32Host.exe` → `DetailManager.dll` chain with mock route sections/trains.

- Test A: station-exit hold, dwell release, passed-signal clearing, SPAD-safe boundary — **16/16 passed**.
- Test B: overshoot → RM-R setback → DOE → AM preselection → CM upgrade while doors remain open — **18/18 passed**.
- Test C: RM-F at 6.1 km/h → EBPB pressed → loop-only, no ATP EB; at standstill three Insert taps reach pending CM and ACK immediately upgrades RM-F → CM and raises ATP EB Reason 8 with EBPB still held; returning to RM-F and repeating with pending AM likewise upgrades and raises Reason 8; post-upgrade EBPB release keeps ATP EB latched through cooldown and ACK clears it — **24/24 passed**.
- Test D: CM → EBPB pressed → ATP EB Reason 8/TX retained and one-way coupling to Train EB loop — **6/6 passed**.
- Test E: Lo Wu pre-departure (`p243=0`, `p245=0`) → RM→CM on preselection/ACK with EBPB off (no ATP EB), and with EBPB held → immediate CM + ATP EB Reason 8 — **12/12 passed**.

### Full regression

The existing end-to-end harness was rerun after updating one expectation that encoded the old station-exit behavior (it previously expected the station exit Blue during approach). Final result: **69/69 passed, 0 failed**.

It covers: plugin load, TBC mode transitions, AM anti-collision/auto-follow, locomotive ATO docking, CM 100 m gate, Rust config hot-reload, TSR hold/tail clearance, fixed-block multi-aspect signals, SPAD immunity, merged TML/EAL signal and facing-point mapping.

### Build details

- Native: MSVC 32-bit x86, `/std:c++17 /O2 /EHsc /MT /LD`.
- Managed bridge: Roslyn, .NET Framework 4.8-compatible `IRuntime`, `x86` host chain.
- Verification ran from scratch paths under `C:\Users\Alan\AppData\Local\Temp\tgmt_ex_signal_mode_fix`, not in the live `plugin` directory.
- The final tests used the same staged binaries that were deployed.
- The first EBPB deployment attempt was blocked by the running `OpenBve.exe`/`TGMTWin32Host.exe` file lock; no process was killed and the live DLL stayed unchanged until the user closed OpenBVE, after which deployment succeeded and matched the staged SHA-256.

---

## 8. Backup and deployment

### Pre-change backups (full plugin trees, 71 files each)

- Before round 1: [TGMT-EX_plugin_before_signal_mode_fix_20261216](<file:///F:/openBVE/Backups/TGMT-EX_plugin_before_signal_mode_fix_20261216>)
- Before round 2: [TGMT-EX_plugin_before_passed_signal_fix_20261216](<file:///F:/openBVE/Backups/TGMT-EX_plugin_before_passed_signal_fix_20261216>)
- Before round 3 (EBPB): [TGMT-EX_plugin_before_ebpb_rm_fix_20261216](<file:///F:/openBVE/Backups/TGMT-EX_plugin_before_ebpb_rm_fix_20261216>)
- Before round 4 (EBPB + preselection interlock): [TGMT-EX_plugin_before_ebpb_preselect_fix_20261216](<file:///F:/openBVE/Backups/TGMT-EX_plugin_before_ebpb_preselect_fix_20261216>)
- Before round 5 (final EBPB preselection / RM→CM / instant ATP EB behavior): [TGMT-EX_plugin_before_ebpb_deferred_preselect_20261216](<file:///F:/openBVE/Backups/TGMT-EX_plugin_before_ebpb_deferred_preselect_20261216>)
- Before round 6 (remove onward-MA gate from RM→CM mode selection): [TGMT-EX_plugin_before_rm_cm_no_ma_fix_20261216](<file:///F:/openBVE/Backups/TGMT-EX_plugin_before_rm_cm_no_ma_fix_20261216>)

The round-6 snapshot is the full plugin tree immediately before removing the onward-MA gate; the round-5 snapshot is immediately before the preselection/upgrade behavior change.

Original `tgmt.dll.bak`, `tgmt2.dll.bak`, `TGMTNetBridge.dll.bak`, and `kcrwr_seltrac.dll.bak` were verified untouched.

### Final deployed fingerprints

| Runtime file | Bytes | SHA-256 |
| --- | ---: | --- |
| `plugin/tgmt2.dll` | 177664 | `5485487EDFBB1FD620005F664AF2644F6A5550F4E28ED4CA81B44B7F352F9551` |
| `plugin/TGMTNetBridge.dll` | 41984 | `C2D656F0D1A7271D2A534F4801D86412AEB967F74A49B0F31C5878F93C512854` |

### Runtime notes

- Restart / reload the scenario so OpenBVE loads the new `TGMTNetBridge.dll` and `tgmt2.dll`.
- No live OpenBVE process was killed or modified during deployment.
- The interactive visual result in OpenBVE was not launched by the agent; validation was by isolated chain harness plus the user's reported runtime log/image used to reproduce the defects.

---

## 9. Related follow-up (same date) — HMI Next Station atlas

After these plugin fixes, a separate train-asset pass rebuilt the HMI `Next Station` station-name atlas from the real cab photos (`Sta2.png` / `Sta2.csv`), restored the original `Next Station:` label, and fitted the station row geometry/position. It did not change plugin source, DLLs, route files, or any behaviour documented above.

See the dedicated [HMI Next Station atlas Walkthrough](../tgmt-ex-hmi-station-names-20261216/Walkthrough.md), [learning proposal](../tgmt-ex-hmi-station-names-20261216/learning_proposal.md), and [current-state README](../tgmt-ex-hmi-station-names-20261216/README.md).
