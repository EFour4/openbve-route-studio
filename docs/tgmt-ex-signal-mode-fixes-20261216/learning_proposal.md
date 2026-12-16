# Learning Proposal: CTC Signal Holds, Recovery-Mode Parity, Passed-Signal Cleanup, EBPB Loop Isolation & RM-to-CM Upgrade

**Context:** OpenBVE MTR R-Train `TGMT-EX` CBTC bridge/native plugin debugging on 2026-12-16.  
**Status:** Proposal only — the rule/skill edits below have not been applied automatically.

---

## 1. Reusable lessons

### A. Signal protection must be anchored to the physical stopping target, not the EOA horizon

**What happened:** CTC Blue was granted for any section whose position was inside `grantedEoaLocM`. The platform stop has a +65 m overlap, so the station-exit signal fell inside the EOA and went Blue during approach. The existing station-hold signal was too late (only after the berth was latched) and unused by the CTC branch.

**Reusable rule:** For CTC platform protection, export an explicit station-exit hold anchor from the authoritative OBCU stopping target. The WCU must choose the first eligible fixed signal beyond that anchor and hold it Danger while approaching and until onward MA is released. Do not try to infer this from the EOA, horizon, or the global station hold flag alone.

**Why:** The EOA intentionally extends past the stopping mark for safety overlap. Any “inside EOA = proceed” rule will leak that overlap into the wrong signal aspect.

### B. Manual and automatic mode-upgrade paths must accept the same source modes

**What happened:** `handleAckPress` explicitly upgraded both RM-F (`g_obcuMode == 2`) and RM-R (`4`), but `wantAutoCmAfterRecovery` checked only `== 2`. Selecting AM during an open-door RM-R stop worked, but recovery silently never ran.

**Reusable rule:** Whenever a mode-selection switch handles `{RM-F, RM-R}`, audit the delayed/automatic paths for the same set. Keep safety predicates in one shared gate (`canUpgradeToCm`) rather than duplicating them across entry points.

### C. Never force a passed signal to a proceed aspect permanently

**What happened:** To suppress SPAD during axle crossing, the CTC branch assigned every section with `sPos < playerFrontAxleM - 30` to the Blue aspect and `continue`d. That kept all passed signals Blue indefinitely, instead of returning them to Danger after clearance.

**Reusable rule:** Keep a proceed aspect through the actual crossing and a proven short clearing margin, then apply the Danger aspect with `Speed = 0` and `SignallerPermission = false`. The already-tested fixed-block margin is **3 m beyond the leading axle**.

### D. Test at legal approach speeds to avoid accidental EB mode changes

**What happened:** Early synthetic runs manually set 55–60 km/h close to the platform. That correctly triggered ATP Speed EB, which silently downgraded AM to CM and made mode-selection/preselection assertions fail for the wrong reason.

**Reusable rule:** Driving simulations must respect the same yellow/red speed curves the real train obeys. If a test needs a clean mode-selection state, clear any ATP EB at standstill with ACK or reduce test speed rather than disabling supervision logic.

### E. A regression suite may encode the old bug as expected behavior

**What happened:** One old assertion required the station-exit signal to be Blue while the player was still approaching. After implementing the new requirement it failed. The other 68 checks passed unchanged.

**Reusable rule:** When product behavior deliberately changes, update the specific obsolete expectation and state it explicitly in the walkthrough. Do not “fix” production code to keep a stale assertion green.

### F. EBPB has different braking-domain meaning in CTC and RM modes

**What happened:** `toggleEbpb()` always set `g_ebReasons |= EB_EBPB`. In RM-F/RM-R that raised the ATP EB badge, reason list and TX banner, even though the required behavior was only the direct Train EB electrical loop. The screenshot/log showed `mode=2`, `eb=0x100`, `p69=1`.

**Reusable rule:** In **AM/CM**, EBPB remains ATP EB Reason 8 and couples one-way to the electrical loop. In **RM-F/RM-R**, EBPB must not add `EB_EBPB` or any ATP EB output; it must energise only `panel[244]`/Brake 9/Power 0 while `panel[78]` shows the physical button. Include `g_ebpbPressed` directly in the train-loop OR term. Releasing it at standstill clears the loop without ACK.

