# Wave 2 · Combat, Damage, Messaging and Boss/Cheat Controllers rewrite spec

**Start with Step 2A: replace 0x3050E1B4 ApplyModifier in Rust.** It is pure arithmetic, has 190 direct call sites, and every enemy's health goes through it. The other 13 live functions of Step 2A are small. Step 2B needs the guest-call bridge (`ShatteredCallOps`), which already exists.

| Step | Functions | Nature |
|---|---|---|
| 2A | 14 live leaves | Stat modifiers, Scorpion rounds, level statistics, state getters. **Zero engine calls** |
| 2A oracles | 2 unused copies | The combo scoring step without its messages |
| 2B | 28 live stateful functions | Hits, combo messages, emblems, civilians |
| 2B oracles | 2 unused copies | |
| Contracts | 5 functions that stay recompiled | The damage arithmetic of 0x30109A60, three OnMessage Hit cases, the results screen |

This covers items 2 and 3 of Wave 2 in [subsystems.md](subsystems.md). Everything here is in GameLogic.sprx.

**The seven rules that break most easily:**

1. Read every global, field and payload word again after an engine call. Sends are synchronous, and the receiver may change them.
2. Keep damage as u32 and let it wrap. A negative stat modifier that goes below zero wraps to a huge number and is then clamped to the **maximum**.
3. Convert float to integer as `x as i64 as u32`. Rust's `x as u32` saturates and gives other results.
4. The Scorpion's lethal test comes **before** his shield test. A hit worth all his health lands even while he refuses hits.
5. His config needs two pointer reads, then the offset. Never cache either pointer.
6. A dry sand enemy returns 1 and takes nothing. A wet one returns 0, and the **base class** takes the damage.
7. Emblem bits are hash slots, not emblem numbers.

## Conventions

- Addresses are guest addresses. All multibyte values are big-endian.
- Arithmetic wraps at 32 bits. "signed" and "unsigned" name the comparison and matter.
- Arguments are 32-bit. Ignore the upper register halves.
- f32 operations round once to single precision. Multiply-add means `f32::mul_add`.
- A comparison with NaN is false unless the text says otherwise.
- `h` marks hexadecimal in the test tables.
- "Hero hit" means the ValidHero check below returned the attacker.
- Functions without a listed result leave junk in r3. That junk is not part of the contract.
- GameLogic's r2 is 0x30A8C7B0.
- An unsigned division by 0 gives 0, as in the lifted code. The console result is undefined.

