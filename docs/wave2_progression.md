# Wave 2 · Progression, Web of Destiny, upgrades, costumes and gallery rewrite spec

**Start with Step 2A: replace the nine live leaf functions in Rust.** They call no engine code. Step 2B needs the guest-call bridge (`ShatteredCallOps`), which already exists.

| Step | Functions | Nature |
|---|---|---|
| 2A | 9 live leaves | Row copies, bit tests, small arithmetic on one static object |
| 2A oracles | 5 unused copies, 2 empty functions | No static caller. Port the five as internal helpers, and test them against the original |
| 2B | 11 live stateful functions, 10 live senders | Global state, engine APIs, messages |
| 2B oracles | 6 unused copies | No static caller. Useful offline |
| Stay recompiled | Loaders, OnInit, constructors, gallery and costume menus | Prefab parsing, lifecycle, UI |

`SkillsManager` is the game's class name. The game calls the feature Web of Destiny. Everything here is in GameLogic.sprx.

**The three rules that break most easily:**

1. A challenge that is already in state 2 must ignore a second completion: no reward, no count, no messages.
2. Never write a target into the progress of a timed row. Its target is -1 and means "unused".
3. Keep no state in Rust across an engine call. The cheat service can complete all 180 challenges inside any send.

## Conventions

- Addresses are guest addresses. All multibyte values are big-endian. `S+` is relative to 0x30AB4BB8.
- Integer arithmetic wraps at 32 bits. "signed" and "unsigned" name the comparison and matter.
- `f32(x)` rounds a double to single precision. Any comparison with NaN is false.
- `h` marks hexadecimal in the test tables.
- Arguments are 32-bit. Ignore the upper register halves: tests with sign-extended and with random upper halves gave the same results. The one exception is the unused 0x308F6538.
- Functions without a listed result leave junk in r3. That junk is not part of the contract.
- GameLogic's r2 is 0x30A8C7B0.

