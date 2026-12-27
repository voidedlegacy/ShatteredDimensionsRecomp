# Wave 2 · HealthManager rewrite spec

**Start with Step 2A: replace 0x3054ADD8, 0x3054AE4C, 0x3054AE70 and 0x3054AF48 in Rust.** They call no engine code. Step 2B needs one new bridge feature first: calling guest functions from Rust.

| Step | Functions | Nature |
|---|---|---|
| 2A | 5 HealthBar methods: 4 new, 1 done in Wave 1 | Arithmetic on one 0x24-byte object, plus one read-only guard |
| 2B | 8 stateful HealthManager functions | Global state, engine APIs, messages |
| Stay recompiled | 10 lifecycle functions | Constructors, destructors, static init |
| Unused | 22 out-of-line copies | No static reference. Useful as offline oracles |

All 45 functions from 0x3054ADA8 to 0x3054E9B0 are in GameLogic.sprx, lifted unit G010.

## Conventions

- Addresses are guest addresses. All multibyte values are big-endian.
- Intervals are half-open. `[4,8)` is relative to incoming r3, `S+` to the state at 0x30A95F70, `r1±` to the incoming stack pointer.
- `low32(x)` is the low 32 bits. Integer arithmetic on fields wraps at 32 bits. Bar addresses wrap at 32 bits too.
- `f32(x)` rounds a double to single precision. `u2f(x)` is `f32(double(x))` for an unsigned 32-bit x.
- `trunc(x)` converts to a signed 64-bit integer toward zero, saturating. **NaN gives 0x8000000000000000**, so its low word is 0. Rust's `as i64` gives 0 for NaN: the low word agrees, but the register and stack copies do not.
- `fma(a,c,b)` is a·c+b, fused in double precision and then rounded to single. That is two roundings, on purpose.
- NaN rules follow `rust/shattered_core/src/float.rs`: the first NaN operand wins, quieted. That file has no `add` yet. Step 2A needs one.
- CR7 holds one of LT, GT, EQ or unordered. XER.SO is copied into the lowest CR7 bit after an integer compare. It is not copied after a float compare, where that bit means unordered.