Evidence labels: **verified** means read from the code and matched by a test run (see [Evidence](#evidence)). **Inferred** means the access is certain and the meaning is proposed.

## Message routing

### Sending

| Call | Cell, slot | r3 | r4 | r5 | r6 | r7 | r8 |
|---|---|---|---|---|---|---|---|
| Send | 0x30AA5120, +0x00 | Recipient | Selector or 0 | Message ID | Payload or 0 | | |
| SendSized | 0x30AA5120, +0x28 | Recipient | Selector or 0 | Message ID | Payload or 0 | Bytes | 0 |

1. The cell holds a pointer to the table. The table slot holds a pointer to an OPD. The OPD is {entry u32, toc u32}.
2. **Resolve all three on every call.** `port/cheats.mm` replaces the entry behind +0x00 and +0x28 at run time. A cached entry skips the cheats.
3. The result is in r3. It means something only for queries, such as 0x3EB to LevelStreamingManager.
4. Recipient 0x80000001 is the object that is running. 0x80000004 means "everyone the selector matches".
5. Payloads are usually on the caller's stack. The receiver may write into them. Read them again after the call where this spec says so.

**Order.** A send runs the receiver to its end before it returns. The receiver may send more. Keep the calls in the listed order, and never queue them.

**Do not swap the two slots.** The same message goes out through both in places. The Scorpion's 0x3EB picks the slot at run time.

### Receiving

A receiver gets r3 self, r4 message ID, r5 payload. It returns a u32 in r3. The class vtable holds it at +0x0C.

**Key every handler by class and ID.** IDs from 0x3E8 up are numbered per class. Three examples from this subsystem:

| ID | Receiver | Meaning |
|---|---|---|
| 0x3EB | ComboScoreManager | Push a move |
| 0x3EB | LevelStreamingManager | Return the index into the control table 0x30A99D18 |
| 0x3EB | Handle at 0x30A24E50 | A u32 about the Scorpion's egg |
| 0x3EC | HealthManager | Take damage |
| 0x3EC | ComboScoreManager | Mark the last move as landed |
| 0x3EC | The metro control itself | Health ratio, f32 |
| 0x3EF | HealthManager, LevelStreamingManager, SkillsManager | StartOverdrive, ZoneSoon, ChallengeState |

0x3EF has 19 receivers in the catalog. 0x429B8109 shows the other side: its result is a class number, and 0x3EF can be one of them. That is a value, not a message.

Large IDs are CRC-32 of a name and mean the same everywhere.

### Which handler runs

| Pattern | Used by | What to do |
|---|---|---|
| Derived handler, then base | Combo managers | Call the base with the same three arguments. Its r3 is the result |
| Derived hit function decides | Sand enemies, lightning ghosts | Nonzero low byte: finish here and return 0. Zero: call the base handler |
| Return without the base | Combo scorer: 0x3E9, a full push, an empty 0x3EA | Return 0 |

StateObject_OnMessage 0x307872C4 is the lowest base. It handles only 0x1B: it stores the object's prefab data pointer at self+4. It returns 0 always.

### Messages of this subsystem

| ID | Name | Payload | Direction |
|---|---|---|---|
| 0x43CB755E | Hit | [Hit record](#hit-record-size-0x9c), 0x9C bytes | To the target |
| 0x5C8A565E | HealthHasChanged | none | Enemy to itself |
| 0x429B8109 | Class number (inferred) | none, result in r3 | Query to an attacker |
| 0xA55BA8CB | Deactivate | none | To an effect or object |
| 0xCD98FA75 | Explode | none, with selector | Egg hit, to everyone in 500 units |
| 0x85ACBF21 | Combo hit landed (inferred) | none | To the combo manager |
| 0x4D981157 | UpdateMaxRank | u32 hit count | To the combo manager |
| 0xBF1FCDA7 | Show | u8 | To HUD widget 16 |
| 0xD1141565 | ComboHitCount | none | To HUD widget 16 |
| 0x23DC001C | GlideIsGliding | u8 out | Hero to itself |
| 0x49F2622F, 0x70835B9B | Move filter queries (inferred) | u8 in and out | To the hero |
| 0x40633CE8 | Dam worker was hit (inferred) | u32 own handle | To the level control |
| 0xEF6B6588 | ScorpionSurvivalHit | {u32 own handle, u32 damage} | To the level control |
| 0xF38D32F5 | Metro lost (inferred) | none | To the hero |
| 0x82F75456 | Sand enemy passes a hit on (inferred) | none | To itself |

## Hero identity

`HeroHandle` 0x30A2AF54, u32. 0xFFFFFFFF means none. 1,776 functions use it.

**ValidHero()** is inlined everywhere. Write it once:

1. h = HeroHandle. If h is 0xFFFFFFFF, go to step 3.
2. e = ResolveEntity(h, 0). Read HeroHandle **again**. If it is not e, write 0xFFFFFFFF.
3. Return HeroHandle, read **again**.

- With no hero, an attacker of 0xFFFFFFFF counts as the hero. The original does this. Keep it.
- 0 is not special here. The cheat code excludes 0 itself.
- Load the attacker from the hit **before** ValidHero, and compare after it.

**Attacker type** is ENT +0x60 with (handle, 0):

| Result | Meaning (inferred) |
|---|---|
| 9 | Hero |
| 0xA | Other character: enemy or civilian |
| 0x50 | Second kind of non-hero attacker |

**AllowedAttacker(handle, list)**, 0x3018C620. `list` is {u16 offset from the list's own address, u16 count}, then u32 class numbers.

1. Count 0: return 0. No call is made.
2. Type is not 0xA: return 0.
3. c = Send(handle, 0x429B8109). Return 1 if c is in the list, else 0. Read the offset after the send. The count is from before it.

## Data layouts

### Hit record, size 0x9C

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x00 | kind | u32 | See below |
| +0x04, +0x08 | | u32 | 0xA and 7 in the counter-hit |
| +0x0C, +0x10 | subtype, value | u32 | Read by the large hit function |
| +0x18 | damage | u32 | **Read and written** |
| +0x20 | position | f32[3] | |
| +0x2C | direction | f32[3] | **+0x30 can be zeroed by the Scorpion** |
| +0x44 | attacker | u32 | Entity handle |
| +0x48 | | u32 | Handle, 0xFFFFFFFF when unused |
| +0x4C | flags | u32 | 0x40 adds the bonus. 0x1000 skips hero scaling |
| +0x5C | result | u32 | Written by the target: 1 accepted, 2 refused, 3 ignored |
| +0x60 | effect | u32 | Resource |
| +0x64 to +0x6C | | u32[3] | 0xFFFFFFFF |
| +0x70 | position 2 | f32[3] | |
| +0x7D | | u8 | 1 in the counter-hit |
| +0x8C | | u8 | 1 in the counter-hit |
| +0x90 | bonus damage | u32 | |
| +0x98 | | u32 | 0 in the counter-hit |

| Kind | Use |
|---|---|
| 6, 0x13 | Answered by the Scorpion's counter in states 0x30 and 0x33 |
| 0xA | Deals 5% to a combat enemy |
| 0x12, 0x18, 0x1F | Refused by lightning ghosts |
| 0x17 | The Scorpion's own ground slam |
| 0x26 | Scorpion egg |
| 0x3A | No damage, and no combo hit |
| 0x3C, 0x44, 0x45 | Water |

### StatBlock, embedded at actor+0x254

| Offset in block | Offset in actor | Field | Type |
|---|---|---|---|
| +0x00 | +0x254 | vtable | ptr |
| +0x04 | +0x258 | current | 19 words. **Word 0 is health** |
| +0x50 | +0x2A4 | base | 19 words |
| +0x9C | +0x2F0 | min | 19 words |
| +0xE8 | +0x33C | max | 19 words |
| +0x180, +0x1CC, +0x218 | +0x3D4, +0x420, +0x46C | modifiers A, B, C | f32[19] each |
| +0x264, +0x265, +0x266 | +0x4B8, +0x4B9, +0x4BA | A, B, C in use | u8 each |

Words at byte offsets **0x00, 0x3C, 0x40, 0x44 and 0x48 are u32**. The other 14 are f32. The modifiers are f32 for all 19.

**Effective stats:** copy the 0x4C bytes at block+4, then ApplyModifier for each list whose byte is nonzero, in the order A, B, C.

### Sand enemies

| Offset | Class | Field | Type |
|---|---|---|---|
| +0x1F4 | both | current target or attacker (inferred) | u32 handle |
| +0x534 | small | config; allowed attackers at +0x148 | ptr |
| +0xD1C | small | bit 0x00020000 cleared when an attacker is taken | u32 |
| +0xEA0 | small | config; effect names, dry at +8, wet at +0xC | ptr |
| +0xEAC | small | wet seconds | f32 |
| +0xEB0 to +0xED0 | small | meshes and effects; +0xEC0 is a live effect handle | u32 |
| +0xF1C | small | **0x80000000 wet**, 0x08000000 cleared by water in state 0x8E | u32 |
| +0x53C | heavy | pointer to a pointer to the config | ptr |
| +0x550 | heavy | bit 0x2000 set when it becomes wet | u32 |
| +0xA28, +0xA2C | heavy | mesh pair | u32 |
| +0xA34, +0xA38 | heavy | wet seconds f32, **wet u8** | |
| +0xA3C | heavy | effect handle | u32 |

### Scorpion, vtable 0x30A39890, size 0x1338

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x18 | current state | u16 | |
| +0x528 | part_config_ref | ptr to ptr | Config A |
| +0x554 | | u32 | Sound argument |
| +0x564 | health | u32 | Not the StatBlock |
| +0x570 | next_state | u32 | Written as 2 by PickAttack |
| +0x574 | weights | f32[8] | Attack weights (inferred) |
| +0x594 | weight sum | f32 | |
| +0x5A8 | last kind | u32 | |
| +0x5B4, +0x5F8 | effect object and its value | | Stopped by the egg |
| +0x1138 | | u32 | Handle that gets Deactivate |
| +0x1160 | | u32 | Per round, from +0x130C |
| +0x1234 | | u32 | Damage of the counter-hit |
| +0x1290 | state | u32 | Bits below |
| +0x1294 | health_config_ref | ptr to ptr | Config B |
| +0x1298 | round | u32 | 0, 1, 2 |
| +0x129C | | u32[] | Per egg, sent as 0x3EB, indexed by +0x12A8 |
| +0x12A8 | | u32 | That index |
| +0x12AC | used | u32 | Damage in this round |
| +0x1304 | | u32 | Per round, from config B |
| +0x130C | | u32[] | Per round |
| +0x1334 | flags | u32 | Bits below |

| Word | Bit | Meaning |
|---|---|---|
| +0x1290 | 0x80000000 | Takes health, but answers 2 and does not count towards the round |
| +0x1290 | 0x01000000 | Exposed: damage is not divided, and he reacts to the hit |
| +0x1290 | 0x00800000 | Counter used (base), or attack 0x2A next (PickAttack) |
| +0x1290 | 0x00020000 | Refuses every hit |
| +0x1290 | 0x00010000 | Set by an egg in a stunned state |
| +0x1334 | 0x40000000, 0x00400000 | Shield. 0x00400000 is the tested one |
| +0x1334 | 0x10000000 | Half of the round is done |
| +0x1334 | 0x20000000 | Set with it |
| +0x1334 | 0x08000000 | Waits for an egg |
| +0x1334 | 0x01000000 | One-shot, taken by OneShotValue |
| +0x1334 | 0x00800000 | Egg has hit |

**Config reads.** A is u32(u32(self+0x528)). B is u32(u32(self+0x1294)).

| Config | Offset | Field | Type |
|---|---|---|---|
| A | +0x14 | full health for the health bar | u32 |
| A | +0x30 | counter-hit effect name | u32 |
| A | +0xA0 | damage divisor | u32 |
| A | +0xCC | value of RoundValue | f32 |
| B | +0x14 | full health for the rounds | u32 |
| B | +0xD4 | value of OneShotValue | f32 |
| B | +0x10C | u16 offset **from +0x10C itself** to a u32 per round | |

Read +0x14 from the config the function names. The bar uses A, the round rules use B.

### Combo scorer

State at 0x30A91188, used by ComboScoreManager (handle 0x30A15498):

| Offset | Field | Type |
|---|---|---|
| +0x00 | moves[20], stride 8 | {u32 move, u8 landed, 3 bytes} |
| +0xA0 | config | ptr to ptr |
| +0xA4 | row_count | u32 |
| +0xA8 | weights[row_count] | f32 |

The sequence length is at **self+0x40**, u32, 0 to 20. The cleared move value is 0x51.

Config: at +4 a u16 offset **from +4** to the rows. The stride is the first u32 of row 0.

| Row offset | Field | Type |
|---|---|---|
| +0x04 | u16 offset **from the row's +4** to the moves | u32 per move |
| +0x06 | move count | u16 |
| +0x0C | start weight | f32 |
| +0x14 | repeat multiplier | f32 |

### Combo meter and globals

| Address | Name | Type |
|---|---|---|
| 0x30AAFD24 | ComboWeightSum | f32 |
| 0x30AAFD28 | ComboCount | f32, counts in steps of 1.0 |
| 0x30AAFCFC | HitCount | u32, 0 to 999 |
| 0x30AAFD00 | LastHitTime | f32 seconds |
| 0x30AB0428 | ComboWindow | f32 seconds |
| 0x30AB05BC | HitClock | {u32 hours, u32 minutes, f32 seconds} |
| 0x30AB05C8 | LevelStatCounters | The same three words: level time |
| 0x30A2AF44 | Combo manager handle (inferred) | u32 |
| 0x30A15490, 0x30A15494 | Combo timer, its parent (inferred) | u32 handles |
| 0x30A9117C | Address of the combo manager's data pointer | ptr to ptr |
| 0x30AB0468 | Hero in play, 1 to 4 (inferred) | u32 |
| 0x30A2597C, 0x30A25980 | Ally full-damage chance, ally damage factor | f32 |
| 0x30AB0474 | EmblemTotal | u32 |

**Time** of a clock is `(h·3600 + m·60) as f32 + s`. The integer part wraps in u32 and converts as unsigned.

Widget 16 is u32(0x30AA0404) + 0xAC0 when HudWidgetCount 0x30A24E5C is above 0x10. Otherwise it is **address 0**, and the original still reads and writes there.

### Level statistics, live block 0x30AAF9A0

| Offset | Address | Field | Type |
|---|---|---|---|
| +0x0C | 0x30AAF9AC | emblem slots | u32[200], 0xFFFFFFFF empty |
| +0x32C | 0x30AAFCCC | emblems in the table | u32 |
| +0x330 | 0x30AAFCD0 | **found bits** | 25 bytes, 200 bits |
| +0x350 | 0x30AAFCF0 | best combo rank | u32 |
| +0x354 | 0x30AAFCF4 | combos ended | u32 |
| +0x358 | 0x30AAFCF8 | average length | u32 |
| +0x35C | 0x30AAFCFC | HitCount | u32 |
| +0x360 | 0x30AAFD00 | LastHitTime | f32 |
| +0x374 | 0x30AAFD14 | damage taken | u32 |
| +0x378 | 0x30AAFD18 | hits | u32 |
| +0x384, +0x388 | 0x30AAFD24, 0x30AAFD28 | combo sum, count | f32 |
| +0xA84 | 0x30AB0424 | essence | u32 |

The two snapshot blocks and their copy functions are in [wave2_streaming.md](wave2_streaming.md#statistic-snapshots-37ch-bytes).

Several functions take an index. **Only index 0 is safe.** Index 1 of the emblem slots overlaps the found bits and the combo fields. Ranks and handles step by 4 bytes and overlap the next field.

## Step 2A · Pure functions

| Address, end | Name | Direct callers | Arguments, result |
|---|---|---|---|
| 0x3050E1B4, 0x3050E770 | ApplyModifier | 190 | r3 StatBlock, r4 out, r5 modifiers |
| 0x304DAD04, 0x304DAD2C | ScaleDamage | 1 | r3 self, r4 damage. u32 |
| 0x307CD558, 0x307CD69C | BeginRound | 0, vtable +0xC4 | r3 self, r4 round |
| 0x304DAD34, 0x304DAD44 | RoundValue | 0, vtable +0xB4 | r3 self. **f1** |
| 0x307CCF04, 0x307CCF48 | OneShotValue | 0, vtable +0xBC | r3 self. **f1** |
| 0x307CCEC8, 0x307CCF04 | PickAttack | 0, vtable +0xAC | r3 self. u32 |
| 0x3084CAF8, 0x3084CB28 | BestRank | 1 | r3 rank, r4 index |
| 0x3084CAD4, 0x3084CAF8 | SetComboHandle | 1 | r3 handle, r4 index |
| 0x3084CD18, 0x3084CE10 | ClearBlock | 1 | r3 snapshot block |
| 0x3084DAC8, 0x3084DBB4 | ResetStats | 1 | |
| 0x3084D350, 0x3084D370 | StoreEssence | 3 | |
| 0x30787458, 0x30787460 | GetCurrentState | 963 | r3 self. u16 at +0x18, zero-extended |
| 0x30787450, 0x30787458 | GetRequestedState | 107 | r3 self. u32 at +0x14 |
| 0x307874E0, 0x307874E8 | GetRequestedState, second copy | 891 | The same |

Unused copies: 0x304670AC ScoreSequence(self) and 0x304672FC ResetWeights().

### ApplyModifier

`out` is a stat array: out+0 is health. For the block, base is +0x50+o, min +0x9C+o, max +0xE8+o.

**First the 14 floats**, o = 4, 8, C, 10, 18, 14, 1C, 20, 24, 28, 34, 30, 38, 2C:

1. m = modifiers[o]. If m == 0.0 (also -0.0), skip. The value is then **not clamped**.
2. v = mul_add(m, base, out). One rounding.
3. v > max: store max. Else v < min: store min. Else store v. NaN is stored.

**Then the 5 integers**, o = 0, 3C, 40, 44, 48:

1. m == 0.0: skip.
2. x = m × (base as f32), base unsigned, rounded to f32.
3. v = (x as i64 as u32) wrapping_add out.
4. v > max unsigned: max. Else v < min: min. Else v.

With min above max, the max test wins.

### The Scorpion's leaves

**ScaleDamage.** If +0x1290 has 0x01000000: return the damage. Else damage / A+0xA0, unsigned.

**BeginRound(k).**

1. +0x1298 = k. +0x1160 = u32(self + 0x130C + 4k). +0x1304 = the config B value for k. +0x12AC = 0.
2. +0x1290 loses 0x01000000. +0x1334 loses 0x10000000. For rounds 1 and 2, +0x1334 gains 0x40400000.
3. For rounds 0, 1, 2: +0x57C, +0x580, +0x588, +0x590 = 0 and +0x58C = 1.0.
4. +0x594 = +0x574 + 0.0, then add +0x578 to +0x58C in order. Last: +0x590 + sum, **in that operand order**.

**RoundValue.** f32 at A+0xCC.

**OneShotValue.** If +0x1334 has 0x01000000: clear it, return 5.0. Else f32 at B+0xD4.

**PickAttack.** If +0x1290 has 0x00800000: 0x2A. Else round 0: 0x29. Else +0x570 = 2, return 0x2C.

### Level statistics leaves

- **BestRank.** +0x350+4i = max of old and new, unsigned.
- **SetComboHandle.** u32 at 0x30A2AF44+4i.
- **StoreEssence.** Copies +0xA84 to 0x30AAFD2C and 0x30AB00A8.
- **ClearBlock(p).** p+0 = 0. p+8 to p+0x327 = 0xFF. p+0x328 = 0. 25 bytes at p+0x32C = 0. The words from p+0x348 to p+0x378 = 0. **p+4 and the 3 bytes at p+0x345 are not written.**
- **ResetStats.** Live block: +0, +4, +8 and the 200 slots = 0xFFFFFFFF. +0x32C, 25 found bytes, +0x34C to +0x388, +0xA84 = 0. The three words at 0x30AB05C8 = 0. Bytes 0x30A2AF30 and 0x30A2AF38 = 1. Words 0x30A2AF3C, 0x30A2AF40, 0x30A2AF48 = 0xFFFFFFFF.

### Step 2A tests

**ApplyModifier, health word**

| Base | Out before | Modifier | Min | Max | Out after |
|---|---|---|---|---|---|
| 1000 | 1000 | 0.5 | 0 | 5000 | 1500 |
| 1000 | 1000 | -0.25 | 0 | 5000 | 750 |
| 1000 | 1000 | **-2.0** | 0 | 5000 | **5000** |
| 1000 | 1000 | -2.0 | 100 | FFFFFFFFh | FFFFFC18h |
| 3 | 10 | 0.5 | 0 | 100 | 11 |
| 3 | 10 | -0.5 | 0 | 100 | 9 |
| 80000000h | 0 | 1.0 | 0 | FFFFFFFFh | 80000000h |
| 16777217 | 0 | 1.0 | 0 | FFFFFFFFh | 16777216 |
| 1000 | 4999 | 1.0 | 0 | 5000 | 5000 |
| 5 | 7 | NaN | 0 | 100 | 7 |
| 5 | 7 | infinity | 0 | 100 | 6 |
| 5 | 7 | 0.0 | 100 | 200 | 7 |

**ApplyModifier, float word +4**

| Base | Out before | Modifier | Min | Max | Out after |
|---|---|---|---|---|---|
| 2.0 | 1.0 | 0.5 | 0 | 10 | 2.0 |
| 2.0 | 1.0 | -1.0 | 0 | 10 | 0.0 |
| 2.0 | 1.0 | 20.0 | 0 | 10 | 10.0 |
| 2.0 | 50.0 | 0.0 | 0 | 10 | 50.0 |
| 1.0 | 1.0 | NaN | 0 | 10 | NaN |
| 1.0 | 5.0 | 1.0 | 9 | 3 | 3.0 |
| 1.0 | -5.0 | 1.0 | 9 | 3 | 9.0 |

**ScoreSequence.** Use the scorer table in [Step 2B tests](#step-2b-tests). The unused copy gives the same sum, count and weights.

## Step 2B · Stateful functions

| Address | Name | Arguments | Direct callers |
|---|---|---|---|
| 0x307CF3C8 | ScorpionHit | r3 self, r4 hit. 0 or 1 | 0, vtable +0xE0 |
| 0x307CD3F0 | CountDamage | r3 self, r4 amount | 0, vtable +0x100 |
| 0x304E8268 | BaseScorpionHit | r3 self, r4 hit. 0 or 1 | 1 |
| 0x304DAEE4 | EggMessage | r3 self, r4 message | 1 |
| 0x304679A0 | ComboScoreManager_OnMessage | r3 self, r4 message, r5 payload | 0, vtable +0x0C |
| 0x304678B4 | FinishSequence | r3 next move | 6 |
| 0x30466F08 | PushMove | r3 move | 2 |
| 0x30466F74 | ClearSequence | | 87 |
| 0x30466FDC | ScoreSequence | | 87 |
| 0x30467044 | ResetWeights | | 1 |
| 0x30467294 | MarkLanded | | 2 |
| 0x30463DB0 | EndCombo | | 2 |
| 0x30464284 | RefreshCombo | | 1 |
| 0x304651E8 | ComboManager_OnMessage | r3 self, r4 message, r5 payload | 0, vtable +0x0C |
| 0x3046455C | MoveBlocked | r3 move, r4, r5, r6. 0 or 1 | 1 |
| 0x3084CB28 | UpdateRank | r3 hit count, r4 index | 2 |
| 0x3084DDCC | LandHit | r3 landed, r4 kind, r5 unused, r6 index | 1, BaseActor_V64 |
| 0x3084D370 | CollectEmblem | r3 emblem ID, r4 index | 1, SpiderTotem_State1_Enter |
| 0x306B20C0 | MetroDamage | r3 self, r4 payload | 1 |
| 0x3018C620 | AllowedAttacker | r3 handle, r4 list. 0 or 1 | 5 |
| 0x30244F50 | SandZombie_OnHit | r3 self, r4 hit. 0 or 1 | 1 |
| 0x30244B70 | SandRefreshAppearance | r3 self | 4 |
| 0x3024ADD4 | SandZombieHeavy_OnHit | r3 self, r4 hit. 0 or 1 | 1 |
| 0x309569F0 | BaseHeroSM_VE0 | r3 self, r4 hit. u8 died | 1, SMUltimate_VE0 |
| 0x30207618 | DamWorker_OnHit | r3 self, r4 hit | 1 |
| 0x304F8364 | ScorpionSurvivalCivilian_OnHit | r3 self, r4 hit | 1 |
| 0x307873F4 | StateObject_SetState | r3 self, r4 state | 3,510 |
| 0x307872C4 | StateObject_OnMessage | r3 self, r4 message, r5 payload. 0 | 65 |

Unused copies: 0x3020A100 Insulated and 0x30467848 PushMove, which takes the move in **r4**.

### Bridge

Use the rules of the other specs. Call through the guest context. Replace a function by the build-time symbol rename, **never** through `ppu_register_function`. Keep the renamed original callable.

### Engine calls

| Call | Cell, slot | Arguments |
|---|---|---|
| Send, SendSized | 0x30AA5120, +0x00, +0x28 | See [Sending](#sending) |
| StateRequested | 0x30AA5120, +0x34 | r3 self, r4 state |
| PrefabData | 0x30AA5120, +0x54 | r3 0x80000001, r4 0. Returns a pointer |
| Is58, Is6C | 0x30AA5120, +0x58, +0x6C | Low byte of r3 is the answer |
| ListIndex | 0x30AA5120, +0x68 | r3 0. Only the **low 16 bits** of the result count |
| Is48 | 0x30AA5140, +0x48 | Low byte of r3 |
| FindText | 0x30AA5148, +0x18 | r3 kind, r4 name hash |
| Cue | 0x30AA5174, +0xC4 | r3 0x80000001, r4 0, r5 0x30AA521C |
| ResolveEntity | 0x30AA515C, +0x04 | r3 handle, r4 0 |
| GetTransform | 0x30AA515C, +0x3C | r3 handle, r4 0, r5 forward or 0, r6 0, r7 0, r8 position or 0 |
| GetFlags, GetType | 0x30AA515C, +0x54, +0x60 | r3 handle, r4 0 |
| Enable | 0x30AA515C, +0x78 | r3 handle, r4 0, r5 on |
| Timer: new, free, stop, set, restart | 0x30AA515C, +0xA8, +0xAC, +0xB0, +0xB8, +0xBC | new: r3 parent, 0, 0. set: r3 timer, **f1** seconds. The others: r3 timer |
| FindResource | 0x30AA515C, +0xCC | r3 type, r4 name hash |
| Fade | 0x30AA515C, +0xD8 | r3 0x80000001, r4 0, r5 0, f1 0.1, **r7** 1 |
| Mesh A8, B0, D4 | 0x30AA5124, +0xA8, +0xB0, +0xD4 | r3 0x80000001, r4 0, then see SandRefreshAppearance |

A float argument takes up its integer register too. That is why Fade skips r6.

**ListEntry(list)**: k = ListIndex() & 0xFFFF. The value is the u32 at list + u16(list) + 4k.

| GameLogic call | Arguments |
|---|---|
| 0x308F5174 AddProgress | r3 challenge, r4 1. See [wave2_progression.md](wave2_progression.md) |
| 0x308381D8 health bar | r3 value, r4 full, r5 bar ID, f1 1.0, f2 1.0 |
| 0x30721BA0 sound | r3 to r10, and a u64 of 3 at r1+0x70 |
| 0x3053DF94 caption | r3 text, f1 5.0, f2 0.0, f3 0.0 |
| 0x3076D0A4 effect at a point | r3 resource, r4 **hit+0x20**, r5 to r8 0 |
| 0x3076B488 start effect | r3 0x80000001, 0, r5 resource, 0, r7 address of the handle, 0, 0, 0, and a u64 of 0 at r1+0x70 |
| 0x30121B48 heavy enemy state | r3 self, r4 state |
| 0x3083E9B4, 0x304EF0D0, 0x304DAB2C, 0x3072D4D0 | Used by the egg, below |

### StateObject

**SetState(s).** If s < u32(self+0x10), **unsigned and strict**: self+0x14 = s, then StateRequested(self, s). Otherwise nothing. The current state at +0x18 changes later, in the engine.

**OnMessage.** 0x1B: self+4 = PrefabData(0x80000001, 0). Always return 0.

### ScorpionHit

1. kind 0x3A: result = 3, return 0. Nothing else changes.
2. If health is 0: clear 0x01000000 in +0x1290. Go to step 4.
3. d = ScaleDamage(damage). **If health ≤ d**, unsigned: health = 0, clear 0x01000000, +0x1334 |= 0x40400000, result = 1, return 1. No engine call is made.
4. If +0x1334 has 0x08000000, kind is 0x26 and this is a hero hit: go to the egg.
5. Health is 0: result = 2, return 0.
6. +0x1334 has 0x00400000: result = 3, clear 0x01000000 in +0x1290, return 0.
7. Return the low byte of BaseScorpionHit(self, hit).

**The egg**, in this order:

1. EggMessage(0xCD98FA75). result = 1.
2. +0x1290 loses 0x80000000. +0x1334 loses 0x08000000 and gains 0x00800000.
3. 0x3083E9B4(self+0x5B4, 0, u32 self+0x5F8).
4. Send(u32 self+0x1138, Deactivate).
5. 0x304EF0D0(self, 0), then 0x304DAB2C(self, 0).
6. If the **whole** result of 0x3072D4D0(0xC) is 0: payload = u32(self + 0x129C + 4 × u32(self+0x12A8)). Then Is58, Is6C, Is48 in order, stopping early:
   - Is58 is true, or Is6C is true, or Is48 is **false**: SendSized(u32 0x30A24E50, 0x3EB, payload, 4).
   - Else: Send with the same arguments.
7. result = 1. Virtual +0xCC(self). Return 1.

The egg deals no damage. It does not clear the shield. Other code does that later.

**EggMessage(m).** Get the own position. Send(0x80000004, m) with this selector of 0x38 bytes: 0x33A60000, 0x38, 0x00201102, position x y z, 500.0, 0x11, five words of 0, 0xFFFFFFFF.

### CountDamage

1. used += amount, wrapping.
2. If +0x1334 lacks 0x10000000: half = (full as i32 as f32) / 3.0 × 0.5. If (used as f32) > half: +0x1334 |= 0x30400000, clear 0x01000000 in +0x1290.
3. Always: next = round + 1. If health/full ≤ next/(-3.0) + 1.0: virtual +0xC4(self, next), which is BeginRound.

Full is u32 at B+0x14 and converts as **signed**. Health and used convert as unsigned. Every step is f32. Do not replace step 3 by an integer rule: with full 300, a health of 200 does **not** end round 0. In round 2 the limit is 0.0, and a hit that kills never reaches this function.

### BaseScorpionHit

1. GetType(attacker) is 0xA, or kind is 0x3A: result = 3, return 0.
2. st = current state. If +0x1290 has 0x00020000: result = 2, return 0. Else result = 1.
3. st is 0x30 or 0x33, kind is 6 or 0x13, hero hit, and +0x1290 lacks 0x00800000: [counter](#counter). Return 1.
4. kind is 0x26 and hero hit:
   - st is 5 to 8 or 0x18 to 0x1B: +0x1290 |= 0x00010000, t = FindText(0xC, 0xA7235147), sound(t, 2, 0x80000001, u32 self+0x554, -1, 1, 0, 1), SetState(9), return 1.
   - Else: result = 2, return 1.
5. d = damage, divided by A+0xA0 unless +0x1290 has 0x01000000.
6. d > health: SetState(0x3A), return 1. **Health does not change.**
7. health -= d. If the word +0x1290 read in step 5 has 0x80000000: result = 2, return 0.
8. Health bar(health, A+0x14, 0xA37135EE). +0x5A8 = kind. Virtual +0x100(self, d), which is CountDamage.
9. Read +0x1290 **again**. Without 0x01000000: return 1.
10. Reaction, by the state from step 2:
    - 0x35: SetState(0x37).
    - 0x37, 0x38: play animation 0x5C for kind 4. Else 0x5B if dot > 0.0, else 0x5A.
    - Others: none.
11. Return 1.

**dot:** get the own forward vector f. **Write 0 to hit+0x30.** dot = mul_add(z, f.z, mul_add(x, f.x, 0.0 × 0.0)), with x and z of the hit direction. NaN gives 0x5A.

**Animation call:** virtual +0x40 with r3 self, r4 animation, r5 0x18, r7 to r9 0, f1 0.1, f2 1.0, f3 0.0, and a u64 of 0 at r1+0x78.

### Counter

1. +0x1290 |= 0x00800000.
2. a = position of the attacker. c = own position. me = ResolveEntity(0x80000001).
3. Read self+0x1234 as the damage. e = FindResource(0x106, A+0x30).
4. Build a Hit: kind 0x17, +4 = 0xA, +8 = 7, +0x10 = 0x7FFFFFFF, attacker me, +0x48 = -1, flags 2, effect e, +0x64 to +0x6C = -1, bytes +0x7D and +0x8C = 1, both positions = a. Direction = (a.x - c.x, a.y - c.y **+ 1.0**, a.z - c.z). All other words are 0.
5. h = ValidHero(). If GetFlags(h) has 0x20: SendSized(h, Hit, record, 0x9C).

The original leaves +0x1C to +0x1F, +0x7E, +0x7F and +0x8D to +0x8F **uninitialized**. Write 0 there.

### Combo scorer messages

| Message | Action | Then |
|---|---|---|
| 0x3E8 push | length > 0x13: return 0. Else moves[length].move = payload u32, length += 1. The landed byte is not touched | Base |
| 0x3E9 clear | length ≠ 0: length = 0, all 20 entries = {0x51, 0} | **Return 0** |
| 0x3EA score | length is 0: return 0. Else score, below | Base |
| 0x3EB forward | SendSized(ComboScoreManagerHandle, 0x3E8, copy of the payload u32, 4) | Base |
| 0x3EC landed | length ≠ 0: moves[length - 1].landed = 1 | Base |
| 0x3ED reset weights | Every weight = its row's start weight | Base |
| Others | | Base |

"Base" is 0x307872C4 with the same arguments, and its result.

**Score:**

1. Stop if no entry below `length` has landed ≠ 0, or if there are no rows.
2. Find the **first** row whose move count equals the length and whose moves are all equal. None: stop.
3. ComboCount += 1.0. ComboWeightSum = weight[i] + sum.
4. weight[i] = weight[i] × the row's repeat multiplier.
5. Every **other** weight = its row's start weight.

So the same combo pays less each time, and any other scored combo restores it.

**Senders.** PushMove, ClearSequence, ScoreSequence, ResetWeights and MarkLanded are one SendSized each to the handle at 0x30A15498: 0x3E8 with 4 bytes, 0x3E9, 0x3EA, 0x3ED, 0x3EC with none. FinishSequence(v) sends 0x3EA, 0x3E9, then 0x3EB {v}. **Score before clear.** Read the handle for each send.

### Combo meter

**expired(t)** is t - LastHitTime > ComboWindow. Strict.

**UpdateRank(count, i).**

1. Payload = count. Send(u32 0x30A2AF44+4i, 0x4D981157, payload).
2. Read the payload **again** as c. n = combos ended.
3. combos ended = n + 1. average = (n × average + c) / (n + 1), wrapping, unsigned.

The name in the catalog says "max rank". This part keeps an average.

**LandHit(landed, kind, _, i).**

1. kind 0x3A: nothing. Else hits += 1.
2. landed is 0: stop.
3. t = HitClock time. If HitCount is 0: LastHitTime = t, then read HitCount **again** and store it + 1. That is 1 for index 0. For index 1 it is the bits of t + 1, because HitCount of index 1 is the same word as LastHitTime.
4. Else if expired(t): do UpdateRank(HitCount) inline, HitCount = 0, LastHitTime = t, HitCount += 1.
5. Else: LastHitTime = t, HitCount = min(HitCount + 1, 999).
6. Send(u32 0x30A2AF44+4i, 0x85ACBF21).

**EndCombo().**

1. If HitCount ≠ 0 and expired: UpdateRank(HitCount, 0), HitCount = 0.
2. b = HitCount ≠ 0. w = widget 16. SendSized(u32 w, Show, &b, 1). Read b **again** and store it at w+0xA4.
3. Look widget 16 up again. Send(u32 w, 0xD1141565).

**RefreshCombo().** Timer stop, timer restart, EndCombo, MarkLanded.

**ComboManager_OnMessage:**

| Message | Action |
|---|---|
| 0x85ACBF21 | RefreshCombo |
| 0x4D981157 | rank = how many of the first 4 thresholds are ≤ the payload count, stopping at the first larger one. BestRank(rank, 0) |
| 0x1B | self+4 = PrefabData. u32 0x30A9117C = self+4. Free the timer at 0x30A15490, store a new one from the parent at 0x30A15494. Timer set, and ComboWindow, both from the f32 at data+8 |
| 7 with payload+4 = 0 | ResetWeights, then hide widget 16 with Show 0. **Return 2, no base** |

All but the last end in the base handler. Thresholds: g = u32(u32(0x30A9117C)). Count is the u16 at g+0xE. The list starts at g + 0xC + u16(g+0xC). Compare unsigned.

**MoveBlocked(move, a, k, b)** returns 1 for "not allowed":

| Move | Result |
|---|---|
| 0x4F | 0 only when the hero in play is 3 |
| 0x1E, 0x1F | 0 when a has 0x10000 |
| 0x4A, 0x4E | Hero in play is not 4: 1. Else ask ValidHero 0x49F2622F with byte 0. Result = byte XOR 1, the whole byte |
| 0xD, 0x33 | Ask ValidHero 0x70835B9B with byte 1. Result = byte ≠ 0 |
| 0x2D | 0 when k is 1 and b has bit 4 |
| Others | 1 |

### CollectEmblem

1. If the table count is 0: slot = 200.
2. Else slot = the first of (ID % 200 + j) % 200, j = 0 to 199, that holds the ID. None: slot = 200.
3. Byte (slot >> 3) of the found bits |= 1 << (slot & 7).
4. AddProgress by level:

| Level | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Challenge | Dh | 3Ah | 94h | 76h | 2Bh | 49h | A3h | 67h | 1Ch | 58h | B2h | 85h |

Other levels: no call. **Slot 200 writes bit 0 of the byte after the 25 found bytes**, 0x30AAFCE9. It is padding and is never counted. Do the same write. Do not index a 25-byte array with it.

### MetroDamage

Payload: +4 damage in, +8 remaining out.

1. payload+8 = 0x00FFFFFF. Stop unless GamePhase 0x30AA6E40 is 2 and the current state is 2.
2. pool +0x7C -= damage, wrapping. payload+8 = pool. u16 +0x80 |= 4.
3. pool ≥ 0, signed:
   - full = u32(u32(u32(self+0x58)) + 0x44), **unsigned**. ratio = pool / full, f32.
   - If byte +0xD4 is 0, u32 +0x88 is 0 and ratio < 0.75: +0xD4 = 1, then caption(FindText(0x83, 0x6FFD2CA9)).
   - Health bar(pool read again if the caption was shown, full, 0x33E25016). SendSized(0x80000001, 0x3EC, &ratio, 4).
4. pool < 0 and u16 +0x80 lacks 0x40: set 0x44, sound(+0xF8, +0x104, +0xFC, +0x100, own handle, 0, byte +0x108, 0), then Send(ValidHero, 0xF38D32F5).

It has **no attacker check**. The sender decides who hurts the metro. A pool of exactly 0 is still alive.

### Civilians and who may hurt them

**DamWorker_OnHit.** The hero cannot hurt him.

1. st = current state. Hero hit, or st is 0x10, or byte +0x608 ≠ 0: result = 2, stop. ValidHero runs first in every case.
2. result = 1. Own handle into a payload. i = Send(LevelStreamingManagerHandle, 0x3EB). SendSized(u32 0x30A99D18+4i, 0x40633CE8, payload, 4).
3. x = u32 +0x600. If not -1: sound(x, 2, 0x80000001, 0, -1, 0, 1, 1).
4. SendSized(0x80000001, 0x5C8A565E). u32 +0x5F4 = st.
5. st is not 5, 6 or 7: SetState(0x10). Then byte +0x608 = 1 and Fade.

**ScorpionSurvivalCivilian_OnHit.** Only type 0xA attackers count.

1. result = 2, always first.
2. Stop unless: GamePhase is 2, current = requested state, byte +0x644 ≠ 0, state ≠ 0x10, bit `state` of +0x64C is set, and GetType(attacker) is 0xA. The shift count is the state's low 6 bits, and counts from 32 give 0.
3. byte +0x644 = 0. Payload = {own handle, damage}. i = Send(LevelStreamingManagerHandle, 0x3EB). **Send**(u32 0x30A99D18+4i, 0xEF6B6588, payload).
4. SetState(0x10). result = 1. u32 +0x648 = the old state.

### Sand enemies: dry and wet

**SandZombie_OnHit:**

1. st = current state. For kinds 0x3C, 0x44, 0x45 do steps 2 to 6. Else go to step 7.
2. kind 0x3C, hero hit and damage 0: AddProgress(0x17).
3. The current state, read again, is 0x8E: +0xF1C loses 0x08000000. **damage = 0.**
4. st is 0x89 or 0x8A and kind is 0x44: result = 2, return 1.
5. +0xEAC = 25.0.
6. Already wet: kind 0x44 or 0x45 gives result = 2, return 1. Not wet: set 0x80000000, SandRefreshAppearance, Cue, and AddProgress(0x1A) for kind 0x44.
7. Effect: list = u32(+0xEA0) + 0xC if wet, + 8 if dry. effect at a point(FindResource(0x103, u32(list + u16(list) + 4))).
8. Attacker is not -1 and not u32 +0x1F4. If GetType is 9 or AllowedAttacker(attacker, u32(+0x534) + 0x148): virtual +0x44(self, attacker), then +0xD1C loses 0x00020000.
9. Read +0xF1C again. **Wet: return 0.** Dry: result = 3. If st is not 0x89, 0x8A, 0x8B: virtual +0xE0(self, 0x8C). Return 1.

**SandZombieHeavy_OnHit:**

1. was = byte +0xA38. st = current state. For water kinds do steps 2 to 4. Else go to step 5.
2. The 0x17 rule as above. damage = 0. st is 0x2F or 0x30 and kind is 0x44: result = 2, return 1.
3. +0xA34 = ListEntry(u32(u32(+0x53C)) + 0xC) × 45.0.
4. Byte +0xA38 was 0 after ListIndex: set it to 1, +0x550 |= 0x2000, Mesh B0(+0xA28, +0xA2C), start effect(FindResource(0x103, 0xADD0E449), self+0xA3C), AddProgress(0x1A) for kind 0x44.
5. Byte +0xA38 is 0: result = 3. If +0x550 lacks 0x2000, st is 0x28 and ValidHero is u32 +0x1F4 (read before it): return 1. Else effect at a point(FindResource(0x103, 0xFEF572F7)), 0x30121B48(self, 0x29), return 1.
6. Wet: kind is not 0x44: return 0. Was wet before: result = 2, return 1. Else result = 1, 0x30121B48(self, 0x14) unless st is 0x14, return 1.

**SandRefreshAppearance.** M(x) is the word at self+x.

| Wet | Calls in order |
|---|---|
| No | If M(0xEC0) is not -1: SendSized(it, Deactivate), M(0xEC0) = -1. Then A8(M EB8), B0(M EB0, **same**), D4(M EB0, M EB4), A8(M ECC), B0(M EC4, **same**), D4(M EC4, M EC8) |
| Yes | A8(M EB0), B0(M EB0, M EB8), D4(M EB8, M EBC), start effect(FindResource(0x103, 0xCA38C6BB), self+0xEC0), A8(M EC4), B0(M EC4, M ECC), D4(M ECC, M ED0) |

D4 ends with the arguments 1, -1, 0. Read each word just before its call.

**Insulated(self, hit)**, unused copy 0x3020A100, for lightning ghosts: if byte 0x30A95FED (overdrive active) ≠ 0 and hero hit, AddProgress(0x8F). Then kind 0x12, 0x18 or 0x1F: result = 2, return 1. Else return 0.

### BaseHeroSM_VE0

1. SendSized(ReminderManagerHandle, 0x3ED, {7}, 4). d = damage.
2. flags has 0x1000: skip to step 5.
3. **Hard mode:** CurrentDifficulty is 2, and CurrentLevel is not 2, 3 or 8. Then Send(0x80000001, 0x23DC001C) with byte 0. If bit 0 of the byte is still 0: d = (d as f32) as f64 × **2.35, in f64**, truncated. Go to step 5.
4. Otherwise: d = (d as f32) × ListEntry(u32(u32(self+0x48)) + 8), **in f32**, truncated.
5. Send(u32 0x30A95FE8, 0x3EC, {d, byte 0}). Return the byte at payload+4.

The byte is the raw u8, not a bool. The payload and what comes back are in [wave2_health_manager.md](wave2_health_manager.md).

## Contracts of functions that stay recompiled

### Damage to a combat enemy, inside 0x30109A60

The function has 0x2854 bytes and 5 direct callers. Leave it recompiled. Only its arithmetic is specified here, from the attacker type to the new health.

1. If the hit has flag 0x40, damage += bonus (+0x90), **written back to the hit**. Read only, not run.
2. Factor m, for a hit that is not an instant defeat:

| Attacker type | Factor |
|---|---|
| 9 | 0.9 if enemy+0xD20 has 0x00100000, else 1.0 |
| 0xA, 0x50 | Squared distance hero to enemy above 400.0: **0.0**. Else 1.0 with chance f32 0x30A2597C, otherwise f32 0x30A25980 |
| Others | 1.0 |

3. v = trunc(m × damage as f32). Kind 0xA: v = trunc((v as f32) × 0.05). Two truncations.
4. Call 0x300B6894(self).
5. Instant defeat: v = effective health. Else virtual +0x104(self, v, hit): a nonzero low byte makes v = 0.
6. health = health - v if v < health unsigned, else 0. Then HealthHasChanged.

So an ally or civilian far from the hero deals **no damage**, and one nearby usually deals the small factor. In the image the factors are 0.1 and 0.05. BaseZoneControl_V18 writes both. BaseCreature_OnHit and BaseHeavyEnemy_OnHit read the same pair.

An instant defeat subtracts the **effective** health from the **stored** health. With a negative modifier the enemy survives with the rest.

### Hit case of three OnMessage functions

| Function | Test | Test is nonzero | Test is 0 |
|---|---|---|---|
| 0x30246A94 SandZombie | SandZombie_OnHit | Finish with 0x300FBE20 | SendSized(0x80000001, 0x82F75456), then base 0x30942320 |
| 0x3024B270 SandZombieHeavy | SandZombieHeavy_OnHit | Finish with 0x30139548 | Base 0x301477D0 |
| 0x3020A550 LightningZombie | Insulated, inlined | Finish with 0x300FBE20 | Base 0x30942320 |

"Finish" is: virtual +0x64(self, hit), compute the effective stats, call the function with (self, hit, effective health ≠ 0), return 0.

### Results screen, inside 0x30541CF8

cfg = u32(self+0x40). Not run with cfg = 0.

| Medal | Field | Value | 3, 2, 1 if |
|---|---|---|---|
| Time | +0x1188 | LevelStatCounters as time | cfg +0xC, +8, +4 **≥** value |
| Combo | +0x118C | ComboWeightSum / ComboCount, or 0.0 if the count is not > 0 | cfg +0x2C, +0x28, +0x24 ≤ value |
| Emblems | +0x1190 | Set bits among the 200 found bits | cfg +0x38, +0x34, +0x30 ≤ value, signed |

1. Take the highest medal that passes, else 0.
2. If CurrentDifficulty ≤ 1, signed: cap each at 2.
3. +0x1194 = sum / 3, rounded down.
4. +0x1220 = ListEntry(cfg + 0x1C, 0x18, 0x14 or 0x10) for overall 0, 1, 2, 3. All four are looked up.
5. +0x1198 = 0x3082F5D4({time, **emblems, combo**, overall}, level).
6. +0x1174 = 0x308F97E0 AwardGallery(level, difficulty, overall). Then Enable(0x80000001, 0, 1) and SetState(1).

Gold needs hard difficulty. The combo medal compares an **average**, so more combos do not help by themselves.

## Contract with the cheats

`port/cheats.mm` stays the only owner of cheat rules. **No Rust function in this spec tests for a cheat.**

| Cheat | Where it acts | What Rust must keep |
|---|---|---|
| One-hit kills, most enemies | The entries behind +0x00 and +0x28. Sets hit+0x18 before the receiver runs | Resolve the OPD per call. Read the damage after entry |
| One-hit kills, sand enemies | 0x30246A94, 0x3024B270. Writes the dry fields, may call 0x30244B70 | Keep the wet fields in guest memory only. Keep 0x30244B70 callable |
| One-hit kills, Scorpion | 0x307CF3C8. Writes hit+0x18 for the next step of the round | Keep +0x564, +0x1290, +0x1298, +0x12AC, +0x1334 and both config chains in guest memory |
| Max combo | Writes 0x30AAFD24, 0x30AAFD28 between any two sends | Never keep the sum or count across a call |
| Max emblems | Writes the found bits at 0x30AAFCD0 | Never keep the bits. Slot order, least significant bit first |

1. The hooks are put in at run time with `ppu_register_function` on these addresses. **Rust must not register them too.** Replace by symbol at build time. The cheat then wraps the Rust version.
2. A cheat may write between entry and first read. Read no hit field ahead of the listed step.
3. The Scorpion cheat steps through the rounds because of rule 4 at the top. A bigger number would end the fight in round 0.

## Traps

**Numbers**

1. `as u32` on a float saturates. 4294967295 × 2.0 must give 0, not 4294967295.
2. u32 to f32 loses precision above 16,777,216. Keep the conversion, even for a factor of 1.0.
3. The hard mode factor is the f64 2.35. An f32 product differs for some values.
4. The Scorpion's full health is signed in one conversion and the metro's is unsigned.

**Order**

5. Lethal test, egg, dead, shield, base. In that order.
6. Max before min in ApplyModifier. A before B before C for the lists.
7. Score, clear, then push the next move.

**Rereads**

8. HeroHandle after ResolveEntity, twice.
9. The payload count after 0x4D981157. The Show byte after the send.
10. +0x1290 after the virtual call to CountDamage. CountDamage may have cleared the exposed bit, and then there is no reaction.

**Names**

11. The low byte of a hit function's result decides. 0x100 is false.
12. Result 0 of a hit function does not mean "refused". For sand enemies it means "hurt me".

## Step 2B tests

Results are output of the original code. A = B = the same config unless noted. "exposed" is 0x01000000 in +0x1290.

**ScorpionHit.** Full 20000, divisor 10, hero attacker.

| Health | +0x1290 | +0x1334 | State | Kind, damage | Returns, result | Health after | +0x1290, +0x1334 after |
|---|---|---|---|---|---|---|---|
| 20000 | 0 | 0 | 10h | 1, 500 | 1, 1 | 19950 | 0, 0 |
| 20000 | 01000000h | 0 | 10h | 1, 500 | 1, 1 | 19500 | 01000000h, 0 |
| 20000 | 0 | 00400000h | 10h | 1, 500 | 0, 3 | 20000 | 0, 00400000h |
| 50 | 0 | 00400000h | 10h | 1, 500 | 1, 1 | **0** | 0, 40400000h |
| 0 | 01000000h | 0 | 10h | 1, 50 | 0, 2 | 0 | 0, 0 |
| 20000 | 01000000h | 0 | 10h | 3Ah, 500 | 0, 3 | 20000 | 01000000h, 0 |
| 20000 | 80000000h | 0 | 10h | 1, 500 | 0, 2 | 19950 | 80000000h, 0 |
| 20000 | 00020000h | 0 | 10h | 1, 500 | 0, 2 | 20000 | 00020000h, 0 |
| 20000 | 01000000h | 10000000h | 35h | 1, 500 | 1, 1 | 19500 | Unchanged, state 37h requested |
| 20000 | 0 | 08400000h | 10h | 26h, 2000 | 1, 1 | 20000 | 0, 00C00000h |

**CountDamage.** +0x1290 starts as exposed.

| Full | Health | Used | Round | +0x1334 | Amount | Used after | Effect |
|---|---|---|---|---|---|---|---|
| 20000 | 16667 | 2833 | 0 | 0 | 500 | 3333 | None |
| 20000 | 16667 | 2834 | 0 | 0 | 500 | 3334 | +0x1334 = 30400000h, no longer exposed |
| 20000 | 13334 | 0 | 0 | 10000000h | 10 | 10 | None |
| 20000 | 13333 | 0 | 0 | 10000000h | 10 | 10 | BeginRound(1) |
| 20000 | 6667 | 0 | 1 | 10000000h | 10 | 10 | None |
| 20000 | 6666 | 0 | 1 | 10000000h | 10 | 10 | BeginRound(2) |
| 20000 | 1 | 0 | 2 | 10000000h | 10 | 10 | None |
| 300 | **200** | 0 | 0 | 10000000h | 1 | 1 | None |
| 6 | **4** | 0 | 0 | 10000000h | 1 | 1 | None |
| 1000 | 666 | 0 | 0 | 10000000h | 1 | 1 | BeginRound(1) |

**Scorer, message 0x3EA.** Rows as moves, start weight, multiplier: (1 1, 200, 0.5), (1 1 2, 500, 0.8), (1 1 2, 900, 0.8), (3, 50, 1.0). Sum 1000, count 4 before.

| Sequence | Landed | Weights before | Sum, count after | Weights after |
|---|---|---|---|---|
| 1 1 2 | 0 0 1 | 200, 500, 900, 50 | 1500, 5 | 200, 400, 900, 50 |
| 1 1 2 | 0 0 0 | 200, 500, 900, 50 | 1000, 4 | Unchanged |
| 1 1 | 1 0 | 100, 400, 900, 50 | 1100, 5 | 50, 500, 900, 50 |
| 2 1 | 1 1 | 100, 400, 900, 50 | 1000, 4 | Unchanged |
| 3 | 1 | 100, 400, 900, 50 | 1050, 5 | 200, 500, 900, 50 |

**LandHit.** Window 3.0. The last column lists the messages.

| Count | Last | Now | Ended, average | Landed, kind | Count after | Ended, average after | Sent |
|---|---|---|---|---|---|---|---|
| 0 | 0 | 100 | 0, 0 | 1, 1 | 1 | 0, 0 | 85ACBF21h |
| 4 | 99 | 100 | 0, 0 | 1, 1 | 5 | 0, 0 | 85ACBF21h |
| 4 | **97** | 100 | 0, 0 | 1, 1 | 5 | 0, 0 | 85ACBF21h |
| 4 | 96.5 | 100 | 2, 10 | 1, 1 | 1 | 3, 8 | 4D981157h {4}, 85ACBF21h |
| 999 | 99 | 100 | 0, 0 | 1, 1 | 999 | 0, 0 | 85ACBF21h |
| 4 | 99 | 100 | 0, 0 | 0, 1 | 4 | 0, 0 | None. Hits +1 |
| 4 | 99 | 100 | 0, 0 | 1, 3Ah | 4 | 0, 0 | None. Hits +0 |

**CollectEmblem.**

| ID | Occupied slots | Count | Level | Byte written | Challenge |
|---|---|---|---|---|---|
| 205 | 5: 205 | 1 | 4 | +0x330 = 20h | 76h |
| 405 | 5: 205, 6: 405 | 2 | 4 | +0x330 = 40h | 76h |
| 599 | 199: 399, 0: 599 | 2 | 1 | +0x330 = 01h | Dh |
| 405 | 5: 205 | 1 | 0 | **+0x349** = 01h | None |
| 205 | None | 0 | 12 | **+0x349** = 01h | 85h |
| DEADBEEFh | 159: DEADBEEFh | 1 | 9 | +0x343 = 80h | 1Ch |

**SandZombie_OnHit.** Hero attacker, +0xF1C starts with 0x08000000.

| Wet | State | Kind, damage | Returns, result | Damage after | Wet after |
|---|---|---|---|---|---|
| No | 10h | 1, 500 | 1, 3 | 500 | No, state 8Ch requested |
| No | 89h | 1, 500 | 1, 3 | 500 | No |
| **Yes** | 10h | 1, 500 | **0**, untouched | 500 | Yes |
| No | 10h | 3Ch, 0 | 0, untouched | 0 | Yes, 25.0, challenge 17h |
| No | 10h | 44h, 300 | 0, untouched | 0 | Yes, 25.0, challenge 1Ah |
| Yes | 10h | 44h, 300 | 1, 2 | 0 | Yes, 25.0 |
| No | 89h | 44h, 300 | 1, 2 | 0 | No |
| Yes | 8Eh | 45h, 300 | 1, 2 | 0 | Yes, 0x08000000 cleared |

**SandZombieHeavy_OnHit.** Hero attacker, +0x1F4 is the hero, list value 1.0.

| Wet | State | Kind, damage | Returns, result | Damage after | Wet seconds, new state |
|---|---|---|---|---|---|
| No | 10h | 1, 500 | 1, 3 | 500 | 0, 29h |
| No | 28h | 1, 500 | 1, 3 | 500 | 0, none |
| Yes | 10h | 1, 500 | 0, untouched | 500 | 0, none |
| No | 10h | 44h, 300 | 1, 1 | 0 | 45.0, 14h |
| No | 14h | 44h, 300 | 1, 1 | 0 | 45.0, none |
| Yes | 10h | 44h, 300 | 1, 2 | 0 | 45.0, none |
| Yes | 10h | 45h, 300 | 0, untouched | 0 | 45.0, none |
| No | 2Fh | 44h, 300 | 1, 2 | 0 | 0, none |

**BaseHeroSM_VE0.** The amount sent to HealthManager.

| Damage | Flags | Level | Difficulty | Gliding | List value | Sent |
|---|---|---|---|---|---|---|
| 100 | 0 | 4 | 1 | 0 | 0.5 | 50 |
| 100 | 0 | 4 | 2 | 0 | 0.5 | 235 |
| 100 | 0 | **3** | 2 | 0 | 0.5 | 50 |
| 100 | 0 | 4 | 2 | 1 | 0.5 | 50 |
| 100 | 1000h | 4 | 2 | 0 | 0.5 | 100 |
| 33 | 0 | 4 | 0 | 0 | 0.1 | 3 |
| 16777217 | 0 | 4 | 0 | 0 | 1.0 | 16777216 |
| FFFFFFFFh | 0 | 4 | 0 | 0 | 2.0 | 0 |
| 3 | 0 | 4 | 0 | 0 | NaN | 0 |

**MetroDamage.** Full 100, damage 10, phase 2 and state 2 unless noted.

| Pool | +0x80 | Pool after, payload+8 | +0x80 after | Calls |
|---|---|---|---|---|
| 100 | 0 | 90 | 4 | Bar, ratio 0.9 |
| 80 | 0 | 70 | 4 | Caption, bar, ratio 0.7 |
| 10 | 0 | 0 | 4 | Caption, bar, ratio 0.0 |
| 5 | 0 | -5 | 44h | Sound, F38D32F5h |
| 5 | 40h | -5 | 44h | None |
| 100, phase 1 | 0 | 100, 00FFFFFFh | 0 | None |

**Results screen.** cfg times 900, 600, 300 seconds. Combo 300, 500, 800. Emblems 40, 80, 120.

| Seconds | Sum, count | Emblems | Difficulty | Time, combo, emblems, overall |
|---|---|---|---|---|
| 300 | 8000, 10 | 120 | 2 | 3, 3, 3, 3 |
| 301 | 7999, 10 | 119 | 2 | 2, 2, 2, 2 |
| 300 | 8000, 10 | 120 | 1 | 2, 2, 2, 2 |
| 900 | 3000, 10 | 40 | 2 | 1, 1, 1, 1 |
| 901 | 2999, 10 | 39 | 2 | 0, 0, 0, 0 |
| 300 | 0, 0 | 120 | 2 | 3, 0, 3, 2 |
| 600 | 5000, 10 | 40 | 2 | 2, 2, 1, 1 |

### Sequences to run

1. **A whole Scorpion fight.** BeginRound(0), then hits until health is 0. Deliver +0xC4 and +0x100 to the real functions. Rounds must go 0, 1, 2.
2. **The same with the cheat arithmetic.** With full 20000 and divisor 10 it takes 6 hits and 5 eggs. The rounds change at 13333 and 6666 health.
3. **Combos.** Push, land, score, clear, wait, with the cheat writing the sum and count between steps.
4. **Sand enemies** through dry, wet, dried and wet again, with one large hit in between.

### Mistakes to plant

| Area | Mistake |
|---|---|
| Hero | Handle not read again, handle not cleared, level list inverted, f32 for 2.35 |
| Stats | Min before max, NaN skipped, two roundings, signed base, saturating conversion, lists in reverse |
| Scorpion | < for ≤ in the lethal test and in the round test, signed division, unsigned full health, list offset from the config start, shield before lethal |
| Combo | Landed ignored, length ignored, other weights kept, no repeat multiplier, no 999 cap, ≥ for the window |
| Emblems | No probing, most significant bit first |
| Sand | Polarity of the result, kind 0x45 missing, damage not cleared |

## Implementation order

1. ApplyModifier and "effective stats" as one shared helper.
2. ValidHero, AllowedAttacker, ListEntry and the two sends as shared helpers.
3. The other Step 2A leaves. Test the scoring helper against 0x304670AC and 0x304672FC.
4. ComboScoreManager_OnMessage and its senders.
5. EndCombo, UpdateRank, LandHit, RefreshCombo and ComboManager_OnMessage **together**.
6. CollectEmblem, MetroDamage, DamWorker and ScorpionSurvivalCivilian.
7. BaseHeroSM_VE0. HealthManager must already work.
8. The two sand hit functions and SandRefreshAppearance.
9. The Scorpion: CountDamage, BaseScorpionHit, ScorpionHit, EggMessage **together**.
10. Last and optional: SetState, StateObject_OnMessage and the three state getters. They have 5,536 direct call sites and gain nothing alone.

## Functions that stay as they are

| Functions | Reason |
|---|---|
| 0x30109A60, 0x300FBE20, 0x30144728, 0x30933468, 0x30139548 | Large hit reactions: animation, physics, rewards |
| 0x30246A94, 0x3024B270, 0x3020A550 | Hooked by the cheats, or mostly about other messages |
| 0x30541CF8 | Screen animation. Several inputs are uninitialized stack |
| 0x3046BB7C HUDComboMeter_OnMessage | Drawing |
| 0x30465D0C | Choice of the next combo move |
| 0x308D3E00 ReplicatedStateObject_OnMessage | Shared base with 561 callers and engine work |
| 0x305B55F8 SMUltimate_VE0 | Overdrive wrapper around the hero function |

## Evidence

Checked by running the original code against an independent model in an offline PPC interpreter. **The game was not run.**

| Scope | Cases | Mismatches |
|---|---|---|
| Step 2A, 14 functions and 2 unused copies | 117,900 | 0 |
| Step 2B, 28 functions and 2 unused copies | 479,160 | 0 |
| Contracts of 4 functions that stay recompiled | 85,500 | 0 |
| Damage arithmetic inside 0x30109A60 | 20,000 | 0 |
| Sequences with delivered messages, compared after every step | 27,168 steps, 118,206 engine calls | 0 |

- **Mistakes planted by hand in the model: 68. Caught: 68.** Two of them, both about allies far away, are caught only by the damage arithmetic run.
- Automatic mistakes, one constant, comparison or operator changed at a time: 1,574. Caught: 1,539, one of them as an endless loop. The other 35 were read one by one. 33 give the same result or change only stack bytes that nothing defines. 2 differ only when a float is exactly 2^-149.
- The cases reach every instruction of the Step 2A and 2B functions except two in ClearBlock, which no input can reach.
- The four contract functions were tested only for the messages and paths described here. 876 of their instructions were not reached.
- No case left the test memory, and none ran into the time limit.
- An earlier run found one error in this document: LandHit with HitCount 0 reads the count again. It showed in 2 of 9,000 cases, only for index 1. The numbers above are from after the correction.
- The test tables above are output of the original code.

Compared in every case: the ordered call log with arguments and payload bytes, the result, all memory outside the stack, and r1, r2, r13 to r31, f14 to f31, CR2 to CR4, LR. After each fake engine call every volatile register held junk. In three of four cases the fake engine also changed the hero handle, state words, or the payload **during** the call.

Read only, not run: the bonus damage step, everything in 0x30109A60 outside its arithmetic, 0x300FBE20, 0x3046BB7C, 0x30465D0C, 0x308D3E00, the results screen with cfg 0 and its animation calls, and the cheat code.

Not compared: the state of memory **during** an engine call, except the payload. A write that is late but ends with the same value would not show up. Keep the order given in the steps.

Not covered: signalling NaN values, real engine behavior behind the API slots, real config data, timing, and hardware. The fight in the sequences opens the egg window and removes the shield by itself, because that code was not traced.

Inferred, not proven:

- All names not in the catalog, and the meaning of states, move numbers and kinds.
- What the attacker types 0xA and 0x50 stand for.
- That "hero in play" at 0x30AB0468 numbers the four heroes.
- "Unused" and "direct callers" count static references. Indirect calls do not show up.
- That only index 0 is used in the statistics functions. The overlap is certain, the callers were not all traced.

## Catalog corrections to apply later

`symbols.toml`:

| Row | Correction |
|---|---|
| Hit, result | Add accepted=1 and ignored=3 |
| Hit, damage | In and out. Add position +0x20, direction +0x2C, flags +0x4C, effect +0x60, bonus +0x90 |
| Hit, kind | Add water 3C, 44, 45, and none=3A |
| Scorpion, 0x1290 | "uncounted" and "unit_multiplier" are right. Add refuse=00020000, counter_used=00800000 |
| Scorpion, 0x1334 | "step_gate" is a shield. A lethal hit passes it |
| ScorpionPartConfig, multiplier | It is a **divisor** of the damage |
| ScorpionNormalHit | It counts damage and starts rounds. The hit itself is 0x304E8268 |
| Sand enemies, health +0x258 | It is word 0 of the StatBlock at +0x254 |

`symbols_gamelogic.toml`:

| Address or ID | Correction |
|---|---|
| 0x3084CB28 SendMessage_UpdateMaxRank | Also keeps the average length. The best rank is set by 0x3084CAF8 |
| 0x306B20C0 MetroCivilianDamage | Now verified. It has no attacker check |
| 0x30244F50, 0x3024ADD4 | Now verified |
| 0x23DC001C GlideIsGliding | Confirmed in use: a set bit turns the 2.35 factor off |
| 0x85ACBF21 | Add a send site in 0x3084DDCC. The catalog lists none |
| 0xD1141565 ComboHitCount | Add the send site in 0x30463DB0. The catalog lists none |

Functions without a name: 0x3050E1B4, 0x304DAD04, 0x304DAEE4, 0x30109A60, 0x300FBE20, 0x3018C620, 0x304678B4, 0x30463DB0, 0x30464284, 0x3046455C, 0x3084CAD4, 0x3084CAF8, 0x3084CD18, 0x3084D350, 0x3084D370, 0x3084DAC8, 0x3084DDCC.

More functions without a name, called or mentioned here: 0x300B6894, 0x30121B48, 0x30139548, 0x3020A100, 0x30465D0C, 0x304670AC, 0x304672FC, 0x304DAB2C, 0x304EF0D0, 0x3053DF94, 0x30721BA0, 0x3072D4D0, 0x3076B488, 0x3076D0A4, 0x307CCF48, 0x3082F5D4, 0x308381D8, 0x3083E9B4, 0x3084CE10, 0x3084DBB4.

Globals without a row: 0x30AAFCD0, 0x30AAFCFC, 0x30AAFD00, 0x30AAFD24, 0x30AAFD28, 0x30AB0428, 0x30AB0468, 0x30AB0474, 0x30AB05BC, 0x30A15490, 0x30A2AF44, 0x30A2597C, 0x30A25980, 0x30A91188, 0x30A9117C, 0x30A95FE8, 0x30A95FED, 0x30A2AF30, 0x30A2AF38, 0x30A2AF40, 0x30AA521C. The fields of the live statistics block also have no rows: 0x30AAF9AC, 0x30AAFCCC, 0x30AAFCF0, 0x30AAFCF4, 0x30AAFCF8, 0x30AAFD18.