Evidence labels: **verified** means read from the code and matched by a test run (see [Evidence](#evidence)). **Inferred** means the access is certain and the meaning is proposed.

## Data

### SkillsManagerState, 0x30AB4BB8, size 0x4A38

This is a static object. **Keep it in guest memory at this address.** At least 127 functions outside this class use it directly. The tutorials write upgrade flags.

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x0000 | progress | SkillProgress[180], stride 0x0C | **Record A**, the working save record |
| +0x0870 | challenges | Challenge[180], stride 0x40 | Live rows, 0x30AB5428 |
| +0x3570 | checkpoint_progress | SkillProgress[180], stride 0x0C | **Record B**, the checkpoint. This one goes to the save file |
| +0x3DE0 | upgrades | Upgrade[109], stride 0x1C | 0x30AB8998. Row 0 is unused, IDs are 1 to 108 |
| +0x49CC | category_counts | {u32 owned, u32 total}[11] | 0x30AB9584. HealthManager reads rows 1 and 3 |
| +0x4A24 | count | u32 | 180 once loaded |
| +0x4A28 | completed | u32 | Challenges completed |
| +0x4A2C | next_unlock_threshold | s32 | Completed count that reveals the next upgrade. -1 means none |
| +0x4A30 | next_order | u8 | Next completion order number. Wraps at 256 |
| +0x4A34 | last_kind | u32 | Kind of the unlock just reached. Read by the pause menus, cleared by the Web of Destiny screens |

Each array ends exactly where the next one starts.

### SkillProgress, size 0x0C

| Offset | Field | Type |
|---|---|---|
| +0x00 | state | u16. A live state of -1 is stored as FFFFh and comes back as 65535 |
| +0x02 | flags | u16. Only 10h (tracked) is ever written |
| +0x04 | progress | u32 |
| +0x08 | timer | f32 |

### Challenge, size 0x40

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x00 | kind | u32 | 0 counter, 1 timed. Anything else shows its text only |
| +0x04 | flags | u8 | Bits below |
| +0x08 | state | s32 | 0 not started, 1 active, 2 complete (names of 0 and 1 inferred) |
| +0x0C | | u32 | From prefab +0x28. Meaning unknown |
| +0x10 | level | u32 | Level or act the row belongs to |
| +0x14 | name text ID | u32 | Shown in the banner |
| +0x18 | description text ID | u32 | Used by the progress text |
| +0x1C | text ID | u32 | Not used here |
| +0x20 | icon | u32 | Shown in the banner |
| +0x24 | order | u8 | next_order at the last state change |
| +0x28 | reward | s32 | Essence. May be negative |
| +0x2C | save_mode | u32 | 0 persists at once, 1 persists at checkpoints, 2 restarts from zero |
| +0x30 | target | u32 | Counters: at least 1. **Timed rows: -1** |
| +0x34 | progress | u32 | |
| +0x38 | timer | f32 | Seconds elapsed |
| +0x3C | limit | f32 | Seconds allowed |

| Flag | Meaning |
|---|---|
| 01h | Timer is running |
| 02h | Survive: success is reaching the limit, not beating it |
| 04h | Banner was shown |
| 08h | Row is defined |
| 10h | Tracked on the HUD |
| 20h | Revealed in the web |
| 40h | Touched by a message or getter |

### Upgrade, size 0x1C

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x00, +0x04 | text IDs | u32 | Not used here |
| +0x0C | category | u32 | 0 to 10. 0, 2 and 4 are character upgrades |
| +0x14 | cost | u16 | Essence price. 0 means not for sale |
| +0x16 | challenges_required | u16 | Completed count that reveals it |
| +0x18 | flags | u8 | 01h owned, 02h suppressed by a tutorial, 04h granted at load |

"Usable" means `flags & 3 == 1`: owned and not suppressed.

### Instance

Gameplay values are not in the 0x54-byte instance. Step 2B reads only the tracker handle at +0x50.

### Essence

| Address | Copy | A challenge reward | Purchase or cheat |
|---|---|---|---|
| 0x30AB0424 | Live, the one the player spends | Written | Written |
| 0x30AB00A8 | Checkpoint | Written | Not written |
| 0x30AAFD2C | Level start, also the saved value | Written | Not written |

Restoring a checkpoint copies the second into the first. Restarting a level copies the third. Because a reward goes to all three, a restart does not lose it. The copies happen in 0x3084D048 and 0x3084CE6C, which were read but not run.

### Collection bits

Item n is byte n/8, bit n%8, with bit 0 the lowest.

| Address | Collection | Highest ID | Bytes |
|---|---|---|---|
| 0x30AA6C04 | List C (hard reward) | 63 | 8 |
| 0x30AA6C14 | List A, character bios (inferred) | 63 | 8 |
| 0x30AA6C24 | Videos | 63, the game uses 0 to 18 | 8 |
| 0x30AA6C34 | List B, concept art (inferred) | 127 | 16 |
| 0x30AA6C54 | Costumes | 63, the game uses 0 to 19 | 8 |

Each has a "seen" copy right after its space. **Never write those here.** They drive the "new" markers.

Completed levels are u16 masks: 0x30AA6AD0 easy, 0x30AA6AD2 normal, 0x30AA6AD4 hard. Level n is bit n, for 0 to 13.

### Other globals

| Address | Name | Use |
|---|---|---|
| 0x30A2B3CC | SkillsHandle | u32. Target of every sender |
| 0x30A2B3D0, 0x30A2B3D4 | format strings | Counter text, time text |
| 0x30A2B3D8 | KIND | u32. Kind of the next unlock: 1 character upgrade, 2 other |
| 0x30A2B3DC | web dirty | u8. Set by ResetAll |
| 0x30A2595C | LEVEL | u32. 0 means outside a level (inferred) |
| 0x30AA6C00 | BITS | u32. 1, 2, 4 boss rewards kept; 8000h, 10000h tutorial prompts shown |
| 0x30A24E5C, 0x30AA0404 | HudWidgetCount, HudWidgetTable | u32, ptr. Stride 0xAC, handle at +0 |
| 0x30A25984 | WebOfSkillsControl handle | u32 |
| 0x30A2AF28 | save manager handle | u32 |
| 0x30AAB1E8 | autosave enabled | u8 |
| 0x30A2AF48, 0x30A2AF54 | HealthManager, hero | u32 handles |
| 0x30A2AF58, 0x30A2AF68 | categories 9 and 10, category 7 | u32 handles |
| 0x30AA6AAC | DLC costumes present | u8 |

## Step 2A · Leaf functions

Zero engine calls. Row index is unchecked unless stated.

| Address | Name | Arguments | Result | Static callers |
|---|---|---|---|---|
| 0x308F4EA8 | LoadProgress | r3 partial | | 2: level start and change |
| 0x308F4FE4 | StoreProgress | | | 1: level start |
| 0x308F62C0 | IsCharacterUpgrade | r3 ID | 0 for character upgrades, else 1 | 2: upgrade screen, trophy check |
| 0x308F63E8 | SyncAllRecords | | | 1: checkpoint restore |
| 0x308F69C4 | UpgradeTier | r3 1 to 4 | 0 to 3 | 1: 0x3095E170 |
| 0x308F6C10 | SetTracked | r3 ID, r4 on | | 2 |
| 0x308F6C74 | IsTracked | r3 ID | 0 or 1 | 2 |
| 0x308F6CAC | IsTrackedHere | r3 ID | 0 or 1 | 3 |
| 0x308F6DC0 | ResetLevel | r3 level | | 3 |

Names are proposed. None of the nine has a named row in the catalog.

### Row copies

For a row, "store into a record" writes state (low 16 bits), `flags & 10h`, progress and timer.

- **LoadProgress(partial).** Zero loads everything from record A for all 180 rows: state, tracked bit, progress, timer. The other seven flag bits stay.
- **LoadProgress, partial ≠ 0.** State always loads. save_mode 1 also loads progress and timer. save_mode 2 zeroes them. Any other mode leaves them alone. Flags never change.
- **StoreProgress.** Stores every row into **record A only**.
- **SyncAllRecords.** Writes the tracked bit into both records for every row. Rows with save_mode 0 are stored completely into both.
- **SyncRow(ID)** 0x308F505C, unused. Stores one row into both records, **whatever its save_mode**. SetChallengeState has the same steps inline.

Checkpoint restore calls SyncAllRecords first and RevertRecords second. So save_mode 0 progress survives a death, on purpose.

Timer copies go through a floating-point register. In the port a signalling NaN comes out quiet. No code here produces one.

### Queries

- **IsCharacterUpgrade(ID).** Returns 1 when ID is outside 1 to 108. Otherwise 0 for categories 0, 2, 4 and 1 for the rest. **The name reads inverted**: 0 is the "yes" answer. Keep the value.
- **UpgradeTier(k).** 0 for k outside 1 to 4, or when the base upgrade is not usable. Otherwise 1 plus one for each usable extra.

| k | Base | Extras |
|---|---|---|
| 1 | 58 | 84, 86 |
| 2 | 55 | 71, 73 |
| 3 | 57 | 76, 80 |
| 4 | 56 | 62, 65 |

- **SetTracked(ID, on).** Sets bit 10h when the whole register word is not zero (256 counts as on), else clears it. ID -1 does nothing.
- **IsTracked(ID).** Bit 10h. ID -1 gives 0.
- **IsTrackedHere(ID).** Bit 10h, and the row's level equals LEVEL. ID -1 gives 0.
- **GetProgress** 0x308F5290 and **GetTarget** 0x308F6F24, unused. ID -1 gives 0 and FFFFFFFFh. **They write**: both set flag 40h, for IDs up to 179 signed.

### ResetLevel(level)

1. For each row with this level, state ≠ 2 and save_mode ≠ 0: timer = 0, progress = 0, clear flag 01h.
2. Take back boss rewards that were not kept. "Take back" clears only flag 01h.

| Level | Unless BITS has | Upgrades taken back |
|---|---|---|
| 1 | 1 | 10, 11, 14, 51 |
| 2 | **4** | 106 |
| 3 | **2** | 42 |

Levels 2 and 3 use bits 4 and 2, not 2 and 4. The records and the category counts do not change.

### ComputeNextUnlock, 0x308F6330

No static caller, but SetChallengeState, LoadSave and ResetAll contain the same steps. Write it once.

1. Look at upgrades 1 to 108. Skip those with cost 0, flag 01h set, or challenges_required ≤ completed (unsigned).
2. Take the smallest challenges_required. **On a tie the lowest ID wins.** That matters only for KIND.
3. next_unlock_threshold = that value, or -1.
4. KIND = 1 if its category is 0, 2 or 4, else 2. With no candidate, KIND keeps its old value.

### AwardCostume(r4 = upgrade ID), 0x308F5F40

r4 is an **upgrade ID**, not a costume ID or a challenge ID. IDs outside this table do nothing.

| Upgrade ID | Costume bit | Byte | Mask |
|---|---|---|---|
| 0x3B (59) | 5 | +0 | 20h |
| 0x3D (61) | 7 | +0 | 80h |
| 0x40 (64) | 8 | +1 | 01h |
| 0x43 (67) | 16 | +2 | 01h |
| 0x45 (69) | 19 | +2 | 08h |
| 0x48 (72) | 18 | +2 | 04h |
| 0x4A (74) | 1 | +0 | 02h |
| 0x4B (75) | 3 | +0 | 08h |
| 0x4E (78) | 2 | +0 | 04h |
| 0x51 (81) | 11 | +1 | 08h |
| 0x53 (83) | 13 | +1 | 20h |
| 0x55 (85) | 12 | +1 | 10h |

The twelve bits together are bytes AE 39 0D, the same masks as `cheats.mm`.

### CostumeHidden(index)

A predicate inside HUDCostumesOp_State1_Enter, at site 0x30426D58. It is not a function, so there is nothing to replace. Implement it only if the costume menu is ported later.

- Hidden when the DLC byte 0x30AA6AAC is 0 and `(1 << (index & 63)) & 24210h` is not 0. Those are costumes **4, 9, 14 and 17**.
- The index is not bounded: 68, 73, 78 and 81 are hidden as well.
- A new save sets those four costume bits every time. They are **owned but hidden**. Do not "fix" the bitmask, and do not add them to the cheat.

### Step 2A tests

All results come from the original code. Row 7 is a counter: flags 8h, state 1, level 1, reward 100, save_mode 1, target 10, progress 3, timer 2.5, limit 30. LEVEL is 2.

**LoadProgress.** Row 7 starts with flags 6Bh. Record A holds state 2, flags FFFFh, progress 77, timer 5.0. Record B holds other values, so reading the wrong record shows up.

| partial | save_mode | Changes to row 7 |
|---|---|---|
| 0 | 0 | flags 6Bh→7Bh, state 1→2, progress 3→77, timer 2.5→5.0 |
| 0 | 1 | flags 6Bh→7Bh, state 1→2, progress 3→77, timer 2.5→5.0 |
| 0 | 2 | flags 6Bh→7Bh, state 1→2, progress 3→77, timer 2.5→5.0 |
| 1 | 0 | state 1→2 |
| 1 | 1 | state 1→2, progress 3→77, timer 2.5→5.0 |
| 1 | 2 | state 1→2, progress 3→0, timer 2.5→0.0 |
| 1 | 3 | state 1→2 |
| 255 | 1 | state 1→2, progress 3→77, timer 2.5→5.0 |

**Stores.** Row 7 has state 2 and flags 7Bh. Before: A = {1, FFFFh, 77, 5.0}, B = {1, 20h, 66, 6.0}. Columns show {state, flags, progress, timer}.

| Function | save_mode | Record A of row 7 | Record B of row 7 |
|---|---|---|---|
| StoreProgress | 0 | 2, 10h, 3, 2.5 | 1, 20h, 66, 6.0 |
| StoreProgress | 1 | 2, 10h, 3, 2.5 | 1, 20h, 66, 6.0 |
| StoreProgress | 2 | 2, 10h, 3, 2.5 | 1, 20h, 66, 6.0 |
| SyncAllRecords | 0 | 2, 10h, 3, 2.5 | 2, 10h, 3, 2.5 |
| SyncAllRecords | 1 | 1, 10h, 77, 5.0 | 1, 10h, 66, 6.0 |
| SyncAllRecords | 2 | 1, 10h, 77, 5.0 | 1, 10h, 66, 6.0 |
| SyncRow(7) | 0 | 2, 10h, 3, 2.5 | 2, 10h, 3, 2.5 |
| SyncRow(7) | 1 | 2, 10h, 3, 2.5 | 2, 10h, 3, 2.5 |
| SyncRow(7) | 2 | 2, 10h, 3, 2.5 | 2, 10h, 3, 2.5 |

**Queries.**

| Call | Setup | Result | Changes |
|---|---|---|---|
| IsCharacterUpgrade(0) | category 0 | 1h | nothing |
| IsCharacterUpgrade(1) | category 0 | 0h | nothing |
| IsCharacterUpgrade(1) | category 2 | 0h | nothing |
| IsCharacterUpgrade(1) | category 4 | 0h | nothing |
| IsCharacterUpgrade(1) | category 1 | 1h | nothing |
| IsCharacterUpgrade(1) | category 3 | 1h | nothing |
| IsCharacterUpgrade(1) | category 11 | 1h | nothing |
| IsCharacterUpgrade(108) | category 0 | 0h | nothing |
| IsCharacterUpgrade(109) | category 0 | 1h | nothing |
| IsCharacterUpgrade(-1) | category 0 | 1h | nothing |
| IsTracked(7) | flags 10h | 1h | nothing |
| IsTracked(7) | flags EFh | 0h | nothing |
| IsTracked(-1) | flags 10h | 0h | nothing |
| IsTrackedHere(7) | flags 10h, row level 1, LEVEL 2 | 0h | nothing |
| IsTrackedHere(7) | flags 10h, row level 2, LEVEL 2 | 1h | nothing |
| IsTrackedHere(7) | flags 0h, row level 2, LEVEL 2 | 0h | nothing |
| IsTrackedHere(-1) | flags 10h, row level 2, LEVEL 2 | 0h | nothing |
| SetTracked(7, 1) | flags 8h | | row7.flags 8h→18h |
| SetTracked(7, 0) | flags FFh | | row7.flags FFh→EFh |
| SetTracked(7, 256) | flags 8h | | row7.flags 8h→18h |
| SetTracked(-1, 1) | flags 8h | | nothing |
| GetProgress(7) | progress 3, flags 8h | 3h | row7.flags 8h→48h |
| GetTarget(7) | target 10, flags 8h | Ah | row7.flags 8h→48h |
| GetProgress(-1) | progress 3, flags 8h | 0h | nothing |
| GetTarget(-1) | target 10, flags 8h | FFFFFFFFh | nothing |
| GetTarget(7) | timed, target -1, flags 48h | FFFFFFFFh | nothing |

**UpgradeTier.** Flags are those of the base and the two extras.

| Tier | Base flags | Second flags | Third flags | Result |
|---|---|---|---|---|
| 1 | 0 | 1 | 1 | 0 |
| 1 | 1 | 0 | 0 | 1 |
| 1 | 1 | 1 | 0 | 2 |
| 1 | 1 | 0 | 1 | 2 |
| 1 | 1 | 1 | 1 | 3 |
| 1 | 3 | 1 | 1 | 0 |
| 1 | 1 | 3 | 1 | 2 |
| 1 | 5 | 5 | 5 | 3 |
| 2 | 1 | 1 | 1 | 3 |
| 3 | 1 | 1 | 0 | 2 |
| 4 | 1 | 0 | 1 | 2 |
| 0 | 1 | 1 | 1 | 0 |
| 5 | 1 | 1 | 1 | 0 |
| -1 | 1 | 1 | 1 | 0 |

**ResetLevel.** Upgrades 10, 11, 14, 42, 51 and 106 start with flags 5h.

| Level | Row 7 before | BITS | Changes |
|---|---|---|---|
| 1 | level 1, state 1, mode 1, flags 9h | 0 | row7.flags 9h→8h, row7.progress 3→0, row7.timer 2.5→0.0, up10.flags 5h→4h, up11.flags 5h→4h, up14.flags 5h→4h, up51.flags 5h→4h |
| 1 | level 1, state 2, mode 1, flags 9h | 0 | up10.flags 5h→4h, up11.flags 5h→4h, up14.flags 5h→4h, up51.flags 5h→4h |
| 1 | level 1, state 1, mode 0, flags 9h | 0 | up10.flags 5h→4h, up11.flags 5h→4h, up14.flags 5h→4h, up51.flags 5h→4h |
| 1 | level 1, state 0, mode 2, flags 7Bh | 1 | row7.flags 7Bh→7Ah, row7.progress 3→0, row7.timer 2.5→0.0 |
| 2 | level 1, state 1, mode 1, flags 9h | 0 | up106.flags 5h→4h |
| 2 | level 1, state 1, mode 1, flags 9h | 4 | nothing |
| 3 | level 3, state 1, mode 1, flags 9h | 0 | row7.flags 9h→8h, row7.progress 3→0, row7.timer 2.5→0.0, up42.flags 5h→4h |
| 3 | level 3, state 1, mode 1, flags 9h | 2 | row7.flags 9h→8h, row7.progress 3→0, row7.timer 2.5→0.0 |
| 3 | level 3, state 1, mode 1, flags 9h | 4 | row7.flags 9h→8h, row7.progress 3→0, row7.timer 2.5→0.0, up42.flags 5h→4h |

**ComputeNextUnlock.**

| completed | Upgrades {id: category, cost, required, flags} | threshold | KIND (was 7) |
|---|---|---|---|
| 9 | none | -1 | 7 |
| 9 | 1: 0, 100, 20, 0 | 20 | 1 |
| 9 | 1: 1, 100, 20, 0; 2: 0, 100, 20, 0 | 20 | 2 |
| 9 | 1: 1, 100, 20, 0; 2: 4, 100, 10, 0 | 10 | 1 |
| 9 | 1: 2, 100, 9, 0; 2: 5, 100, 30, 0 | 30 | 2 |
| 9 | 1: 2, 100, 10, 1; 2: 3, 100, 30, 0 | 30 | 2 |
| 9 | 1: 2, 0, 10, 0; 2: 3, 100, 30, 2 | 30 | 2 |
| 9 | 0: 2, 100, 10, 0 | -1 | 7 |
| 9 | 108: 2, 100, 10, 4 | 10 | 1 |
| 9 | 1: 64, 100, 10, 0 | 10 | 2 |
| 200 | 1: 0, 100, 180, 0 | -1 | 7 |

**Differential matrix.** Generate random whole states, run both sides, and compare all of S, the globals above, results and preserved registers.

| Dimension | Values |
|---|---|
| state | 0, 1, 2, 3, 7, -1, 80000000h |
| save_mode | 0, 1, 2, 3 |
| flags | All 256 values |
| record flags | 0, 10h, random 16 bits |
| target, progress | 0, 1, equal, one below, half, -1, random |
| timers | 0, -0, 1/60, 1/30, just under a minute, 3e37, ±infinity, subnormal, quiet NaN with payload |
| row ID | 0, 179, 180, 181, -1, -2 |
| upgrade ID | 0, 1, 107, 108, 109, 110, -1, -2 |
| category | 0 to 12, 31, 32, 63, 64, 65, -1 |
| challenges_required | 0, completed, completed + 1, ties, 65535 |

**Planted mistakes that the Rust tests must also catch:** loading all flags, storing into both records, treating save_mode 2 like 1, ignoring flag 02h in UpgradeTier, stopping at ID 107, taking the last of a tie, swapping BITS 2 and 4, resetting completed rows.

## Step 2B · Stateful functions

| Address | Name | Arguments | Result |
|---|---|---|---|
| 0x308F73D0 | SetChallengeState | r3 self, r4 ID, r5 state, r6 flags (u8) | |
| 0x308F88A4 | OnMessage | r3 self, r4 message, r5 payload | r3 |
| 0x308F869C | State0_Update | r3 self, f1 dt | |
| 0x308F7008 | CommitRecords | | |
| 0x308F70C8 | RevertRecords | | |
| 0x308F50D4 | ExportRecords | r3 progress out, r4 flags out | |
| 0x308F7E1C | LoadSave | r3 progress in, r4 flags in | |
| 0x308F71E0 | ResetAll | | |
| 0x308F97E0 | AwardGallery | r3 level, r4 difficulty | r3, bits of new lists |
| 0x30427608 | AwardVideos | | |
| 0x308F5430 | FormatProgress | r3 ID, r4 text out | |

0x308F9028 is a **site** inside OnMessage, the case for 0x3EF. It is not a function and cannot be hooked by address.

### Bridge

Use the same rules as the other two specs: resolve the API on every call, call through the guest context, replace the function by the build-time symbol rename, and never through `ppu_register_function`. A static call inside GameLogic would skip a registered replacement.

### Engine calls

| Call | Cell, slot | Arguments |
|---|---|---|
| Send | 0x30AA5120, +0x00 | r3 to, r4 0, r5 message, r6 payload |
| SendSized | 0x30AA5120, +0x28 | The same, r7 byte count, r8 **2** |
| Copy | 0x30AA5138, +0x18 | r3 to, r4 from, r5 bytes |
| HashToId, FindResource | 0x30AA5148, +0x18 and +0x20 | r3 type 15h, r4 hash 79028B66h; then r3 ID, r4 0 |
| ResolveEntity | 0x30AA515C, +0x04 | r3 handle |
| Text, Format | 0x30AA513C, +0x40; 0x30AA5164, +0x3C | Used by FormatProgress |

| GameLogic call | Role |
|---|---|
| 0x308D3E00 | Base message handler. r3 self, r4 message, r5 payload. Its r3 is the result |
| 0x30829CB0 | Challenge trophies (inferred). No arguments |
| 0x30829ACC | Upgrade trophies (inferred). No arguments |
| 0x3083867C | Refresh after a load or reset (inferred). No arguments |
| 0x308387E8 | Banner. r3 style, r4 text ID |
| 0x3072CDE4 | Is time frozen? Only the **low byte** of r3 counts. This is not HealthManager's list |

Send is synchronous (inferred). Two receivers answer by writing into the payload, so the payload must be in guest stack memory and must be read back.

### Shared building blocks

**Widget(n).** If HudWidgetCount > n (unsigned), the handle at HudWidgetTable + 0xAC·n. Otherwise **read the handle at guest address 0** and send anyway. Do not skip the send.

**Track(ID, kind).** Send 4D8290EFh to the handle at self+0x50 with {ID, 0, kind, 0}. The reply is the second word.

- IDs above 179 (unsigned) send nothing.
- Kinds 1 and 5 also need state ≠ 2, and either state ≠ 0 or flag 20h.
- Kind 2 has no state condition.
- Kind 1 with reply 2 sets flag 10h. Kind 2 with reply 1 clears it. Kind 5 ignores the reply.

**AwardUpgrade(ID).** Unused copy at 0x308F6538.

1. Stop if ID is 0, ID > 108 (signed) or category > 10 (signed).
2. If total > owned for the category, owned += 1. The rest happens even when it is full.
3. Tell the owner: send 23B4D9CBh with {category, ID}. Skip a handle of -1.

| Category | Receiver |
|---|---|
| 0, 2, 4 | None |
| 1, 3 | HealthManager |
| 5, 6 | Hero, after ResolveEntity. If the result is not the same handle, **store -1 in the hero handle** and send nothing |
| 7 | Handle at 0x30A2AF68 |
| 8 | No message. AwardCostume(ID) |
| 9, 10 | Handle at 0x30A2AF58 |

4. Check the upgrade trophies.

### SetChallengeState(self, ID, state, flags)

| Flag | Meaning |
|---|---|
| 1 | Show the banner |
| 2 | Write both records and request an autosave |
| 4 | Force, even when the state does not go up |
| 8 | Used by the sender only: allow outside a level |
| 10h | Write both records, no autosave |

There is no "quiet" bit. **Quiet means 2 without 1.**

1. Continue only if state > current state (signed) or flags has 4. Otherwise do nothing at all.
2. Write the state. row.order = next_order, then next_order += 1 as a u8. This happens for **every** accepted change, not only completions.
3. If state is 2, run the completion below.
4. Check the challenge trophies. Again for every accepted change.
5. If flags has 2 or 10h, store the row into **both** records, whatever its save_mode.
6. If flags has 2 and autosave is enabled: send D8772E78h to the save manager with {its handle, 0, 2}.

**Completion:**

1. completed += 1. Clear flag 10h.
2. If flags has 1: show the banner, then set flag 04h. Style words are {icon, FFAE00FFh, 4.0f, -1, 0}.
3. Send B859F4D0h to WebOfSkillsControl with {ID, then seven times FFh}. For each of the eight words that is not FFh afterwards, set flag 20h on that row. There is no bounds check.
4. Send 0x3EB {reward} to widget 26.
5. **Read the reward again**, then apply it to live, checkpoint and level-start essence. Positive: add, wrapping, no cap. Zero or negative: subtract from each one separately and stop at 0.
6. If completed equals the threshold: last_kind = KIND, run ComputeNextUnlock, send 0x3EC {u8 1} to widget 28. Then, if LEVEL is 1 and BITS lacks 10000h, send 0x3ED {u8 1} to widget 28 and set that bit **after** the send.
7. If LEVEL is 1 and BITS lacks 8000h: set the bit **before** the send, then send 0x3ED {u8 1} to widget 27.

Consequences:

- When nobody answers step 3, word 0 is still the ID. The row reveals itself.
- Force on a completed row pays again and counts again. None of the 50 static calls to the 0x3EF sender uses flag 4. They use {2, 3} 37 times, {1, 0} 10 times, and {2, 1}, {1, 10h} and {2, 18h} once each. Other places may send 0x3EF directly.
- The threshold test is "equals". Jumping past it skips the prompt and leaves the old threshold.
- Without 2 or 10h, a checkpoint restore undoes the state but not the reward or the completed count. No static call to the sender does this: the one {2, 1} call, at 0x300887E4, passes ID -1 and sends nothing.

### OnMessage

Every message ends with the base handler, whose result is returned. **0x3F2 is the exception: it returns 0 and never calls it.** Unknown IDs go straight to the base handler.

0x3E8 to 0x3EE first set flag 40h, for IDs up to 179 signed.

| Message | Payload | Behavior |
|---|---|---|
| 0x3E8 | ID, u32 amount | Add progress, below |
| 0x3E9 | ID, u8 keep | If state ≤ 1 (signed): progress = 0. If keep is 0, progress = 0 in both records too, whatever the save_mode |
| 0x3EA | ID, u8 reset | If state ≠ 2: set 01h; if reset, timer = 0; Track kind 1 |
| 0x3EB | ID | timer = 0 |
| 0x3EC | ID | Clear 01h |
| 0x3ED | ID | Clear 01h, timer = 0, Track kind 2 |
| 0x3EE | ID | End a timed challenge, below |
| 0x3EF | ID, state, u8 flags at +8 | SetChallengeState |
| 0x3F0 | ID, u8 owned | Below |
| 0x3F1 | | For rows 0 to 108: set 01h, and AwardUpgrade if it was clear |
| 0x3F2 | | For every timed row: clear 01h, timer = 0, Track kind 2. Return 0 |

**0x3E8, add progress.**

1. State 2: nothing.
2. Add min(amount, target − progress), unsigned. If progress is already above the target the difference wraps, and the full amount is added.
3. save_mode 0: write progress into both records now.
4. progress ≥ target (unsigned): SetChallengeState(ID, 2, 3). Otherwise Track kind 5.

A timed row has target -1, so 0x3E8 only counts up and never completes it.

**0x3EE, end a timed challenge.**

1. If 01h is set: over = timer > limit. Success when over equals flag 02h: beat the limit normally, or exceed it on a survive row. On success SetChallengeState(ID, 2, 3). Then timer = 0 and clear 01h.
2. Track kind 2, even if it was not running.

A timer equal to the limit is not over. The records are written before the timer is zeroed, so they keep the finishing time.

**0x3F0, set upgrade ownership.**

1. Set 01h.
2. owned ≠ 0 and it was clear before: AwardUpgrade.
3. owned = 0: clear 01h. **The category count does not go down**, so revoking and granting again counts twice, up to the total.

There is no bounds check on the ID here. The sender has one.

### State0_Update(self, dt)

For each timed row with 01h set, in ID order:

1. Ask 0x3072CDE4. A nonzero low byte skips this row for this frame. Ask **per row**, not once per frame.
2. timer = f32(dt + timer). If limit ≥ timer, or either is NaN, go to the next row.
3. Survive rows, when LEVEL ≠ 0: SendSized 0x3EF {ID, 2, u8 3}, 12 bytes, to SkillsHandle.
4. Clear 01h. Track kind 2.

The timer keeps its value past the limit. A normal row that times out just stops: no state change.

### Records, save and reset

- **CommitRecords.** StoreProgress, then Copy A into B, 870h bytes.
- **RevertRecords.** Copy B into A, then a full LoadProgress.
- **ExportRecords.** Copy B out, then the 109 upgrade flag bytes.
- **LoadSave.**
  1. Copy the input into B, then B into A. Full LoadProgress.
  2. Clear flags 05h on every row. **completed += rows in state 2.** It adds to the old value.
  3. Upgrade 0 gets its saved flag byte. For 1 to 108: flags = 0; if the saved byte has 01h, Send 0x3F0 {ID, 1} to SkillsHandle; then flags = the saved byte.
  4. Refresh, then ComputeNextUnlock.
- **ResetAll.**
  1. Every row: state, progress and timer = 0. Clear flags 15h. Revealed and touched stay.
  2. Every upgrade: flags = 0 if it has a cost, otherwise clear only 02h. Then clear 01h on 10, 11, 14, 42, 51 and 106.
  3. completed = 0 and all owned counts = 0. Refresh, ComputeNextUnlock, web dirty = 1.
  4. It does not touch the records, next_order, essence or costumes.

LoadSave without a ResetAll before it doubles the completed count. The game's own flow is expected to reset first (inferred). Do not add a reset inside LoadSave.

### AwardGallery(level, difficulty)

1. Return 0 if level > 13 (signed), the resource is missing, or its first word is 0.
2. Item = array + level · stride. The array is at base+4 plus the u16 at base+4. The stride is the array's first word.
3. Each list is {u16 offset, u16 count}. Entries are u32, at the list's own address + offset.

| Condition (signed) | List at | Collection | Result bit | Highest ID |
|---|---|---|---|---|
| difficulty ≥ 0 | item+0x08 | A, 0x30AA6C14 | 1 | 63 |
| difficulty > 0 | item+0x0C | B, 0x30AA6C34 | 2 | 127 |
| difficulty > 1 | item+0x04 | C, 0x30AA6C04 | 4 | 63 |

A new item sets its bit and the result bit. **An ID out of range also sets the result bit but writes nothing.** Lists are processed in the order A, B, C.

### AwardVideos

The gallery menu calls this on every entry. It only ever adds bits.

1. Return if the resource is missing.
2. For each level 0 to 13 completed on any difficulty: AwardGallery with the **hardest** completed one, then the level's video.

| Level | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Video | 12 | 7 | 9 | 0 | 3 | 6 | 10 | 1 | 4 | 8 | 11 | 2 | 5 | 16 |

3. Extra videos:

| Video | Needs levels |
|---|---|
| 13 | **0 only**. A leftover loop suggests it was meant to need all of them (inferred). Keep the original behavior |
| 14 | 1, 2, 3, 8 |
| 15 | 4, 6, 7, 9 |
| 16 | 5, 10, 11, 12 |
| 17 and 18 | 13 |

### Senders

All send to SkillsHandle. ID -1 sends nothing.

| Address | Message | Payload, bytes | Extra condition |
|---|---|---|---|
| 0x308F4E40 | 0x3F2 | none, 0 | No ID argument. Payload pointer 0 |
| 0x308F5174 | 0x3E8 | ID, amount: 8 | LEVEL ≠ 0 |
| 0x308F5214 | 0x3E9 | ID, u8: 8 | None |
| 0x308F5310 | 0x3EF | ID, state, u8 flags: 12 | Skipped when state is 2, flags lacks 8 and LEVEL is 0 |
| 0x308F53BC | 0x3EE | ID: 4 | None |
| 0x308F56A4 | 0x3F0 | ID, u8 owned | **Plain Send.** Skips 0 and IDs above 108 signed |
| 0x308F6AB4 | 0x3EC | ID: 4 | None |
| 0x308F6B28 | 0x3EB | ID: 4 | None |
| 0x308F6B9C | 0x3ED | ID: 4 | None |
| 0x308F6D20 | 0x3EA | ID, u8: 8 | LEVEL ≠ 0 |

Everything except 0x308F56A4 uses SendSized with r8 = 2. The padding bytes after a u8 are stack junk in the original: do not compare them.

**UnlockUpgrade lets negative IDs through**, and OnMessage then writes outside the table. ID -1 is therefore not "nothing" here. Reproduce it or reject it on purpose, but say which in the code.

### FormatProgress(ID, out)

- Counter: format the counter string with progress and target. In state 2 it shows the target twice.
- Timed: remaining = f32(limit − timer). Below 0 is 0:00. Otherwise round **up** to a whole second and show minutes and seconds.
- Other kinds: the text ID at +0x18 is passed directly as the format.

## Traps

**Completion**
1. Sending a completion twice is safe only because of the state test. Test it with 0x3E8, 0x3EE and 0x3EF.
2. The state comparison is signed. State -1 is lower than 0.
3. Read the reward after the widget message, not before.

**Timed rows against counters**
4. Target -1 is unsigned FFFFFFFFh in every comparison.
5. "Equal to the limit" counts as in time, in both the update and 0x3EE.
6. 0x3EE uses `timer > limit`. A NaN timer therefore counts as success on a normal row.

**Records**
7. Completion writes both records for every save_mode. LoadProgress, SyncAllRecords and ResetLevel do look at it.
8. StoreProgress writes A only. Only CommitRecords makes it a checkpoint.
9. Reverting does not restore essence, completed or next_order.

**Costumes and upgrades**
10. Costume bits come from category 8 **upgrades**, through 0x3F0.
11. Four costumes are owned and hidden without the DLC flag.
12. Owned counts only go up, except in ResetAll.

**Essence**
13. There is no cap. FFFFFFF0h plus 100 is 84.
14. A penalty is floored in each copy separately, so the three can drift apart.

**Re-entrancy**
15. SetChallengeState can run again inside its own sends. Reload everything from guest memory after each call.

## Contract with port/cheats.mm

`cheats.mm` finds functions in the static function table. A build-time rename puts the Rust version in that table, so **no change to the file is needed**.

| Cheat | Depends on | Result with the original code |
|---|---|---|
| Add 5,000 Spider Essence | Live essence at 0x30AB0424 | Live copy only. A checkpoint restore or restart takes it back unless a commit came first |
| Unlock All Costumes | Bytes at 0x30AA6C54 | ORs AE, 39, 0D |
| Unlock All Upgrades | 0x308F56A4 with 1 to 108, owned 1 | All 108 owned |
| Complete Web of Destiny & Unlock All Extras | Everything below | |

What the last one needs from Rust:

1. S+0x4A24 is 180 and SkillsHandle is neither 0 nor -1. Otherwise the cheat waits.
2. Row layout: kind +0x00, state +0x08, target +0x30, progress +0x34. The cheat writes progress itself, **for counters only**.
3. 0x3EF {ID, 2, flags 2} completes the row, pays, and stores both records without a banner.
4. AwardGallery accepts levels 0 to 13 with difficulty 2.
5. A second run changes nothing.

The cheat uses the plain Send slot, so its r7 = 12 and r8 = 0 do not reach OnMessage. It can add up to 180 autosave requests in one frame. That is existing behavior.

**The cheat runs inside someone else's send.** It can start in the middle of SetChallengeState. This was tested by completing all other rows from inside the reveal, reward and autosave messages. Each time the original ended with 180 completed, every reward paid exactly once in all three copies, and 180 different order numbers.

## Step 2B tests

### Fixture for the tables

- S is zero except: count 180, completed 9, threshold 50, next_order 5. All other rows have target -1.
- Row 7 as in Step 2A. LEVEL 2, BITS 0, KIND 0, autosave enabled.
- Essence: live 1000, checkpoint 800, level start 600.
- HudWidgetCount 40. Widgets 26, 27, 28 are `w26`, `w27`, `w28`.
- The tracker replies 0, WebOfSkillsControl does not reply, and the hero resolves, unless the table says otherwise.

Shorthand in the tables:

| Text | Meaning |
|---|---|
| **done** | Row 7: state 1→2, order 0→5. completed 9→10, next_order 5→6 |
| essence +100 | All three copies |
| A7 = B7 = {…} | Both records of row 7: state, flags, progress, timer |
| track(k, id n) | 4D8290EFh with kind k |
| reveal → web | B859F4D0h |
| trophyC, trophyU | 0x30829CB0, 0x30829ACC |
| base | 0x308D3E00 |

"Calls" lists every call in order.

### SetChallengeState

| # | state, flags | Setup, when not default | Changes | Calls |
|---|---|---|---|---|
| 1 | 2, 3h | | **done**, essence +100, flags 8h→2Ch, A7 = B7 = {2, 0, 3, 2.5} | banner · reveal → web · 3EB {100} → w26 · trophyC · autosave |
| 2 | 2, 2h | | **done**, essence +100, flags 8h→28h, A7 = B7 = {2, 0, 3, 2.5} | reveal → web · 3EB {100} → w26 · trophyC · autosave |
| 3 | 2, 1h | | **done**, essence +100, flags 8h→2Ch | banner · reveal → web · 3EB {100} → w26 · trophyC |
| 4 | 2, 0h | | **done**, essence +100, flags 8h→28h | reveal → web · 3EB {100} → w26 · trophyC |
| 5 | 2, 10h | | **done**, essence +100, flags 8h→28h, A7 = B7 = {2, 0, 3, 2.5} | reveal → web · 3EB {100} → w26 · trophyC |
| 6 | 2, 3h | row state 2 | nothing | none |
| 7 | 2, 6h | row state 2, force | start 600→700, ckpt 800→900, essence 1000→1100, flags 8h→28h, order 0→5, completed 9→10, next_order 5→6, A7 = B7 = {2, 0, 3, 2.5} | reveal → web · 3EB {100} → w26 · trophyC · autosave |
| 8 | 1, 2h | row state 0 | state 0→1, order 0→5, next_order 5→6, A7 = B7 = {1, 0, 3, 2.5} | trophyC · autosave |
| 9 | 1, 2h | | nothing | none |
| 10 | 0, 4h | | state 1→0, order 0→5, next_order 5→6 | trophyC |
| 11 | 3, 0h | | state 1→3, order 0→5, next_order 5→6 | trophyC |
| 12 | -1, 0h | | nothing | none |
| 13 | 2, 0h | reward -700 | **done**, start 600→0, ckpt 800→100, essence 1000→300, flags 8h→28h | reveal → web · 3EB {-700} → w26 · trophyC |
| 14 | 2, 0h | reward 0 | **done**, flags 8h→28h | reveal → web · 3EB {0} → w26 · trophyC |
| 15 | 2, 0h | live essence FFFFFFF0h | **done**, start 600→700, ckpt 800→900, essence -16→84, flags 8h→28h | reveal → web · 3EB {100} → w26 · trophyC |
| 16 | 2, 0h | reward changed to 40 during 3EB | **done**, start 600→640, ckpt 800→840, essence 1000→1040, flags 8h→28h, reward 100→40 | reveal → web · 3EB {100} → w26 · trophyC |
| 17 | 2, 0h | web replies 3, 4, then FFh | **done**, essence +100, row3.flags 0h→20h, row4.flags 0h→20h | reveal → web · 3EB {100} → w26 · trophyC |
| 18 | 2, 0h | web clears word 0 | **done**, essence +100 | reveal → web · 3EB {100} → w26 · trophyC |
| 19 | 2, 0h | threshold 10, KIND 1, upgrade 1 = {1, 100, 30, 0} | **done**, essence +100, KIND 1→2, flags 8h→28h, threshold 10→30, last_kind 0→1 | reveal → web · 3EB {100} → w26 · 3EC {1} → w28 · trophyC |
| 20 | 2, 0h | as before, LEVEL 1 | **done**, essence +100, KIND 1→2, BITS 0h→18000h, flags 8h→28h, threshold 10→30, last_kind 0→1 | reveal → web · 3EB {100} → w26 · 3EC {1} → w28 · 3ED {1} → w28 · 3ED {1} → w27 · trophyC |
| 21 | 2, 0h | as before, LEVEL 1, BITS 18000h | **done**, essence +100, KIND 1→2, flags 8h→28h, threshold 10→30, last_kind 0→1 | reveal → web · 3EB {100} → w26 · 3EC {1} → w28 · trophyC |
| 22 | 2, 0h | LEVEL 1 | **done**, essence +100, BITS 0h→8000h, flags 8h→28h | reveal → web · 3EB {100} → w26 · 3ED {1} → w27 · trophyC |
| 23 | 2, 2h | autosave off | **done**, essence +100, flags 8h→28h, A7 = B7 = {2, 0, 3, 2.5} | reveal → web · 3EB {100} → w26 · trophyC |
| 24 | 2, 0h | widget count 26 | **done**, essence +100, flags 8h→28h | reveal → web · 3EB {100} → 0h · trophyC |
| 25 | 2, 0h | order FFh | start 600→700, ckpt 800→900, essence 1000→1100, flags 8h→28h, state 1→2, order 0→255, completed 9→10, next_order 255→0 | reveal → web · 3EB {100} → w26 · trophyC |

### OnMessage

| # | Message | Payload | Setup, when not default | Changes | Calls |
|---|---|---|---|---|---|
| 1 | 3E8 | 7, 4 | | flags 8h→48h, progress 3→7 | track(5, id 7) · base |
| 2 | 3E8 | 7, 7 | | **done**, essence +100, flags 8h→6Ch, progress 3→10, A7 = B7 = {2, 0, 10, 2.5} | banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · base |
| 3 | 3E8 | 7, 1000 | | **done**, essence +100, flags 8h→6Ch, progress 3→10, A7 = B7 = {2, 0, 10, 2.5} | banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · base |
| 4 | 3E8 | 7, 4 | save_mode 0 | A7.progress 0→7, flags 8h→48h, progress 3→7, B7.progress 0→7 | track(5, id 7) · base |
| 5 | 3E8 | 7, 4 | state 2 | flags 8h→48h | base |
| 6 | 3E8 | 7, 4 | state 0 | flags 8h→48h, progress 3→7 | base |
| 7 | 3E8 | 7, 4 | state 0, flags 28h | flags 28h→68h, progress 3→7 | track(5, id 7) · base |
| 8 | 3E8 | 7, 4 | timed, target -1, progress 0 | flags 8h→48h, progress 0→4 | track(5, id 7) · base |
| 9 | 3E8 | 7, 4 | progress 12 above target | **done**, essence +100, flags 8h→6Ch, progress 12→16, A7 = B7 = {2, 0, 16, 2.5} | banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · base |
| 10 | 3E8 | 7, 0 | target 0, progress 0 | **done**, essence +100, flags 8h→6Ch, A7 = B7 = {2, 0, 0, 2.5} | banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · base |
| 11 | 3E9 | 7, 1 | records hold 3 | flags 8h→48h, progress 3→0 | base |
| 12 | 3E9 | 7, 0 | records hold 3 | A7.progress 3→0, flags 8h→48h, progress 3→0, B7.progress 3→0 | base |
| 13 | 3E9 | 7, 0 | state 2 | flags 8h→48h | base |
| 14 | 3E9 | 7, 0 | state -1 | A7.progress 3→0, flags 8h→48h, progress 3→0, B7.progress 3→0 | base |
| 15 | 3EA | 7, 0 | timed | flags 8h→49h | track(1, id 7) · base |
| 16 | 3EA | 7, 1 | timed, tracker replies 2 | flags 8h→59h, timer 2.5→0.0 | track(1, id 7) · base |
| 17 | 3EA | 7, 1 | timed, state 0 | flags 8h→49h, timer 2.5→0.0 | base |
| 18 | 3EA | 7, 1 | timed, state 2 | flags 8h→48h | base |
| 19 | 3EB | 7 | timed, flags 9h | flags 9h→49h, timer 2.5→0.0 | base |
| 20 | 3EC | 7 | timed, flags 9h | flags 9h→48h | base |
| 21 | 3ED | 7 | timed, flags 19h, tracker replies 1 | flags 19h→48h, timer 2.5→0.0 | track(2, id 7) · base |
| 22 | 3ED | 7 | timed, flags 19h, tracker replies 0 | flags 19h→58h, timer 2.5→0.0 | track(2, id 7) · base |
| 23 | 3EE | 7 | timed, flags 9h, timer 2.5, limit 30 | **done**, essence +100, flags 9h→6Ch, timer 2.5→0.0, A7 = B7 = {2, 0, 0, 2.5} | banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · track(2, id 7) · base |
| 24 | 3EE | 7 | timed, flags 9h, timer 30, limit 30 | **done**, essence +100, flags 9h→6Ch, timer 30.0→0.0, A7 = B7 = {2, 0, 0, 30.0} | banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · track(2, id 7) · base |
| 25 | 3EE | 7 | timed, flags 9h, timer 31 | flags 9h→48h, timer 31.0→0.0 | track(2, id 7) · base |
| 26 | 3EE | 7 | timed, flags Bh, timer 31 | **done**, essence +100, flags Bh→6Eh, timer 31.0→0.0, A7 = B7 = {2, 0, 0, 31.0} | banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · track(2, id 7) · base |
| 27 | 3EE | 7 | timed, flags Bh, timer 2.5 | flags Bh→4Ah, timer 2.5→0.0 | track(2, id 7) · base |
| 28 | 3EE | 7 | timed, flags 18h, tracker replies 1 | flags 18h→48h | track(2, id 7) · base |
| 29 | 3EF | 7, 2, 2 | | **done**, essence +100, flags 8h→28h, A7 = B7 = {2, 0, 3, 2.5} | reveal → web · 3EB {100} → w26 · trophyC · autosave · base |
| 30 | 3EF | 7, 2, 2 | state 2 | nothing | base |
| 31 | 3F0 | 20, 1 | category 0, flags 0, owned 0 of 5 | up20.flags 0h→1h, owned[0] 0→1 | trophyU · base |
| 32 | 3F0 | 20, 1 | category 1, flags 0, owned 0 of 5 | up20.flags 0h→1h, owned[1] 0→1 | upgrade{1, 20} → health · trophyU · base |
| 33 | 3F0 | 20, 1 | category 3, flags 0, owned 0 of 5 | up20.flags 0h→1h, owned[3] 0→1 | upgrade{3, 20} → health · trophyU · base |
| 34 | 3F0 | 20, 1 | category 5, flags 0, owned 0 of 5 | up20.flags 0h→1h, owned[5] 0→1 | resolve · upgrade{5, 20} → hero · trophyU · base |
| 35 | 3F0 | 20, 1 | category 6, flags 0, owned 0 of 5, hero does not resolve | HERO 16385→-1, up20.flags 0h→1h, owned[6] 0→1 | resolve · trophyU · base |
| 36 | 3F0 | 20, 1 | category 7, flags 0, owned 0 of 5 | up20.flags 0h→1h, owned[7] 0→1 | upgrade{7, 20} → h7 · trophyU · base |
| 37 | 3F0 | 20, 1 | category 9, flags 0, owned 0 of 5 | up20.flags 0h→1h, owned[9] 0→1 | upgrade{9, 20} → h910 · trophyU · base |
| 38 | 3F0 | 61, 1 | category 8, flags 0, owned 0 of 5 | costumes[0] 0h→80h, up61.flags 0h→1h, owned[8] 0→1 | trophyU · base |
| 39 | 3F0 | 20, 1 | category 8, flags 0, owned 0 of 5 | up20.flags 0h→1h, owned[8] 0→1 | trophyU · base |
| 40 | 3F0 | 20, 1 | category 11, flags 0, owned 0 of 5 | up20.flags 0h→1h | base |
| 41 | 3F0 | 20, 1 | category 1, already owned | nothing | base |
| 42 | 3F0 | 20, 0 | category 1, flags 5h, owned 1 of 5 | up20.flags 5h→4h | base |
| 43 | 3F0 | 20, 1 | category 1, owned 5 of 5 | up20.flags 0h→1h | upgrade{1, 20} → health · trophyU · base |
| 44 | 3F0 | 0, 1 | category 1 | up0.flags 0h→1h | base |
| 45 | 3F0 | 20, 1 | category 1, health handle -1 | up20.flags 0h→1h, owned[1] 0→1 | trophyU · base |
| 46 | 3F2 | | rows 7 and 9 timed, flags 19h; row 8 a counter, flags 19h; tracker replies 1 | flags 19h→8h, timer 2.5→0.0, row9.flags 19h→8h | track(2, id 7) · track(2, id 9) |
| 47 | 3F3 | 0 | | nothing | base |

### State0_Update

| dt | Row 7 (timed) | LEVEL | Other | Changes | Calls |
|---|---|---|---|---|---|
| 0.033333 | timer 2.5, flags 9h | 2 | | timer 2.5→2.533333 | frozen? |
| 0.033333 | timer 29.99, flags 9h | 2 | | flags 9h→8h, timer 29.99→30.023333 | frozen? · track(2, id 7) |
| 0.033333 | timer 29.99, flags Bh | 2 | | flags Bh→Ah, timer 29.99→30.023333 | frozen? · sized 3EF {7, 2, 3} → mgr · track(2, id 7) |
| 0.033333 | timer 29.99, flags Bh | 0 | | flags Bh→Ah, timer 29.99→30.023333 | frozen? · track(2, id 7) |
| 0.033333 | timer 29.99, flags 19h | 2 | tracker replies 1 | flags 19h→8h, timer 29.99→30.023333 | frozen? · track(2, id 7) |
| 0.5 | timer 29.5, flags 9h | 2 | exactly the limit | timer 29.5→30.0 | frozen? |
| 0.033333 | timer 29.99, flags 9h | 2 | frozen | nothing | frozen? |
| 0.033333 | timer 29.99, flags 9h | 2 | frozen result 100h | flags 9h→8h, timer 29.99→30.023333 | frozen? · track(2, id 7) |
| 0.033333 | timer 2.5, flags 8h | 2 | not running | nothing | none |
| 0.033333 | timer 2.5, flags 9h, kind 0 | 2 | a counter | nothing | none |
| 0.0 | timer 31.0, flags 9h | 2 | dt 0 | flags 9h→8h | frozen? · track(2, id 7) |
| nan | timer 2.5, flags 9h | 2 | | timer 2.5→7FC00000 | frozen? |

### FormatProgress

| kind | Row | Format calls: string, first number, second number |
|---|---|---|
| 0 | default | counter string, 3, 10 |
| 0 | state 2 | counter string, 10, 10 |
| 0 | state 2, progress 25 | counter string, 10, 10 |
| 1 | default | time string, 0, 28 |
| 1 | timer 0.0 | time string, 0, 30 |
| 1 | limit 90.0, timer 0.5 | time string, 1, 30 |
| 1 | limit 60.0, timer 0.001 | time string, 1, 0 |
| 1 | timer 31.0 | time string, 0, 0 |
| 1 | timer nan | time string, 35791394, 8 |
| 2 | default | row +0x18 as the format |

### AwardGallery

Every level has list A {3, 9}, list B {5, 127} and list C {0, 63}, unless noted. All collections start empty.

| level, difficulty | Before | Result | Changes |
|---|---|---|---|
| 0, 0 | | 1 | listA[0] 0h→8h, listA[1] 0h→2h |
| 0, 1 | | 3 | listA[0] 0h→8h, listA[1] 0h→2h, listB[0] 0h→20h, listB[15] 0h→80h |
| 0, 2 | | 7 | listC[0] 0h→1h, listC[7] 0h→80h, listA[0] 0h→8h, listA[1] 0h→2h, listB[0] 0h→20h, listB[15] 0h→80h |
| 13, 2 | | 7 | listC[0] 0h→1h, listC[7] 0h→80h, listA[0] 0h→8h, listA[1] 0h→2h, listB[0] 0h→20h, listB[15] 0h→80h |
| 14, 2 | | 0 | nothing |
| 0, -1 | | 0 | nothing |
| 0, 2 | all six owned | 0 | nothing |
| 0, 2 | IDs out of range: 64, 128, 64 | 7 | nothing |
| 0, 2 | empty lists | 0 | nothing |
| 0, 2 | resource pointer 0 | 0 | nothing |

### AwardVideos

The last column is what each AwardGallery call receives, as level:difficulty.

| easy | normal | hard | Video bytes +0, +1, +2 | Gallery difficulty per level |
|---|---|---|---|---|
| 0h | 0h | 0h | 00 00 00 | none |
| 1h | 0h | 0h | 00 30 00 | 0:0 |
| 3FFFh | 0h | 0h | FF FF 07 | all 0 |
| 0h | 0h | 3FFFh | FF FF 07 | all 2 |
| 10Eh | 0h | 0h | 91 42 00 | 1:0 2:0 3:0 8:0 |
| 100h | 8h | 6h | 91 42 00 | 1:2 2:2 3:1 8:0 |
| 2D0h | 0h | 0h | 0A 85 00 | 4:0 6:0 7:0 9:0 |
| 1C20h | 0h | 0h | 64 08 01 | 5:0 10:0 11:0 12:0 |
| 2000h | 0h | 0h | 00 00 07 | 13:0 |
| 1h | 1h | 0h | 00 30 00 | 0:1 |
| 3h | 2h | 1h | 80 30 00 | 0:2 1:1 |
| C000h | 0h | 0h | 00 00 00 | none |

### Sequences

Deliver messages for SkillsHandle back into OnMessage and compare after every step.

| Sequence | Must hold |
|---|---|
| Fresh game, then the full cheat | 180 in state 2 in rows and both records. All rewards in all three essence copies. 108 upgrades owned. Costumes AE 39 0D. Videos FF FF 07. Timed progress unchanged. Threshold -1 unless an unowned upgrade needs more than 180 |
| The full cheat twice | The second run sends no 0x3EF and changes no byte of S |
| Honest play of 40 rows, then the cheat | The same end state. Rows already complete are not paid again |
| Counter to its target, then 0x3E8 and 0x3EF again | No change |
| Commit, more progress, revert | Rows return exactly, except save_mode 0 progress and completed rows |
| Export, ResetAll, LoadSave | Same rows. completed equals the number of rows in state 2 |
| Export, LoadSave without reset | completed is too high by that number |
| Cheat started inside B859F4D0h, 0x3EB or D8772E78h | Every reward paid exactly once |

### Differential matrix

| Dimension | Values |
|---|---|
| SetChallengeState flags | 0 to 7, 10h, 12h, 18h, random, and values above 255 |
| completed against threshold | One below (most cases), equal, above, -1 |
| LEVEL and BITS | 0, 1, other; each of 8000h and 10000h set and clear |
| HudWidgetCount | 0, 25, 26, 27, 28, 29, 40 |
| Reward | 0, positive, -100, -1, 7FFFFFFFh, 80000000h |
| Essence | 0, 50, 5000, FFFFFFF0h, random |
| Tracker reply | none, 0, 1, 2, 3 |
| Web reply | none, FFh, any row, the same row twice |
| Handles | Valid, -1, hero that does not resolve |
| Frozen result | 0, 1, 255, 100h |
| Changes during a call | Reward, flags and state of the **active** row; completed, LEVEL, BITS, KIND, widget count, SkillsHandle |

The last line matters most. The first version of these tests changed random rows only, and missed a planted "reads the reward too early" mistake.

### Method

Compare the ordered call log with its arguments and payload bytes, the result where one is listed, all memory outside the stack, and r1, r2, r13 to r31, f14 to f31, CR2 to CR4 and LR. After each fake engine call, fill every volatile register with junk.

### In-game checks after the offline tests pass

1. Finish a counter challenge. The banner shows once and essence rises once.
2. Finish one, die, and reload the checkpoint. The reward and the completion are still there.
3. Let a timed challenge run out, then beat it.
4. Pause during a timed challenge. The timer stops.
5. On a disposable save, run each of the four cheats, then restart the game and load the save.

## Implementation order

1. Step 2A, all nine at once. They share the row layout.
2. ComputeNextUnlock, SyncRow, AwardCostume and Track as Rust helpers, tested against the unused originals.
3. SetChallengeState and OnMessage together. OnMessage calls it directly.
4. State0_Update, then the five record functions.
5. AwardGallery and AwardVideos.
6. The senders and FormatProgress. They are optional: small, and safe to leave recompiled.

## Functions that stay as they are

| Functions | Reason |
|---|---|
| 0x308F5734, 0x308F5B2C | Prefab loaders for challenges and upgrades |
| 0x308F7BB8 OnInit, 0x308F8310 Create, 0x308F6834, 0x308F68FC constructors | Lifecycle |
| 0x308F64A4, 0x308F6528 | Static initialization |
| 0x308F5F38, 0x308F5F3C | Empty |
| 0x30426B24 HUDCostumesOp_State1_Enter | Menu construction. Only its DLC test is specified here |
| 0x304270C8 to 0x3042753C, 0x30427B18 GalleryControl | Menu lifecycle. It calls AwardVideos |
| 0x30829ACC, 0x30829CB0, 0x3083867C, 0x308387E8, 0x3072CDE4 | Trophies, HUD and freeze helpers. Called, not replaced |
| 0x308F9AB0 and up | SkillsTracker, another class |

Unused copies: 0x308F505C, 0x308F5290, 0x308F5F40, 0x308F6330 and 0x308F6F24 in Step 2A. 0x308F6088 Track, 0x308F61E8 untrack, 0x308F6538 AwardUpgrade, 0x308F6FA8 send 0x3F1, 0x308F81E0 complete all and 0x308F8468 add progress (returns the unused amount) in Step 2B.

0x308F81E0 uses flags 18h: it persists without autosave. The cheat uses 2. Do not swap one for the other.

## Evidence

Verified by running the original code against an independent model in an offline PPC interpreter. The game was not run.

| Scope | Cases | Mismatches |
|---|---|---|
| Step 2A, 16 functions | 63,122 | 0 |
| Step 2B, 27 functions, 11 messages and unknown IDs | 149,195 | 0 |
| Sequences with delivered messages, compared after every step | 9,034 steps, 30,786 engine calls | 0 |
| DLC costume test, run in place | 396 | 0 |

- **Mistakes planted in the model: 60. Caught: 60.**
- The cases reach 4,129 of the 4,140 instructions in the 43 functions. The other 11 are dead code: loop checks for values the loop never has.
- 29 Step 2B cases used a negative upgrade ID whose garbage category led to an address outside the test memory. Both sides stopped at the same address after the same calls. Nothing after that point was compared.
- The test tables above are output of the original code.

Not covered: signalling NaN timers, FPSCR, real engine behavior behind the API slots, real prefab data (costs, categories and targets are invented), and hardware.

Inferred, not proven:

- Names of functions, of states 0 and 1, and of lists A, B and C.
- "Unused" means no static reference was found. An indirect call would not show up.
- Sends are synchronous. The replies written into the payload require it.
- The game resets before it loads a save.
- The meaning of the freeze check, the trophy checks and the refresh call.

Corrections to [symbols_gamelogic.toml](symbols_gamelogic.toml), which was not edited:

| Entry | Catalog | Correct |
|---|---|---|
| Upgrade +0x14 | act_required | Essence cost |
| SkillsManagerState +0x4A30 | suspend_notifications | Completion order counter |
| SkillsManagerState +0x4A34 | word_4a34 | Kind of the last unlock reached |
| SkillsManagerState +0x4A2C | u32 | -1 means none, so signed |
| Challenge | No fields at +0x0C, +0x10, +0x18, +0x1C, +0x24 | Prefab word, level, description, text ID, order |
| 29 functions in 0x308F4EA8 to 0x308F8468, two of them empty | No named row | The names in this document, plus the unnamed senders 0x308F5310 (0x3EF) and 0x308F6D20 (0x3EA) |

Corrections to other documents, also not edited:

| Document | Says | Correct |
|---|---|---|
| [subsystems.md](subsystems.md) | Quiet is bit 2 of ChallengeChange.flags | Value 2 means persist and autosave. Quiet is the absence of value 1 |
| [symbols.toml](symbols.toml), UnlockUpgrade | Ignores ID 0 and IDs above 108 | Right, but negative IDs pass |
| Task brief | 0x308F9028 and 0x30426D58 listed as handlers | Sites inside OnMessage and HUDCostumesOp_State1_Enter |