Evidence labels: **verified** means read from the code and matched by a test run (see [Evidence](#evidence)). **Inferred** means the access is certain and the meaning is proposed.

## Data

### HealthBar, size 0x24

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x00 | vtable | ptr | 0x30A34E08. Two slots, both destructors. No method here reads it |
| +0x04 | limit | u32 | Current maximum |
| +0x08 | upgraded_limit | u32 | Maximum with every health upgrade |
| +0x0C | current | u32 | Current value |
| +0x10 | drain_per_second | u32 | Used only by Drain |
| +0x14 | regen_per_second | u32 | Used only by Update |
| +0x18 | time_since_damage | f32 | Seconds. Reset by Subtract and refill |
| +0x1C | regen_delay | f32 | Seconds before regeneration starts |
| +0x20 | regen_fraction | f32 | Remainder carried between frames |

Do not assume `current <= limit` on entry. Add accepts malformed values and only Update corrects them.

The bar type is shared. AcceleratedVisionManager, BaseSpiderSense and SMUltimate call the same methods on their own bars, so Step 2A changes them too.

### HealthManagerState, 0x30A95F70, size 0x94

This is a static object, all zero in the image. The next object starts at +0x94. **Keep it in guest memory at this address.** Other classes read and write it directly.

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x00 | bar_count | u32 | 1 in every observed run |
| +0x04 | bars[0] | HealthBar | Hero health. There is room for exactly one bar |
| +0x28 | config | HealthConfig | 7 words, below |
| +0x44 | regen_base_current | u32 | Regeneration after upgrades |
| +0x48 | regen_boost | u8 | 1 multiplies regeneration by boost_multiplier |
| +0x49 | | 3 bytes | Never touched |
| +0x4C | active_bar | u32 | 0 in every observed run |
| +0x50 | overdrive_available | u8 | Set by 0x3ED, cleared by 0x3EE. HealthManager never reads it |
| +0x51 | | 3 bytes | Never touched |
| +0x54 | overdrive_pool | HealthBar | limit +0x58, current +0x60, drain +0x64, regen +0x68 |
| +0x78 | handle | u32 | Copy of HealthManagerHandle 0x30A2AF48 |
| +0x7C | low_health_effect | u8 | Used only by unused code |
| +0x7D | overdrive_active | u8 | |
| +0x7E | | 2 bytes | Never touched |
| +0x80 | overdrive_time | f32 | Seconds in the current overdrive, in hero time |
| +0x84 | overdrive_min_time | f32 | 0 until message 0x3F5 |
| +0x88 | overdrive_hold | u8 | **The per-frame drain runs only while this is 0** |
| +0x89 | | 3 bytes | Never touched |
| +0x8C | regen_applied | u32 | Last value written to every bar's regen_per_second |
| +0x90 | overdrive_total_time | f32 | Adds up while not frozen. Passed to 0x30829338 |

HealthConfig at S+0x28:

| State offset | Field | Type | Usual value |
|---|---|---|---|
| +0x28 | record_size | u32 | 0x1C |
| +0x2C | regen_base | u32 | 8 |
| +0x30 | regen_base_upgraded | u32 | 10 |
| +0x34 | critical_regen_multiplier | f32 | 40.0 |
| +0x38 | critical_threshold | f32 | 0.15 |
| +0x3C | regen_delay | f32 | 3.0 |
| +0x40 | boost_multiplier | f32 | 1.0 |

Usual values come from port traces. Read them from memory, never hard-code them.

Invariants the code depends on:

1. `active_bar < bar_count`.
2. `bar_count >= 1` before a refill (messages 0x23B4D9CB and 0x75A343C0). With 0, active_bar becomes 0xFFFFFFFF and the original then loops about 4 billion times.
3. The loops support several bars, but bars[1] would overlap config at +0x28. Implement the loops generally over guest memory. Do not model a separate array.

Initial values: static init writes only the two bar vtable pointers. OnInit sets the count and limits. State1_Enter sets delay and regeneration. `current` stays 0 until message 0xCFEFCB4D, 0x75A343C0 or 0x23B4D9CB arrives.

### HealthManager instance, size 0x40

| Offset | Field | Type |
|---|---|---|
| +0x00 | vtable, 0x30A34E18 | ptr |
| +0x04 | handle | u32 |
| +0x10 | state_count | u32 |
| +0x14 | requested_state | u32 |
| +0x18 | current_state | u16 |
| +0x3D | critical_health | u8 |

Step 2B touches only +0x3D. Everything else belongs to the base class.

### Other globals

| Address | Name | Use |
|---|---|---|
| 0x30A15E9C | HealthConfigPrefabId | u32, 0xFFFFFFFF when unset |
| 0x30A24E5C | HudWidgetCount | u32 |
| 0x30AA0404 | HudWidgetTable | ptr. Widget 11's handle is the u32 at table+0x764 |
| 0x30AB9584 | UpgradeCounts | {u32 owned, u32 total} at 8·id. Health is id 1 (+0x08, +0x0C), regeneration id 3 (+0x18, +0x1C) |
| 0x30A2AF54 | HeroHandle | u32, 0xFFFFFFFF when unset |
| 0x30A24E50 | BaseCutsceneManagerHandle | u32 |
| 0x30A15E20 | ReminderManagerHandle | u32 |
| 0x30A2595C | level or mode ID, compared with 3 (inferred) | u32 |
| 0x30AAFD14 | DamageTakenTotal | u32, wrapping |
| 0x30A2AF3C, 0x30AAFD30, 0x30AB00AC | saved health and two saved counters (last two inferred) | u32, set to 0xFFFFFFFF by a health upgrade |
| 0x30A998CC | freeze list (inferred name) | Entries of 8 bytes, flags u32 at 0x30A998D4 + 8·i, count at 0x30A999D0 |

The freeze list is part of the object at 0x30A997B8. That address is the object itself, not a pointer to it.

### Who else uses the state

| State | Direct readers and writers outside HealthManager |
|---|---|
| +0x04, +0x08, +0x4C | BaseHeroSM_OnMessage (GetCurrentHealthBar 0xA1D83625), BaseHeroSM_V34, SMUltimate_VDC, Tutorial040SMNControl_State5_Update, Osborn040 and Osborn060 TransitionControl_OnMessage |
| +0x04 | HUDHealth_V58 |
| +0x54 | HUDHealth_V58, HUDOverdriveMode_V58, 0x305B3410, and SMUltimate_V34, which writes through SetCurrent |
| +0x7D | BaseActor_V68, BaseCombatEnemy_State66_Update, LightningGhoul_OnMessage, LightningZombie_OnMessage, DeadpoolLight_V68, 0x3020A100 |
| +0x88 | 0x305B6EDC |
| +0x00 to +0x57 | `port/cheats.mm` trace, 22 words |

## Step 2A · HealthBar methods

| Address, end | Name | Direct callers |
|---|---|---|
| 0x3054ADD8, 0x3054AE14 | HealthBar_Subtract | HealthManager_ApplyDamage at 0x3054D670 |
| 0x3054AE14, 0x3054AE4C | HealthBar_Add, **done** | Returns to 0x3054B864, 0x3054C8C8, 0x3054E534 |
| 0x3054AE4C, 0x3054AE70 | HealthBar_SetCurrent | 0x304C0008 (AcceleratedVisionManager_OnMessage), 0x3054D2BC (SetTotalHealth), 0x305B77BC (SMUltimate_V34) |
| 0x3054AE70, 0x3054AF48 | HealthBar_Drain | 0x304BF094 (AcceleratedVisionManager_State1_Update), 0x3054C034 (unused), 0x3054CE4C (State1_Update), 0x3054E0D8 (OnMessage) |
| 0x3054AF48, 0x3054B044 | HealthBar_Update | 0x304BF050 (AcceleratedVisionManager_State1_Update), 0x3054CBF8 (State1_Update), 0x309F8844 (BaseSpiderSense_State1_Update) |

No vtable slot, state row or other data references these five functions except their own OPDs, so no indirect call was found. The addresses in the last column are the call instructions unless marked as returns.

### Registers and memory

r3 is the bar in all five. r1, r2, r13 to r31, f14 to f31, LR and CR fields other than CR7 are preserved.

| Method | In | Out | Reads | Writes |
|---|---|---|---|---|
| Subtract | r4 low32 amount | r3 excess, r0, r9, r11, CR7 | [0xC,0x10) | [0x18,0x1C), then [0xC,0x10) |
| Add | r4 low32 amount | r3 excess, r0, r9, r10, r11, CR7 | [4,8), [0xC,0x10) | [0xC,0x10) |
| SetCurrent | r4 low32 value | r3 excess, r0, r11, CR7 | [4,8) | [0xC,0x10), once or twice |
| Drain | f1 seconds | r3 = 1 or 0, see below | [0xC,0x14), guard | [0xC,0x10), stack |
| Update | f1 seconds | r3 = 1 or 0, see below | [4,8), [0xC,0x10), [0x14,0x24), guard | [0x18,0x1C), [0xC,0x10), [0x20,0x24), stack |

r3 is always zero-extended. XER.CA and CTR change only in Drain and Update, through the guard.

### Subtract

1. Read current. Write time_since_damage = 0.0. This happens even for amount 0.
2. CR7 = unsigned compare of current with amount.
3. If current < amount: excess = amount − current, current = 0. Otherwise current −= amount, excess = 0.

Exit registers, where `amt` is all 64 bits of r4: r9 = old current. On underflow r11 = amt − current and r0 = 0. Otherwise r11 = 0 and r0 = current − amt. r3 = low32(r11).

### Add (reference)

1. room = low32(limit − current), wrapping. CR7 = unsigned compare of room with amount.
2. If room < amount: current = limit, excess = amount − room. Otherwise current = low32(current + amount), excess = 0.

Exit registers: r0 = limit − current (64-bit), r9 = limit, r11 = current + amt, r10 = amt − r0 or 0, r3 = low32(r10).

### SetCurrent

1. Write current = low32(amt). CR7 = unsigned compare of amount with limit.
2. If amount > limit: write current = limit, excess = amount − limit. Otherwise excess = 0.

Exit registers: r0 = limit, r11 = amt − limit or 0, r3 = low32(r11). time_since_damage is untouched.

### Freeze guard

Drain and Update call 0x3072CD8C, which calls 0x3077DA7C. Both only read guest memory and write their stack. Port them as one private Rust helper. Leave the originals in place for their other callers.

- Result: 1 if any of the `count` flag words is nonzero, otherwise 0.
- Always after it: r4 = 0xFFFFFFFF, r5 = 0, r11 = number of nonzero flag words, XER.CA = 0.
- If count > 0: CTR = 0, r9 = 1 if the last flag word is nonzero else 0, r10 = all ones if the last flag word has its top bit set else 0.
- If count is 0: r9, r10 and CTR keep the caller's values.

When Drain or Update returns early after the guard, r4, r5, r10, r11 and CTR stay as the guard left them. So does r9 in Update. Drain sets r9 to the guard result.

### Drain

1. If current is 0: return 1. The guard is not called. CR7 = EQ.
2. If the guard returns 1: **return 1 with the bar unchanged.** r9 = 1, CR7 = GT.
3. n = trunc(f32(u2f(drain_per_second) · seconds)).
4. CR7 = unsigned compare of low32(n) with current.
5. If low32(n) < current: current −= low32(n), return 0. Otherwise current = 0, return 1.

Exit registers after step 5: r9 = 0, r11 = old current, f0 = the bits of n, f13 = drain_per_second as a double. In every case r0 = LR.

Consequences to preserve:

- A return of 1 does not prove the bar is empty. AcceleratedVisionManager ignores it and reads current again.
- NaN seconds leave current unchanged and return 0.
- Negative seconds give a huge unsigned n, empty the bar and return 1.
- Fractions are lost each call. Drain 30 at 60 fps removes nothing. Do not add a carry.

### Update

1. r9 = limit. If current equals limit: return 0. CR7 = EQ. The timer does not advance.
2. If the guard returns 1: return 0 with the bar unchanged. CR7 = GT.
3. t = f32(seconds + time_since_damage). Write time_since_damage = t.
4. CR7 = float compare of regen_delay with t. If regen_delay > t: return 0, with f0 = t and f13 = regen_delay. **An unordered compare continues.**
5. acc = f32(fma(seconds, u2f(regen_per_second), regen_fraction)). low = low32(trunc(acc)).
6. new = low32(current + low). Write current = new.
7. Write regen_fraction = f32(acc − u2f(low)).
8. CR7 = unsigned compare of new with limit. If new > limit: write current = limit.
9. **Return 1, even if current did not change.**

Exit registers after step 9: r9 = low, r10 = limit, r11 = old current, f0 = u2f(low), f12 = low as a double, f13 = the new fraction. In every case r0 = LR.

Consequences to preserve:

- current above limit is not "full". It passes step 1 and is clamped in step 8.
- With a limit near 0xFFFFFFFF, step 6 can wrap to a small value. There is no overflow check.
- The return value drives the HUD update in State1_Update. Returning "changed" instead would drop messages.

### Stack writes of Drain and Update

Match the originals, as Wave 1 does. All are 64-bit stores relative to incoming r1.

| Offset | Value | When |
|---|---|---|
| r1−0xA0 | r1 | Always |
| r1−0x30 | Drain: n. Update: low, zero-extended | Only if the arithmetic ran |
| r1−0x18 | r31 | Always |
| r1−0x08 | f31 | Always |
| r1+0x10 | LR | Always |
| r1−0x120 | r1−0xA0 | Guard called |
| r1−0xB0 | r30 | Guard called |
| r1−0x90 | 0x3054AEBC in Drain, 0x3054AF98 in Update | Guard called |

The complete write window for a live check is `[r3, r3+0x24)` and `[r1−0x120, r1+0x18)`.

### Step 2A tests

Limit is 90000 (0x15F90) unless stated. Results come from running the original code in an interpreter.

**Subtract**, time_since_damage 2.0 before and 0.0 after in every row:

| current | amount | current after | r3 | CR7 |
|---|---|---|---|---|
| 90000 | 1000 | 89000 | 0 | GT |
| 90000 | 90000 | 0 | 0 | EQ |
| 90000 | 90001 | 0 | 1 | LT |
| 90000 | 0xFFFFFFFF | 0 | 0xFFFEA06F | LT |
| 0 | 0xFFFFFFFF | 0 | 0xFFFFFFFF | LT |
| 0 | 0 | 0 | 0 | EQ |
| 0x80000000 | 0x7FFFFFFF | 1 | 0 | GT |

**SetCurrent**, current 7 before:

| limit | value | current after | r3 | CR7 |
|---|---|---|---|---|
| 90000 | 0 | 0 | 0 | LT |
| 90000 | 90000 | 90000 | 0 | EQ |
| 90000 | 90001 | 90000 | 1 | GT |
| 90000 | 0xFFFFFFFF | 90000 | 0xFFFEA06F | GT |
| 0 | 5 | 0 | 5 | GT |

**Drain**, limit 1000. Seconds are the f32 nearest the value shown:

| current | drain | seconds | frozen | current after | r3 | CR7 |
|---|---|---|---|---|---|---|
| 1000 | 100 | 1/30 | no | 997 | 0 | LT |
| 1000 | 30 | 1/60 | no | 1000 | 0 | LT |
| 4 | 100 | 1/30 | no | 1 | 0 | LT |
| 3 | 100 | 1/30 | no | 0 | 1 | EQ |
| 0 | 100 | 1/30 | either | 0 | 1 | EQ |
| 1000 | 100 | 1/30 | yes | 1000 | 1 | GT |
| 1000 | 100 | NaN | no | 1000 | 0 | LT |
| 1000 | 100 | −1.0 | no | 0 | 1 | GT |
| 1000 | 100 | +infinity | no | 0 | 1 | GT |
| 0xFFFFFFFF | 0xFFFFFFFF | 1.0 | no | 0xFFFFFFFF | 0 | LT |

The last row exposes rounding: the drain rounds up to 2^32, whose low word is 0.

**Update**, limit 90000 and delay 3.0 unless stated. Float results are bit patterns:

| Case | current | regen | time | fraction | seconds | current after | time after | fraction after | r3 | CR7 |
|---|---|---|---|---|---|---|---|---|---|---|
| Fraction only | 100 | 10 | 3.0 | 0 | 1/30 | 100 | 40422222 | 3EAAAAAB | 1 | LT |
| Carry reaches 1 | 100 | 10 | 3.0 | 0.9 | 1/30 | 101 | 40422222 | 3E6EEEF0 | 1 | LT |
| Before delay | 100 | 10 | 2.95 | 0 | 1/30 | 100 | 403EEEEF | 00000000 | 0 | GT |
| Exactly at delay | 100 | 10 | 2.0 | 0 | 1.0 | 110 | 40400000 | 00000000 | 1 | LT |
| Critical rate | 100 | 320 | 5.0 | 0 | 1/30 | 110 | 40A11111 | 3F2AAAB0 | 1 | LT |
| Overshoot | 89999 | 320 | 5.0 | 0 | 1/30 | 90000 | 40A11111 | 3F2AAAB0 | 1 | GT |
| Full | 90000 | 320 | 5.0 | 0 | 1/30 | 90000 | 40A00000 | 00000000 | 0 | EQ |
| Above limit | 90005 | 10 | 5.0 | 0 | 1/30 | 90000 | 40A11111 | 3EAAAAAB | 1 | GT |
| Regen 0 | 100 | 0 | 5.0 | 0.5 | 1/30 | 100 | 40A11111 | 3F000000 | 1 | LT |
| Frozen | 100 | 10 | 5.0 | 0 | 1/30 | 100 | 40A00000 | 00000000 | 0 | GT |
| NaN time | 100 | 10 | NaN | 0 | 1/30 | 100 | 7FC00000 | 3EAAAAAB | 1 | LT |
| NaN seconds | 100 | 10 | 5.0 | 0 | NaN | 100 | 7FC00000 | 7FC00000 | 1 | LT |
| NaN delay | 100 | 10 | 5.0 | 0 | 1/30 | 100 | 40A11111 | 3EAAAAAB | 1 | LT |
| NaN fraction | 100 | 10 | 5.0 | NaN | 1/30 | 100 | 40A11111 | 7FC00000 | 1 | LT |
| Negative seconds | 100 | 10 | 9.0 | 0 | −1.0 | 90 | 41000000 | CF800000 | 1 | LT |
| Negative wrap | 5 | 10 | 9.0 | 0 | −1.0 | 90000 | 41000000 | CF800000 | 1 | GT |
| Zero seconds | 100 | 10 | 5.0 | 0 | 0 | 100 | 40A00000 | 00000000 | 1 | LT |
| u32 wrap, limit 0xFFFFFFFF | 0xFFFFFFF0 | 32 | 5.0 | 0 | 1.0 | 16 | 40C00000 | 00000000 | 1 | LT |

Then fuzz each method against the recompiled original:

1. Integers: 0, 1, limit−1, limit, limit+1, 0x7FFFFFFF, 0x80000000, 0xFFFFFFFE, 0xFFFFFFFF, 2^24+1 and random. For Subtract, Add and SetCurrent also put garbage in the high half of r3 and r4.
2. Floats: both zeros, infinities, quiet and signalling NaNs with payloads, subnormals, 1/30, 1/60, 1/120, 0.1 and values around the delay.
3. Freeze list: count 0, 1, 2 and 32, all flags zero, only the last nonzero, top bit set.
4. XER.SO and XER.CA both ways, and random values in every register.
5. Compare all GPRs, FPRs, CR, XER, CTR, LR, all memory and the set of written addresses.

## Step 2B · Stateful functions

| Address, end | Name | Reached by | In | Out |
|---|---|---|---|---|
| 0x3054C280, 0x3054C528 | OnInit | Vtable +0x08 | r3 self | none |
| 0x3054C528, 0x3054C8DC | Heal | Direct from OnMessage 0x3054E00C. Unused thunk 0x3054C8DC | r3 self, r4 low32 amount | r3 = remaining amount, **sign-extended** from 32 bits |
| 0x3054C8E0, 0x3054CEB0 | State1_Update | State row, OPD 0x30A705C4 | r3 self, f1 seconds | none |
| 0x3054CEB0, 0x3054D1BC | ApplyRegenUpgrade | Tail jump from State1_Enter 0x3054D20C, direct from OnMessage 0x3054DCA4 and 0x3054E234 | r3 self | none |
| 0x3054D1BC, 0x3054D210 | State1_Enter | State row, OPD 0x30A705D4 | r3 self | none |
| 0x3054D210, 0x3054D5C4 | SetTotalHealth | Direct from OnMessage 0x3054E17C | r3 self, r4 low32 total | none |
| 0x3054D5C4, 0x3054D918 | ApplyDamage | Direct from OnMessage 0x3054E288 | r3 self, r4 payload | none, payload updated |
| 0x3054DBE4, 0x3054E9B0 | OnMessage | Vtable +0x0C, OPD 0x30A705F4. No direct callers | r3 self, r4 low32 ID, r5 payload | r3 = low32 of the base handler's result |

All eight follow the standard PPC64 ABI: r1, r2, r13 to r31, f14 to f31, CR2 to CR4 and LR are preserved. Everything else is scratch after the first engine call, so do not compare it. CR and XER carry no result.

### Bridge requirement

Rust can read and write guest memory today. It cannot call guest code. Add one operation with these rules:

1. **Call an OPD.** Read the entry from OPD+0 and the TOC from OPD+4. Set r2 and CTR, set LR, dispatch by guest address through the runtime's indirect call, run pending trampolines, then restore r2 = 0x30A8C7B0.
2. **Resolve on every call.** The cheats replace function-table entries for the send slots at run time. A cached host pointer would bypass one-hit kill and all queued unlocks.
3. **Call a recompiled function by symbol** for 0x308D3E00, 0x307873F4 and 0x30829338, and run pending trampolines after it.
4. **Lower r1 first.** Write the back chain at the new r1, keep it 16-byte aligned, and leave at least 0x70 bytes for the callee's save area. Payloads go at new r1+0x70, as in the original.
5. **Hold no borrow, lock or cached field across a call.** Nested calls can re-enter OnMessage. No panic may cross the boundary.

Original frame sizes: OnMessage and State1_Update 0xE0, Heal, ApplyDamage, SetTotalHealth and ApplyRegenUpgrade 0xD0, OnInit 0xA0. State1_Enter has no frame. Scratch stack bytes need not match in Step 2B.

Re-entry is real. Any send can run the cheat service, which can unlock upgrades, and that can deliver 0x23B4D9CB to this same handler before the send returns.

### Engine calls

Each API cell holds a pointer to a table, and each table slot holds a pointer to an OPD. All arguments are zero-extended.

| Name | Cell, slot | Arguments | Result |
|---|---|---|---|
| Send | 0x30AA5120 +0x00 | r3 to, r4 0, r5 ID, r6 payload or 0 | r3 |
| SendSized | 0x30AA5120 +0x28 | r3 to, r4 0, r5 ID, r6 payload or 0, r7 bytes, r8 0 | ignored |
| GetConfig | 0x30AA5120 +0x54 | r3 0x80000001, r4 0 | r3 = config blob |
| FindResource | 0x30AA5148 +0x20 | r3 ID, r4 → u32 size out at new r1+0x70 | r3 = pointer to pointer, or 0 |
| ResolveEntity | 0x30AA515C +0x04 | r3 handle, r4 0 | r3 = handle |
| EntityTimeScale | 0x30AA515C +0x6C | r3 hero, r4 0 | f1 |
| EntityUsesOwnTime | 0x30AA515C +0x74 | r3 hero, r4 0 | low byte of r3 |
| EntityFlag78 | 0x30AA515C +0x78 | r3 0x80000001, r4 0, r5 1 | ignored |
| GetDelta | 0x30AA5140 +0x1C | r3 2 | f1 |

Slot names are proposed. Slots, arguments and results are verified.

Config blob: h = result + 4. u16 at h is the item offset, u16 at h+2 the item count. Items start at h + offset. The stride is the first u32 of item 0. In each item, limit is at +0x04 and upgraded_limit at +0x14.

### Shared building blocks

These are inlined in the original. Write each once in Rust.

**total(a)** = low32(sum of limit for bars 0..a−1, plus current of bar a). **cap(a)** = low32(sum of limit for bars 0..=a).

**Widget11** = u32 at HudWidgetTable + 0x764 if HudWidgetCount > 11. Otherwise the original reads the u32 at guest address 0. Keep that read.

**SendUpdate** = Send(Widget11, 0x7AA2777B, 0).

**Refresh(self, base)**. base defaults to regen_base_current.

1. Read active_bar, base, total and cap now.
2. critical = f32(u2f(total) / u2f(cap)) < critical_threshold. NaN gives 0.
3. If self+0x3D differs from critical: write self+0x3D, then SendSized(Widget11, 0x8D1A8AF6, &critical as u8, 1).
4. **After that send**, read the multipliers: m1 = critical ? critical_regen_multiplier : 1.0, m2 = regen_boost ≠ 0 ? boost_multiplier : 1.0. Keep critical and base from steps 1 and 2.
5. v = low32(trunc(f32(m2 · f32(m1 · u2f(base))))).
6. If v differs from regen_applied: write regen_applied = v, then write regen_per_second = v in every bar.

**Ratio(owned, total)** = f32(u2f(owned) / u2f(total)), or 1.0 if that is not below 1. **Lerp(lo, hi, r)** = low32(lo + trunc(f32(r · u2f(low32(hi − lo))))).

**ApplyLimits(h)**: for each bar i, limit = Lerp(item limit, item upgraded_limit, Ratio(health owned, health total)). Skip all of it if health total is 0.

**Refill**: for each bar, time_since_damage = 0 and current = limit. regen_fraction is kept. Then active_bar = bar_count − 1.

**LoadConfig(id)**: stop if id is 0xFFFFFFFF. p = FindResource(id). Stop if p is 0. q = u32 at p. If the u32 at q equals the returned size, copy 7 words from q to S+0x28. No send, no refresh.

**ValidHero**: if HeroHandle is not 0xFFFFFFFF, call ResolveEntity on it. If the result differs from HeroHandle **as read again now**, write HeroHandle = 0xFFFFFFFF. Return HeroHandle read once more.

### OnInit

1. h = GetConfig + 4. bar_count = item count. Copy limit and upgraded_limit of each item into its bar.
2. GetConfig again. Always, even if step 3 is skipped.
3. If health total ≠ 0 and bar_count ≠ 0: ApplyLimits.
4. EntityFlag78.

Reads the config blob and UpgradeCounts [+0x08,+0x10). Writes S+[0,4), bar [4,0xC). Does not write current.

### State1_Enter and ApplyRegenUpgrade

State1_Enter: for each bar, regen_delay = config.regen_delay and regen_per_second = config.regen_base. Then regen_base_current = config.regen_base. Then jump to ApplyRegenUpgrade.

ApplyRegenUpgrade:

1. GetConfig, result ignored. Keep the call.
2. If regeneration total is 0: return.
3. base = Lerp(regen_base, regen_base_upgraded, Ratio(regeneration owned, total)). Write regen_base_current = base.
4. Refresh(self, base). There is no SendUpdate.

State1_Enter does not touch regen_applied. If Refresh then computes the same v as before, the bars keep regen_base. Preserve this.

### Heal

1. If total(active_bar) is 0: return the amount, sign-extended. No sends.
2. If amount ≠ 0, loop: rest = Add(bar[active_bar], rest). Stop if rest is 0. Stop if low32(bar_count − 1) <= active_bar, unsigned. Otherwise active_bar += 1.
3. SendUpdate, then Refresh. Both run for amount 0 too.
4. Return rest, sign-extended.

A dead hero cannot be healed by 0x3EB or 0x3F1.

### ApplyDamage

1. DamageTakenTotal = low32(DamageTakenTotal + amount).
2. The original calls 0x308F5214 with r3 = 0xFFFFFFFF and r4 = 1. That function returns at once for this ID and does nothing. Rust may skip it.
3. died (payload+4) = 0.
4. If amount ≠ 0, loop:
   1. excess = Subtract(bar[active_bar], amount). Write payload.amount = excess.
   2. If current of bar[active_bar] ≠ 0: stop.
   3. If active_bar is 0: died = 1 and stop.
   4. active_bar −= 1. amount = payload.amount. Stop if it is 0.
5. SendUpdate, then Refresh. Both run for amount 0 too.

Reads payload [0,4). Writes payload [0,5) and never the bytes after. Writes DamageTakenTotal, bar [0xC,0x10) and [0x18,0x1C), active_bar, plus what Refresh writes.

payload.amount on return is the damage that was not absorbed. It is not the health left. The hero's sender reads only died.

### SetTotalHealth

1. rest = min(total argument, cap(active_bar)), unsigned. Only bars up to the active one count.
2. active_bar = 0.
3. For each bar i: rest = SetCurrent(bar i, rest). If rest ≠ 0 and i+1 < bar_count: active_bar = i+1.
4. SendUpdate, Refresh, then SendSized(Widget11, 0x95F15709, 0, 0).

Setting 0 does not set a died flag. It empties the bars and makes the state critical.

### State1_Update

1. GetConfig, result ignored.
2. If current of bar[active_bar] ≠ 0 and Update(bar[active_bar], seconds) ≠ 0: SendUpdate, Refresh.
3. If overdrive_active is 0: return.
4. d = GetDelta(2).
5. If the freeze guard returns 0: overdrive_total_time = f32(d + overdrive_total_time), then call 0x30829338 with f1 = that value.
6. hero = ValidHero. If EntityUsesOwnTime(hero) ≠ 0 (low byte): d = seconds.
7. hero = ValidHero. d = f32(d · EntityTimeScale(hero)). Read overdrive_hold. overdrive_time = f32(d + overdrive_time).
8. If overdrive_hold is **0**: Drain(overdrive_pool, d). Ignore the result.
9. r = Send(BaseCutsceneManagerHandle, 0x3F3, 0). Continue if low32(r) ≠ 0, or if overdrive_hold and the pool's current are both 0. Otherwise return.
10. If the u32 at 0x30A2595C is 3: SendSized(ReminderManagerHandle, 0x3E8, &6 as u32, 4).
11. Send(S+0x78 handle, 0x3F0, &0 as u8).

Step 11 goes through the engine and arrives at OnMessage by its vtable. Do not call the Rust handler directly.

A dead hero does not regenerate, because step 2 skips Update when current is 0.

### OnMessage

Dispatch on the low 32 bits of r4. After the case, **always** call the base handler 0x308D3E00 with the original self, ID and payload, and return the low 32 bits of its r3. Unknown IDs go straight there. The original does not check payload for null.

| ID | Name | Payload | Effect |
|---|---|---|---|
| 0x3E8 | Enable | none | 0x307873F4(self, 1): request state 1 |
| 0x3E9 | Disable | none | 0x307873F4(self, 0): request state 0 |
| 0x3EA | LoadHealthConfig | u32 resource ID | HealthConfigPrefabId = ID, then LoadConfig(ID). ID 0xFFFFFFFF is stored but loads nothing |
| 0x3EB | Heal | u32 amount | Heal. Result ignored, payload unchanged |
| 0x3EC | Damage | u32 amount in/out, u8 died out | ApplyDamage |
| 0x3ED | SetupOverdrivePool | u32 limit, u32 drain | overdrive_available = 1, pool regen = 0, limit, drain. current is unchanged |
| 0x3EE | DisableOverdrivePool | none | overdrive_available = 0 |
| 0x3EF | StartOverdrive | u8 hold | StartOverdrive, below |
| 0x3F0 | StopOverdrive | u8 respect_min_time | StopOverdrive, below |
| 0x3F1 | Heal, second ID | u32 amount | Same as 0x3EB. No sender found |
| 0x3F2 | AddOverdriveEnergy | u32 amount | Add(overdrive_pool, amount). Result ignored |
| 0x3F3 | EnableRegenBoost | none | regen_boost = 1. Takes effect at the next Refresh |
| 0x3F4 | DisableRegenBoost | none | regen_boost = 0. Takes effect at the next Refresh |
| 0x3F5 | SetOverdriveMinDuration | f32 seconds | overdrive_min_time, copied through a float register |

Four hashed and two engine messages:

| ID | Name | Payload | Effect |
|---|---|---|---|
| 0x23B4D9CB | UpgradeChanged (name not recovered) | u32 category, u32 ID | Category 1: GetConfig, ApplyLimits, Refill, SendUpdate, Refresh, then write 0xFFFFFFFF to 0x30AAFD30, 0x30A2AF3C and 0x30AB00AC. Category 3: ApplyRegenUpgrade. Others: nothing |
| 0x75A343C0 | FullHeal | none | Refill, SendUpdate, Refresh. Works on a dead hero |
| 0x96F2DD1A | GetTotalHealth (name not recovered) | u32 out | payload = total(active_bar) |
| 0xCFEFCB4D | SetTotalHealth (name not recovered) | u32 total | SetTotalHealth |
| 0x1B | Engine message | none | GetConfig, then load bar_count, limit and upgraded_limit as in OnInit step 1. Drops applied upgrades until the next recompute |
| 0x76 | Engine message | none | LoadConfig(HealthConfigPrefabId), then State1_Enter's writes, then ApplyRegenUpgrade |

**StartOverdrive(hold)**:

1. If the pool's current is 0: do nothing.
2. overdrive_time = 0, overdrive_active = 1, overdrive_hold = hold.
3. If hold ≠ 0: Drain(overdrive_pool, 0.1f), a one-time cost. 0.1f is 0x3DCCCCCD.
4. SendSized(ValidHero, 0xF379CD47 OverdriveModeStart, 0, 0).

**StopOverdrive(respect_min_time)**:

1. If overdrive_active is 0: do nothing.
2. If respect_min_time ≠ 0 and overdrive_time < overdrive_min_time: do nothing. NaN does not block the stop.
3. overdrive_hold = 0, overdrive_active = 0.
4. SendSized(ValidHero, 0xBF5B33E2 OverdriveModeStop, 0, 0).

In both, the original reads the SendSized OPD pointer before it validates the hero.

Main senders, for live coverage:

| ID | Sent by |
|---|---|
| 0x3E8, 0x3EA, 0xCFEFCB4D | BaseHeroSM_V34 on respawn |
| 0x3E9 | BaseHeroSM_State0_Enter |
| 0x3EC | BaseHeroSM_VE0 for hits, BaseHeroSM_State113_Enter for the fatal fall |
| 0x3EB | Electro065TransitionCControl_V34, SMNoir_OnMessage, 0x3052F25C, 0x3060BC18 |
| 0x3ED, 0x3EE, 0x3EF, 0x3F2, 0x3F5 | SMUltimate and 0x305B6EDC |
| 0x3F0 | HealthManager itself, SMUltimate, BaseHeroSM_State126_Enter, Electro065TransitionCControl_V34, 0x305B6EDC, 0x30964F98, 0x309C5AC8 |
| 0x23B4D9CB | SkillsManager_OnMessage and 0x308F6538 |
| 0x96F2DD1A | 0x308BC77C, which stores the result in 0x30A2AF3C |
| 0x3F3, 0x3F4 | Boss level controls: Osborn090, Vulture070, Vulture020, MysterioNoir, Hammer090 |

## God Mode and the fatal fall

These rules are part of the contract. `port/cheats.mm` must work without any change.

How the hook works: `health_hook` finds the function for 0x3054DBE4 in the static GameLogic function table, then registers itself for that address. On message 0x3EC with a payload, and with God Mode on, it writes amount = 0 **unless amount is 0xFFFFFFFF**. Then it calls the function it found.

Rules for the Rust version:

1. **Replace the symbol.** Add `gl_func_3054DBE4` to the build-time rename list. The static table then points to the Rust bridge, and the hook finds it.
2. **Never call `ppu_register_function` for 0x3054DBE4.** That would remove the hook or put it in the wrong order.
3. **Read amount from guest memory after entry.** The hook changes the payload just before the call. Do not take the amount from an earlier copy.
4. **Treat 0xFFFFFFFF as an ordinary unsigned amount.** No signed compare, no saturating "unlimited damage" type, no early return.
5. **Do not add God Mode logic to Rust.** The cheat policy stays in the hook.

Expected results:

| Case | Bars | Timer | died | DamageTakenTotal | Sends |
|---|---|---|---|---|---|
| God Mode, any normal hit (amount 0) | Unchanged | Unchanged | 0 | +0 | Update, critical if it changed, base handler |
| Fatal fall, health 90000 | 0 | 0.0 | 1 | −1, wrapping | Same |
| Fatal fall with God Mode | Same as without it | 0.0 | 1 | −1, wrapping | Same |
| Fatal fall, health already 0 | 0 | 0.0 | 1 | −1, wrapping | Same |

If died stays 0 after a fatal fall, the hero never lands. That is the failure the hook's exception exists to prevent.

## Step 2B tests

### Fixture for the table

- One bar: limit 90000, upgraded_limit 360000, current 90000, regen 10, time 5.0, delay 3.0, fraction 0. active_bar 0.
- Config: size 0x1C, regen_base 10, regen_base_upgraded 20, critical multiplier 40.0, threshold 0.15, delay 3.0, boost 1.5.
- regen_base_current 10, regen_applied 10, critical_health 0, DamageTakenTotal 100.
- Config blob item: limit 90000, upgraded_limit 360000. Freeze list empty. Hero handle valid.
- "Critical n" means the SetCriticalHealth send with value n. Every row ends with one base handler call.

| Message and input | Starting change | State after | Payload after | Sends in order |
|---|---|---|---|---|
| Damage 1000 | | current 89000, time 0 | 0, died 0 | Update |
| Damage 76500 | | current 13500 | 0, died 0 | Update. 13500/90000 is not below 0.15 |
| Damage 76501 | | current 13499, regen and applied 400 | 0, died 0 | Update, Critical 1 |
| Damage 80000 | regen_boost 1 | current 10000, regen and applied 600 | 0, died 0 | Update, Critical 1 |
| Damage 89999 | | current 1, regen 400 | 0, died 0 | Update, Critical 1 |
| Damage 90000 | | current 0, regen 400 | 0, died 1 | Update, Critical 1 |
| Damage 90001 | | current 0, regen 400 | 1, died 1 | Update, Critical 1 |
| Damage 0xFFFFFFFF | | current 0, regen 400, total 99 | 0xFFFEA06F, died 1 | Update, Critical 1 |
| Damage 0xFFFFFFFF | current 0, critical 1 | time 0, regen 400, total 99 | 0xFFFFFFFF, died 1 | Update |
| Damage 0 | died byte 0xFF | bars unchanged, total 100 | 0, died 0 | Update |
| Heal 500 | current 89000 | current 89500 | unchanged | Update |
| Heal 5000 | current 89000 | current 90000 | unchanged | Update |
| Heal 0 | current 89000 | unchanged | unchanged | Update |
| Heal 5000 | current 0, critical 1 | unchanged | unchanged | none |
| Heal 5000 by 0x3F1 | current 10000, critical 1, applied 400 | current 15000, critical 0, applied and regen 10 | unchanged | Update, Critical 0 |
| SetTotalHealth 100000 | current 0, critical 1, applied 400 | current 90000, applied and regen 10 | unchanged | Update, Critical 0, SetInstantUpdate |
| SetTotalHealth 0 | | current 0, regen 400 | unchanged | Update, Critical 1, SetInstantUpdate |
| FullHeal | current 5, critical 1, applied 400 | current 90000, time 0, regen 10 | | Update, Critical 0 |
| GetTotalHealth | current 1234 | unchanged | 1234 | none |
| UpgradeChanged 1, owned 2 of 4 | current 5 | limit and current 225000, time 0, three saved words 0xFFFFFFFF | unchanged | Update |
| UpgradeChanged 1, owned 5 of 4 | current 5 | limit and current 360000 | unchanged | Update |
| UpgradeChanged 1, total 0 | current 5 | limit 90000, current 90000 | unchanged | Update |
| UpgradeChanged 3, owned 1 of 2 | | regen, base and applied 15 | unchanged | none |
| UpgradeChanged 2 | | unchanged | unchanged | none |
| StartOverdrive 0 | pool current 0 | unchanged | | none |
| StartOverdrive 0 | pool current 100 | active 1, hold 0, time 0 | | OverdriveModeStart |
| StartOverdrive 1 | pool current 100, drain 50 | active 1, hold 1, pool current 95 | | OverdriveModeStart |
| StopOverdrive 1 | active, time 1.0, minimum 2.0 | unchanged | | none |
| StopOverdrive 0 | active, time 1.0, minimum 2.0 | active 0, hold 0 | | OverdriveModeStop |
| StopOverdrive 1 | active, time NaN, minimum 2.0 | active 0 | | OverdriveModeStop |
| AddOverdriveEnergy 150 | pool limit 100, current 20 | pool current 100 | unchanged | none |
| Unknown ID 0x77 | | unchanged | unchanged | none |

State1_Update, same fixture:

| Case | Expected |
|---|---|
| Full health, no overdrive | Only GetConfig. No write |
| current 0 | No write, no send |
| current 80000, 0.1 s | current 80001, time 0x40A33333, one Update |
| Overdrive, pool 100, drain 50, hold 0, delta 0.1, scale 1.0 | pool 95, both timers 0x3DCCCCCD, asks the cutscene manager, no stop |
| Same with pool 3 | pool 0, then 0x3F0 to the own handle with byte 0 |
| Pool 0, hold 1 | No drain, no stop |
| Pool 100, hold 1, cutscene manager returns 1 | 0x3F0 to the own handle |
| Overdrive while frozen | overdrive_total_time unchanged, 0x30829338 not called, overdrive_time still advances, pool unchanged |

### Method

1. **Offline only.** Replace the engine slots, the base handler, 0x307873F4 and 0x30829338 with scripted stubs. Give both versions the same script.
2. **Compare the call log**: order, all arguments, payload bytes at the time of the call, r2 at entry.
3. **Compare guest memory** outside the stack, and the set of written addresses.
4. **Change state inside the stubs.** Modify the config, regen_applied, regen_boost and HeroHandle during a call. This finds values cached across a send.
5. **Script the hero results** as same handle, different handle, and unset. Script widget count 11 and 12, resource missing, and size mismatch.
6. **Cover bar counts 1, 2 and 3.** Never 0 with a refill.
7. **Fuzz** with random config floats, NaN included, and all 20 IDs plus neighbours 0x1A, 0x77, 0x3E7, 0x3F6 and 0x75A343C1.

Never run both versions on live state. Sends, death and overdrive would happen twice. `PORT_RUST=check` must call only the original for all eight functions, or compare recorded values without sending.

### In-game checks after the offline tests pass

1. Take a hit, wait 3 seconds, watch the bar refill.
2. Drop below 15 percent. The critical effect appears and regeneration speeds up.
3. Turn on God Mode and take hits. Health stays the same.
4. Fall to death with God Mode on. The hero dies and respawns.
5. Respawn at a checkpoint, buy a health upgrade, and use Ultimate Spider-Man's overdrive until it empties.

## Implementation order

1. Add `add` and the i64 conversion to the Rust float helpers.
2. Port Subtract and SetCurrent, then the guard, Drain and Update. Add the four symbols to the rename list. Run the 2A tests.
3. Play one level with `PORT_RUST=check`. Drain and Update need the general write check with the window given above.
4. Add the guest-call operation and test it with a stub.
5. Port Step 2B one function at a time: OnInit, State1_Enter with ApplyRegenUpgrade, Heal, SetTotalHealth, ApplyDamage, State1_Update, OnMessage. Each one can be switched alone, because the recompiled callers use the same symbols.

Inside Step 2B, call the Step 2A logic as plain Rust functions on guest memory.

## Functions that stay as they are

Lifecycle, live, leave recompiled:

| Address | Role |
|---|---|
| 0x3054ADC0, 0x3054B080, 0x3054B044 | HealthBar vtable write, destructor, deleting destructor |
| 0x3054B754, 0x3054B824, 0x3054B834 | Static init and fini, and their two module thunks |
| 0x3054B87C, 0x3054BBB4 | Instance constructor and factory |
| 0x3054BAEC, 0x3054BB3C | Instance deleting destructor and destructor |

Unused copies that match an inlined block. Compile them into the offline tests as extra oracles:

| Address | Block |
|---|---|
| 0x3054B0B0 | OnInit step 1 |
| 0x3054B1EC | LoadConfig(HealthConfigPrefabId) |
| 0x3054B2BC | SendUpdate |
| 0x3054B5A8 | GetConfig, then ApplyLimits |
| 0x3054BDFC, 0x3054BF2C | StopOverdrive, StartOverdrive. r4 = the payload byte |
| 0x3054C064 | Refresh |
| 0x3054D918 | FullHeal |

The other 14 unused functions are 0x3054ADA8, 0x3054B098, 0x3054B198, 0x3054B344, 0x3054B374, 0x3054B51C, 0x3054B554, 0x3054B570, 0x3054B58C, 0x3054B844, 0x3054B9B4, 0x3054BB78, 0x3054BC80 and 0x3054C8DC.

"Unused" means no static reference besides the function's own OPD. Leave them compiled.

## Evidence

Verified by running the original code against an independent model in an offline PPC interpreter. The game was not run.

| Scope | Cases | Mismatches |
|---|---|---|
| Step 2A, 5 methods: all registers, memory, written addresses, stack | 100,000 | 0 |
| Step 2B, 20 messages, 7 other IDs, Heal result, OnInit, State1_Enter, State1_Update twice, 8 unused copies: call log, memory, written addresses | 12,000 | 0 |

Half of the Step 2B cases changed state during engine calls. The test tables above are output of the original code.

Not covered: FPSCR, real engine behavior behind the API slots, and hardware. Floating-point arithmetic in the recompiled code does not update FPSCR status either.

Inferred, not proven:

- The freeze guard means "gameplay is paused or frozen".
- API slot names, the meaning of 0x30A2595C, and that 0x30829338 is for a trophy.
- SetInstantUpdate for 0x95F15709. It is a dictionary match of the hash.
- bar_count is always 1. True in every trace so far, not enforced by the code.
- No indirect call reaches the "unused" functions or the Step 2A methods.

Corrections to [symbols_gamelogic.toml](symbols_gamelogic.toml), which is older on these points:

| Entry | Catalog | Correct |
|---|---|---|
| Message 0x3EB, sender 0x3060BC18 | No matching case in the handler | Handled as Heal |
| State +0x88 | overdrive_drains | Hold flag. The drain runs when it is 0 |
| State +0x90 | word_90 | Total overdrive time |
| Damage payload | Amount after the call | Unabsorbed excess, not remaining health |
| HealthBar_Drain result | 1 when empty | Also 1 while frozen, with nothing changed |
| SetTotalHealth | Clamps to the sum of all bar limits | Clamps to the bars up to active_bar |
| HealthBar +0x00 | No field listed | Vtable pointer 0x30A34E08 |