**Coupled transition rule:** Do **not** block HMI preselection, ACK confirmation, or `canUpgradeToCm` merely because `g_ebpbPressed` is true in RM. A loop-only EBPB in RM does not set `g_ebReasons`, so the HMI should remain usable normally: Insert cycles to AM/CM, ACK stores `g_preselectMode`, and with localisation/sieving/radio valid the RM→CM upgrade proceeds — onward MA is not required for the mode selection. Immediately after that transition the mode is **CM**, so the per-frame EBPB rule (guarded only by current-mode-is-RM) sets `EB_EBPB` in the same Elapse — raising ATP EB Reason 8, TX banner and ATP EB UI instantly. This is the intended behavior when EBPB is still held during preselection.

**Release behavior after upgrade:** Once the transition has made current mode CM, releasing EBPB leaves ATP EB Reason 8 latched through the 3 s cooldown until ACK clears it. Do not clear ATP EB just because the physical EBPB was released after a CTC upgrade. `allowAtoStart` may retain `!g_ebpbPressed` as a secondary guard, though the active ATP EB already blocks it.

### G. Distinguish TX area states when testing EBPB

**What happened:** After ACK mode confirmation, `panel[66]` was `9` ("ACK successful") for 2.5 seconds. Treating any non-zero `panel[66]` as an EB banner produced a false test failure.

**Reusable rule:** For the EBPB test, wait for `panel[66]` to return to `0` after mode ACK before pressing EBPB, or assert specifically against EB banner states `1`/`2`. The ATP EB path is verified by `panel[69]`, reason slots `panel[72..74]`, and the TX banner; the train loop is verified separately by `panel[244] == 1`, `Brake=9`, and `Power=0`.

### H. RM→CM is a mode selection, not a movement-authority grant

**What happened twice:** First, an AM/CM preselection in RM with doors open stayed in RM until all doors closed, because `canUpgradeToCm()` included `g_doorClosed`. Later, at Lo Wu before the 10:33:07 departure time, mode stayed `2` with `pre=0`, `p243=0`, `p245=0` even with EBPB held; ACK stored preselection but could not upgrade because `canUpgradeToCm()` still required `hasObcuMaAvailable`. Since no upgrade occurred, the expected instant ATP EB after upgrade never fired.

**Reusable rule:** Coded Manual is valid at a platform with doors open and before onward MA is granted. `canUpgradeToCm()` should require only the localisation/communications guards (seen CTC beacon, not delocalised, TVS sieved, radio available), no AM restriction, and no RM enforcement (with permanent lockout checked by callers) — **not** `g_doorClosed`, **not** `!g_ebpbPressed`, and **not** `hasObcuMaAvailable`. Keep doors-closed and valid-MA checks in `allowAtoStart()` so ATO launch remains fully gated. On ACK, current RM-F/RM-R becomes CM immediately even with doors open, before MA exists, and/or with EBPB held; if EBPB is held, the CTC EBPB path raises ATP EB Reason 8 immediately after the upgrade.

**Harness detail:** In RM modes `panel[245]` (CTC EOA) is normally `0` because `atpEoaLocM` is only populated for CTC. An RM→CM upgrade can now succeed with `p243=0` and `p245=0`; assert `p70=1` directly rather than waiting for MA or polling `panel[245]`. After the upgrade, if there is still no MA, `p245` may remain zero while the mode is correctly CM/EB.

---

## 2. Proposed workspace rule additions

