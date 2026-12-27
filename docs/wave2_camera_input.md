# Wave 2 · Camera and input rewrite spec

**Start with Step 2A: replace 0x30874EB0, 0x30874EF4 and 0x30874D60 in Rust.** They wrap, clamp and ease the camera angles, call no engine code, and hold most of the float traps. Step 2B uses the guest-call bridge that `rust/include/shattered_rust.h` already has (`ShatteredCallOps`).

| Step | Functions | Nature |
|---|---|---|
| 2A | 29: 16 camera, 13 input | Math and state on guest memory. No engine call |
| 2B | 32: 26 camera, 6 input | Updates, messages and the input tick. Engine APIs, virtual calls, shared math |
| Stay recompiled | Lifecycle, collision, transforms, transitions, thin wrappers | See [Functions that stay as they are](#functions-that-stay-as-they-are) |
| Unused | 7 out-of-line copies, plus 1 copy of a 2B function | No static caller. Useful as offline oracles |

All functions are in GameLogic.sprx. Six rules that are easy to break:

1. Camera3rd wraps yaw **once**. CameraCrawl wraps in a **loop**.
2. Pitch clamps test the **maximum first**, and a NaN limit switches its side off.
3. Moving up is one fused step, moving down is two rounded steps. The results differ in the last bit.
4. `sinf`, `cosf` and `acosf` are guest code from the EBOOT and do not match the host's. Never use `f32::sin`.
5. A direct call stays direct and a virtual call stays virtual, because the mouse hooks see only virtual ones.
6. Camera3rdCombat's aim writes pitch **without** a clamp.

## Conventions

- Addresses are guest addresses. All multibyte values are big-endian. Intervals are half-open. Offsets are from the object in r3 unless said otherwise.
- `low32(x)` is the low 32 bits, `low8(x)` the low byte. Integer fields wrap at their size.
- `f32(x)` rounds a double to single precision. Every `+ − · /` on fields is one such rounding.
- `fma(a,c,b)` is a·c+b, fused in double precision and then rounded to single. `fms(a,c,b)` is a·c−b the same way.
- Angles are radians in f32. π = 40490FDB, 2π = 40C90FDB, π/2 = 3FC90FDB, −π = C0490FDB. FLT_MAX = 7F7FFFFF means "off" in several timers.
- Hex floats without 0x are f32 bit patterns.
- **Comparisons are false on NaN** unless a step says otherwise. "not (a < b)" is therefore not the same as "a ≥ b". The steps below use the form the code has.
- NaN results follow `rust/shattered_core/src/float.rs`. Negation flips the sign of a NaN too. Two absolute values exist: `fabs` clears the sign of a NaN, `cabs` is "negate if below zero" and keeps it.
- `cross(a,b)` computes each part as fms(first pair, f32(second pair)). `norm(v)` is: l = sqrt(fma(z,z, fma(x,x, y·y))). If l > 358637BD (1e-6), multiply v by f32(1/l), else return (0,0,1). NaN lengths take the fallback. The original calls the guest `sqrtf` only for a NaN root. That call wrote nothing in any test and can be dropped.
- `api(cell, slot)` is an engine call through a table, `virt(slot)` a virtual call on r3.

Evidence labels: **verified** means read from the code and matched by a test run (see [Evidence](#evidence)). **Inferred** means the access is certain and the meaning is proposed.

### Registers

The camera and input functions leave many scratch values in volatile registers. Rust does not have to reproduce them. All 220 direct call sites of the 2A functions were scanned, and none reads r0, r3 to r12, f0 to f13, CR0, CR1 or CR5 to CR7 after the call, except the declared result.

Compare these in 2A and 2B tests:

- r1, r2, r13 to r31, f14 to f31, CR2 to CR4 and the return address.
- The declared result: r3 or f1. "none" means r3 is not compared.
- All guest memory except the stack: everything below incoming r1, and the caller's linkage and parameter area `[r1, r1+0x70)`.
- For 2B, the ordered list of outgoing calls with their arguments.

The harness's `compare` checks every register, so it needs a masked variant. Virtual call sites cannot be listed statically. For those the mask relies on the normal PPC64 calling convention.

Float arguments also use up their integer slot: for `(self, f1, f2, vec, vec)` the vectors are in r6 and r7.

## Class hierarchy

| Class | Parent | Vtable | Slots | Size |
|---|---|---|---|---|
| BaseCamera | ReplicatedStateObject | 0x30A3AEA8 | 23 | |
| Camera1st | BaseCamera | 0x30A3AF10 | 23 | 0x164 |
| Camera3rd | BaseCamera | 0x30A3AF78 | 30 | 0x2C4 |
| CameraCrawl | BaseCamera | 0x30A3B248 | 23 | 0x1AC |
| CameraFocus | BaseCamera | 0x30A3B670 | 24 | 0x2EC |
| Camera3rdCombat | Camera3rd | 0x30A3AFF8 | 30 | 0x33C |
| Camera3rdLoose | Camera3rd | 0x30A3B078 | 30 | 0x2DC |
| Camera3rdTransition | Camera3rd | 0x30A3B0F8 | 30 | 0x2DC |
| CameraCrawlDrop | Camera3rd | 0x30A3B318 | 30 | 0x2F4 |
| CameraRubberBand | Camera3rd | 0x30A3B7E8 | 30 | 0x2E4 |
| CameraWebSwing | CameraRubberBand | 0x30A3BA08 | 30 | 0x2FC |
| Camera3rdCrawl | Camera3rd | 0x30A3C200 | 30 | 0x2D8 |
| CameraPreStealthTakedownWallCrawl | Camera3rdCrawl | 0x30A36BC8 | 30 | 0x318 |
| Camera3rdFinisher | Camera3rd | 0x30A3C280 | 31 | 0x2C4 |
| FreefallCameraFocus | CameraFocus | 0x30A30EE0 | 24 | 0x310 |
| CameraPreStealthTakedown | CameraFocus | 0x30A36B60 | 24 | 0x314 |

| Input class | Parent | Vtable | Size |
|---|---|---|---|
| BaseInputManager | StateObject | 0x30A38A50 | |
| BaseInputManagerMenu | BaseInputManager | 0x30A38A00 | |
| InputManagerMain | BaseInputManagerMenu | 0x30A389B0 | 0x28 |
| BaseInputManagerGame | InputManagerMain | 0x30A3A7B8 | |
| InputManagerSM2010 | BaseInputManagerGame | 0x30A3A768 | 0x9C |

All five input vtables have 17 slots. The Game class derives from InputManagerMain, but its OnMessage calls the Menu handler directly and skips Main's. CameraCrawl does **not** derive from Camera3rd or Camera3rdCrawl. It has its own yaw and pitch fields.

| Camera slot | Role | Input slot | Role |
|---|---|---|---|
| +0x0C | OnMessage | +0x0C | OnMessage |
| +0x18 | Load config | +0x18 | Per-player hook, empty in most classes |
| +0x1C | Activate | +0x1C | Value of one binding |
| +0x20 | Update | +0x20 | Assign pads |
| +0x28 | Reset to prefab | +0x24 | Button token of a binding |
| +0x40 | Refresh focus position and basis | +0x28 | Pad has input |
| +0x44 | Focus offset | +0x34 | Build button tokens |
| +0x54 | Smooth and collide the eye position | +0x38 | Release all pads |
| +0x5C | Limits and orbit basis | +0x3C | Map gameplay input |
| +0x64, +0x70 | Build transform, collision | +0x40 | Set entry masks |
| +0x68, +0x6C, +0x74 | Auto yaw, auto pitch, roll | | |

Slot roles other than +0x0C, +0x18, +0x20 and the verified functions below are inferred.

## Data

### BaseCamera

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x04 | prefab | ptr | Read by slots +0x18 and +0x28 |
| +0x40 | target | u32 | Entity handle |
| +0x44 | target_offset | f32[3] | |
| +0x50 | focus_offset | f32[3] | Returned by slot +0x44 |
| +0x5C | bone | u32 | |
| +0x90 | blend_time | f32 | Prefab +0x04 (inferred meaning) |
| +0x94, +0x98 | ease_a, ease_b | f32 | Control points of the orient ease. Prefab +0x08, +0x0C |
| +0xB6 | | u8 | CameraFocus sends its field of view only while this is 0 |
| +0xB8 | | f32[3] | All three = prefab +0x18 |
| +0xC4, +0xD0 | | f32[3] | Prefab +0x1C, +0x28 |
| +0xDC, +0xE0 | | f32 | Reset to 0 and FLT_MAX |

### Camera3rd

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x164 | focus_position | f32[3] | Written by slot +0x40 |
| +0x170 | target_basis | f32[9] | Rows right, up, forward. Forward is +0x188 |
| +0x194 | out_position | f32[3] | Sent to the engine |
| +0x1A0 | out_basis | f32[9] | Rows right, up +0x1AC, forward +0x1B8 |
| +0x1C4 | focus_velocity | f32[3] | Used when +0x2C0 is set |
| +0x1D0 | distance | DistanceDamper | |
| +0x1E8 | height | f32 | Config +0x38 |
| +0x1F0 | rest_pitch_down | f32 | Used negated |
| +0x1F4 | rest_roll | f32 | |
| +0x1F8, +0x1FC | pitch_min, pitch_max | f32 | Clamp limits |
| +0x200, +0x204 | yaw_speed, pitch_speed | f32 | rad/s at full stick |
| +0x208, +0x20C | yaw_accel, pitch_accel | f32 | rad/s². 0 means instant |
| +0x214, +0x218 | yaw_follow, pitch_follow | f32 | Gain per second. 0 switches the follow off |
| +0x21C | aim_yaw_offset | f32 | Combat only |
| +0x224 | follow_delay | f32 | Seconds after input before auto-follow |
| +0x228, +0x22C | roll_amplitude, roll_gain | f32 | |
| +0x230 | config_flags | u32 | Bits 23 to 31, see Camera3rd_V18 |
| +0x234 | | u32 | Set to −1, then passed by address in message 0x94F361E6 |
| +0x238 | orbit_basis | f32[9] | Rows right, up +0x244, forward +0x250. **All nine zero means unset** |
| +0x25C, +0x260, +0x264 | start yaw, pitch, roll | f32 | Ease start |
| +0x268, +0x26C, +0x270 | target yaw, pitch, roll | f32 | Ease end |
| +0x274, +0x278, +0x27C | **yaw, pitch**, roll | f32 | Current angles |
| +0x280, +0x284 | yaw, pitch velocity | f32 | From the stick |
| +0x288, +0x28C | ease_time, ease_rate | f32 | Runs from 0 to 1 |
| +0x294 | roll_offset | f32 | |
| +0x298 | follow_wait | f32 | Counts down, goes negative |
| +0x29C | recenter_timer | f32 | −FLT_MAX means off |
| +0x2A4, +0x2A8, +0x2AC | track pitch, yaw, speed | f32 | |
| +0x2B0 | track_time | f32 | FLT_MAX off, 0 endless |
| +0x2B4 | track_entity | u32 | −1 none |
| +0x2B8 | track_stick_cancels | u8 | |
| +0x2BC | **orient_active** | u8 | The ease is running |
| +0x2BD | | u8 | Set by 0x4C53BC74. Combat then keeps its pitch |
| +0x2BE | **orient_locked** | u8 | With +0x2BC: a scripted lock, input is ignored |
| +0x2BF | | u8 | Message 0x03F3EF33 |
| +0x2C0 | velocity_from_focus | u8 | Message 0xCCFD0A79 |

**The scripted lock is `+0x2BC ≠ 0 && +0x2BE ≠ 0`.** Neither byte alone locks anything.

**DistanceDamper, size 0x18:** +0x00 target, +0x04 current, +0x08 rate, +0x0C delay (FLT_MAX off), +0x10 pending, +0x14 threshold. All f32.

### Subclasses

| Class | Offset | Field | Type |
|---|---|---|---|
| Combat | +0x2D0 | distance_far | f32 |
| | +0x2D8, +0x2DC | **aim_wait, distance_wait**: values loaded on input | f32 |
| | +0x2E4, +0x2E8 | near, far | f32 |
| | +0x2ED, +0x2EE, +0x2EF | distance on, aim on, aim skips the visibility test | u8 |
| | +0x2F4, +0x300 | hero position, enemy position (inferred) | f32[3] |
| | +0x30C | enemy, −1 none | u32 |
| | +0x310 | near_distance. Its current value is +0x314 | DistanceDamper |
| | +0x328 | Written by the target query | u32 |
| | +0x330, +0x334 | **aim_wait_left, distance_wait_left**: the running cooldowns | f32 |
| RubberBand | +0x2C4, +0x2C8 | ease_b, ease_a (reversed on the way out) | f32 |
| | +0x2CC, +0x2D0 | out_time, back_time | f32 |
| | +0x2D4, +0x2D8, +0x2DC | peak, start, end distance | f32 |
| | +0x2E0 | time | f32 |
| WebSwing | +0x2E4 | swing_config, pointer to pointer | ptr |
| | +0x2F0 | limit_hold, seconds | f32 |
| | +0x2F8 | bit 0: tilt mode | u8 |
| CrawlDrop | +0x2C4, +0x2E8 | start basis, start vector | f32[9], f32[3] |
| 3rdCrawl | +0x2C4 | smooth_normal | f32[3] |
| CameraCrawl | +0x164, +0x170 | target normal, current normal | f32[3] |
| | +0x17C, +0x188 | right, forward | f32[3] |
| | +0x194, +0x198 | **yaw, pitch** | f32 |
| | +0x19C, +0x1A0 | copies taken **before** wrap and clamp | f32 |
| | +0x1A8 | time since input | f32 |
| CameraFocus | +0x170 | rotation state of the 0x30899xxx functions | |
| | +0x254, +0x258 | **look yaw, look pitch** | f32 |
| | +0x264, +0x268 | last field of view, a word copied from +0x168 | f32, u32 |

Camera3rdLoose and Camera3rdTransition only reset words at +0x2C8 to +0x2D8 in this scope.

### Input state, static object at 0x30A9AA38

| Offset | Field | Type | Meaning |
|---|---|---|---|
| +0x00 | logic_count | u32 | 0x4F in the game |
| +0x04 | player_count | u32 | |
| +0x08 | players | ptr | InputPlayer[] |
| +0x18 | sentinel | InputBinding | 0x30A9AA50. Ends a group list |
| +0x34 | binding_count | u32 | |
| +0x38 | bindings | InputBinding[800] | |
| +0x57B8 | players_processed | u32 | Loop count of the input tick |
| +0x57BC | | u8 | Set to 1 when player 0 loses the pad |
| +0x57C0 | menu_binding_count | u32 | binding_count returns to this value |

**InputPlayer, 0x10:** +0x04 pad (0xFF none), +0x08 flags (1 invert, 2 disabled), +0x0C entries.

**InputEntry, 0x30, one per logical ID:**

| Offset | Field | Type |
|---|---|---|
| +0x00 | groups[4]: {bindings ptr, count u8, 3 unused} | 0x20 |
| +0x20 | held or override value | f32 |
| +0x24 | override time | f32 |
| +0x28 | mask | u32 |
| +0x2C | flags | u16 |
| +0x2E | override count | u8 |
| +0x2F | group count | u8 |

| Entry flag | Meaning | Binding flag | Meaning |
|---|---|---|---|
| 0x0400 | Forced: output the held value | 0x0002 | Negate |
| 0x0800 | Output the held value once | 0x0004, 0x0008 | Drop positive, drop negative |
| 0x1000 | Add bindings | 0x0010 | Clamp to ±1 |
| 0x2000 | Follows the player's invert flag | 0x0020 | Dead zone |
| 0x4000 | The forced value has a time | 0x0040, 0x0080 | Must be released, must be held |
| 0x8000 | Keep the last value while masked | 0x0100 | Scale |
| | | 0x0200 | Add |
| | | 0x0400 | Range test |

**InputBinding, 0x1C:** +0x00 kind (0 end, 1 pad value, 2 flick), +0x04 index, +0x08 dead zone, +0x0C low, +0x10 high, +0x14 scale, +0x18 flags u16.

**Payload of message 0xE:** +0x04 logic count (inferred), +0x10 pointer to an array of pad pointers with 20 floats each, **+0x18 current logical values**, f32 per ID, 0x4F per player. The previous values are not in the payload. They live in the EBOOT's input manager 0x0075BB60: +0x34 current, +0x38 previous, +0x3C count, +0x5C active mask. `port/input_map.mm` uses these offsets. "Pressed" compares the two arrays (inferred), so Rust must write a value on every tick exactly when the original does.

InputManager objects use +0x25 (u8, copy of the message 0x5C byte) and +0x98 (u32, a handle).

### Globals

| Address | Name | Type and use |
|---|---|---|
| 0x30A2AFA8 | CameraEnabled | u8. 0 makes the camera stick read as zero |
| 0x30AA6E3D, 0x30AA6E3C | InvertX, InvertY | u8. Nonzero multiplies by −1 |
| 0x30A2AF54 | HeroHandle | u32, −1 when unset |
| 0x30A2AF4C, 0x30A2AF50 | two handles | u32, arguments of the visibility test. The second is also the receiver for field-of-view changes (inferred) |
| 0x30A9AA10 | FlickConfig | ptr to rows of 0x10 bytes. The next words are one state pointer per player |
| 0x30A9AA34 | | u8. The Menu class returns it for 0x32E9F74C |
| 0x30A00570 | ButtonTokenTable | u16, indexed by pad value |
| 0x30AA0204 | InputLayoutByPlayer | u32 per player |
| 0x30AAF9A4 | | u32 copied to +0x5C |
| 0x30AA51A4 | UnsetBasis | f32[9], all zero |
| 0x30AA5234, 0x30AA5240, 0x30AA524C | X, up, Z axis | f32[3] |

## Step 2A · Camera

r3 is the camera in every row. "dt" is f1, seconds.

| Address, end | Name | Called by | In | Out |
|---|---|---|---|---|
| 0x30874D60, 0x30874EB0 | Camera3rd_StepOrient | Combat_Update. Also inlined in Camera3rd_Update | dt | none |
| 0x30874EB0, 0x30874EF4 | Camera3rd_WrapYaw | 0x308FD3BC (Camera3rdCrawl auto yaw) | | none |
| 0x30874EF4, 0x30874F44 | Camera3rd_ClampPitch | 0x308FD01C (Camera3rdCrawl auto pitch) | | none |
| 0x30878E88, 0x30879038 | Camera3rdCombat_UpdateDistance | Combat_Update, 0x308791D0 | | none |
| 0x30899F98, 0x3089A144 | CameraRubberBand_StepDistance | RubberBand_Update, 0x3089A204 | dt | none |
| 0x3087D548, 0x3087D6D0 | CameraCrawl_OnSetNormal | CameraCrawl_OnMessage | r4 vec | none |
| 0x308732D4, 0x30873388 | BaseCamera_V18 | 26 direct sites, slot +0x18 | | none |
| 0x30873388, 0x30873410 | BaseCamera_V28 | 4 direct sites, slot +0x28 | | none |
| 0x308750F4, 0x3087518C | Camera3rd_V28 | 5 direct sites, slot +0x28 | | none |
| 0x30879FC0, 0x30879FF8 | Camera3rdLoose_V28 | Slot +0x28 | | none |
| 0x3087A634, 0x3087A664 | Camera3rdTransition_V28 | Slot +0x28 | | none |
| 0x30871F10, 0x30871F2C | BaseCamera_V44 | Slot +0x44 | r4 vec out | none |
| 0x308FC858, 0x308FC894 | Camera3rdCrawl_V44 | Slot +0x44 | r4 vec out | none |
| 0x30871860, 0x30871878 | BaseCamera_V58 | Slot +0x58 | r4 → u32 | none |
| 0x30881F7C, 0x30882008 | CameraCrawlDrop_V30 | Slot +0x30 | r4 data | none |
| 0x308FD7B8, 0x308FD7C0 | Camera3rdFinisher_V78 | Slot +0x78 | | r3 = 0 |

### SetTarget, shared helper on a damper d

Inlined in the original. Write it once.

1. If not (d.delay > 0): return. NaN returns.
2. x = cabs(d.target − v). If not (d.threshold ≤ x): return.
3. If d.pending = 0: d.pending = v.
4. If d.rate ≤ 0: d.current = v.
5. d.target = v.

### Ease(t, a, b), shared helper

A cubic curve through 0, a, b, 1. The order matters for the last bit.

1. a3 = a·3, b3 = b·3, u = 1 − t, t2 = t·t, u2 = u·u.
2. k = t·f32(u2·a3). k = fma(f32(u·u2), 0, k). k = fma(t2, f32(u·b3), k).
3. Result fma(t, t2, k).

The product with 0 matters for infinities and NaN. Keep it.

### WrapYaw

1. y = yaw. If y < −π: y = y + 2π, store.
2. If y > π: store y − 2π.

It is a single pass. **10 rad stays above π after it** (406DE04A). NaN and ±infinity stay as they are.

### ClampPitch

1. If pitch > pitch_max: r = pitch_max.
2. Else if pitch < pitch_min: r = pitch_min.
3. Else if pitch is NaN: r = pitch.
4. Else return without a write.
5. pitch_velocity +0x284 = 0, pitch = r.

With min > max, a pitch above max gives max, even though that is below min.

### StepOrient(dt)

1. If orient_active = 0: WrapYaw, return.
2. t = fma(dt, ease_rate, ease_time). Store it in +0x288.
3. If t > 1: clear +0x2BE, then +0x2BC. pitch = target pitch, roll = target roll, yaw = target yaw. WrapYaw, return.
4. e = Ease(t, +0x94, +0x98). If not (e < 1): e = 1.
5. For yaw, pitch and roll: if current ≠ target, current = fma(f32(1 − e), start, f32(e·target)).
6. WrapYaw.

Consequences to preserve:

- At t = 1 exactly the angles arrive but the flags stay set for one more frame.
- Step 4 turns a NaN ease into 1, so a NaN time jumps to the target.
- An angle that already equals its target is skipped, so a stale start value does no harm.
- Only yaw is wrapped. Pitch is not clamped here.

### Camera3rdCombat_UpdateDistance

1. dx = +0x2F4 − +0x300, dy = +0x2F8 − +0x304. **z is ignored.**
2. d = sqrt(fma(dx, dx, f32(dy·dy))).
3. If d ≤ near: v = +0x314. Else if d ≥ far: v = +0x2D0. Else t = (d − near)/(far − near), v = fma(t, f32(+0x2D0 − +0x314), +0x314).
4. SetTarget(damper +0x1D0, v). A NaN v changes nothing.

### CameraRubberBand_StepDistance(dt)

1. t = dt + time, store. end = out_time + back_time. If end < t: t = end, store.
2. If t < out_time: e = Ease(t/out_time, a = +0x2C8, b = +0x2C4), from start to peak.
3. Else: e = Ease((t − out_time)/back_time, a = 1 − +0x2C4, b = 1 − +0x2C8), from peak to end.
4. v = fma(e, f32(to − from), from). SetTarget(damper +0x1D0, v).

### CameraCrawl_OnSetNormal(n)

1. target normal +0x164 = n.
2. If |+0x170|² ≠ 0, NaN included: return.
3. +0x170 = n. axis = X if n.y > n.x, else up. Store axis in +0x188.
4. right +0x17C = norm(cross(n, axis)).
5. forward +0x188 = cross(right, n).

### Small state methods

| Function | Steps |
|---|---|
| BaseCamera_V28 | c = prefab. +0xB8, +0xBC, +0xC0 = c+0x18. +0xC4 vec = c+0x1C. +0xD0 vec = c+0x28. +0xDC = 0. +0xE0 = FLT_MAX |
| BaseCamera_V18 | The same, plus +0x90, +0x94, +0x98 = c+0x04, c+0x08, c+0x0C |
| Camera3rd_V28 | +0x2BD = 0, BaseCamera_V28, then +0x238 [9] = UnsetBasis |
| Camera3rdLoose_V28 | +0x2D8, +0x2D0, +0x2D4 = 0, then Camera3rd_V28 |
| Camera3rdTransition_V28 | +0x2C8 = 0xFFFFFFFF, then Camera3rd_V28 |
| BaseCamera_V44 | r4 vec = +0x50 vec |
| Camera3rdCrawl_V44 | r4 vec = +0x50 vec + +0x44 vec |
| BaseCamera_V58 | If *r4 = 5: *r4 = u32 at +0x88 |
| CameraCrawlDrop_V30 | +0x9C = 0, +0x90 = 3E4CCCCD, +0x2E8 vec = r4+0x04, +0x2C4 [9] = r4+0x10 |
| Camera3rdFinisher_V78 | Return 0 |

Vector and matrix copies go through FPRs as f32 load and store. **A float that is loaded and stored at once keeps all its bits, also those of a signalling NaN.** Copy the word (`copy_single`), not through the f32 load helper, which makes such a NaN quiet. Use the load helper (`read_single`, `write_single`) only if another store lies between the load and the store: there the recompiled code does make it quiet.

## Step 2A · Input

G is the input state at 0x30A9AA38. `entry(player, id)` = players[player].entries + 0x30·id. No bound check on id anywhere.

| Address, end | Name | Called by | In | Out |
|---|---|---|---|---|
| 0x30753DB8, 0x30753E78 | BaseInputManager_AddBinding | 90 direct sites in 0x3075285C and MapGameplayInput | r3 player, r4 id, r5 kind, r6 index, r7 flags u16, f1 dead zone, f2 scale | none |
| 0x307550C4, 0x307551E4 | BaseInputManager_AddBindingGroup | 2 sites in MapGameplayInput | r3 player, r4 id, r5 bindings, r6 count u8, r7 entry flags u16 | none |
| 0x30753E78, 0x30753ED8 | BaseInputManager_SetEntryMask | 70 sites in the two V40 | r3 id, r4 mask u32 | none |
| 0x30755830, 0x307558F8 | BaseInputManager_ClearGameplayBindings | MapGameplayInput | r3 player | none |
| 0x30754C40, 0x30754CAC | BaseInputManager_BuildButtonToken | 12 sites in 0x30843700 | r4 out, r5 icon (64 bits), r6 second icon u16, r7 joined u8, r8 separator u16 | r3 = r4 |
| 0x30754BC0, 0x30754C0C | BaseInputManager_V38 | Slot +0x38 | | none |
| 0x30754C0C, 0x30754C20 | BaseInputManager_V1C | Slot +0x1C | | f1 = 0.0 |
| 0x30752760, 0x307527A4 | BaseInputManagerMenu_V24 | GameV24, slot +0x24 | r4 = binding − 4 | r3 u16 |
| 0x30844868, 0x30844890 | BaseInputManagerGame_V24 | Slot +0x24 | r4 = binding − 4, passed on | r3 u16 |
| 0x307527A4, 0x30752810 | BaseInputManagerMenu_V28 | Slot +0x28 | r4 payload, r5 pad | r3 0 or 1 |
| 0x30751E58, 0x30751FFC | InputManagerMain_V40 | SM2010_V40, slot +0x40 | | none |
| 0x308433CC, 0x30843700 | InputManagerSM2010_V40 | Slot +0x40 | | none |
| 0x30844A98, 0x30845260 | MapGameplayInput | Slot +0x3C | r4 player, r5 layout | none |

### Semantics

**AddBinding.**

1. If player_count ≤ player (unsigned): return.
2. n = binding_count. If low32(n + 1) > 0x31F: return. Slot 0x31F is never used.
3. k = the entry's group count. Group k = {bindings[n], 1}. **k has no bound**: a fifth group overwrites the held value and the time.
4. Write scale, kind, index, dead zone and flags. **low and high keep their old bytes.**
5. Group count + 1 (u8), binding_count + 1.

**AddBindingGroup.** The same with low8(count) bindings copied whole, limit low32(n + count) > 0x31F. It also **sets the entry's flags** to r7 and adds count to binding_count.

**SetEntryMask.** Writes the mask for every player below player_count.

**ClearGameplayBindings.** Returns if player_count ≤ player. For IDs 0x1D to 0x4E: flags, held value and mask = 0, every used group = {0, 0}, group count = 0. Then binding_count = menu_binding_count. The entry's time and override count stay.

**BuildButtonToken.** Writes u16 values. If all 64 bits of r5 are 0: write nothing. Otherwise +0 = icon. Then:

- second icon 0: +2 = 0.
- joined 0: +6 = 0, +2 = separator, +4 = second icon.
- joined ≠ 0: +2 = 0x20, +4 = separator, +6 = 0x20, +8 = second icon, +0xA = 0.

**V38** sets pad = 0xFF for every player. **V24** gets a pointer 4 bytes before the binding: the kind is at r4 + 4 and the index at r4 + 8. It returns ButtonTokenTable[index] for kind 1, else 0. **V28** returns 1 if any of the 20 floats of the pad differs from 0. −0 does not, NaN does.

**V40.** SetEntryMask for these IDs. Each ID is written once per class, so the order inside a class has no effect:

| Class | IDs → mask |
|---|---|
| Main | 0x12, 0x00, 0x01 → FFFFFFFF. 0x03, 0x05, 0x0B, 0x0C, 0x02 → 3. 0x06 to 0x09 → 0x8006. 0x0A, 0x0D, 0x0E, 0x0F → 0x8002. 0x10 → 0x8006. 0x18 to 0x1B → 2 |
| SM2010, after Main | 0x1D to 0x45 without 0x42, and 0x4E → 0x10. 0x46, 0x47, 0x49 to 0x4D → 2. 0x48 → 7 |

**MapGameplayInput.** ClearGameplayBindings, then AddBinding with kind 1, dead zone 0, scale 0 and flags 0 in this order (ID←pad index):

0x1D←8, 0x1E←9, 0x1F←10, 0x20←11, 0x21←15, 0x22←3, 0x2B←0, 0x30←0, 0x23←2, 0x25←1, 0x29←4, 0x24←1, 0x2E←5, 0x31←8, 0x2C←3, 0x2D←5, 0x32←1, 0x33←4, 0x34←5, 0x35←6, 0x36←7, 0x3B←0, 0x3C←8, 0x3D←9, 0x3E←10, 0x3F←11, 0x40←19, 0x27←2, 0x43←0, 0x44←4, 0x45←15, 0x46←8, 0x47←9, 0x48←13, 0x49←5, 0x49←4 (second group), 0x4A←3, 0x4B←8, 0x4C←9, 0x4D←11.

**0x3D and 0x3F have binding flag 2 (negate).** The port writes both negated for the same reason. After that, by layout:

| Layout | InputLayoutByPlayer | 0x2A | 0x2F | 0x41 |
|---|---|---|---|---|
| 0 | 0 | One group with indices 4 and 0, all other binding fields 0 | ←7 | ←6 |
| 1 | 1 | ←7 | ←6 | One group with indices 14 and 15 |
| other | unchanged | none | none | none |

## Step 2A tests

Every value in the tables is output of the original code. dt is 1/30 (3D088889), 1/60 (3C888889) or 1/120 (3C088889).

**WrapYaw:**

| yaw before | yaw after |
|---|---|
| C0490FDB, 40490FDB | No write |
| C0490FDC | 40490FDA |
| 40490FDC | C0490FDA |
| 40A00000 (5) | BFA43F6C |
| 41200000 (10) | 406DE04A, still above π |
| C1200000 | C06DE04A |
| 7F800000 | 7F800000, stored |
| 7FC12345, 80000000 | No write |

**ClampPitch,** pitch velocity 2.0 before:

| min | max | pitch | pitch after | velocity after |
|---|---|---|---|---|
| −1 | 1 | 3F800000 or BF800000 | No write | 2.0 |
| −1 | 1 | 3F800001 | 3F800000 | 0 |
| −1 | 1 | BF800001 | BF800000 | 0 |
| −1 | 1 | 7FC12345 | 7FC12345 | 0 |
| −1 | 1 | FF800000 | BF800000 | 0 |
| 1 | −1 | 0 | BF800000 | 0 |
| −1 | NaN | 2 | No write | 2.0 |

**StepOrient,** active and locked, ease_a 0.25, ease_b 0.75, yaw start 1, current 1, target 2, pitch start 0, current 0, target −0.5, rate 2:

| Case | yaw | pitch | ease_time | Flags after |
|---|---|---|---|---|
| time 0, dt 1/30 | 3F86CEC6 | BCD9D8B6 | 3D888889 | 1, 1 |
| time 0, dt 1/60 | 3F834DE6 | BC537996 | 3D088889 | 1, 1 |
| time 0, dt 1/120 | 3F81A05A | BBD02CE8 | 3C888889 | 1, 1 |
| time 0.5, dt 1/30 | 3FC994BF | BE93297E | 3F111111 | 1, 1 |
| time 1, rate 0 | 40000000 | BF000000 | 3F800000 | 1, 1 |
| time 1, dt 1/30 | 40000000 | BF000000 | 3F888889 | 0, 0 |
| time NaN | 40000000 | BF000000 | 7FC00000 | 1, 1 |
| Control points 2, 2, time 0.5 | 40000000 | BF000000 | 3F111111 | 1, 1 |
| time 1, dt 1/30, yaw target 4 | C0121FB6 | BF000000 | 3F888889 | 0, 0 |
| Not active, yaw 4 | C0121FB6 | No write | No write | No write |

**UpdateDistance,** damper target 3, current 3, rate 2, delay 0.25, threshold 0.5, near 2, far 8, +0x314 = 4, +0x2D0 = 10. The enemy is at 0:

| Hero position | target +0x1D0 | current +0x1D4 | pending +0x1E0 |
|---|---|---|---|
| (3, 4, 99) | 40E00000 | No write | 40E00000 |
| Below near | 40800000 | No write | 40800000 |
| Beyond far | 41200000 | No write | 41200000 |
| NaN | No write | No write | No write |
| Any, delay 0 | No write | No write | No write |
| near = far, distance 3 | 41200000 | No write | 41200000 |
| Beyond far, rate 0 | 41200000 | 41200000 | 41200000 |

**StepDistance,** ease_b 0.25, ease_a 0.75, out 0.25, back 0.5, start 3, peak 5, end 3, dt 1/30:

| time before | time after | target +0x1D0 |
|---|---|---|
| 0 | 3D088889 | 405EA00C |
| 0.2 | 3E6EEEEF | 40976B54 |
| 0.25, dt 0 | 3E800000 | 40A00000 |
| 0.5 | 3F088889 | 407CB487 |
| 1.0 | 3F400000 | 40400000 |
| Both durations 0 | 0 | No write (NaN) |

**OnSetNormal,** first call:

| Normal | right +0x17C | forward +0x188 |
|---|---|---|
| (1, 0, 0) | (0, 0, 1) | (0, 1, 0) |
| (0, 1, 0) | (0, 0, −1) | (1, −0, 0) |
| (0, 0, 1) | (−1, 0, 0) | (0, 1, −0) |
| (0.6, 0.8, 0) | (0, 0, −1) | (3F4CCCCD, BF19999A, 0) |
| (0, 0, 0) | (0, 0, 1) | (0, 0, 0) |
| Any, +0x170 already set | No write | No write, only +0x164 |

**Bindings.** Table empty, one player. The bindings start at 0x30A9AA70:

| Call | Entry | Binding | binding_count |
|---|---|---|---|
| AddBinding(0, 0x1D, 1, 8, 2, 0.25, 2.0) | group 0 = {30A9AA70, 1}, groups 1 | 1, 8, 3E800000, old, old, 40000000, 0002 | 1 |
| The same ID again with index 9 | group 1 = {30A9AA8C, 1}, groups 2 | | 2 |
| Player 1 | No write | No write | 0 |
| binding_count 0x31E before | group 0 = {30AA01B8, 1} | Slot 0x31E | 0x31F |
| binding_count 0x31F before | No write | No write | 0x31F |
| AddBindingGroup(0, 0x2A, two, 2, 0x1000) | {30A9AA70, 2}, flags 1000, groups 1 | Both copied whole | 2 |
| Count 0x101 | {30A9AA70, 1}, flags 1000 | One copied | 1 |
| Group of 2, binding_count 0x31D before | {30AA019C, 2} | Slots 0x31D, 0x31E | 0x31F |
| Group of 2, binding_count 0x31E before | No write | No write | 0x31E |
| ClearGameplayBindings(0), menu count 0x21 | 0x1D and 0x4E cleared. 0x1C and player 1 unchanged | No write | 0x21 |

**BuildButtonToken,** separator 0x43. "." is an untouched halfword:

| r5 | r6 | r7 | +0 | +2 | +4 | +6 | +8 | +0xA |
|---|---|---|---|---|---|---|---|---|
| 0 | 42 | 0 | . | . | . | . | . | . |
| 41 | 0 | 0 | 0041 | 0000 | . | . | . | . |
| 41 | 42 | 0 | 0041 | 0043 | 0042 | 0000 | . | . |
| 41 | 42 | 1 | 0041 | 0020 | 0043 | 0020 | 0042 | 0000 |
| 41 | 42 | 100 | 0041 | 0043 | 0042 | 0000 | . | . |
| 100000000 | 42 | 0 | 0000 | 0043 | 0042 | 0000 | . | . |
| 10041 | 10000 | 1 | 0041 | 0000 | . | . | . | . |

r3 = r4 in every row. **V28,** only value 19 set: 00000000 → 0, 80000000 → 0, 00000001 → 1, 7FC00000 → 1.

Then fuzz each function against the recompiled original:

1. Floats: both zeros, infinities, quiet NaNs of both signs with payloads, subnormals, the three dt values, ±π and its neighbors, the pitch limits and their neighbors. Use about 12 percent special values per field.
2. Equal pairs on purpose: current = target, d = near, d = far, t = out_time, threshold = distance.
3. Yaw for the crawl oracle only within ±20000, see [CameraCrawl](#cameracrawl).
4. Input: players 0 to 2, binding counts around 0x31D to 0x320, garbage in the high half of integer arguments.
5. Compare memory, written addresses and the registers listed under [Registers](#registers).

### Oracles

These copies have no static caller. Compile them into the offline tests:

| Address, end | Matches |
|---|---|
| 0x30874F44, 0x30874FD0 | ResetOrient: track pitch, yaw, speed = 0, track_time = FLT_MAX, track_entity = −1, +0x2B8 = 1, targets = current angles, +0x2BE = 0, +0x2BC = 0 |
| 0x3087D22C, 0x3087D2C0 | CameraCrawl wrap and clamp |
| 0x30871674, 0x308716FC | BaseCamera_V28 |
| 0x3087D8E8 | CameraCrawl_V1C (Step 2B) |
| 0x30753F40, 0x30753FD8 | Clear one entry, the loop body of ClearGameplayBindings |
| 0x30754AEC, 0x30754B8C | Zero the held value of entries with flag 0x8000 |
| 0x30754B8C, 0x30754BBC | r3 = 1 unless low32(r3) is the sentinel |
| 0x30755068, 0x307550C4 | Group k = {sentinel, 1}, **without** raising the group count |

## Step 2B · Shared rules

### Calls out of Rust

Use `ShatteredCallOps`. Rust sets r1, r2, LR and the arguments.

| Kind | How | Used for |
|---|---|---|
| Engine API | `indirect` through the OPD in the table slot, resolved **on every call** | All `api` calls below |
| Virtual | `indirect` through the OPD in the object's vtable | All `virt` calls below |
| Fixed guest function | `direct` by address | Shared math, base class functions, everything listed as "stays" |
| Rust 2A or 2B logic | Plain Rust call on guest memory | Only where the original has a direct call or inlined code |

1. **Keep the kind.** The port's hooks replace entries of the function table, so only indirect calls run them. CameraWebSwing_Update calls CameraRubberBand_Update directly, and that calls Camera3rd_Update directly. As virtual calls they would run the port's hooks and the test `dt` override again.
2. **Hold no cached field across a call.** Every engine call and virtual call can change the camera. The test stubs did that at random.
3. Lower r1, keep it 16-byte aligned, leave at least 0x70 bytes for the callee, and put out-parameters above that.
4. No panic may cross the boundary.

### Engine calls

| Name | Cell, slot | Arguments | Result |
|---|---|---|---|
| Send | 0x30AA5120 +0x00 | r3 to, r4 0, r5 ID, r6 payload | r3 |
| SendSized | 0x30AA5120 +0x28 | r3 to, r4 0, r5 ID, r6 payload, r7 bytes, r8 0 | ignored |
| GetConfig | 0x30AA5120 +0x54 | r3 0x80000001, r4 0 | r3 config |
| TargetPositions | 0x30AA5124 +0xE8 | r3 target +0x40, r4 0, r5 self+0x2F4, r6 self+0x328 | ignored |
| GetDelta | 0x30AA5140 +0x1C | r3 clock, 2 or 3 | f1 seconds |
| ResolveEntity | 0x30AA515C +0x04 | r3 handle, r4 0 | r3 handle |
| GetTransform | 0x30AA515C +0x3C | r3 handle, r4 0, r5, r6, r7 basis rows out or 0, r8 position out | ignored |
| SetTransform | 0x30AA515C +0x44 | r3 0x80000001, r4 0, r5 up or 0, r6 forward or 0, r7 position or 0 | ignored |
| InputValue | 0x30AA5168 +0x00 | r3 ID, r4 mask 0x10 | f1 |
| InputPressed | 0x30AA5168 +0x04 | r3 ID, r4 mask 0x10 | low byte of r3 |
| ActiveMask | 0x30AA5168 +0x28 | | r3 |
| Velocity | 0x30AA5174 +0xC8 | r3 handle, r4 0, r5 vec out | ignored |

Names are proposed. Slots and arguments are verified. Handle 0x80000001 is the current camera or the global receiver, by context (inferred). Out-vectors are zeroed before each call.

### Shared math that stays recompiled

Many other classes call these. Call them with `direct`:

| Address | Name | Arguments | Result |
|---|---|---|---|
| 0x30776248 | Angle | r3 a, r4 b | f1, 0 to π |
| 0x30777638 | SignedAngle | r3 a, r4 b, r5 axis | f1 |
| 0x30789098 | RotateVector | r3 out, r4 vec, r5 axis, f1 angle | *r3 |
| 0x30787904 | RotateMatrix | r3 out, r4 matrix, r5 axis, f1 angle | *r3 |
| 0x30788624 | RotateMatrixY | r3 out, r4 matrix, f1 angle | *r3 |
| 0x30788174 | BuildBasis | r3 out, r4 up, r5 forward | *r3 |
| 0x3078887C | LookBasis | r3 out, r4 direction, r5 up | *r3 |

They use the EBOOT's math functions, which are recompiled guest code. Samples that differ from the host's libm:

| Call | Guest | Host |
|---|---|---|
| sinf(0.99) | 3F5605CC | 3F5605CD |
| sinf(−2.5) | BF193579 | BF193578 |
| sinf(100) | BF01A154 | BF01A12E |
| sinf(1e10) | BF3AADB8 | BEF99A64 |
| cosf(6) | 3F75CDB9 | 3F75CDB8 |

### Shared Rust helpers

**DamperUpdate(d, dt).**

1. If delay ≠ FLT_MAX:
   - delay = 0: if current = pending, delay = FLT_MAX.
   - else: delay = delay − dt, store. If delay ≤ 0: delay = 0, target = pending, and rate = 3.0 if rate ≤ 0.01.
2. If current = target: return.
3. If not (rate > 0): current = target, return.
4. current < target: n = fma(dt, rate, current). Store target if target < n, else current if current > n, else n.
5. Otherwise: n = current − f32(dt·rate). Store current if current < n, else target if target > n, else n.

**Step(cur, target, rate, dt)** returns a value. If cur = target: cur. If cur < target: n = fma(dt, rate, cur), and target if target < n, else n. Otherwise: n = cur − f32(dt·rate), and target if target > n, else n. The equal case matters for zeros: cur = +0 with target −0 stays +0.

**Approach(cur, target, gain, dt, abs)** is Step with rate f32(abs(target − cur)·gain). It slows down near the target, so results depend on the frame rate.

**ResolveHero()**: h = HeroHandle. If h ≠ −1 and ResolveEntity(h) ≠ h, store −1 in HeroHandle. Return HeroHandle, read again.

**deg(x)** = f32(f32(x/180)·π).

**BasisUnset(self)**: all nine floats at +0x238 equal those at UnsetBasis. −0 counts as 0, NaN does not.

## Step 2B · Camera

| Address, end | Name | Called by | In | Out |
|---|---|---|---|---|
| 0x30871438, 0x308715A8 | Camera_GetStick | 8 direct sites | r3 x out, r4 y out | r3 |
| 0x30874FD0, 0x3087500C | Camera3rd_YawToVector | 0x308FD3BC | r4 vec | f1 |
| 0x3087500C, 0x308750BC | Camera3rd_PitchToVector | 0x308FD01C | r4 vec | f1 |
| 0x30877144, 0x30877364 | Camera3rd_OrientTo | Gate, SetOrientation, OnMessage | r4 vec, r5 flags, f1 speed | none |
| 0x30877364, 0x30877714 | CameraAutoOrientGate | Both big Updates | dt | r3 u8 |
| 0x30877908, 0x30877C00 | Camera3rd_SetOrientation | TrackEntity, OnMessage | r4 vec, f1 pitch, f2 yaw, f3 speed | none |
| 0x30878130, 0x30878394 | Camera3rd_TrackEntity | Both big Updates | dt | none |
| 0x30876854, 0x30876A98 | Camera3rd_V68, auto yaw | Slot +0x68 | dt | none |
| 0x30876A98, 0x30876C5C | Camera3rd_V6C, auto pitch | Slot +0x6C | dt | none |
| 0x308764A8, 0x30876644 | Camera3rd_V74, roll | Slot +0x74 | dt | none |
| 0x30876C5C, 0x30877144 | Camera3rd_V18, load config | 4 direct sites, slot +0x18 | | none |
| 0x30877C00, 0x30878130 | Camera3rd_OnMessage | 6 direct sites, slot +0x0C | r4 ID, r5 payload | r3 |
| 0x30878394, 0x308788C8 | CameraThirdUpdate | RubberBand, 0x308FC6C8, slot +0x20 | dt | none |
| 0x30878D90, 0x30878E88 | Camera3rdCombat_OnMessage | Slot +0x0C | r4, r5 | r3 |
| 0x308793D8, 0x308799F8 | CameraCombatUpdate | Slot +0x20 | dt | none |
| 0x3089A144, 0x3089A1BC | CameraRubberBand_OnMessage | 0x3089F4E0, slot +0x0C | r4, r5 | r3 |
| 0x3089A1BC, 0x3089A204 | CameraThirdVariantA (RubberBand) | WebSwing, slot +0x20 | dt | none |
| 0x3089EB58, 0x3089ED3C | CameraWebSwing_UpdatePitchLimits | WebSwing Update | dt | none |
| 0x3089F674, 0x3089F8D0 | CameraHeroThirdUpdate (WebSwing) | Slot +0x20 | dt | none |
| 0x308FC568, 0x308FC680 | Camera3rdCrawl_SmoothNormal | 0x308FC9AC | | none |
| 0x3087DE98, 0x3087E0A0 | CameraCrawl_AlignToNormal | Crawl Update | dt | none |
| 0x3087E378, 0x3087E538 | CameraCrawl_V1C, seed angles | Slot +0x1C | | none |
| 0x3087D2C0, 0x3087D548 | CameraCrawl_PlaceBehindHero | Crawl Update | | none |
| 0x3087DC5C, 0x3087DE98 | CameraCrawl_AimAtHero | Crawl Update | | none |
| 0x3087E1D0, 0x3087E378 | CameraCrawlUpdate | Slot +0x20 | dt | none |
| 0x3088C6EC, 0x3088CCEC | CameraFirstUpdate (CameraFocus) | 0x30373098, 0x3065A778, slot +0x20 | dt | none |

Some catalog names come from the port and are misleading. "CameraFirstUpdate" belongs to CameraFocus, not Camera1st.

### Camera_GetStick

1. If CameraEnabled = 0: x = y = 0, return 0. No engine call.
2. x = f32(±1 · InputValue(0x1F)), minus if InvertX ≠ 0. y = f32(±1 · InputValue(0x20)), minus if InvertY ≠ 0.
3. Return 1 if x ≠ 0 or y ≠ 0. NaN counts as input.

### PitchToVector and YawToVector

- YawToVector(v) = SignedAngle(v, +0x250, +0x244).
- PitchToVector(v): p = −(Angle(v, +0x244) − π/2). p > pitch_max gives pitch_max, else p < pitch_min gives pitch_min, else p.

### OrientTo(v, flags, speed)

| Flag | Meaning |
|---|---|
| 0x01 | Keep pitch |
| 0x02 | Keep yaw |
| 0x04 | Ease. Without it the angles snap |
| 0x08 | Use the rest pitch. Wins over 0x01 |
| 0x10 | Lock while easing |

1. Yaw target +0x268: flag 0x02: yaw. Else YawToVector(v).
2. Pitch target +0x26C: flag 0x08: −(+0x1F0). Else flag 0x01: pitch. Else PitchToVector(v).
3. Without 0x04: yaw = yaw target, pitch = pitch target, return. **The lock bytes and the ease stay as they were.**
4. d = yaw − target. If d > π: target = yaw + f32(2π − d). Else if d < −π: target = yaw − f32(d + 2π). Store the new target.
5. dist = 0. If target ≠ yaw: dist = fabs(target − yaw), start yaw = yaw.
6. If pitch target ≠ pitch: e = fabs(difference), dist = e if e > dist, start pitch = pitch.
7. If dist < 0.001 (3A83126F): return. Equal continues.
8. +0x2BC = 1, +0x2BE = flag 0x10 as 0 or 1, ease_time = 0, ease_rate = speed/dist.

### CameraAutoOrientGate(dt)

Returns 1 if the player or an ease controls the camera in this frame. The caller then skips auto-follow.

1. If recenter_timer ≥ 0: add dt.
2. If InputPressed(0x21): recenter_timer = 0.
3. If InputValue(0x41) ≠ 0, or else InputValue(0x42) ≠ 0: recenter_timer = −FLT_MAX. Otherwise, if recenter_timer ≥ 0.25: OrientTo(target forward +0x188, 0x1C, π), then recenter_timer = −FLT_MAX.
4. If +0x2BC ≠ 0 and +0x2BE ≠ 0: **return 0**. No stick is read.
5. Camera_GetStick.
6. yaw velocity: goal = f32(−x·yaw_speed). With yaw_accel = 0 store the goal, else Step(velocity, goal, yaw_accel, dt). The same for pitch with −y.
7. follow_wait = follow_wait − dt.
8. If both velocities are 0: return orient_active as it is.
9. yaw = fma(dt, yaw velocity, yaw). pitch = fma(dt, pitch velocity, pitch). orient_active = 0, follow_wait = follow_delay. WrapYaw, ClampPitch. Return 1.

Consequences to preserve:

- Recentering in step 3 locks at once, so step 4 returns in the same call.
- With instant speed, an idle stick stores **−0** (80000000) in both velocities.
- Stick input stops an unlocked ease and leaves +0x2BE unchanged.
- A locked camera returns 0, so auto yaw and auto pitch still run during a scripted lock.
- With acceleration, the camera keeps turning after release until the velocity reaches 0.

### SetOrientation(v, pitch, yaw, speed)

1. If v = (0,0,0) or BasisUnset: return.
2. flags = 0 if speed ≤ 0, else 4.
3. yaw > 0: v = RotateVector(v, up, yaw). yaw = 0: nothing. Else, negative or NaN: flags |= 2.
4. pitch ≥ 0: a = pitch − π/2. If a ≠ 0: v = RotateVector(v, norm(cross(up, v)), a). pitch < 0: flags |= 1. **NaN pitch does neither.**
5. OrientTo(v, flags, speed).

"up" is the global up axis, not the orbit basis.

### TrackEntity(dt)

1. If track_time = FLT_MAX, track_entity = −1 or BasisUnset: return.
2. If track_time ≠ 0: track_time = FLT_MAX if track_time ≤ dt, else track_time − dt.
3. If +0x2B8 ≠ 0 and **both** velocities ≠ 0: track_time = FLT_MAX.
4. GetTransform(track_entity) position p. SetOrientation(norm(p − focus_offset +0x50), track pitch, track yaw, track speed).

Step 4 still runs in the frame that ends the tracking. Moving the stick on one axis only does not cancel it.

### Auto yaw, slot +0x68

1. Return if yaw_follow = 0 or follow_wait > 0.
2. v = +0x1C4 if +0x2C0 ≠ 0, else Velocity(target).
3. If fma(v.z, v.z, fma(v.x, v.x, 0)) < 0.1 (3DCCCCCD): return if config_flags & 0x01000000, else use x and z of the target forward. y = 0 in both cases.
4. a = SignedAngle(v, +0x250, +0x244), c = yaw.
5. If c − π > a: a = a + 2π. Else if not (c + π ≥ a): a = a − 2π.
6. If not (c + π/2 ≥ a): a = f32(f32(c + c) + π) − a. Else if c − π/2 > a: a = f32(f32(c + c) − π) − a. This mirrors a direction behind the camera to its front.
7. yaw = Approach(c, a, yaw_follow, dt, fabs), store always. WrapYaw.

### Auto pitch, slot +0x6C

1. Return if pitch_follow = 0 or follow_wait > 0.
2. v as above. If fma(z, z, fma(x, x, y·y)) < 0.1 and config_flags & 0x00800000: return.
3. pitch = Approach(pitch, −(+0x1F0), cabs(pitch_follow), dt, fabs), store always. ClampPitch.

### Roll, slot +0x74

1. If not (roll_gain > 0): return.
2. r = yaw velocity / yaw_speed. q = r·r if r < 1, else 1. Negative r is squared without a limit.
3. If q > 0: goal = fma(±1, f32(q·roll_amplitude), rest_roll), plus only if yaw velocity > 0. gain = roll_gain, fabs. Else goal = rest_roll, gain = 2·roll_gain, cabs.
4. n = Approach(roll_offset, goal, gain, dt). If n = roll_offset: return.
5. out_basis = RotateMatrix(out_basis, out forward, rest_roll − n). roll_offset = n.

### CameraThirdUpdate(dt)

1. direct 0x30871F2C BaseCamera_Update(self, dt).
2. DamperUpdate(+0x1D0, dt).
3. If +0x2C0 ≠ 0: +0x1C4 = +0x164.
4. virt +0x40 (self+0x164, self+0x170).
5. If +0x2C0 ≠ 0, read again: +0x1C4 = f32(f32(+0x164 − +0x1C4)·f32(1/dt)) if dt > 0, else zero.
6. virt +0x5C.
7. If config_flags & 0x02000000: BuildBasis(self+0x170, up, self+0x188).
8. If low8(Gate(dt)) = 0: virt +0x68 (dt), virt +0x6C (dt).
9. StepOrient(dt), TrackEntity(dt).
10. virt +0x64, virt +0x70 (dt), virt +0x74 (dt).
11. SetTransform(0x80000001, up +0x1AC, forward +0x1B8, position +0x194).

### CameraCombatUpdate(dt)

1. BaseCamera_Update. DamperUpdate on +0x1D0, then on +0x310.
2. virt +0x40, virt +0x5C, TargetPositions.
3. If low8(Gate(dt)) ≠ 0: **aim_wait_left = aim_wait, distance_wait_left = distance_wait.** Else virt +0x68, virt +0x6C.
4. direct 0x308788C8(self, dt), the target search.
5. If +0x2ED ≠ 0, enemy ≠ −1 and distance_wait_left ≤ 0: UpdateDistance.
6. If +0x2EE ≠ 0, enemy ≠ −1 and aim_wait_left ≤ 0, and (+0x2EF ≠ 0 or low8(direct 0x3077B24C(u32 at 0x30A2AF4C, u32 at 0x30A2AF50, self+0x300)) = 0):
   - d = enemy position − hero position.
   - Unless config_flags & 0x20000000 or +0x2BD ≠ 0: w = d − f32(f32(up + up)·height) with up = +0x244, **pitch = π/2 − Angle(w, +0x244), not clamped.**
   - yaw = SignedAngle(d, +0x250, +0x244) + aim_yaw_offset.
7. StepOrient, TrackEntity, virt +0x64, virt +0x70 (dt), SetTransform as above.
8. For distance_wait_left, then aim_wait_left: if > 0, subtract dt.

Combat does not call slot +0x74, does not use +0x2C0 for velocity, and does not test config_flags & 0x02000000.

### RubberBand and WebSwing

**CameraThirdVariantA(dt):** StepDistance(dt), then CameraThirdUpdate(dt) as a direct call.

**CameraHeroThirdUpdate(dt),** c = *(+0x2E4):

1. h = ResolveHero(). vy = Velocity(h).y.
2. If tilt bit = 0 and vy > 0: height = Step(height, c+0x38, 0.8, dt), stored even if equal.
3. Else: k = c+0xD8 if vy < 0, else c+0xD4. n = height − f32(dt·f32(k·vy)). height = c+0xE0 if n > c+0xE0, else −(c+0xDC) if n < −(c+0xDC), else n.
4. UpdatePitchLimits(dt), CameraThirdVariantA(dt), both direct. Then direct 0x3089E9C0(self, dt), 0x3089ED3C(self, dt).

**UpdatePitchLimits(dt):**

1. Camera_GetStick.
2. If y > 0.1 (3DCCCCCD): pitch_min = deg(c+0xC8), pitch_max = deg(c+0xC4), limit_hold = c+0xCC. Return.
3. If not (limit_hold ≤ 0): limit_hold = limit_hold − dt. Return.
4. pitch_min = Step(pitch_min, tilt bit ? deg(c+0x44) : BF91361E, pitch_follow, dt). pitch_max = Step(pitch_max, deg(c+0x48), pitch_follow, dt).

### Camera3rdCrawl_SmoothNormal

k = f32(GetDelta(2)·4). +0x2C4 = norm(fma(k, f32(+0x17C − +0x2C4), +0x2C4)), per component. It uses its own clock, not dt.

### CameraCrawl

**AlignToNormal(dt):** a = Angle(+0x164, +0x170). Return unless a > 0.001. axis = norm(cross(+0x164, +0x170)). step = f32(dt·π) if a > that, else a. Rotate +0x170, +0x188 and +0x17C about the axis by step.

The axis comes from the normal **before** any of the three rotations.

**V1C, seed:** n = +0x170. If its squared length is 0: return. ref = n if cabs(n.y) < 0.99 (3F7D70A4), else −(+0x188). ref.y = ref.y − 1. yaw and +0x19C = SignedAngle(+0x188, ref, n). pitch and +0x1A0 = −(Angle(n, ref) − π/2). Then wrap and clamp.

**Wrap and clamp:**

1. If yaw < −π: add 2π **until** it is not, store. If the result > π: subtract 2π until it is not, store.
2. pitch: > 3F91361E (65°) gives 3F91361E, else < BFB2B8C3 (−80°) gives BFB2B8C3, else unchanged. Always stored.

The loop never ends for ±infinity, and for |yaw| above about 2^27, where 2π is lost in rounding. Keep the loop for normal input, since each step rounds. A guard for those two cases is allowed: the original would hang.

**CameraCrawlUpdate(dt):**

1. AlignToNormal(dt). +0x1A8 = dt + +0x1A8.
2. If Camera_GetStick returns nonzero: +0x1A8 = 0. pitch = fma(dt, f32(y·π), pitch). yaw = fma(dt, f32(−x·π), yaw). +0x19C and +0x1A0 get these values.
3. Wrap and clamp, always. PlaceBehindHero. AimAtHero.

Pitch has the opposite sign to Camera3rd here: +y raises it. The port's crawl hook subtracts its pitch delta for that reason.

**PlaceBehindHero:**

1. v = RotateVector(forward, right, pitch), then RotateVector(v, normal, yaw), then ·3.
2. h = ResolveHero(). p = GetTransform(h) position. q = fma(normal, 3, p). eye = v + q.
3. t = GetDelta(2). virt +0x54 (self, f1 t, f2 1.0, r6 &q, r7 &eye). It can change eye.
4. SetTransform(0x80000001, 0, 0, &eye).

**AimAtHero:**

1. c = GetTransform(0x80000001) position. h = ResolveHero(). p = GetTransform(h) position.
2. k = 1.5. If not (pitch > 0): t = cabs(pitch/BFB2B8C3), k = fma(t, −0.7, 1.5).
3. look = f32(fma(k, normal, p) − c). m = LookBasis(look, normal), from a zeroed matrix.
4. SetTransform(0x80000001, m row 1, m row 2, 0).

### CameraFirstUpdate (CameraFocus)

P is a 0x34-byte block: +0x24 turn speed, +0x28 yaw limit, +0x2C pitch limit, +0x30 field of view. c = +0x04.

1. BaseCamera_Update(dt). SendSized(0x80000001, 0x3E8, 0, 0). direct 0x309FA884(self+0x27C, dt).
2. direct 0x3088BF08(self, r4 &a, r5 &b, r6 &P, f1 dt).
3. p = GetTransform(+0x40) position + +0x44. virt +0x54 (self, f1 dt, f2 2.0, r6 &p, r7 &a).
4. With q = self+0x170: direct 0x30899440(q, &b, up), 0x30899498(q, &a), 0x30899410(q, f1 turn speed), 0x30899B60(q, f1 dt, r5 0x80000001), 0x308993D8(q, f1 dt, r5 0x80000001).
5. If +0xB6 = 0 and +0x264 ≠ field of view: +0x264 = it, +0x268 = u32 +0x168, direct 0x30729A24(r3 u32 at 0x30A2AF50, r4 0, f1 field of view, r6 +0x268, f2 and f3 c+0x78, f4 FLT_MAX).
6. **If u32 c+0x48 = 0: return.** Look yaw and pitch are not read, recentered or clamped.
7. Camera_GetStick. Nonzero: look yaw = fma(dt, f32(−x·turn speed), look yaw), look pitch the same with −y. Zero: Recenter both.
8. GetTransform(0x80000001) rows to m, position to e.
9. If u32 c+0x64 ≠ 0: clamp look yaw to ±P+0x28 and look pitch to ±P+0x2C. Maximum first, NaN kept, always stored. Else direct 0x3088B16C(self, r4 self+0x254, r5 &m, r6 &e).
10. m = RotateMatrixY(m, look yaw). m = RotateMatrix(m, m row 0, look pitch). direct 0x3089946C(q, &m), 0x308993D8(q, f1 dt, r5 0x80000001).

**Recenter(v):** 0 stays. g = f32(cabs(0 − v)·3FA0D97C), which is 0.4π. If v < 0: n = fma(dt, g, v), 0 if n > 0. Else n = v − f32(dt·g), 0 if n < 0. Always stored.

### Camera3rd_V18, load config

1. BaseCamera_V18. c = GetConfig().
2. SetTarget(+0x1D0, c+0x34).
3. Fields, all through f32:

| Field | Value | Field | Value |
|---|---|---|---|
| +0x1E8 | c+0x38 | +0x210 | c+0x54 |
| +0x1EC, +0x290 | c+0x3C | +0x214 | fabs(deg(c+0x58)) |
| +0x1F0 | deg(c+0x40) | +0x218 | cabs(deg(c+0x60)) |
| +0x1F4 | deg(c+0x78) | +0x21C | deg(c+0x80) |
| +0x1F8 | f32(c+0x48 / 180)·(−π) | +0x220 | c+0x8C |
| +0x1FC | f32(c+0x44 / 180)·(−π) | +0x224 | c+0x9C |
| +0x200 | deg(c+0x4C) | +0x228 | deg(c+0xA0) |
| +0x204 | deg(c+0x50) | +0x22C | deg(c+0xA4) |
| +0x208 | +0x200 / (c+0x64) if c+0x64 > 0, else 0 | +0x20C | +0x204 / (c+0x64) if c+0x64 > 0, else 0 |

4. config_flags: the low 23 bits stay. Each bit is 1 if the config word is nonzero: 31 c+0x90, 30 c+0x5C, 29 c+0x68, 28 c+0x74, 27 c+0x7C, 26 c+0x84, 25 c+0x88, 24 c+0x94, 23 c+0x98.
5. h = ResolveHero(). +0x40 = h. +0x5C = u32 at 0x30AAF9A4. +0x44 vec = (0, +0x1E8 + 1, 0). +0x234 = −1.
6. Send(h, 0x94F361E6, self+0x234).
7. ResetOrient (see [Oracles](#oracles)). recenter_timer = −FLT_MAX.

### Messages

**Camera3rd_OnMessage.** Each case returns 1 unless noted. p is the payload.

| ID | Payload | Action |
|---|---|---|
| 0x615E14A1 | f32 speed. Null means π | virt +0x40, then OrientTo(+0x188, 0x1C if speed > 0 else 0x18, speed) |
| 0x9ADFE152 CameraSetDistance | +0x08 distance, +0x0C rate, +0x10 delay | damper +0x1D8 = rate, +0x1DC = delay **first**, then SetTarget(+0x1D0, distance) |
| 0xE655DCCD CameraBreakOrientation | u8 yaw, u8 pitch, u8 roll | For each nonzero byte, that target = the current angle. k = 1 if any of the three still differs. +0x2BE &= k, +0x2BC = k |
| 0x09A67DC8 | f32[3] position | Unless BasisUnset: OrientTo(norm(position − +0x164), 4, π) |
| 0x0AEE429C CameraTrackObj | +0x08 five words, +0x1C u8 | +0x2A4 to +0x2B4 = the words, +0x2B8 = the byte |
| 0x7DE9D3A9 CameraSetOrientation | +0x08 pitch, +0x0C yaw, +0x10 speed, +0x14 u32 type | SetOrientation(v, pitch, yaw, speed). v by type: 0 (0,0,1), 1 target forward with y = 0, 2 out forward +0x1B8, other zero |
| 0xCCFD0A79 | u8 | +0x2C0 |
| 0x03F3EF33 | u8 | +0x2BF |
| 0x4C53BC74 | | +0x2BD = 1, then the base handler and its result |
| other | | direct 0x30873DE8 BaseCamera_OnMessage, its result |

k = 1 in 0xE655DCCD also **starts** an ease that was not active, with the old ease_time and ease_rate.

**Camera3rdCombat_OnMessage.** 0x9ADFE152: SetTarget(**+0x310**, distance) **first**, then +0x318 = rate, +0x31C = delay, return 1. The old delay decides, the reverse of Camera3rd. Everything else goes directly to Camera3rd_OnMessage.

**CameraRubberBand_OnMessage.** 0x6FA5A884 Reset: +0x2D8 = +0x2DC = damper current +0x1D4, time = 0, return **0**. Everything else goes directly to Camera3rd_OnMessage.

## Step 2B · Input

| Address, end | Name | Called by | In | Out |
|---|---|---|---|---|
| 0x30754320, 0x30754AEC | BaseInputManager_ProcessTick | Base OnMessage | r4 payload | none |
| 0x30754CAC, 0x30754ECC | BaseInputManager_OnMessage | Menu OnMessage | r4 ID, r5 payload | r3 |
| 0x30753154, 0x307531D0 | BaseInputManagerMenu_OnMessage | 0x30751CD8, Game OnMessage | r4, r5 | r3 |
| 0x30844414, 0x308444F8 | InputOnMessageMid (Game) | 0x308431B0 | r4, r5 | r3 |
| 0x30753A00, 0x30753C68 | BaseInputManagerMenu_V1C | Slot +0x1C, the wrapper below | r4 player, r5 payload, r6 binding, r7 id | f1 |
| 0x30844890, 0x308448B4 | BaseInputManagerGame_V1C | Slot +0x1C | the same | f1, from Menu_V1C |

### ProcessTick(payload), message 0xE

1. virt +0x20 (payload). n = players_processed. active = ActiveMask().
2. For each player pl below n: virt +0x18 (pl, payload). If player flags & 2: skip the player, **including step 4**.
3. For each id below logic_count, with out = &payload(+0x18)[pl·logic_count + id] and the entry flags F:
   - F & 0x800: out = held, held = 0, clear 0x800.
   - else F & 0x400: out = held. If F & 0x4000: d = GetDelta(3), d = time if not (d < time), time = time − d, override count − 1 if not 0. **The forced flag stays when the time is over.**
   - else mask & active = 0: out = held if F & 0x8000, else **no write**.
   - else Evaluate.
4. If Send(0x80000001, 0x32E9F74C, 0) returns 0: pad = 0xFF, and for player 0 also +0x57BC = 1.

**Evaluate.** acc = 0, best = 0. For each group until the group count, the sentinel, or a first binding of kind 0:

1. For each binding until the count or kind 0: v = virt +0x1C (pl, payload, binding, id). With the binding flags f, if f ≠ 0:
   - Zero v if one of these holds, tested in this order: f & 0x20 and dead zone > cabs(v); f & 0x400 and (low > v or high < v); f & 4 and v > 0; f & 8 and v < 0.
   - Otherwise, if f & 2: v = −v.
   - f & 0x100: v = v·scale.
   - f & 0x40: if cabs(v) > 0.01 (3C23D70A): acc = 0 and leave the group. Else go to the next binding.
   - f & 0x80: if cabs(v) < 0.01: acc = 0 and leave the group. Else go to the next binding.
   - f & 0x10: clamp v to ±1.
2. If player flags & 1 and F & 0x2000: v = −v.
3. If F & 0x1000 or f & 0x200: acc = acc + v, next binding.
4. If −0.001 < v < 0.001 (3A83126F): **acc = 0, end this group, go on with the next group** and skip step 6.
5. If cabs(v) > cabs(acc): acc = v.
6. After the group: with F & 0x1000, best = acc if acc > best. Without it, stop if acc ≠ 0.

Result: out = best if F is **exactly** 0x1000, else acc. Then, if F & 0x8000: held = out.

Consequences to preserve:

- A small second binding erases a larger first one in the same group: 0.3 then 0.0005 gives 0.
- acc is not reset between groups.
- best never goes below 0, so a purely additive entry cannot output a negative value.
- A masked entry without 0x8000 leaves the old array content. Nothing clears it here.
- F is read again after the bindings, since virtual calls can change it.

### Binding value, slot +0x1C (Menu)

1. Kinds other than 1 and 2: 0. players = 0 or pad = 0xFF: 0.
2. raw = pads[pad][index]. Kind 1: return raw.
3. Kind 2: row = FlickConfig + 0x10·id: {threshold, sum limit, time limit, flags u32}. state = player state pointer + 8·id: {sum, time}.
4. x = f32(raw + raw) − 1. Flag 2: x = fabs(x).
5. If (flag 1 ? threshold ≥ x : threshold ≤ x): sum = f32(cabs(x − threshold) + sum), time = time + GetDelta(3). Else both = 0.
6. Return sum if sum limit ≠ 0 and sum limit < sum. Else time if time limit ≠ 0 and time limit < time. Else 0.

### Messages

| Class | ID | Action | Result |
|---|---|---|---|
| Base | 0xE | ProcessTick | Base handler |
| Base | 0x3E8 | virt +0x24 (payload) | Its result. The base handler is not called |
| Base | 0x3E9 | {id, player, flags, f32 value, f32 time, u8 set, u8 count}. set ≠ 0: F \|= flags, else F &= ~flags. Always held = value, override count = count, time = time | Base handler |
| Base | 0x3EA | {player, layout}. virt +0x3C (player, layout), +0x40, +0x34 | Base handler |
| Base | 0xBE0C89D4 | virt +0x38 | Base handler |
| Base | other | | direct 0x307872C4(self, ID, payload) |
| Menu | 0x32E9F74C | | 1 if u8 at 0x30A9AA34 ≠ 0, else 0. Not forwarded |
| Game | 0x5C | old = +0x25, +0x25 = u8 payload. New 0 and old ≠ 0: direct 0x3072D71C(+0x98), +0x98 = 0, 0x30834E7C(+0x25). New ≠ 0, old = 0 and +0x98 = 0: +0x98 = direct 0x3072D7D0(7), 0x30834E7C(+0x25) | Continues with Menu |

Menu passes everything else directly to Base. Game always passes directly to **Menu, not to InputManagerMain**.

## Step 2B tests

Fixture unless stated: object zeroed, dt 1/30, CameraEnabled 1, no inversion, pitch_min −1, pitch_max 1, recenter_timer off, +0x238 = 1.0 so that the basis is set, engine stubs return 0. Results are output of the original code.

**Gate,** yaw_speed 2, pitch_speed 1, follow_delay 0.5:

| Case | yaw | pitch | Velocities | follow_wait | Other | r3 |
|---|---|---|---|---|---|---|
| Idle | No write | No write | 80000000, 80000000 | BD088889 | | 0 |
| x = −1 | 3D888889 | 0 | 40000000, 80000000 | 3F000000 | +0x2BC = 0 | 1 |
| x = y = 1, both accelerations 4 | BB91A2B5 | BB91A2B5 | BE088889, BE088889 | 3F000000 | +0x2BC = 0 | 1 |
| Idle, yaw velocity 1, yaw_accel 4 | 3CECA865 | 0 | 3F5DDDDE, 80000000 | 3F000000 | +0x2BC = 0 | 1 |
| y = −1, pitch 0.99 | 0 | 3F800000 | 80000000, 0 | 3F000000 | +0x2BC = 0 | 1 |
| Active and locked, x = 1 | No write | No write | No write | No write | | **0** |
| Active, not locked, idle | No write | No write | 80000000, 80000000 | BD088889 | | **1** |
| Active, not locked, x = 1 | BD888889 | 0 | C0000000, 80000000 | 3F000000 | +0x2BC = 0 | 1 |
| ID 0x21 pressed | No write | No write | 80000000, 80000000 | BD088889 | recenter_timer 0 | 0 |
| ID 0x21 pressed, ID 0x41 = 1 | No write | No write | 80000000, 80000000 | BD088889 | recenter_timer FF7FFFFF | 0 |
| recenter_timer 0.24, forward (1,0,0) | No write | No write | No write | No write | targets BFC90FDB, 80000000. rate 40000000. +0x2BC = +0x2BE = 1. recenter_timer FF7FFFFF | 0 |
| After a mouse move, follow_wait 0.5 | No write | No write | 80000000, 80000000 | 3EEEEEEF | | 0 |

**OrientTo,** orbit up (0,1,0), forward (0,0,1), v (1,0,0), rest_pitch_down 0.25, yaw −3, pitch 0.1, speed 2:

| Flags | target yaw | target pitch | yaw, pitch | start yaw, pitch | ease_rate | +0x2BC, +0x2BE |
|---|---|---|---|---|---|---|
| 0 | BFC90FDB | 80000000 | BFC90FDB, 80000000 | No write | No write | No write |
| 4 | BFC90FDB | 80000000 | No write | C0400000, 3DCCCCCD | 3FB31EE8 | 1, 0 |
| 0x1C | BFC90FDB | BE800000 | No write | C0400000, 3DCCCCCD | 3FB31EE8 | 1, 1 |
| 7 | C0400000 | 3DCCCCCD | No write | No write | No write | No write |
| 4, yaw 1 | BFC90FDB | 80000000 | No write | 3F800000, 3DCCCCCD | 3F4728FA | 1, 0 |
| 4, v zero | 0 | 3F800000 | No write | C0400000, 3DCCCCCD | 3F2AAAAB | 1, 0 |

**SetOrientation,** the same state:

| pitch, yaw, speed | target yaw | target pitch | Other |
|---|---|---|---|
| 1, 0.5, 2 | BF890FDB | BF121FB6 | ease_rate 3F84B27E, +0x2BC = 1, +0x2BE = 0 |
| −1, −1, 2 | C0400000 | 3DCCCCCD | No ease, distance 0 |
| 1, 0.5, 0 | BF890FDB | BF121FB6 | yaw and pitch snap to the targets |

**Messages.** The damper has target 3, current 3, rate 2, delay 0.25, threshold 0.5:

| Class, ID | Payload | Writes | r3 |
|---|---|---|---|
| Camera3rd 0x9ADFE152 | 5, rate 0, delay 0.5 | +0x1D0 = +0x1D4 = +0x1E0 = 40A00000, +0x1D8 = 0, +0x1DC = 3F000000 | 1 |
| Camera3rd 0x9ADFE152 | 5, rate 0, delay 0 | Only +0x1D8 = 0, +0x1DC = 0. **The distance is ignored** | 1 |
| Combat 0x9ADFE152 | 5, rate 0, delay 0 | +0x310 = +0x320 = 40A00000, +0x318 = +0x31C = 0. +0x314 stays, the old rate was 2 | 1 |
| Combat 0x9ADFE152, old delay 0 | 5, rate 1, delay 1 | Only +0x318 = +0x31C = 3F800000 | 1 |
| RubberBand 0x6FA5A884 | | +0x2D8 = +0x2DC = 40400000, +0x2E0 = 0 | 0 |
| Camera3rd 0x4C53BC74 | | +0x2BD = 1 | Base result |
| Camera3rd 0xE655DCCD, yaw 1, target 2 | 1, 0, 0 | +0x268 = 3F800000, +0x2BC = 0, +0x2BE = 0 | 1 |
| The same, target pitch 0.5 | 1, 0, 0 | +0x268 = 3F800000, +0x2BC = 1, +0x2BE = 1 | 1 |

**Auto pitch,** gain 2, pitch 0.5, rest_pitch_down 0.25, +0x2C0 = 1: velocity (1,0,0) gives 3EE66666. Velocity 0 with bit 0x00800000: no write. follow_wait 0.01: no write.

**Auto yaw,** gain 2, yaw 0: velocity (1,0,0) gives BDD67751. (0,0,1) gives 0. (0.5,0,−1) gives BCFD36AC. Velocity 0 with bit 0x01000000: no write.

**Crawl wrap and clamp:**

| yaw, pitch before | yaw after | pitch after |
|---|---|---|
| 3F800000, 3F000000 | No write | 3F000000 |
| 41200000, 40000000 | C0243F6C | 3F91361E |
| C1200000, C0000000 | 40243F6C | BFB2B8C3 |
| 40490FDB, 3F91361E | No write | 3F91361E |
| 40490FDC, 7FC12345 | C0490FDA | 7FC12345 |

**ProcessTick,** one player, one entry with mask 0x10, active mask 0x10. Values are what slot +0x1C returns. The held value is 0 and out was 42 unless stated:

| Case | Values | out after |
|---|---|---|
| Two bindings, one group | 0.3, −0.6 | BF19999A |
| | 0.3, 0.0005 | **0** |
| | 0.0005, 0.3 | **0** |
| One binding | 3A83126F | 3A83126F |
| Two groups | 0 \| 0.5 | 3F000000 |
| | 0.2 \| 0.9 | 3E4CCCCD |
| Entry flags 0x1000 | 0.75, 0.5 | 3FA00000 |
| Entry flags 0x9000 | 0.75, 0.5 | 3FA00000, held the same |
| Binding flags 0x200 on both | 0.75, 0.5 | 3FA00000 |
| 0x20, dead zone 0.3 | 0.29 | 0 |
| 0x20, dead zone 0.3 | 0.3 | 3E99999A |
| 0x400, range 0 to 0.4 | 0.5 | 0 |
| 0x4 | 0.5 | 0 |
| 0x112, scale 2 | 0.75 | BF800000 |
| 0x40, then a plain binding | 0.005, 0.5 | 3F000000 |
| | 0.5, 0.5 | 0 |
| 0x80, then a plain binding | 1.0, 0.5 | 3F000000 |
| | 0, 0.5 | 0 |
| Player flag 1, entry 0x2000 | 0.5 | BF000000 |
| | NaN | 0 |
| Entry mask 2 | 0.5 | 42, no write |
| Entry mask 2, flags 0x8000, held 0.25 | 0.5 | 3E800000 |
| Flags 0x8000 | 0.5 | 3F000000, held the same |
| Flags 0x800, held 0.7 | 0.5 | 3F333333, held 0, flags 0 |
| Flags 0x400, held 0.7, mask 0 | 0.5 | 3F333333, held stays |
| Flags 0x4400, held 0.7, time 0.02, count 1 | 0.5 | 3F333333, time 0, count 0, flags stay 4400 |
| Player flag 2 | 0.5 | 42, no write |
| No groups | | 0 |

**Flick binding,** kind 2, threshold 0.6, sum limit 0.5, time limit 0.1, GetDelta 1/30:

| raw | Flags | sum, time before | f1 | sum, time after |
|---|---|---|---|---|
| 1.0 | 0 | 0, 0 | 0 | 3ECCCCCC, 3D088889 |
| 1.0 | 0 | 0.2, 0 | 3F199999 | 3F199999, 3D088889 |
| 1.0 | 0 | 0, 0.09 | 3DFC9630 | 3ECCCCCC, 3DFC9630 |
| 0.5 | 0 | 0.2, 0.09 | 0 | 0, 0 |
| 0 | 2 | 0, 0 | 0 | 3ECCCCCC, 3D088889 |
| 0, threshold −0.6 | 1 | 0, 0 | 0 | 3ECCCCCC, 3D088889 |
| NaN | 0 | 0.2, 0.05 | 0 | 0, 0 |
| 1.0, both limits 0 | 0 | 5, 5 | 0 | 40ACCCCD, 40A11111 |

### Method

1. Run the recompiled original and the Rust version on the same memory. Stub every API slot and virtual slot.
2. Stubs log their arguments, return random results and **change camera fields at random**. That catches cached fields.
3. Run the shared math as recompiled code, never as host math.
4. Compare the call log in order, memory, written addresses and the registers under [Registers](#registers).
5. Give extra weight to: locked and unlocked eases, dt equal to track_time, ease distance exactly 0.001, NaN pitch in SetOrientation, both, one or no velocity zero, hero handle stale, limit_hold around 0, small bindings before and after large ones.

## Contract with port/input_map.mm

The port adds mouse and keyboard by wrapping guest functions in the function table. Rust has to leave the same state at the same points. The build-time rename keeps the wrappers working, because they call whatever sits in the table. Never register Rust functions with `ppu_register_function`.

### Hooks

| Port name | Address | Class at run time |
|---|---|---|
| InputOnMsg leaf, mid, base | 0x308431B0, 0x30844414, 0x30751CD8 | InputManagerSM2010, BaseInputManagerGame, InputManagerMain |
| Camera3rd | 0x30878394 | Camera3rd, Loose, Transition, CrawlDrop, Finisher |
| Sub1, Hero, Sub2, Sub3 | 0x3089A1BC, 0x3089F674, 0x308FC6C8, 0x3065B16C | RubberBand, WebSwing, Camera3rdCrawl, PreStealthTakedownWallCrawl |
| Combat | 0x308793D8 | Camera3rdCombat |
| Crawl | 0x3087E1D0 | CameraCrawl |
| "Camera1st" | 0x3088C6EC, 0x30373098, 0x3065A778 | CameraFocus, FreefallCameraFocus, CameraPreStealthTakedown |

The real Camera1st update 0x30874A94 and CameraFallOfDeath's 0x30888BF4 have no hook. A thread-local flag makes nested hooked calls apply the mouse only once.

### What each hook does before the original update

Mouse deltas are **angles, never multiplied by dt**. yaw delta = −dx·scale, negated if InvertX ≠ 0. pitch delta = −dy·scale, negated if the port's invert setting differs from InvertY. The delta is thrown away if CameraEnabled is 0, the active mask lacks 0x10, or the window has no focus.

| Hook | Writes | Rust must |
|---|---|---|
| All Camera3rd kinds, locked | Nothing. The delta is dropped if +0x2BC ≠ 0 and +0x2BE ≠ 0 | Keep both bytes exact, including when they are cleared |
| All Camera3rd kinds, mouse moved | yaw wrapped, pitch clamped to pitch_min and pitch_max if min ≤ max, +0x280 = +0x284 = 0, follow_wait = follow_delay, +0x2BC = 0 (one byte) | Read these fields only after the hook, inside Update |
| Combat, also | +0x330 = +0x2D8, +0x334 = +0x2DC | Keep both cooldowns at these offsets and subtract at the **end** of Update |
| Crawl | yaw = wrap(yaw + d) to +0x194 and +0x19C. pitch = clamp(pitch − d, −1.3963, 1.1345) to +0x198 and +0x1A0. +0x1A8 = 0 | Clamp again in the same update to −80° and 65° |
| CameraFocus | +0x254 += yaw delta, +0x258 += pitch delta, no clamp | Clamp in step 9. The port relies on it |
| Input 0xE | After the original: current value of an ID, only if the key's value is larger, the entry mask matches the active mask, entry flags & 0x0C00 = 0 and player 0's flag 2 is clear. IDs 0x3D and 0x3F are written negated | Keep the layouts of entries, players and payload, and the flag bits |
| Input, IDs 0x1F and 0x20 | Mouse as stick, only if no camera hook ran in the last two logic frames | Keep Camera_GetStick on these two IDs |

Inversion happens in two places: Camera_GetStick for the stick, the port for the mouse. Do not add a third.

### What survives the update

The hook's writes were applied to memory and the original update was run with an idle stick, at 1/30, 1/60, 1/120 and 1/1000 s:

| Camera | Result |
|---|---|
| Camera3rd and Combat, normal delays | Angles kept bit for bit in 250 of 250 cases per rate |
| Camera3rd and Combat, locked | The hook wrote nothing, 50 of 50 per rate |
| CameraCrawl | yaw kept, pitch = native clamp, +0x1A0 kept, 200 of 200 per rate |
| follow_delay below dt | Auto-follow moves the angles in the same update. Camera3rd kept 11, 6, 11 and 13 of 50, Combat 0 of 50 |
| Combat with aim_wait = 0 | Auto-aim takes over at once, 0 of 50 kept |

The last two rows are original behavior. Rust must reproduce them and not "fix" them.

Three limits of the port, also original behavior:

1. A mouse-only player never widens the swing pitch limits, because that needs stick y > 0.1 and the mouse writes angles directly.
2. CameraFocus moves a mouse look back to the center on every frame without a stick, see below.
3. While a focus camera has c+0x48 = 0, mouse deltas pile up in +0x254 and +0x258 without limit and take effect when the word becomes nonzero.

### Frame rates

Rust must match the original at each rate, not make the rates equal. Output of the original:

| Test | 1/30 | 1/60 | 1/120 | 1/240 | 1/1000 |
|---|---|---|---|---|---|
| Stick yaw, speed 2, instant, 0.5 s | 3F800000 | 3F800003 | 3F7FFFFB | 3F7FFFF6 | 3F7FFF9F |
| Stick yaw, speed 2, acceleration 8, 0.5 s | 0.782222 | 0.766667 | 0.758333 | 0.754166 | 0.750997 |
| Orient ease of 0.5 s: frames until the lock clears | 16 | 30 | 61 | 121 | 501 |
| The same ease: yaw after 0.2 s | 3EB43959 | 3EB43959 | 3EB4395F | 3EB43955 | 3EB4396E |
| RubberBand 0.25 + 0.5 s: frames | 23 | 46 | 91 | 181 | 751 |
| Auto pitch 0.5 to 0, gain 2, after 0.5 s | 0.177632 | 0.180831 | 0.182396 | 0.183171 | 0.183756 |
| Roll to 0.2, gain 4, after 0.2 s | 0.115249 | 0.112608 | 0.111351 | 0.110738 | 0.110278 |
| Focus look yaw 0.5, no stick, after 0.5 s | 0.263157 | 0.264970 | 0.265862 | 0.266304 | 0.266639 |
| Focus look pitch −0.3, no stick, after 0.5 s | −0.157894 | −0.158982 | −0.159517 | −0.159782 | −0.159983 |
| Combat cooldown 0.5 s: frames until ≤ 0 | 16 | 30 | 61 | 121 | 501 |
| Focus mouse look 1.0 and −1.0, limits 0.6 and 0.4 | 3F19999A, BECCCCCD | same | same | same | same |

Times hold at every rate to within one frame. Stick acceleration and the follow gains differ by up to 5 percent between 30 fps and uncapped.

### In-game checks after the offline tests pass

At 30, 60, 120 and uncapped, with mouse and with a pad:

1. Turn the camera past ±180° in both directions. No jump.
2. Push the pitch to both limits, then change the camera and repeat.
3. Set both invert options and check stick and mouse.
4. Start a scripted camera and move the mouse. The view stays locked, then control returns without a jump.
5. Fight one enemy, move the mouse, let go. Auto-aim returns after the cooldown.
6. Crawl on a wall and a ceiling. Check the limits, then swing, focus and a first-person fight.

## Implementation order

1. Add `sqrt` and a fused multiply-subtract to the float helpers. Build fms from its own NaN rule: negating b first flips the sign of a NaN b.
2. Add the masked comparison to the harness.
3. Port WrapYaw, ClampPitch, Ease, SetTarget, StepOrient, UpdateDistance, StepDistance and OnSetNormal. Run the 2A tables and fuzz.
4. Port the small state methods and the 13 input functions. All of 2A can ship at this point.
5. Port Camera_GetStick, OrientTo, SetOrientation, Gate and TrackEntity, then slots +0x68, +0x6C and +0x74.
6. Port the updates one at a time: CameraThirdUpdate, RubberBand, WebSwing, Combat, CameraCrawl, CameraFocus. Then V18 and the three message handlers.
7. Port ProcessTick, the binding value functions and the three input message handlers last. Every action in the game passes through them.

Each function can be switched alone, because recompiled callers use the same symbols. `PORT_RUST=check` works for 2A. 2B sends messages, so it must not run twice in a live game.

## Functions that stay as they are

These were read or only listed. **Their behavior is not verified here.**

| Group | Addresses |
|---|---|
| Lifecycle | All constructors, destructors and OnInit of the 21 classes. Static init 0x30755780, 0x308430CC, 0x30844360, 0x3087B5A8 |
| Thin message forwarders | 0x30751CD8 and 0x308431B0 handle only PostInit and KillInputMain, then forward. Both are port hooks. 0x30881D38, 0x308FC540 |
| Thin updates | 0x308FC6C8, 0x30373098, 0x3065A778, 0x3065B16C. All four are port hooks |
| BaseCamera | OnMessage 0x30873DE8, Update 0x30871F2C, slots +0x30, +0x34, +0x40, +0x48, +0x4C, +0x50, +0x54 |
| Camera3rd | Slots +0x1C, +0x30, +0x34, +0x40, +0x54, +0x5C, +0x60, +0x64, +0x70 and their overrides |
| Combat | Target search 0x308788C8, visibility 0x3077B24C, V18, V1C |
| WebSwing | OnMessage 0x3089F4E0, 0x3089E9C0, 0x3089ED3C |
| CameraFocus | Parameters 0x3088BF08, limits 0x3088B16C, OnMessage 0x3088ABFC, the rotation functions 0x30899xxx |
| Camera3rdCrawl | Slots +0x5C, +0x64, +0x68, +0x6C |
| Camera1st | Update 0x30874A94 |
| Input | Assign pads 0x307531D0 and 0x307551E4, token builders 0x30755CE0 and 0x30843700, pad lost and assigned 0x3084470C and 0x3084462C |
| Shared math | The seven functions listed above, and the EBOOT's math library |

The analyzed camera vtables use 148 different functions. 124 of them are outside the two steps, most of them lifecycle, transitions and collision.

0x3087A820 (CameraAerialAttack) belongs to Wave 1. The EBOOT's pad conversion 0x002ACB48 is separate: raw axis (raw − 127.5)/127.5, radius below 0.3 gives 0, larger values are scaled by min(1, (r − 0.3)·1.666667)/r and clamped to ±1.

## Evidence

Verified by running the original code against an independent model in an offline PPC interpreter. The game was not run, and no Rust code was tested.

| Scope | Cases | Mismatches |
|---|---|---|
| Step 2A and oracles: memory, written addresses, r3 or f1, saved registers | 136,400 | 0 |
| Crawl normal and wrap, second run | 28,800 | 0 |
| Step 2B camera math, messages, Camera3rd, RubberBand and Combat updates: also the call log | 273,600 | 0 |
| Step 2B crawl, focus, web swing, config load, input tick and input messages: also the call log | 111,600 | 0 |
| Binding value, slot +0x1C | 14,400 | 0 |

Two checks of the method:

- 24 deliberate errors were put into the 2B models. The tests caught 21. The other three do not change results for real inputs: a constant 0.01 as f32 or f64, and scale or negate on a value that is already 0.
- The scan of the 220 direct call sites was run with two results left out on purpose. It reported them.

Not covered:

- Volatile registers, CR0, CR1, CR5 to CR7, FPSCR, and stack contents.
- Real engine behavior behind the API slots, and hardware.
- Crawl yaw outside the range where the loop ends.
- What virtual callers read after a call.

Inferred, not proven:

- Names of fields, slots, API calls and messages marked so above, and the four CameraXxx message names. They are dictionary matches of the hash.
- The meaning of hero and enemy position, of the config words, and of handle 0x80000001.
- That the 8 unused copies are never called. No static reference was found besides their own OPDs.

Changes made to [symbols_gamelogic.toml](symbols_gamelogic.toml) with this spec:

| Entry | Before | Now |
|---|---|---|
| Functions | 29 functions above had no row | Added. 23 existing rows say what was verified |
| Layouts | Camera3rd had 4 fields. BaseCamera +0x90 was one vector | Full Camera3rd, 14 new layouts for subclasses, damper and input, +0x90 split into three floats |
| Globals | 123 | 129: UnsetBasis, WorldUp, WorldX, ButtonTokenTable, InputLayoutByPlayer, FlickConfig |
| Messages | 12 rows without a verified meaning | Payload and effect added |
