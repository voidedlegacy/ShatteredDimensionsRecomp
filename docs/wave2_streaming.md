# Wave 2 · Level, Zone and Checkpoint Streaming rewrite spec

**Start with Step 2A: replace the eleven live leaf functions in Rust.** They call no engine code. Step 2B needs the guest-call bridge (`ShatteredCallOps`), which already exists.

| Step | Functions | Nature |
|---|---|---|
| 2A | 11 live leaves | Checkpoint lookups, statistic snapshots, small globals |
| 2A oracles | 5 unused copies | Zone table reset, ready test, action rewrite. Port them as internal helpers and test them against the original |
| 2B | 15 live stateful functions | Zone entry, package loads, checkpoints, restart |
| 2B oracles | 9 unused copies | No static caller. The live functions contain the same steps |
| Leave recompiled | Package loader, level controls, front screen | Their contracts are listed here |

Everything here is in GameLogic.sprx. "Manager" means `LevelStreamingManager`.

**The four rules that break most easily:**

1. Keep no zone, slot or checkpoint value in Rust across an engine call. Read it again from guest memory. Sends are synchronous, and the receiver may change it.
2. A zone ID above 19 has no bounds check in the original. Send those calls to the recompiled original, see [Out-of-range IDs](#out-of-range-ids).
3. Zone 20 means "none". Checkpoint 255 means "none". -1 is neither.
4. Going back to a lower checkpoint marks the row as reached and changes nothing else.

## Conventions

- Addresses are guest addresses. All multibyte values are big-endian.
- Arithmetic wraps at 32 bits. "signed" and "unsigned" name the comparison and matter.
- `h` marks hexadecimal in the test tables.
- Arguments are 32-bit. Ignore the upper register halves. The one exception is the unused AddZone at 0x3073347C, which takes its record in 64-bit registers.
- Functions without a listed result leave junk in r3. That junk is not part of the contract.
- GameLogic's r2 is 0x30A8C7B0.

Evidence labels: **verified** means read from the code and matched by a test run (see [Evidence](#evidence)). **Inferred** means the access is certain and the meaning is proposed.

## Data

### LevelStreamingManager, size 0xDA4, vtable 0x30A38848

Its handle is at 0x30A24DF8. The object is reached through r3.

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x1C | zones | Zone[20], stride 0x9C | Start zone records |
| +0xC4C | count | u32 | Zones added |
| +0xC50 | current | u32 | Current zone. 20 means none |
| +0xC54 | previous | u32 | Zone before it. 20 means none |
| +0xC58 | area_handles | u32[20][4] | Handles of the spawned areas. Row stride 0x10 |
| +0xD98 | waiting | u32 | Packages the current zone still waits for |
| +0xD9C | soon | u32 | Entries of action 3 seen while previous was 20 |
| +0xDA0 | pending | u32 | Package opens not finished yet |

The zone array ends exactly at the count, and the handle array exactly at +0xD98.

### Zone record, size 0x9C

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x00 | id | u32 | Never used for lookups. The index counts |
| +0x04 | area_count | u32 | 0 to 4 |
| +0x08 | areas | u32[4] | Area IDs that lead into this zone. -1 is unused |
| +0x18 | spawn_parent | u32 | Parent of the spawned areas |
| +0x1C | handle | u32 | Control object that receives the zone messages |
| +0x20 | action_count | u32 | 0 to 10 |
| +0x24 | actions | Action[10], stride 0x0C | |

| Action offset | Field | Type |
|---|---|---|
| +0x00 | package | u32 |
| +0x04 | action | u32 |
| +0x08 | slot | u8. 32h means not assigned |

| Action | Meaning |
|---|---|
| 0, 1, 4 | Needed now. Wait for it, then open it |
| 3 | The same, but does not ask for the loading screen when it was announced |
| 5 | Wait for it, never open it |
| 2 | Next zone. Prefetch, then open in the background |
| 6 | Prefetch only. The zone is told when it is there |
| 7 | Nothing. The reset value |

A reset record has id 20, area_count 4, areas, spawn_parent and handle -1, action_count 0, every package 32h and every action 7. **The slot bytes keep their old values.**

### Package slots, 0x30A99B88, 50 rows of 8 bytes

| Offset | Field | Type | Values |
|---|---|---|---|
| +0 | state | u32 | 0 free, 1 wanted, 2 prefetching, 3 cached, 4 open or opening |
| +4 | package | u16 | |
| +6 | flags | u8 | 1 counted in `waiting`, 2 arrived while the zone was still waiting |

The table ends at 0x30A99D18, where **ZoneEntityHandles** (u32[20]) starts. A slot index of 50 therefore writes into the entity word of zone 0.

### Package table, 0x30A17640, 202 rows of 0x110 bytes

| Offset | Field | Type | Use here |
|---|---|---|---|
| +0x00 | id | u32 | -1 ends the table, at 0x30A24CE0 |
| +0x04 | file name | char[0x40] | Not used |
| +0x44 | dependencies | u32[6] | Loader only (inferred) |
| +0x60 | flags | u32 | StartGame clears 20h in every row |
| +0xE8 | status | u32 | 1 cached, 2 open. Everything else counts as "neither" |
| +0xEC, +0xF0 | requester | u32, ptr | Receives the finished message |

### Package request, size 0x20, on the guest stack

{requester, 0, 0, 0, 0, -1, -1, priority}. The requester is the result of ResolveEntity(80000001h), asked **before every request**. Priority is 3 for a prefetch of action 2 or 6, else 2.

### Checkpoint row, size 0x14

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x00 | entity | u32 | Its transform is the respawn point |
| +0x04 | area | u32 | Trigger area. -1 means none |
| +0x08 | zone | s32 | -2 means never spawn a trigger |
| +0x0C | trigger | u32 | Handle of the spawned area, or -1 |
| +0x10 | flags | u8 | Bits below |

| Flag | Meaning |
|---|---|
| 1 | Reached |
| 2 | Trigger is spawned |
| 4 | Transient. It is active, but a level restart goes back to the one before |
| 8 | Restart with full health |

The table belongs to the level's main control: pointer at +0x90, count at +0x94.

### Checkpoint and start state

| Address | Name | Type | Meaning |
|---|---|---|---|
| 0x30A2B3A0 | control | u32 | Receiver of CheckpointReached. -1 means none |
| 0x30A2B3A4 | active | u32 | Active checkpoint. 255 means none |
| 0x30A2B3A8 | restart | u32 | Last checkpoint without flag 4. 255 means none |
| 0x30A2B3AC | hud_object | u32 | Resource ID |
| 0x30AB05DC | hud_flag | u8 | Show the checkpoint widget |
| 0x30AB05E0 | restart_zone | u32 | Zone of `restart` |
| 0x30AA6BB8 | **requested_zone** | u32 | **Start zone** of the next level start or respawn |
| 0x30AA6ED8 | section | u32 | Zone the level control was last told about |
| 0x30AA6E40 | phase | u32 | 0 to 4. 2 while playing |
| 0x30AA6EC8 | recorded | u8 | A real checkpoint was stored since the level start |
| 0x30AA6BBC | data_present | u8 | A level control stored private data |
| 0x30A25940, 44, 48 | saved level, checkpoint, difficulty | u32 | Written by SetStart |
| 0x30A2595C, 60 | LEVEL, difficulty | u32 | Running game |
| 0x30A2594C, 50, 54 | sound handles | u32 | -1 means none |
| 0x30A2596C, 0x30A25974 | fade handle, zone entity | u32 | |
| 0x30AB0438, 0x30AB042C | respawn transform, position | f32[9], f32[3] | |
| 0x30A2AF3C | saved_health | s32 | -1 means full |
| 0x30AAB1E8 | autosave enabled | u8 | |

Three blocks of 40h bytes hold private data of the level: live 0x30AA6E48, checkpoint 0x30AA6E88, level start 0x30AA6BC0.

HudWidgetCount 0x30A24E5C, HudWidgetTable 0x30AA0404, HealthManager 0x30A2AF48, hero 0x30A2AF54, save manager 0x30A2AF28 and the loading screen 0x30A1763C are handles or tables described in the other specs.

### Statistic snapshots, 37Ch bytes

Checkpoint 0x30AB00A8, level start 0x30AAFD2C, live block 0x30AAF9A0. Sources marked with an address are outside the live block.

| Snapshot | Live source | Size | Restored at a checkpoint |
|---|---|---|---|
| +0x000 | 0x30AB0424 essence | u32 | Yes |
| +0x004 | 0x30A2AF3C saved_health | s32 | Yes |
| +0x008 | +0x00C | 324h bytes | No |
| +0x32C | +0x330 | 25 bytes | Yes |
| +0x348 | +0x34C | u32 | Yes |
| +0x34C | +0x37C | u32 | No |
| +0x350 | +0x380 | u32 | No |
| +0x354 | +0x350 | u32 | No |
| +0x358 | +0x384 | f32 | Yes |
| +0x35C | +0x388 | f32 | Yes |
| +0x360 to +0x36C | +0x368 to +0x374 | u32[4] | No |
| +0x370 to +0x378 | 0x30AB05C8 | u32, u32, f32 | No |

The three padding bytes at +0x345 are not written by a store, but a block copy includes them.

## Step 2A · Leaf functions

Zero engine calls. The snapshot functions use only memcpy.

| Address | Name | Arguments | Result | Static callers |
|---|---|---|---|---|
| 0x308BBED0 | GetCheckpoint | | active, or restart if active is 255 | 77 |
| 0x308BC664 | GetCheckpointOrZero | | The same, 255 becomes 0 | 36 |
| 0x308BBEF8 | HasCheckpoint | | 0 if both are 255, else 1 | 6 |
| 0x308BBEB8 | SetMainControl | r3 handle | | 1 |
| 0x308BBF44 | SetHudFlag | r3 low byte | | 1 |
| 0x3082FEFC | SetLevelInfo | r3 word | | 3 |
| 0x3084D188 | StoreCheckpointStats | | | 1 |
| 0x3084D8D4 | StoreBothStats | | | 9 |
| 0x3084D048 | RestoreCheckpointStats | | | 2 |
| 0x3084CE6C | RestoreLevelStats | | | 1 |
| 0x3084C9D4 | ClearStats | r3 index, 0 in every test | | 3 |
| 0x3073263C | IsZoneReady | r3 self, r4 zone | 0 or 1 | 0, oracle |
| 0x30732740 | PromoteActions | r3 self, r4 zone | | 0, oracle |
| 0x30732114 | Reset | r3 self | | 0, oracle |
| 0x3073250C | ClearSlotFlags | r3 self | | 0, oracle |
| 0x307327B8 | ClearCurrent | r3 self | | 0, oracle |

Names are proposed.

### Behavior

- **SetHudFlag(v).** hud_flag = v, then byte +0xA4 of widget 10 = v. **With 10 or fewer widgets the widget address is 0** and the write still happens.
- **SetLevelInfo(v).** Word 0x30AA6E1C = v. Bytes 0x30AA6E20 and 0x30AA6E21 = 0.
- **IsZoneReady(zone).** For each action, in order:
  1. Scan the 50 slots from row 0. A row whose package matches ends the scan.
  2. A match must be in state 3 for action 6 and in state 4 for **every other action**, including 5 and 7. Otherwise return 0.
  3. A free row (state 0) that does not match also ends the scan. Not found counts as **ready**.
  - Compare the u16 of the slot with the whole u32 package. The match is tested before the state.
- **PromoteActions(zone).** Rewrites actions 0, 1 and 4 to 3. This change is permanent until the next reset.
- **ClearCurrent.** current = previous = 20. Nothing else.
- **ClearSlotFlags.** All 50 flag bytes, `soon` and `waiting` = 0.
- **Reset.** Slot states and flags = 0, the slot package words stay. All 20 records to the reset values, all area handles and entity words = -1. count = 0, current = previous = 20, the three counters = 0.
- **StoreCheckpointStats.** Fills the checkpoint snapshot. **StoreBothStats** does the same, then copies the block to the level start snapshot.
- **RestoreCheckpointStats.** Only the rows marked "Yes" above. **RestoreLevelStats** copies level start over checkpoint first, then restores every row.
- **ClearStats(0).** saved_health and the word after it = -1. Live +0x0C: 200 words of -1, then one 0 word. Everything from +0x330 to +0x388 that a snapshot covers = 0, plus +0x354, +0x358, +0x35C, +0x360, +0x364 and +0x378. The three words at 0x30AB05C8 = 0.

### Validation helpers

Write these as pure Rust functions. Only the first four exist in the original, spread over its callers.

| Check | Original test | When it fails |
|---|---|---|
| Start zone at a level start | requested_zone ≤ 19, unsigned | Nothing is streamed |
| Start zone at a respawn | -1 or equal to `section`: respawn in place. Else ≤ 19, unsigned | Neither streams nor respawns |
| Resume checkpoint | table not null and count > saved checkpoint, unsigned | Start without a checkpoint. 255 always fails |
| Area lookup | row < count, and zone < count in the manager | Not found |
| Zone ID in 0x3EA, 0x3EF, 0x3F1, 0x3F2 | **None** | See [Out-of-range IDs](#out-of-range-ids) |
| Zone count in 0x3E8 | **None** | See the same section |
| Checkpoint ID in SetCheckpoint | **None** | See the same section |

### Step 2A tests

All results come from the original code. P1 to P60 are different package IDs from the table.

**IsZoneReady(0).** Slots are listed from row 0.

| Actions of zone 0 (package, kind) | Slots (package, state) | Result |
|---|---|---|
| (P1, 0) | (P1, 4) | 1 |
| (P1, 0) | (P1, 3) | 0 |
| (P1, 6) | (P1, 3) | 1 |
| (P1, 6) | (P1, 4) | 0 |
| (P1, 2) | (P1, 3) | 0 |
| (P1, 2) | (P1, 4) | 1 |
| (P1, 5) | (P1, 3) | 0 |
| (P1, 7) | (P1, 3) | 0 |
| none | (P1, 1) | 1 |
| (P1, 0) | all free | 1 |
| (P1, 0) | (P2, 4) | 1 |
| (P1, 0) (P2, 1) | (P1, 4) (P2, 2) | 0 |
| (P1, 0) (P2, 1) | (P2, 4) (P1, 4) | 1 |
| (P1, 0) | 50 rows, all (P2, 4) | 1 |
| (P1 + 65536, 0) | (P1, 3) | 1 |
| (P1, 0) | (P1, 0): a freed row that still names P1 | 0 |

**Checkpoint lookups.**

| active | restart | GetCheckpoint | HasCheckpoint | GetCheckpointOrZero |
|---|---|---|---|---|
| 255 | 255 | 255 | 0 | 0 |
| 5 | 255 | 5 | 1 | 5 |
| 255 | 5 | 5 | 1 | 5 |
| 5 | 3 | 5 | 1 | 5 |
| 0 | 3 | 0 | 1 | 0 |
| 255 | 0 | 0 | 1 | 0 |
| -1 | 3 | -1 | 1 | -1 |

**SetHudFlag.** hud_flag was 2 and the widget byte 7.

| Call | Widget count | Changes |
|---|---|---|
| SetHudFlag(1) | 11 | widget shown 7→1, hud_flag 2→1 |
| SetHudFlag(0) | 40 | widget shown 7→0, hud_flag 2→0 |
| SetHudFlag(256) | 40 | widget shown 7→0, hud_flag 2→0 |
| SetHudFlag(1) | 10 | hud_flag 2→1, byte A4h of guest address 0 is written |

**PromoteActions.** Actions 0 to 7 become 3, 3, 2, 3, 3, 5, 6, 7.

**Snapshots.** Fill the live block, both snapshots and the outside words with different random bytes. After each function compare all of them. Include -0.0, denormals and infinities in the floats. A signalling NaN is not covered.

## Step 2B · Stateful functions

| Address | Name | Arguments | Static callers |
|---|---|---|---|
| 0x307355D4 | OnMessage | r3 self, r4 message, r5 payload. Result in r3 | Vtable slot +0x0C |
| 0x307341E8 | EnterZone | r3 self, r4 zone | 2, both in OnMessage |
| 0x3073384C | StartLoads | r3 self. Result 0 or 1 | 1, EnterZone |
| 0x307347EC | OnPackageLoaded | r3 self, r4 package | 1, OnMessage |
| 0x308BC77C | SetCheckpoint | r3 ID, r4 table | 3 |
| 0x308BCE08 | CheckpointForArea | r3 area, r4 table, r5 count. Result 0 or 1 | 1 |
| 0x308BBFE4 | UpdateTriggers | r3 zone, r4 table, r5 count | 2 |
| 0x308BC1CC | RemoveTriggers | r3 table, r4 count | 3 destructors |
| 0x308BC29C | UpdateRangeObjects | r3 rows, r4 count | 2 |
| 0x30830D4C | SetStart | r3 zone, r4 checkpoint | 5, one is the level select |
| 0x308BC594 | RestartLevel | | 1 |
| 0x308BC6A4 | ResetCheckpoints | | 6 |
| 0x3083428C | ReloadCheckpoint | r3 payload for Respawn, r4 low byte "fresh" | 91 |
| 0x308BBCF0 | SendCheckpointReached | r3 ID | 207 |
| 0x308BBD64 | BroadcastCheckpoint | r3 ID | 1 |

Unused copies: 0x30732294 PrepareZone, 0x3073254C SendZoneReady, 0x307327C8 RemoveAllAreas, 0x30732848 OpenActions, 0x30732AB4 PrefetchActions, 0x30732C94 ReleaseUnlisted, 0x30732D98 ReleaseAll, 0x3073347C AddZone, 0x308BBF88 FindHudObject.

### Bridge

Use the same rules as the other specs: resolve the API on every call, call through the guest context, and replace the function by the build-time symbol rename, never through `ppu_register_function`. Keep the renamed original callable. Rule 2 needs it.

`port/testing/level_warp.cpp` wraps two entries of the function table itself, see [its contract](#contract-with-level_warp). The table entries 0x307355D4 and 0x3058A1C8 must stay callable.

### Engine calls

| Call | Cell, slot | Arguments |
|---|---|---|
| Send | 0x30AA5120, +0x00 | r3 to, r4 selector or 0, r5 message, r6 payload |
| SendSized | 0x30AA5120, +0x28 | The same, r7 byte count, r8 **0** |
| SendDelayed | 0x30AA5120, +0x4C | r3 to, r4 selector, r5 message, r6 payload, r7 bytes, r8 kind, r9, a doubleword in the ninth argument slot at r1+0x70, f1 seconds |
| System | 0x30AA5120, +0x50 | r3 = 4 (meaning unknown) |
| Copy | 0x30AA5138, +0x18 | r3 to, r4 from, r5 bytes |
| QueryPackage | 0x30AA5144, +0x24 | r3 package, 0, 0. Only the **low byte** of r3 counts |
| ResolveEntity | 0x30AA515C, +0x04 | r3 handle, r4 selector or 0 |
| Remove | 0x30AA515C, +0x18 | r3 entity, r4 selector |
| GetTransform | 0x30AA515C, +0x3C | r3 entity, 0, then four pointers to f32[3] |
| Enable | 0x30AA515C, +0x78 | r3 entity, r4 selector, r5 on |
| FindResource | 0x30AA515C, +0xCC | r3 type, r4 name hash |

| GameLogic call | Role |
|---|---|
| 0x3072FA30 | Open package. r3 package, r4 request |
| 0x30730EEC | Prefetch package. r3 package, r4 request |
| 0x30730370 | Release package. r3 package |
| 0x30750204 | Spawn. r3 area, r4 parent, 0, 1. Returns a handle |
| 0x307872C4 | Base message handler. Its r3 is the result |
| 0x308F6DC0, 0x308F7008, 0x308F63E8, 0x308F70C8, 0x308F4EA8, 0x308F4FE4 | ResetLevel, CommitRecords, SyncAllRecords, RevertRecords, LoadProgress, StoreProgress. See [wave2_progression.md](wave2_progression.md) |
| 0x3072D758, 0x3072D810, 0x30833F4C | Stop sound, start sound (12), fade (0) (names inferred) |

SendDelayed arguments used here:

| Message | r7 bytes | r8 | r9 | Slot 9 | Delay |
|---|---|---|---|---|---|
| 0x3EC to the manager | 0 | 2 | 4 | 0 | 0 |
| 0x3ED to the manager | 4 | 2 | 4 | 0 | 0 |
| SectionStreamingFinish | 4 | 3 | 4 | 0 | 0 |
| PreRespawn | 1 | 2 | 4 | 4 | 0.1f |
| Respawn | 4, or 0 when who is 0 | 4 | 4 | 4 | 0.15f |
| PostRespawn | 0 | 6 | 4 | 4 | 0.2f |

### Shared building blocks

**Unassigned slot.** For an action with slot 32h, scan from row 0. A free row is claimed: state 1, package, slot number. A row with the same package is reused. **The scan takes the first of the two**, so a free row before the match gives the package a second row. With no free row the slot stays 32h.

**Prepare(zone).** For each action: assign the slot, then look up the package status.

| Status | New slot state |
|---|---|
| 2 | 4 |
| 1 | 3 |
| Anything else, or not in the table | Ask QueryPackage: 2 if the reply is not 0, else 1 |

A 2 from here starts no prefetch. The zone then waits for 1E0CD921h, so the reply probably means "already on its way" (inferred).

**OpenActions(action).** For each action of this kind whose package status is not 2: pending += 1 (**not for action 2**), ask for the requester, open, slot state = 4. A slot that is already open is not opened twice.

**PrefetchActions(action).** For each action of this kind: ask for the requester, prefetch, slot state = 2. **There is no state test.** An open package is prefetched again and goes back to state 2.

**ReleaseUnlisted.** For each slot with state above 1 (signed): if the current zone does not list the package under any action, release it and set state 1. The row stays reserved.

**Poke.** SendDelayed 0x3EC to the handle at 0x30A24DF8.

**SetListener(entity, delay).** If the receiver is 80000001h, resolve it first. Send 618127E3h {receiver, 0, delay}.

### EnterZone(self, zone)

1. If zone equals `current`, do nothing. There is no message either.
2. previous = current, current = zone.
3. ClearSlotFlags. ReleaseUnlisted. Prepare(current).
4. StartLoads. If its low byte is not 0: PrefetchActions 2, then 6.
5. **Always** send SectionChange (565C2425h) to the handle of the current zone. The payload pointer is &current itself.

`pending` is not cleared.

### StartLoads(self)

1. soon = 0. For each action 0, 1, 3, 4 or 5 of the current zone:
   - Action 3 while previous is 20: soon += 1.
   - Slot state 1: prefetch with priority 2, state = 2.
   - Slot state was 1 or 2: slot flag 1, waiting += 1.
2. If there was no such action, return 1.
3. If waiting is not 0:
   - soon ≥ waiting (unsigned) and previous is 20: return 0, quietly.
   - Otherwise send Activate (05999555h) {u8 1} to the loading screen and return 0.
4. OpenActions 1, 0, 3, 4, **in this order**.
5. If pending is 0, poke. Return 1.

This explains 0x3F0 and 0x3EF. With both sent first, all actions are "soon" and the change is quiet. Without 0x3F0, `previous` is a real zone and a missing package brings up the loading screen.

### OnPackageLoaded(self, package)

1. Find the slot by package, all 50 rows, free rows included. State = 3. With no match the index is 50.
2. For each action of the current zone with this package:
   - Action 6: send F045EB6Eh {package} to the zone handle.
   - Action 2, waiting is 0: open it **with requester -1**, state = 4, SendDelayed 0x3ED {package} to the manager.
   - Action 2, waiting is not 0: slot flag 2.
3. If waiting is not 0 and the slot has flag 1: waiting −= 1. If it is now 0:
   1. OpenActions 1, 0, 3, 4.
   2. OpenActions 2, only slots with flag 2, not counted in `pending`.
   3. PrefetchActions 2, then 6. This includes a package just opened in the step before.
   4. If pending is 0, poke.
4. If IsZoneReady(current): SendDelayed SectionStreamingFinish (0BFEB9F4h) with &current to the zone handle.

An open with requester -1 sends no 6085F2E6h back to the manager. That is why it is not counted.

The package ID sits in one stack word whose address goes into these sends. Read it back from there for every comparison.

### OnMessage

Every message ends with the base handler, whose result is returned. **0x3EB and 0x3F2 are the exceptions.** Unknown IDs go straight to the base handler.

| Message | Payload | Behavior |
|---|---|---|
| 0x3E8 | Zone record, 9Ch bytes | Add a zone, below |
| 0x3E9 | | RemoveObject to all 80 area handles, -1 included. Release every slot with state above 1. Reset |
| 0x3EA | zone | EnterZone |
| 0x3EB | | Return `current` |
| 0x3EC | | SectionReady (4F80C570h) with &current to the zone handle. **Read current again.** 2A312297h with the address of the zone's entity word |
| 0x3ED | package | 0A6AA731h with a copy of the word to the zone handle |
| 0x3EF | zone | PromoteActions |
| 0x3F0 | | ClearCurrent |
| 0x3F1 | zone | RemoveObject to its four area handles. The handles stay stored |
| 0x3F2 | zone | Return IsZoneReady |
| 6085F2E6h | package | pending −= 1. If it is now 0, poke. 0 wraps to -1 |
| 848495D5h ZoneEntered | area ID | For each zone below `count`: if one of its first area_count areas matches, EnterZone. **Do not stop at the first match** |
| 1E0CD921h | package | OnPackageLoaded |

**0x3E8, add a zone.**

1. Copy the whole record to zones[count] first.
2. For each area: spawn it under spawn_parent, store the handle, SetListener with 0.001f. `count` is read again after each spawn.
3. Prepare(count). count += 1.

### SetCheckpoint(ID, table)

1. Stop if the row has flag 1. Set flag 1.
2. old = GetCheckpoint. Stop if old is not 255 and ID < old (unsigned).
3. If flag 2 is set: drop the trigger. RemoveListener, RemoveObject, trigger = -1, clear flag 2.
4. Read the transform of the entity. Store nine floats at 0x30AB0438 and three at 0x30AB042C.
5. SetStart(row.zone, ID).
6. SendSized C4AA6DD1h {ID} to the control. Flags 4 and 8 and the test in step 7 are taken before this send. **Read the ID back from the payload afterwards.** Step 8 stores that one.
7. Choose one path:

| Case | Steps |
|---|---|
| old is 255 or the same ID, `recorded` is 0 | ResetLevel(LEVEL), CommitRecords, ClearStats(0), StoreBothStats, live→checkpoint→start. If not transient: recorded = 1, autosave |
| old is 255 or the same ID, `recorded` is 1 | LoadProgress(1), RestoreCheckpointStats, checkpoint→live |
| New ID, transient | Health. StoreProgress, StoreCheckpointStats, live→checkpoint |
| New ID, not transient | Health. Show the widget. CommitRecords, StoreBothStats, live→checkpoint→start, recorded = 1, autosave |

8. active = ID. If not transient: restart = ID, restart_zone = row.zone.

- **Health.** Flag 8: saved_health = -1. Otherwise, if HealthManager is not -1: send 96F2DD1Ah {-1} and store the word it leaves in the payload.
- **Show.** Only if hud_flag: SendSized BF1FCDA7h {u8 1} to widget 10, then store the payload byte at widget +0xA4.
- **Autosave.** Only if enabled: send D8772E78h {handle, 0, 3} to the save manager. Progression uses 2 in the last word.

### Restart and start functions

- **SetStart(zone, ID).** If LEVEL ≠ saved level: ResetLevel(saved level), CommitRecords. Then store saved level, difficulty, checkpoint and requested_zone.
- **RestartLevel.** active = 255. SetStart(restart_zone, restart). SyncAllRecords, RevertRecords, RestoreLevelStats, start→checkpoint→live. **It does not stream.** The caller does that.
- **ResetCheckpoints.** recorded = data_present = 0. SetStart(0, 255). hud_flag = 0, active = restart = 255, control = -1, restart_zone = 0, widget byte 0. Then find resource 101h, 160F93BFh for hud_object.
- **ReloadCheckpoint(who, fresh).**
  1. System(4). Stop the first two sounds if they are not -1. Start sound 12 if the third is -1.
  2. If fresh is 0 (low byte): fade.
  3. If requested_zone is neither -1 nor equal to `section`: above 19 return, else send 0x3F0, 0x3EF {zone}, 0x3EA {zone} to the manager and return. **No respawn message, no phase change and no restore on this path.**
  4. phase = 1. If fresh is 0: LoadProgress(1), RestoreCheckpointStats, checkpoint→live.
  5. SendDelayed PreRespawn {fresh}, Respawn {who} to the fade handle, PostRespawn.
- **CheckpointForArea.** The first row with flag 2 and this area: SetCheckpoint, return 1. A row whose trigger is not spawned is ignored.
- **SendCheckpointReached.** Send 089DEC2Eh {ID} to the control. Nothing if it is -1.
- **BroadcastCheckpoint.** Sends 089DEC2Eh to every entity a query with mask 80000h returns.

### UpdateTriggers(zone, table, count)

For each row, in order:

1. Skip zone -2. Skip rows with flag 1.
2. Row zone equals the argument, area is not -1 and flag 2 is clear: set flag 2. If the hero handle is not -1, resolve it, and **store -1 when the result differs**. Spawn the area under the hero, store the trigger, SetListener with 0.0.
3. Another zone and flag 2 set: drop the trigger.

RemoveTriggers drops the trigger of every row with flag 2, reached or not.

### UpdateRangeObjects(rows, count)

Rows of 54h bytes: entity, selector at +4 (38h bytes), first +0x3C, end +0x40, actions +0x44, +0x48, +0x4C, state +0x50.

1. Stop if GetCheckpoint is 255.
2. New state: 3 if end ≤ checkpoint, else 1 if first > checkpoint, else 2 (unsigned). Skip the row if it did not change.
3. Action of that state: 1 enables, then sends 6FA5A884h and 9F745AB0h. 2 sends ABE47D47h and disables. 3 does the same and removes. Other values do nothing.

## Level start and special cases

These functions stay recompiled. Their contracts were tested as well.

### From the front screen to the first zone

1. HUDGameScreen sets LEVEL and sends StartGame {package ID}. A new save always sends 300.
2. 0x3058A1C8 FrontScreenControl calls 0x30589E7C: sends to the front-end widgets, clears package flag 20h, opens the package without a request, releases package 3.
3. The level's main control starts (0x30826BF8). It queues 6C289373h to itself, sets hud_flag = 1 and `control`, and builds its checkpoint table. On a resume it calls SetCheckpoint(saved checkpoint).
4. The level adds its zones with 0x3E8 (sender not traced).
5. 6C289373h: if requested_zone ≤ 19, send 0x3F0, 0x3EF and 0x3EA to the manager.
6. Packages arrive, the manager opens them, then 0x3EC sends SectionReady to the control.
7. SectionReady: the control sends SectionStart {zone} to up to 12 entities. The main control answers it with UpdateTriggers.

| LEVEL | Package | Level | LEVEL | Package | Level |
|---|---|---|---|---|---|
| 0 | 300 | Tutorial | 7 | 600 | Deadpool |
| 1 | 500 | Kraven | 8 | 700 | Hammerhead |
| 2 | 50 | Hobgoblin | 9 | 400 | Sandman |
| 3 | 150 | Electro | 10 | 90 | Lady Octopus |
| 4 | 19 | Vulture | 11 | 637 | Carnage |
| 5 | 30 | Juggernaut | 12 | 720 | Osborn |
| 6 | 70 | Scorpion | 13 | 1200 | Mysterio |

Package 1000 is the gallery.

### What the level control does with zone messages

| Message | Effect |
|---|---|
| SectionChange | section = zone |
| 2A312297h | ResolveEntity, stored at 0x30A25974 |
| SectionReady | Clears the list at +0x48, then sends SectionStart to every entity with mask 40000h. **No bound: the 13th entity overwrites its own counter** |
| 0A6AA731h | SectionStart to entities that are not in the list yet. Skipped while the byte at +0x8C is set |
| CheckpointReached | SetCheckpoint, unchecked |
| ZoneEntered | CheckpointForArea |
| SectionStart | UpdateTriggers, then virtual +0x2C |
| C4AA6DD1h | BroadcastCheckpoint |

### Hobgoblin

- 17 checkpoints, 13 zones. Checkpoint 16 is the restart after the nightmare: zone 12, full health, not transient. Checkpoint 15 is in the same zone and transient.
- **Boss life.** CheckpointReached on a new row asks the fight monitor (0x30A13778) for its value with 0x3EC, stores it in the first word of the live level data and sets data_present. After a reload, PostInit (C1954E3Bh) sends 0x3F0 {value} if data_present is set, else 0x3E8.
- **Fight phase.** From the zone the manager reports: 0 to 3 gives 0, 4 to 6 gives 1, 7 to 11 gives 2, above 11 gives 3. Zone 20 "none" also gives 3. A checkpoint above 16 would keep the old phase, but this level has none.
- **SectionStart in the monitor.** Zones 0, 5, 7 and 12 always refill the life. Other zones only when phase is not 2 and data_present is 0.
- Keep the guard for 0x302F1658 in `port/gamelogic_table.cpp`. It is separate from this code.

### Sandman

Bit 0 of the byte at +0x224 of the main control is a flag of unknown meaning.

| Message | Effect |
|---|---|
| 03FF6927h | Store the bit in the first byte of the live level data, data_present = 1 |
| 95C9616Bh | Set it |
| 3E30B149h | Clear it |
| 4822E055h | Return it. No base handler |
| 7F4D72F1h | Write the position of the row GetCheckpointOrZero names into the payload |

### Lady Octopus

The live table at +0x290 (37 rows) is in **order of visits**, because the player chooses the way. At a new game only row 0 is filled. The rows are copied from a fixed table of 37 rows at +0x574. A checkpoint ID in this level is a visit number. The copy rules were not analysed.

### Checkpoint tables

Read back after running the original builders. "0×10" means ten rows of zone 0.

| Level | Rows | Table | Zones | Flags |
|---|---|---|---|---|
| Tutorial | 5 | +0x98 | 0, 1, 2, 3, 3 | 0, 4, 4, 4, 4 |
| Kraven | 19 | +0x98 | 0, 1, 2, 3, 4, 5, 6, 7, 7, 8, 9, 9, 10, 11×5, 12 | 0, 0, 4, 0, 0, 0, 0, 0, 4, 0, 4, 12, 0, 4×5, 8 |
| Hobgoblin | 17 | +0x12C | 0, 1, 3, 3, 4, 5×4, 6, 7, 8, 10, 10, 11, 12, 12 | 0, 4, 12, 0, 4, 0, 4, 4, 0, 4, 0, 4, 4, 0, 4, 4, 8 |
| Electro | 23 | +0x98 | 0, 1, 2×4, 3, 4, 5, 6, 7, 8×3, 9, 10, 11, 12×4, 13, 13 | 0, 4, 0, 0, 8, 0, 4, 0, 0, 4, 4, 4, 8, 0, 4, 4, 4, 0, 4, 4, 4, 4, 8 |
| Vulture | 25 | +0x98 | 0×3, 1, 2, 2, -2, 3, 4, 4, 5×6, -2, 6, 7, 7, -2, -2, 8×3 | 0, 4, 4, 0, 0, 4, 0, 8, 0, 4×6, 0, 0, 0, 0, 4, 0, 0, 8, 12, 12 |
| Juggernaut | 12 | +0x9C | 0, 1, 1, 2, 3, 4, 5, 6, 7, 8, 8, 9 | 8, 0, 4, 0, 0, 4, 0, 4, 0, 4, 4, 8 |
| Scorpion | 17 | +0x108 | 0, 1, 2×4, 3, 4, 5, 6×4, 7, 8, 8, 9 | 0, 4, 0, 4, 4, 0, 4, 8, 0, 4, 4, 0, 0, 4, 8, 0, 8 |
| Deadpool | 25 | +0x98 | 0×10, 1, 2×8, 3, 3, 4, 4, 5, 5 | 0, 0, 4, 4, 4, 0, 4×4, 8, 0, 0, 4, 4, 0, 4, 4, 4, 0, 4, 0, 4, 8, 12 |
| Hammerhead | 20 | +0x98 | 0×4, 1, 2, 3, 4, 5, 6×7, 7, 8, 8, -2 | 0, 4, 4, 4, 0, 0, 0, 8, 0, 0, 4×5, 0, 0, 8, 12, 0 |
| Sandman | 15 | +0x98 | 0, 0, 1, 2, 2, 3, 4, 5, 6×3, 7, 8, 9, 10 | 0, 12, 0, 0, 4, 0, 12, 4, 0, 4, 4, 0, 4, 4, 8 |
| Lady Octopus | 37 | +0x574 | 0, 1, 4, 2×4, 3, 6, 5, 3, 6, 4, 5, 15×4, 9×3, 10, 10, 13×5, 14×3, 7, 8, 11, 12, 16, 16 | 0, 4, 0×5, 12, 12, 4, 0×10, 4, 0, 4, 4, 4, 4, 0, 0, 0, 4×6, 8, 8 |
| Carnage | 19 | +0x98 | 0×3, 1, 2×3, 3, 4×3, 5, 6×4, 7, 8, 9 | 0, 4, 4, 4, 0, 4, 4, 4, 0, 4, 4, 4, 4, 8, 12, 0, 4, 4, 8 |
| Osborn | 20 | +0x98 | 0×4, 1, 1, 2×4, 3, 4×4, 5, 6, 6, 7, 8 | 0, 4, 4, 4, 0, 4, 0, 4, 4, 4, 0, 0, 4, 4, 0, 4, 0, 4, 4, 8 |
| Mysterio | 7 | +0x98 | 0×4, 1, 2, 3 | 0, 4, 4, 4, 12, 12, 12 |

## Out-of-range IDs

What the original does. "Runs away" means it reads an action count from unrelated memory and loops through whatever follows.

| Input | Original |
|---|---|
| 0x3EA {20}, no current zone | Nothing: 20 equals `current` |
| 0x3EA {20}, a zone is current | `current` = 20. The action count is read from the handle of area 1 of zone 1, +0xC6C. Runs away |
| 0x3EA {21} | The action count is read from the handle of area 0 of zone 11, +0xD08. Runs away, even when that handle is -1 |
| 0x3EA {22 or more} | Reads outside the object |
| 0x3EF {20 or more} | The same, and **overwrites every word that is 0, 1 or 4** |
| 0x3F2 {20 or more} | The same reads, returns 0 or 1 without meaning |
| 21st 0x3E8 | The record overwrites count, current, previous and the area handles. The new count is the record's id + 1 |
| 0x3E8 with count 21 or more | Overwrites area handles and writes the new handles past the object |
| 51st package | State 1 to 4 is written over the entity word of zone 0. The package is never tracked |
| 1E0CD921h with an unknown package | 3 is written over the entity word of zone 0 |
| 0x3F1 {zone} | Sends to whatever the four words hold |
| SetCheckpoint(ID ≥ count) | Uses the memory after the table as a row, and stores the ID in every global |
| SetCheckpoint(-1) | Also passes the "lower ID" test. `active` = -1, which HasCheckpoint counts as a checkpoint |
| Resume with a saved checkpoint ≥ count | Ignored. The start zone still comes from requested_zone |

**What Rust should do:** at the entry of EnterZone, PromoteActions, IsZoneReady, 0x3E8 and 0x3F1, test zone ≤ 19 (count ≤ 19 for 0x3E8). If it fails, log once and call the recompiled original with the same arguments. This keeps the behavior identical and keeps unsafe reads out of Rust.

For slot index 50, reproduce the write to 0x30A99D18. It is well defined and stays inside known data.

## Contract with level_warp

`port/testing/level_warp.cpp` is a test tool. It must keep working:

1. It wraps 0x3058A1C8 and 0x307355D4 through the function table. Both must stay in the table and callable.
2. It rewrites the StartGame package ID and requested_zone, and the zone word of 0x3EF and 0x3EA before the real handler runs. Read the payload inside the handler, not earlier.
3. It reads `count` at +0xC4C and the zones from +0x30 with stride 9Ch: action count at +0x0C, actions at +0x10. That is the same data as here, counted from 14h bytes later.
4. For later jumps it sends 0x3EF, then 0x3EA, **without 0x3F0**. That is allowed: `previous` is then a real zone, and a missing package shows the loading screen.

Its WARP_NEXT option sends 1E0CD921h with a zone number. **That message means "package loaded"**, so the number is taken as a package ID. It does not change the zone, and it usually ends in the slot 50 write above.

## Traps

**Zones**
1. SectionChange is sent even when loading has just begun. It does not mean "ready".
2. Open order is 1, 0, 3, 4. Prefetch order is 2, 6.
3. In OnPackageLoaded, if the current zone's action_count is 0 at one of these steps, the remaining open and prefetch steps are skipped.
4. An action 6 package that is already open keeps its zone "not ready" for good. SectionStreamingFinish never comes.
5. A second 0x3EA in the middle of a load leaves `pending` as it was.

**Checkpoints**
6. Transient rows change `active` and the save, but not `restart`.
7. `recorded` stays 0 after a resume at a transient row. The next checkpoint sets it.
8. Flag 1 is set before the "lower ID" test. A skipped row can never be activated later.
9. saved_health is stored **before** the snapshot, so the snapshot contains it.
10. ReloadCheckpoint takes a different path when the hero died in another zone than the checkpoint. See step 3 there.

## Step 2B tests

### Fixture for the tables

- Manager after Reset. Zone n has handle `Zn`. All slots are free and all actions have slot 32h. Every package status is 0. QueryPackage replies 0.
- ResolveEntity returns the same handle. Spawn returns 7001h. HealthManager replies 57.
- Checkpoint table with 8 rows. Entities E000h + n, areas A000h + n, no triggers. LEVEL 2, saved level 2, saved_health 33, hud_flag 1, autosave on, 40 widgets.

| Row | 0 | 1 | 2 | 3 | 4 | 5, 6, 7 |
|---|---|---|---|---|---|---|
| Zone | 0 | 1 | 1 | 2 | 2 | 3 |
| Flags | 0 | 0 | 4 | 8 | 12 | 0 |

"Changes" lists only the fields named in this document, without the transform and the snapshots. "Calls" lists every call in order, without the ResolveEntity(80000001h) before each open, prefetch and listener. `prefetch P1 (2)` has priority 2. `later` is SendDelayed. `query` is QueryPackage. `health?` is 96F2DD1Ah. `system 50h` is System(4). `z0.a1 slot→2` means action 1 of zone 0 got slot 2. Message numbers are hexadecimal. **commit+save** stands for CommitRecords · copy live→checkpoint · copy checkpoint→start · Save {3}.

### Prepare

| Setup of zone 0 | query reply | Changes | Calls |
|---|---|---|---|
| (P1, 0), all slots free | 0h | z0.a0 slot→0, slot0.state 0→1, slot0.package 0→P1 | query P1 |
| (P1, 0), all slots free | 1h | z0.a0 slot→0, slot0.state 0→2, slot0.package 0→P1 | query P1 |
| (P1, 0), all slots free | 100h | z0.a0 slot→0, slot0.state 0→1, slot0.package 0→P1 | query P1 |
| (P1, 0), P1 status 1 | 0h | z0.a0 slot→0, slot0.state 0→3, slot0.package 0→P1 | none |
| (P1, 0), P1 status 2 | 0h | z0.a0 slot→0, slot0.state 0→4, slot0.package 0→P1 | none |
| (P1, 0), slot 0 = (P2, 4), slot 1 = (P1, 4) | 0h | z0.a0 slot→1 | none |
| (P1, 0) twice | 0h | z0.a0 slot→0, z0.a1 slot→0, slot0.state 0→1, slot0.package 0→P1 | query P1 · query P1 |
| (P1, 0), 50 slots used by others | 0h | slot50.state -1→3 | none |
| (P1, 0) with action slot 3, slot 3 = (P1, 4) | 0h | nothing | none |

### EnterZone and StartLoads

| # | Before | EnterZone | Changes | Calls |
|---|---|---|---|---|
| 1 | no zone; zone 0 = (P1, 0); P1 not cached | 0 | z0.a0 slot→0, current 20→0, waiting 0→1, slot0.state 0→2, slot0.package 0→P1, slot0.flags 0h→1h | query P1 · prefetch P1 (2) · Activate {1} → loading screen · SectionChange {0} → Z0 |
| 2 | the same, P1 status 1 | 0 | z0.a0 slot→0, current 20→0, pending 0→1, slot0.state 0→4, slot0.package 0→P1 | open P1 · SectionChange {0} → Z0 |
| 3 | the same, P1 status 2 | 0 | z0.a0 slot→0, current 20→0, slot0.state 0→4, slot0.package 0→P1 | later 3EC → mgr · SectionChange {0} → Z0 |
| 4 | no zone; zone 0 = (P1, 3); not cached | 0 | z0.a0 slot→0, current 20→0, waiting 0→1, soon 0→1, slot0.state 0→2, slot0.package 0→P1, slot0.flags 0h→1h | query P1 · prefetch P1 (2) · SectionChange {0} → Z0 |
| 5 | no zone; zone 0 = (P1, 3) (P2, 0); neither cached | 0 | z0.a0 slot→0, z0.a1 slot→1, current 20→0, waiting 0→2, soon 0→1, slot0.state 0→2, slot0.package 0→P1, slot0.flags 0h→1h, slot1.state 0→2, slot1.package 0→P2, slot1.flags 0h→1h | query P1 · query P2 · prefetch P1 (2) · prefetch P2 (2) · Activate {1} → loading screen · SectionChange {0} → Z0 |
| 6 | zone 0 = (P1, 0) (P2, 2), both open; zone 1 = (P2, 0) (P3, 2) | 1 | z1.a0 slot→1, z1.a1 slot→2, current 0→1, previous 20→0, slot0.state 4→1, slot2.state 0→2, slot2.package 0→P3 | release P1 · query P3 · later 3EC → mgr · prefetch P3 (3) · SectionChange {1} → Z1 |
| 7 | the same, zone 1 also has (P4, 3) not cached | 1 | z1.a0 slot→1, z1.a1 slot→2, current 0→1, previous 20→0, waiting 0→1, slot0.state 4→1, slot2.state 0→2, slot2.package 0→P4, slot2.flags 0h→1h | release P1 · query P4 · prefetch P4 (2) · Activate {1} → loading screen · SectionChange {1} → Z1 |
| 8 | all kinds in zone 1: (P3, 0) (P4, 1) (P5, 3) (P6, 4) (P7, 2) (P8, 6), P3 to P6 status 1 | 1 | z1.a0 slot→2, z1.a1 slot→3, z1.a2 slot→4, z1.a3 slot→5, z1.a4 slot→6, z1.a5 slot→7, current 0→1, previous 20→0, pending 0→4, slot0.state 4→1, slot1.state 4→1, slot2.state 0→4, slot2.package 0→P3, slot3.state 0→4, slot3.package 0→P4, slot4.state 0→4, slot4.package 0→P5, slot5.state 0→4, slot5.package 0→P6, slot6.state 0→2, slot6.package 0→P7, slot7.state 0→2, slot7.package 0→P8 | release P1 · release P2 · query P7 · query P8 · open P4 · open P3 · open P5 · open P6 · prefetch P7 (3) · prefetch P8 (3) · SectionChange {1} → Z1 |
| 9 | zone 1 = (P7, 2) only | 1 | z1.a0 slot→2, current 0→1, previous 20→0, slot0.state 4→1, slot1.state 4→1, slot2.state 0→2, slot2.package 0→P7 | release P1 · release P2 · query P7 · prefetch P7 (3) · SectionChange {1} → Z1 |
| 10 | zone 1 has no actions | 1 | current 0→1, previous 20→0, slot0.state 4→1, slot1.state 4→1 | release P1 · release P2 · SectionChange {1} → Z1 |
| 11 | zone 1 = (P3, 5), status 1 | 1 | z1.a0 slot→2, current 0→1, previous 20→0, slot0.state 4→1, slot1.state 4→1, slot2.state 0→3, slot2.package 0→P3 | release P1 · release P2 · later 3EC → mgr · SectionChange {1} → Z1 |
| 12 | current is already 1 | 1 | nothing | none |
| 13 | current 0, waiting 2, pending 3 from an unfinished load | 1 | z1.a0 slot→1, current 0→1, previous 20→0, waiting 2→0, slot0.state 4→1 | release P1 · SectionChange {1} → Z1 |

### OnPackageLoaded

Slots are listed as (package, state, flags) from row 0.

| # | Zone 0 is current | Slots | waiting, pending | Package | Changes | Calls |
|---|---|---|---|---|---|---|
| 1 | (P1, 0) | (P1, 2, 1h) | 1, 0 | P1 | waiting 1→0, pending 0→1, slot0.state 2→4 | open P1 · later SectionStreamingFinish {0} → Z0 |
| 2 | (P1, 0) (P2, 1) | (P1, 2, 1h) (P2, 2, 1h) | 2, 0 | P1 | waiting 2→1, slot0.state 2→3 | none |
| 3 | (P1, 0) (P2, 1) | (P1, 3, 1h) (P2, 2, 1h) | 1, 0 | P2 | waiting 1→0, pending 0→2, slot0.state 3→4, slot1.state 2→4 | open P2 · open P1 · later SectionStreamingFinish {0} → Z0 |
| 4 | (P1, 0) (P2, 2) | (P1, 4, 0h) (P2, 2, 0h) | 0, 0 | P2 | slot1.state 2→4 | open P2, no requester · later 3ED {P2} → mgr · later SectionStreamingFinish {0} → Z0 |
| 5 | (P1, 0) (P2, 2) | (P1, 2, 1h) (P2, 2, 0h) | 1, 0 | P2 | slot1.state 2→3, slot1.flags 0h→2h | none |
| 6 | (P1, 0) (P2, 2) | (P1, 2, 1h) (P2, 3, 2h) | 1, 0 | P1 | waiting 1→0, pending 0→1, slot0.state 2→4, slot1.state 3→2 | open P1 · open P2 · prefetch P2 (3) |
| 7 | (P1, 0) (P2, 6) | (P1, 4, 0h) (P2, 2, 0h) | 0, 0 | P2 | slot1.state 2→3 | F045EB6Eh {P2} → Z0 · later SectionStreamingFinish {0} → Z0 |
| 8 | (P1, 0) (P2, 6) (P3, 2) | (P1, 2, 1h) (P2, 1, 0h) (P3, 1, 0h) | 1, 0 | P1 | waiting 1→0, pending 0→1, slot0.state 2→4, slot1.state 1→2, slot2.state 1→2 | open P1 · prefetch P3 (3) · prefetch P2 (3) |
| 9 | (P1, 0) | (P1, 4, 0h) (P2, 2, 0h) | 0, 0 | P2 | slot1.state 2→3 | later SectionStreamingFinish {0} → Z0 |
| 10 | (P1, 0) | (P1, 4, 0h) | 0, 0 | P5 | slot50.state -1→3 | later SectionStreamingFinish {0} → Z0 |
| 11 | (P1, 0) | (P1, 2, 0h) | 1, 0 | P1 | slot0.state 2→3 | none |

### OnMessage

The base handler returns 77.

| # | Message | Payload | Before | Result | Changes | Calls |
|---|---|---|---|---|---|---|
| 1 | 3EA | 0 | zone 0 = (P1, 0) open | 77 | current 20→0 | later 3EC → mgr · SectionChange {0} → Z0 · base |
| 2 | 3EB |  | current 7 | 7 | nothing | none |
| 3 | 3EC |  | current 0 | 77 | nothing | SectionReady {0} → Z0 · 2A312297h {entity word 0} → Z0 · base |
| 4 | 3ED | P2 | current 0 | 77 | nothing | 0A6AA731h {P2} → Z0 · base |
| 5 | 3EF | 0 | zone 0 = kinds 0 to 7 | 77 | zone0.action0.kind 0→3, zone0.action1.kind 1→3, zone0.action4.kind 4→3 | base |
| 6 | 3F0 |  | current 7, previous 6 | 77 | current 7→20, previous 6→20 | base |
| 7 | 3F1 | 1 | handles of zone 1 = 71h, 72h, -1, -1 | 77 | nothing | RemoveObject → 71h · RemoveObject → 72h · RemoveObject → -1 · RemoveObject → -1 · base |
| 8 | 3F2 | 0 | zone 0 = (P1, 0) open | 1 | nothing | none |
| 9 | 3F2 | 0 | zone 0 = (P1, 0), slot state 3 | 0 | nothing | none |
| 10 | 6085F2E6 | P1 | pending 2 | 77 | pending 2→1 | base |
| 11 | 6085F2E6 | P1 | pending 1 | 77 | pending 1→0 | later 3EC → mgr · base |
| 12 | 6085F2E6 | P1 | pending 0 | 77 | pending 0→-1 | base |
| 13 | 848495D5 | B1h | zones 1 and 2 list areas B0h to B3h, area_count 2 | 77 | current 0→2, previous 20→1, slot0.state 4→1 | release P1 · SectionChange {1} → Z1 · SectionChange {2} → Z2 · base |
| 14 | 848495D5 | B2h | the same | 77 | nothing | base |
| 15 | 3EE | 1 | any | 77 | nothing | base |

### SetCheckpoint

| # | Row | active, restart, recorded | Other | Changes | Calls |
|---|---|---|---|---|---|
| 1 | 0 | 255, 255, 0 | first of a new game | row0.flags 0h→1h, saved_checkpoint 255→0, saved_health 33→-1, active 255→0, restart 255→0, recorded 0→1 | transform · C4AA6DD1h {0} → control · ResetLevel(2) · **commit+save** |
| 2 | 2 | 255, 255, 0 | resume at a transient row | row2.flags 4h→5h, saved_checkpoint 255→2, saved_health 33→-1, active 255→2, requested_zone 0→1 | transform · C4AA6DD1h {2} → control · ResetLevel(2) · CommitRecords · copy live→checkpoint · copy checkpoint→start |
| 3 | 1 | 255, 1, 1 | resume, data already recorded | row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→-1, active 255→1, requested_zone 0→1, restart_zone 0→1 | transform · C4AA6DD1h {1} → control · LoadProgress(1) · copy checkpoint→live |
| 4 | 1 | 0, 0, 1 | normal progress | widget shown 0→1, row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1 | transform · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · **commit+save** |
| 5 | 1 | 0, 0, 1 | trigger 7001h spawned | widget shown 0→1, row1.trigger 7001h→-1, row1.flags 2h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1 | RemoveListener → 7001h · RemoveObject → 7001h · transform · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · **commit+save** |
| 6 | 2 | 1, 1, 1 | transient row | row2.flags 4h→5h, saved_checkpoint 255→2, saved_health 33→57, active 1→2, requested_zone 0→1 | transform · C4AA6DD1h {2} → control · health? · StoreProgress · copy live→checkpoint |
| 7 | 3 | 1, 1, 1 | full-health row | widget shown 0→1, row3.flags 8h→9h, saved_checkpoint 255→3, saved_health 33→-1, active 1→3, restart 1→3, requested_zone 0→2, restart_zone 0→2 | transform · C4AA6DD1h {3} → control · Show {1} → widget 10 · **commit+save** |
| 8 | 4 | 1, 1, 1 | transient and full health | row4.flags Ch→Dh, saved_checkpoint 255→4, saved_health 33→-1, active 1→4, requested_zone 0→2 | transform · C4AA6DD1h {4} → control · StoreProgress · copy live→checkpoint |
| 9 | 1 | 0, 0, 1 | row already reached | nothing | none |
| 10 | 0 | 1, 1, 1 | going back | row0.flags 0h→1h | none |
| 11 | 1 | 1, 1, 1 | same row again, flag 1 clear | row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→-1, requested_zone 0→1, restart_zone 0→1 | transform · C4AA6DD1h {1} → control · LoadProgress(1) · copy checkpoint→live |
| 12 | 2 | 255, 1, 1 | active none, restart 1 | row2.flags 4h→5h, saved_checkpoint 255→2, saved_health 33→57, active 255→2, requested_zone 0→1 | transform · C4AA6DD1h {2} → control · health? · StoreProgress · copy live→checkpoint |
| 13 | 1 | 0, 0, 1 | no HealthManager | widget shown 0→1, row1.flags 0h→1h, saved_checkpoint 255→1, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1 | transform · C4AA6DD1h {1} → control · Show {1} → widget 10 · **commit+save** |
| 14 | 1 | 0, 0, 1 | HUD flag off | row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1 | transform · C4AA6DD1h {1} → control · health? · **commit+save** |
| 15 | 1 | 0, 0, 1 | autosave off | widget shown 0→1, row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1 | transform · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · CommitRecords · copy live→checkpoint · copy checkpoint→start |
| 16 | 1 | 0, 0, 1 | LEVEL 5, saved level 2 | widget shown 0→1, row1.flags 0h→1h, saved_level 2→5, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1 | transform · ResetLevel(2) · CommitRecords · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · **commit+save** |
| 17 | 1 | 0, 0, 1 | receiver of C4AA6DD1 writes 3 into the payload | widget shown 0→1, row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→3, restart 0→3, requested_zone 0→1, restart_zone 0→2 | transform · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · **commit+save** |

### Triggers and area lookup

| Call | Rows changed before | Changes | Calls |
|---|---|---|---|
| UpdateTriggers(1), 8 rows | none | row1.trigger -1→7001h, row1.flags 0h→2h, row2.trigger -1→7001h, row2.flags 4h→6h | resolve hero · spawn A001h under hero · SetListener {0 s} → 7001h · resolve hero · spawn A002h under hero · SetListener {0 s} → 7001h |
| UpdateTriggers(2), 8 rows | rows 1 and 2 spawned | row1.trigger 7101h→-1, row1.flags 2h→0h, row2.trigger 7102h→-1, row2.flags 2h→0h, row3.trigger -1→7001h, row3.flags 8h→Ah, row4.trigger -1→7001h, row4.flags Ch→Eh | RemoveListener → 7101h · RemoveObject → 7101h · RemoveListener → 7102h · RemoveObject → 7102h · resolve hero · spawn A003h under hero · SetListener {0 s} → 7001h · resolve hero · spawn A004h under hero · SetListener {0 s} → 7001h |
| UpdateTriggers(1), 8 rows | row 1 reached, row 2 area -1 | nothing | none |
| UpdateTriggers(-2), 8 rows | row 1 zone -2 | nothing | none |
| UpdateTriggers(0), 1 row | hero does not resolve | row0.trigger -1→7001h, row0.flags 0h→2h, hero 4001h→-1 | resolve hero · spawn A000h under -1 · SetListener {0 s} → 7001h |
| CheckpointForArea(A001h) | row 1 spawned, active 0 | widget shown 0→1, row1.trigger 7001h→-1, row1.flags 2h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1; returns 1 | RemoveListener → 7001h · RemoveObject → 7001h · transform · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · **commit+save** |
| CheckpointForArea(A001h) | row 1 not spawned | nothing; returns 0 | none |

### Restart

| Call | Before | Changes | Calls |
|---|---|---|---|
| SetStart(3, 6) | LEVEL = saved level | saved_checkpoint 255→6, requested_zone 0→3 | none |
| SetStart(3, 6) | LEVEL 5, saved level 2 | saved_level 2→5, saved_checkpoint 255→6, requested_zone 0→3 | ResetLevel(2) · CommitRecords |
| RestartLevel() | active 4, restart 3, restart_zone 2 | saved_checkpoint 255→3, saved_health 33→57, active 4→255, requested_zone 0→2 | SyncAllRecords · RevertRecords · copy start→checkpoint · copy checkpoint→live |
| ResetCheckpoints() | active 4, restart 3 | control 2001h→-1, active 4→255, restart 3→255, hud_object 0h→F00Dh, recorded 1→0, hud_flag 1→0 | find |
| ReloadCheckpoint(who, 0) | requested_zone 2, section 2 | saved_health 33→57, phase 2→1 | system 50h · fade · LoadProgress(1) · copy checkpoint→live · later PreRespawn {0} → broadcast at 0.10 s · later Respawn → fade at 0.15 s · later PostRespawn → broadcast at 0.20 s |
| ReloadCheckpoint(who, 1) | requested_zone 2, section 2 | phase 2→1 | system 50h · later PreRespawn {1} → broadcast at 0.10 s · later Respawn → fade at 0.15 s · later PostRespawn → broadcast at 0.20 s |
| ReloadCheckpoint(who, 256) | requested_zone 2, section 2 | saved_health 33→57, phase 2→1 | system 50h · fade · LoadProgress(1) · copy checkpoint→live · later PreRespawn {0} → broadcast at 0.10 s · later Respawn → fade at 0.15 s · later PostRespawn → broadcast at 0.20 s |
| ReloadCheckpoint(who, 0) | requested_zone 1, section 2 | nothing | system 50h · fade · 3F0 → mgr · 3EF {1} → mgr · 3EA {1} → mgr |
| ReloadCheckpoint(who, 0) | requested_zone 19, section 2 | nothing | system 50h · fade · 3F0 → mgr · 3EF {19} → mgr · 3EA {19} → mgr |
| ReloadCheckpoint(who, 0) | requested_zone 20, section 2 | nothing | system 50h · fade |
| ReloadCheckpoint(who, 0) | requested_zone -1, section 2 | saved_health 33→57, phase 2→1 | system 50h · fade · LoadProgress(1) · copy checkpoint→live · later PreRespawn {0} → broadcast at 0.10 s · later Respawn → fade at 0.15 s · later PostRespawn → broadcast at 0.20 s |

### UpdateRangeObjects

One row, entity EEh.

| Range, old state | Checkpoint | Actions for state 1, 2, 3 | Changes | Calls |
|---|---|---|---|---|
| 3 to 6, 0 | 2 | 1, 2, 3 | object0.state 0→1 | enable · Reset → EEh · 9F745AB0h → EEh |
| 3 to 6, 1 | 3 | 1, 2, 3 | object0.state 1→2 | ABE47D47h → EEh · disable |
| 3 to 6, 2 | 5 | 1, 2, 3 | nothing | none |
| 3 to 6, 2 | 6 | 1, 2, 3 | object0.state 2→3 | ABE47D47h → EEh · disable · drop |
| 3 to 6, 0 | none | 1, 2, 3 | nothing | none |
| 3 to 3, 0 | 3 | 1, 2, 3 | object0.state 0→3 | ABE47D47h → EEh · disable · drop |

### Sequences

Deliver messages for the manager, the main control and the fight monitor into their handlers, and queue the delayed ones. Answer an open with 6085F2E6h **only when the requester is the manager**, and a prefetch with status 1 and 1E0CD921h. Compare after every step.

| Sequence | Must hold at the end |
|---|---|
| New save, 13 zones, no checkpoint | current 0, section 0, waiting 0, pending 0, zone ready, active 255 |
| Walk through all 13 zones and all 17 Hobgoblin checkpoints | active follows every row, restart only rows without flag 4. No trigger is left spawned on a reached row |
| Die at checkpoint 16 in zone 12 | No streaming. phase 1 |
| Transient checkpoint 1 in zone 1, walk to zone 2, die | Zone 1 is streamed again with previous 20. phase stays 2 |
| Die once more there | No streaming. phase 1 |
| RestartLevel after it, then ReloadCheckpoint(1) | active 255, requested_zone 0, saved checkpoint 0. Zone 0 is streamed |
| Resume at each checkpoint 0 to 16 | The row's zone is current and ready. active is the row. recorded 1 only for rows without flag 4 |
| Resume with saved checkpoint 17, 18, 254, 255 | Ignored. active 255, zone 0 |
| Checkpoint 16 with boss life 1234, change the life, die, PostInit | Life is 1234 again, fight phase 3, saved_health -1 |
| Resume from a save at checkpoint 16 | data_present is 0, so the life comes from the table for phase 3 |
| Warp 0 to 5 without 0x3F0, then again, then with 0x3F0 | current 5 and previous 0. The repeat does nothing. With 0x3F0 previous is 20 |
| 300 random orders of zone changes, checkpoints, deaths and late package messages | Same state as the original after each step |

The last sequence can end "not ready", in the original too. That happens when zones change faster than packages arrive. Do not repair it in Rust.

### Differential matrix

| Dimension | Values |
|---|---|
| Zone argument | 0 to 19, the current one, 20, 21, 40h, -1 |
| current, previous | 0 to 19, 20 |
| action_count | 0, 1, 2, 3, 5, 7, 10 |
| Actions | Each of 0 to 7, 8, -1, 80000000h; only 3; only 2 and 6; mixed |
| Action slot | 32h, 0 to 49, 50, random |
| Slot table | Empty, 1, 10, 40 and 50 rows used; package below and above 65535; the same package twice |
| Slot state | 0 to 4, -1 |
| Slot flags | 0, 1, 2, 3, random |
| Package table | 0, 3, 8, 20 and 202 rows before the end marker; status 0, 1, 2, 3, 5, 6, random |
| waiting, soon, pending | 0, 1, 2, 3, -1 |
| QueryPackage reply | 0, 1, 100h, 255, with junk in the upper half |
| Checkpoint ID | Lower, equal, higher, beyond the count, 255, -1 |
| active, restart | 255, equal, lower, higher, -1 |
| Row flags | All 16 combinations of the low bits, plus random high bits |
| recorded, autosave, hud_flag | 0, 1, 255 |
| Widget count | 0, 9, 10, 11, 40 |
| Handles | Valid, -1, hero that resolves to another handle |
| requested_zone against section | Equal, different, 19, 20, 21, -1 |
| fresh | 0, 1, 255, 100h |
| Changes during a call | current, action_count, action kind, slot state and flags, waiting, pending, zone handle, count, active, restart, row flags, recorded, LEVEL, widget count, control and HealthManager handles; the checkpoint ID in the payload |

The last line matters most. Apply the changes to the **current** zone and the **active** row, not to random ones.

### Mistakes to plant

The tests must catch each of these. All were caught in the model.

| Area | Mistakes |
|---|---|
| Slots | 16-bit package compare, slot 50 write skipped, flag 2 ignored, release sets state 0, release of "wanted" rows |
| Loading | Open order, prefetch order, priority, action 5 skipped, action 2 counted in pending, open twice, pending stopped at 0 |
| Entering | Same zone entered again, previous set wrong, `soon` counted for any previous, stale `current` in 0x3EC, stop at the first matching area |
| Checkpoints | No fallback to restart, 255 not turned into 0, ≤ instead of <, transient ignored, flag 8 ignored, autosave kind 2 |
| Restart | restart taken from active, wrong block restored, all statistics restored at a checkpoint, no test for zone 19, fresh read as a whole word |

### Method

Compare the ordered call log with its arguments and payload bytes, the result where one is listed, all memory outside the stack, and r1, r2, r13 to r31, f14 to f31, CR2 to CR4 and LR. After each fake engine call, fill every volatile register with junk.

### In-game checks after the offline tests pass

1. Start a new save. The tutorial loads and the first checkpoint saves.
2. Resume a save in the middle of a level. You start at the checkpoint, in the right zone.
3. Die right after a checkpoint, and once more after walking into the next zone.
4. Hobgoblin: finish the nightmare, die in the final fight, and restart. The fight starts with full health and the right phase. Then quit and resume there.
5. Sandman: pass a checkpoint, die, and restart.
6. Run level_warp once to zone 0 and once to a later zone.

## Implementation order

1. Step 2A: the four lookups and setters, then the five snapshot functions.
2. The five manager helpers in Rust, tested against the unused originals.
3. Prepare, OpenActions, PrefetchActions and ReleaseUnlisted, tested the same way.
4. StartLoads, EnterZone, OnPackageLoaded and OnMessage **together**.
5. SetStart, then SetCheckpoint, CheckpointForArea, UpdateTriggers and RemoveTriggers.
6. RestartLevel, ResetCheckpoints and ReloadCheckpoint.
7. The two senders and UpdateRangeObjects. They are optional: small, and safe to leave recompiled.

## Functions that stay as they are

| Functions | Reason |
|---|---|
| 0x3072FA30, 0x30730EEC, 0x30730370, 0x30731294, 0x30731770 | Package loader: requests, dependencies, file state |
| 0x3072E670 | Clears the package flags at game start |
| 0x30827E14, 0x30827800 BaseLevelControl | Entity queries, intro handling |
| 0x30826974, 0x30826BF8 BaseMainControl | Virtual calls into each level |
| Every `…MainControl` table builder | Data for one level each |
| 0x302A7E64, 0x302A6640, 0x302BFF4C, 0x302BF560 | Hobgoblin |
| 0x30241240 | Sandman |
| 0x3042F0DC, 0x3042D2F4 | Lady Octopus, order of visits |
| 0x3058A1C8, 0x30589E7C, 0x30574FEC, 0x30585DA0, 0x30579F40 | Front screen, level select, save select |

## Evidence

Checked by running the original code against an independent model in an offline PPC interpreter. The game was not run.

| Scope | Cases | Mismatches |
|---|---|---|
| Step 2A, 16 functions | 24,750 | 0 |
| Step 2B, 24 functions, 13 messages and unknown IDs | 187,991 | 0 |
| Contracts of 9 functions that stay recompiled | 31,650 | 0 |
| Sequences with delivered messages, compared after every step | 17,763 steps, 143,620 engine calls | 0 |

- **Mistakes planted in the model: 65. Caught: 65.**
- The cases reach every instruction of the 40 functions except three in StartLoads, which no input can reach.
- In 1,827 cases both sides left the test memory after the same calls, because of an out-of-range ID. Nothing after that point was compared.
- 49 more cases ran into the time limit with an endless action count and are **not** in the numbers above.
- The nine contract functions were tested only for the messages described here.
- The test tables above are output of the original code.

Verified by reading only, not run: the package loader, the level selection table, the two finished messages and their payload, and the level_warp contract.

Not covered: signalling NaN values, real engine behavior behind the API slots, real zone records (packages and actions are invented), timing of real loads, and hardware.

Inferred, not proven:

- Names of functions, of fields and of the slot states.
- "Unused" means no static reference was found. An indirect call would not show up.
- Sends are synchronous. The replies written into the payload require it.
- A request with requester -1 gets no answer.
- What brings the hero back after ReloadCheckpoint took the streaming path. The sender was not traced.
- The meaning of action 5, of the byte at +0x8C and of the Sandman bit.

Corrections to other documents, which were not edited:

| Document | Says | Correct |
|---|---|---|
| [symbols.toml](symbols.toml) | 1E0CD921h is ZoneNext | "Package loaded". The payload is a package ID |
| [symbols.toml](symbols.toml) | Zone +0x08 is areas u32[5] | Four areas. The word at +0x18 is the spawn parent |
| `port/testing/level_warp.cpp` | WARP_NEXT goes to a zone | It reports a package as loaded |

Applied to [symbols_gamelogic.toml](symbols_gamelogic.toml): the corrections listed at the end of [wave2_progression.md](wave2_progression.md), and the names, globals and layouts of this document.