Target: [GEMINI.md](<file:///F:/openBVE/GEMINI.md>) — append under a new `## CTC Signal Aspect & Mode Recovery Invariants` section.

```md
## CTC Signal Aspect & Mode Recovery Invariants

- **Station-Exit Fixed Signal Hold:** Under CTC, a fixed signal at or beyond the active
  station stopping target must stay Danger/Red throughout the platform approach and while
  stopped at the berth before MA release. The +65 m platform EOA overlap must never turn
  that signal Blue early. TGMT2 exports the held stop anchor as `panel[250]`; the bridge
  forwards it to the WCU; the WCU holds the first eligible fixed signal after that anchor.
- **Passed CTC Signal Cleanup:** A signal behind the train must not remain Blue forever.
  Keep the proceed aspect through the front-axle crossing and the 3 m SPAD-safe clearing
  window, then apply the Danger aspect with `Speed = 0.0` and `SignallerPermission = false`.
- **RM-F / RM-R Parity:** Manual and automatic mode-recovery paths must handle both
  RM-F (`g_obcuMode == 2`) and RM-R (`4`). With AM/CM preselected and localisation/sieving/
  radio valid, the current mode must upgrade to CM using the shared `canUpgradeToCm` gate —
  **even if passenger doors are open, onward MA has not been granted yet, and EBPB is
  still held**. Do not put `g_doorClosed`, `hasObcuMaAvailable`, or `g_ebpbPressed` in
  the mode-upgrade gate; keep doors-closed and MA checks in `allowAtoStart()`.
- **Station Hold vs EOA:** The station-exit hold is derived from `g_stopTargetM`/physical
  berth state, not from `grantedEoaLocM` or the time-based scheduled proceed timestamp.
- **EBPB Domain Separation:** In RM-F/RM-R, EBPB (`g_ebpbPressed`, `panel[78]`) must not
  add `EB_EBPB` or any ATP EB reason/UI **while current mode remains RM**. It energises
  only the Train EB electrical loop (`panel[244] = 1`, `Brake = 9`, `Power = 0`).
  HMI AM/CM preselection and ACK must still work while EBPB is pressed in RM. Do not put
  `g_ebpbPressed` in `cycleHmiPreselection`, ACK-confirm, or `canUpgradeToCm`. If ACK
  upgrades RM→CM while EBPB is still held, the now-CTC per-frame EBPB rule must raise
  `EB_EBPB` immediately (same Elapse): `panel[69] = 1`, Reason 8, TX banner, loop active.
  After such an upgrade, release of EBPB leaves ATP EB latched until the 3 s cooldown + ACK.
```

---

## 3. Proposed update to `openbve-cbtc-plugin-dev`

Target: [SKILL.md](<file:///F:/openBVE/.agents/skills/openbve-cbtc-plugin-dev/SKILL.md>) and its [panel-beacon-map.md](<file:///F:/openBVE/.agents/skills/openbve-cbtc-plugin-dev/references/panel-beacon-map.md>).

### Add to `panel[]` map

```md
| `panel[250]` | `TGMT2` | Station-exit CTC hold anchor (station stop target in metres while approaching/at berth before MA release; `0` = none) |
```

### Add to skill workflow: signal/mode regression checklist

Before deploying a CTC/HMI change, verify:

1. **Station exit** — with valid MA approaching a platform, the exit signal is Danger while `panel[250]` equals the stop anchor; it becomes Blue only after dwell release/onward MA.
2. **Passed signal** — at exact axle crossing and up to +3 m, the signal stays Blue; beyond +3 m it is Danger (`Speed = 0`).
3. **Fixed-block separation** — RM-F/RM-R conventional signal behavior is unchanged.
4. **RM-R recovery** — after overshoot, confirm RM-R, confirm AM preselection with doors open. Current mode must become `panel[70] = 1` (CM), `panel[71] = 0` (AM preselected) **before DOOR_CLOSE**, even if `panel[243] = 0`/`panel[245] = 0` (no onward MA yet). ATO must still not engage while doors are open or MA is unavailable.
5. **Safety gates** — localization, sieving, radio, no restriction, no permanent lockout, and no RM enforcement block upgrade when false. Door-closed, valid MA, and EBPB-held are **not** RM→CM mode-entry gates (they remain ATO-start/interlock gates). Also test the Lo Wu pre-departure case: ACK with `p243=0`, `p245=0` must still change `p70` to `1`; with EBPB held, `p69=1` and Reason 8 must appear immediately.
6. **EBPB while still RM** — press EBPB at speed: `panel[78] = 1`, `panel[244] = 1`, Brake 9, Power 0, but `panel[69] = 0`, reasons `72..74 = 0`, and no EB TX state. At standstill with EBPB still on, Insert taps + ACK must reach pending AM/CM (`panel[65]`), ACK must upgrade `panel[70]` to `1`, preserve `panel[71]` as `1` for CM or `0` for AM, and immediately set `panel[69] = 1` with Reason 8 and `panel[244] = 1`. Release EBPB after that upgrade: ATP EB stays latched; after 3 s + ACK, `panel[69] = 0`, `panel[244] = 0`, current mode stays CM.
7. **EBPB in CM/AM remains unchanged** — pressing EBPB must still set `panel[69] = 1`, Reason 8 in `panel[72..74]`, TX banner, and the electrical loop.

### Add to harness pitfalls

- Do not drive synthetic approaches above the current yellow/red curve; an unexpected ATP EB downgrades AM → CM and can make mode-selection tests look like UI failures.
- After stopping at a platform, berth/DOE release can occur between adjacent `Elapse` calls depending on the test clock; inspect immediate post-stop state before waiting.
- When a previous test awaited “exit signal turns Blue during approach,” update that single obsolete assertion and document it in the test report.
- Acknowledge mode selection can leave `panel[66] = 9` ("ACK successful") for 2.5 s; wait for it to expire before asserting `panel[66] == 0` for an EBPB-only Train EB test.
- Avoid a blanket `panel[66] != 0` EB assertion; `panel[66]` is a multi-purpose TX slot with preselect/ACK/timeout states.
- In RM modes `panel[245]` (CTC EOA) is normally zero; RM→CM can and should upgrade with `p243=0` and `p245=0` (e.g. Lo Wu before the scheduled proceed time). Do not poll `panel[243]`/`panel[245]` as a prerequisite for the mode transition.

### Suggested helper function contract

Keep the WCU API explicit rather than deriving the hold from EOA inside the WCU:

```text
UpdateSectionAspects(selfLocM, obcuLevel, radioAvailable, hasCbtcMa,
                     grantedEoaLocM, stationRouteHeld, stationExitHoldLocM)
```

`stationExitHoldLocM` is the OBCU-exported station stop target while a hold is active. The WCU locates the first non-buffer, non-distant fixed signal at/after that position and forces Danger only for that section while the train has not yet passed it.

---

## 4. Verification evidence to retain

- Targeted signal test: **16/16 passed** (exit hold, release to Blue, exact crossing Blue, inside 3 m Blue, after 3 m Red with Speed 0).
- Targeted RM-R recovery, including doors-open RM→CM upgrade: **18/18 passed**.
- Targeted EBPB in RM-F: loop-only before upgrade, AM and CM preselection + ACK accepted while EBPB held, immediate RM→CM upgrade, instant ATP EB after upgrade, and post-upgrade release/ACK lifecycle: **24/24 passed**.
- Targeted EBPB in CM ATP EB Reason 8 retained: **6/6 passed**.
- Targeted Lo Wu pre-departure RM→CM before onward MA exists (`p243=0`, `p245=0`), both with EBPB off and with EBPB held (immediate ATP EB Reason 8): **12/12 passed**.
- Full bridge/native-chain regression: **69/69 passed**.
- Pre-change plugin backups:
  - `Backups\TGMT-EX_plugin_before_signal_mode_fix_20261216`
  - `Backups\TGMT-EX_plugin_before_passed_signal_fix_20261216`
  - `Backups\TGMT-EX_plugin_before_ebpb_rm_fix_20261216`
  - `Backups\TGMT-EX_plugin_before_ebpb_preselect_fix_20261216`
  - `Backups\TGMT-EX_plugin_before_ebpb_deferred_preselect_20261216`
  - `Backups\TGMT-EX_plugin_before_rm_cm_no_ma_fix_20261216`
- Final deployed hashes are recorded in [Walkthrough.md](./Walkthrough.md).

---

## 5. `/learn` summary

This session produced seven durable rules for OpenBVE MTR CBTC work:

1. **Station exit starts held** — the physical stopping target, not the EOA overlap, controls whether the station-exit signal may turn Blue.
2. **RM-R is not an afterthought** — every automatic recovery path must include both RM-F and RM-R, gated by the same canonical upgrade predicate.
3. **Passed signals go Red** — keep only a short 3 m axle-clearing grace period, never permanent Blue.
4. **Test legal speed and update only stale expectations** — synthetic overspeed creates false mode failures; one legacy assertion may encode the old behavior.
5. **EBPB domain follows the current mode, including mid-Elapse upgrade** — while current mode is RM it is loop-only and no ATP EB UI; HMI preselection/ACK and RM→CM upgrade must remain available even while EBPB is held. If ACK upgrades RM→CM with EBPB still held, same-frame CTC EBPB logic raises ATP EB Reason 8 instantly. Releasing EBPB after that leaves ATP EB latched through cooldown + ACK.
6. **Doors and onward MA gate ATO launch/authority, not CM mode entry** — RM→CM preselection/ACK upgrades current mode even with doors open, before MA is granted (`p243=0`, `p245=0`), and with EBPB held; keep those checks in `allowAtoStart`/supervision, not `canUpgradeToCm`.
7. **Verify the actual upgrade happened before expecting ATP EB** — with EBPB held in RM and no MA, an ACK that only stores preselection leaves `p70=2, p69=0`; the fix is to allow the mode selection, then the same-frame CTC EBPB logic raises Reason 8. Check `p70` and `p69` together.

---

## 6. Related follow-up (same date) — HMI Next Station atlas

A separate HMI asset pass produced additional reusable rules for photo-derived textures, layer-scoped alignment, uniform aspect scaling, in-band vertical nudges and preserving user-edited Paint.NET transparency:

- [HMI Next Station atlas — learning proposal](../tgmt-ex-hmi-station-names-20261216/learning_proposal.md)
- [HMI Next Station atlas — Walkthrough](../tgmt-ex-hmi-station-names-20261216/Walkthrough.md)
