# Wave 3 · Rewrite specs for the last five SPURS jobs

**All five jobs now have a separate Rust model that matched the lifted job bit for bit, in both float modes.** One case of 1ED5B24D must stay with the lifted job, because the original reads uninitialised memory there. See [Fallbacks](#fallbacks).

This document continues [wave3_spurs_remaining.md](wave3_spurs_remaining.md) and replaces its sections on these jobs wherever the two differ. See [Corrections](#corrections-to-other-documents).

| Order | Job | Role | Status |
|---|---|---|---|
| 1 | FD5B897D | RSX command builder, second variant | **Verified**, whole job |
| 2 | 4928F3BB | Trail simulation | **Verified**, whole job |
| 3 | BE9F0B01 | Combine two poses | **Verified**, whole job |
| 4 | 9FDE3AD8 | Clip to pose | **Verified**, whole job. Real evidence is thin |
| 5 | 1ED5B24D | Shapes against triangles | **Verified**, whole job except one undefined hull case |

Ten rules that are easy to break:

1. **The "pair records" of 1ED5B24D are triangles.** The job tests every shape against every triangle.
2. Several results below look like mistakes. They are original behavior. Reproduce them.
3. Compare bits, not tolerances. Poses and contacts feed gameplay.
4. The order of additions in a dot product is part of the result. See [Shared arithmetic](#shared-arithmetic).
5. FD5B897D has **three** record slots, not two, and writes no identity world matrix at the start.
6. BE9F0B01 merges the *scanned* joint range into the output header, not the range it wrote.
7. BE9F0B01 mode 0x40 never uses the floats of pose b.
8. 9FDE3AD8 must parse keys of unused tracks. Otherwise the read position drifts.
9. The last PUT of BE9F0B01 and 9FDE3AD8 is a **PUTF**. The PPU may read the pose as soon as it sees that block.
10. 1ED5B24D waits on a ring. FD5B897D talks to the PPU. Neither can run twice on live memory.

## Conventions

The [conventions](wave3_spurs_remaining.md#conventions) and the [shared staging](wave3_spurs_remaining.md#staging-that-all-jobs-share) of the previous document apply: LS, EA, `a16`, "halt", `sqrt` and `div`.

- **Verified**: a separate Rust model matched the lifted job in a differential test. **Read**: taken from the image without such a test. **Inferred**: proposed meaning.
- Offsets and flag masks are hex. Float constants are bit patterns, for example 3F800000 for 1.0.
- `fm` is multiply, `fma(a,b,c)` is a·b+c, `fnms(a,b,c)` is c−a·b, `fms(a,b,c)` is a·b−c.
- "Model" names a file in `run/spurs_final5_scratch/`. It is the exact reference for the order of operations. The text gives the structure.
- All names are proposed.

### Shared arithmetic

| Name | Order of operations |
|---|---|
| `dot(a,b)` | fma(az,bz, fma(ax,bx, fm(ay,by))). **Starts with y** |
| `dot4(a,b)` | fma(bw,aw, fma(bz,az, fma(bx,ax, fm(by,ay)))) |
| `unit(v)` | v times div(1, sqrt(dot(v,v))) |
| `lerp(t,a,b)` | fma(t, b−a, a), unless a section says otherwise |

`acos`, `sin` and `cos` are polynomials with fixed coefficients. They are in the model `trs.rs`. A host math library gives other bits.

### Job entry points

| Job | Main (LS) | Image EA | Launch site | Image bytes |
|---|---|---|---|---|
| FD5B897D | 0x00F8 | 0x00628500 | 0x001DAAB0 | 41,904 |
| 4928F3BB | 0x3E10 | 0x005F5100 | 0x001CB910 | 17,632 |
| BE9F0B01 | 0x3778 | 0x00623B80 | 0x0006A6D8 | 17,936 |
| 9FDE3AD8 | 0x33E8 | 0x0063C000 | 0x0006B158 | 16,272 |
| 1ED5B24D | 0x100E8 | 0x00612000 | 0x0039FDF8 | 69,504 |

## FD5B897D, RSX command builder

**Verified**, whole job. Model: `rsxab.rs`, which runs both 52340253 (A) and FD5B897D (B).

All 49 functions pair with functions of 52340253. Only main and the draw path differ. **Write it as a second draw function on top of the existing 52340253 module.** The writer, handshake, command hole, finish, vertex job and constants job are the ones in [wave3_spurs_remaining.md](wave3_spurs_remaining.md#52340253-and-fd5b897d-rsx-command-builders).

### Input list

| Input | Size | Content |
|---|---|---|
| 0 | 0x250 | P, parameters |
| 1 | 0x8D0 | Vertex constants |
| 2 | 0x30 | K, job range and buffers, as in 52340253 |
| 3 | varies | EA of each draw record |
| 4 | 0x300 | First record |
| 5 | 0x10 | Block A of the first record |
| 6 | 0x340 | Block B of the first record |
| 7 | 0x300 | Second record. **Absent if the job has one record** |
| next | varies | Per program: header, info, microcode, and a patch if the info block asks for it |
| last | 32 × count | Texture list of the first record, only if record +0x2B8 ≠ 0 |

### Parameter block P

| Offset | Meaning |
|---|---|
| +0x00, +0x04 | Flag words f1 and f2 |
| +0x08 | View-projection matrix |
| +0x48 | Second matrix |
| **+0x88** | Three floats: origin offset |
| +0x94 | EA of the control block table |
| +0x98 | Vertex job: u64 image, u16 size (+0xA0), three words (+0xA4, +0xA8, +0xAC) |
| +0xB0 | Constants job: u64 image, u16 size (+0xB8), three words (+0xBC, +0xC0, +0xC4) |
| +0xC8 | u8 program count |
| +0xC9 | u8 default program |
| +0xCA | u8, not 0: each record chooses its program |
| +0xCB | u8 program ids |
| +0xD8 | Defaults D0. Header pointers at D0+0x124, info pointers at D0+0x14C |

### Draw record, 0x300 bytes

| Offset | Meaning |
|---|---|
| +0x000 | Flags: 1 extra vertex streams, 2 six matrix vectors, 4 normal, 8 id color |
| +0x004, +0x008 | EA of block A (0x10 bytes) and block B (0x340 bytes) |
| +0x00C | World matrix, 4×4. Translation at +0x3C |
| +0x04C | w of vertex constant 55 |
| +0x050 | Render state R |
| +0x2B4, +0x2B8 | Texture count, EA of the texture list |
| +0x2BC, +0x2C0 | EA of bone matrices, bone count |
| +0x2C4 | J2: EA of a stream with 12 bytes per vertex |
| +0x2C8 | J3: EA of a second stream. Flag 1 only |
| +0x2CC | J4: bits OR-ed into the primitive word. Flag 1 only |
| +0x2D0 | J5: bytes per vertex of J3. Flag 1 only |
| +0x2D4 | J6: float, 1.0 if flag 1 is clear |
| +0x2D8 | Mesh header G |

| Block | Offset | Meaning |
|---|---|---|
| A | +0, +1, +2 | Color bytes |
| A | +4 | Alpha, float |
| A | +8 | Four id bytes |
| B | +0x000 | Count of extra constants, then 20-byte entries. Entry: index at +4, four floats at +8. At most 37 fit |
| B | +0x2E8 | Program id |
| B | +0x2EC | Normal, 3 floats |
| B | +0x2F8 | 18 floats for the six matrix vectors |

### Main loop

Slot i mod 3 holds record i. The DMA uses tag 9.

1. Load the programs, set up the writer, read the control block.
2. If f2 & 0x400000: use program 0 and ignore +0xCA.
3. For record i: point the record at its slot's copies of A, B and the texture list.
4. GET record i+2 (0x300) if it exists.
5. GET block A, block B and the texture list (32 × count, if its EA is not 0) of record i+1 if it exists.
6. Draw record i. Wait for tag 9, except after the last record.
7. Finish the command buffer and flush both job lists as in 52340253.

A texture list slot is 128 bytes, so a record can have at most 4 entries.

### Draw, step by step

1. If f2 & 0x400000 and the bone count is not 0: with one bone, P+0x88 **replaces** the world translation. With more, it is added.
2. Write the world matrix and vertex constants 0–3 and 12–15. Always.
3. Constant 55 = (1, 1, 1, record +0x4C).
4. Constant 13, first match:

   | Condition | Value |
   |---|---|
   | f1 & 0x10 | A bytes 0–2 times 3B808080, then the float A+4 |
   | f1 & 0x20 | 0, 0, 0, 0 |
   | f1 & 0x80 | 0, 0, 0, 1 |
   | record flag 8 | (byte + 1) times 3B800000 for A+8, +9, +A, +B in this order |
   | otherwise | not written |

5. Record flag 2: constants 81–86. Vector i = (M[o], M[o+6], M[o+12], 1), where M is the float array at B+0x2F8 and o = 0, 3, 1, 4, 2, 5.
6. Record flag 4: normalize B+0x2EC, unless its length is 0. Constant 63 = (normal, 1).
7. Write the extra constants of B. Always.
8. Set render state R. Always. State flag 4 binds the texture list.
9. Bind the program: the default, or the low byte of B+0x2E8 if P+0xCA is set.
10. Vertex job, constants job.
11. Restore the render state.
12. If f1 & 0xB0 or record flag 8: constant 13 = 0. Then constant 55 = four times 3F8CCCCC, constant 63 = 0.

**Texture list entry**, 32 bytes: byte 0 unit, byte 1 wrap mode, texture record from +4. Method 0x1A08 gets `3 | 3<<8 | 3<<16 | wrap<<20`. 52340253 uses 5 in place of 3.

**Vertex job.** Bone matrices are passed only if the bone count is above 1. The extra inputs come in this order:

| Input | Size | Condition |
|---|---|---|
| J2 stream | a16(12n) | J2 ≠ 0 |
| Extra stream of the mesh | a16(4n) | as in 52340253 |
| J3 stream | a16(n × J5) | J3 ≠ 0 |
| Bone matrices | 64 × count | count > 1 |

The scratch size grows by the same amounts if the mesh has more than one segment. Attribute bit 0x20000 stays only with J2, bit 0x8000 only with bones. J3 sets attribute bit 0x10000000 and ORs J4 into the primitive word. The parameter block gets J2 at +0x18, J3 at +0x24, J6 at +0x28 and J5 at +0x2C. Words +0x1C and +0x20 are 0.

## 4928F3BB, trail simulation

**Verified**, whole job. Model: `trailsim.rs`. It writes the ring that 9811847F draws.

### Input list

| Input | Size | Content |
|---|---|---|
| 0 | 0x200 | C, settings |
| 1 | 0x170 | T, state |
| 2 | a16(24 × max) | Nodes |
| 3 | a16(12 × max × n) | Points |
| 4 | 0x90 + 64 × bones | U, this frame |

| Block | Offset | Meaning |
|---|---|---|
| C | +0x1C0 | Life in seconds |
| C | +0x1D8 | Nodes per second |
| C | +0x1DC | N, in-between nodes |
| C | +0x1E0 | max, nodes allocated |
| C | +0x1E4 | Period of the v coordinate. 0 turns the wrap off |
| U | +0x00, +0x0C | Output: box center, half extents |
| U | +0x18 | dt |
| U | +0x1C | u8 stop |
| U | +0x20, +0x28, +0x30, +0x38 | u64 EAs of U, nodes, T, points |
| U | +0x40 | Default center |
| U | +0x50 | Matrix of this frame |
| U | +0x90 | Bone matrices |

State T:

| Offset | Meaning |
|---|---|
| +0x00 | Node base EA |
| +0x04, +0x08, +0x0C | Head index, ring capacity, live count. Capacity 0 halts |
| +0x10 | u8 hold |
| +0x18 | Matrix of the previous frame |
| +0x58 | Previous matrix is valid. Set from +0xB8 at the end |
| +0x5C, +0x60 | Time accumulator, time offset |
| +0x64, +0x68 | k held-back nodes (at most 20) and their EAs |
| +0xC8, +0xCC, +0xDC | n points per node (at most 4), bone index per point, position per point |
| +0x14C, +0x154 | Pointers to C and points. Relocated in the job, restored before the PUT |
| +0x150 | Use the default center |
| +0x158 | Vertex count |
| +0x15C, +0x160 | Current v, total length |
| +0x168 | u8, a node was emitted |

Node, 24 bytes: time left, v, flags (1 alive, 2 held, 8 start of a gap), distance from the head, next EA, previous EA.

### Step

1. Relocate the node pointers, the held-back list, C and the points to LS.
2. accumulator += dt. period = div(1, rate).
3. If the accumulator reaches the period: subtract the period until it is smaller again. If neither stop nor hold is set, run catch-up and emit **one** group with fr = dt − T+0x60. Then clear T+0x60 and T+0x64.
4. Vertex count = 0.
5. If nodes are alive: unless hold, write the current points into the head node. With hold or stop, set head flag 2. Then run decay.
6. If C+0x1E4 > 0 and v < 0: add the life to v and to the v of every live node.
7. Bounds: walk from the head to the oldest node. Sum the distances between the first points into node +0xC and T+0x160. Half extents = (max − min) × 0.5. Center = half + min.
8. T+0x58 = T+0xB8. The previous matrix becomes the current one.
9. Undo the relocation. Of the held-back list, only the original k entries are restored.
10. PUT T (0x170), points, nodes, U (0x20) with the job tag. There is no tag wait in the job.

**Point.** Position × (bone × matrix), then a divide by w through div(1, w). Each element of the product is fma(b3,m3, fma(b2,m2, fma(b0,m0, b1·m1))).

**Emit.** Take the next ring node. If the old head is alive, N in-between nodes follow and s = div(1, N+1). Otherwise there are none and fr = 0. With an old head: fr = s·fr, life = the head's time left, step = s·(new − old points). Node times are fma(fr, j, life), at least 3727C5AC. v moves by −fr / period per node. The gap flag of the final head is cleared.

**Catch-up.** Only if T+0x64 > 0, the previous matrix is valid and no held node has flag 2. The movement of the emitter is spread over the held nodes in k+1 equal parts. The curve around each one is then recomputed.

**Decay.** Skipped if exactly one node is alive. From the oldest node: subtract dt, clear dead nodes and lower the live count. The head keeps the full life unless it is held. Each live node adds max(n, 2) to the vertex count.

**Curve**, for the in-between nodes of four consecutive nodes p0–p3 (without p0 or p1: a straight line):

- l1 = |p1 − p0|. Directions of p2 − p1 and p3 − p2 are zero if the length is below 38D1B717.
- t1 = p1 + l1 · dir(p2 − p1). t2 = t1 + l1 · dir(p3 − p2).
- A cubic Hermite curve through p1 and t1, then a lerp from p1 by l2 / l1.
- A missing outer point is extrapolated as a + (a − b).

**Quirk:** a dead in-between node that comes back to life adds n to the vertex count, not max(n, 2).

## Pose data

BE9F0B01 and 9FDE3AD8 share this layout. **Verified.**

Pose header H, 0x30 bytes:

| Offset | Meaning |
|---|---|
| +0x04, +0x08 | n joints, m floats |
| +0x0C, +0x10 | First and last used joint, inclusive |
| +0x14 | u16 flags: 1 additive or weighted, 2 valid |
| +0x18 | Weight |
| +0x1C, +0x20, +0x24 | EAs of the flag bytes, transforms, floats |

A transform has 40 bytes: position (3), quaternion xyzw (4), scale (3). A flag byte with bit 0 set means the joint is present. A float with C47A0000 (−1000) is not set.

"Clear" means: first = n, last = 0, all flag bytes 0, valid bit off.

**Slerp**, used by both jobs:

1. d = dot4(a, b). If d < B8D1B717, negate d and b.
2. If 1 − d > 38D1B717: weights sin(g·(1−w))/sin(g) and sin(w·g)/sin(g) with g = acos(d). Otherwise 1 − w and w.
3. Clamp only the w component to −1 … 1.

## BE9F0B01, combine poses

**Verified**, whole job. Models: `blend.rs`, `trs.rs`.

Node N, 0x30 bytes: +0x08 mode bits, +0x0C weight w, +0x10 EA of a, +0x14 EA of b (0 = none), +0x20 EA of out.

Inputs: N, then for b (if present) header, flags, transforms, floats, then the same four for a, then the header of out. The EA of N is the user word at descriptor +0x34 + 8r, with r = 10 with b and 6 without. **N+0x14 decides, not the input count of the descriptor.**

If a and out have the same EA, the job copies a's data into the output buffer and uses out as a. Otherwise it clears the flag bytes and sets all floats to −1000. Transforms that are never written keep undefined buffer bytes.

### Modes

The lowest set bit of N+8 & 0x7F decides. Afterward the job sets bit 0x1000.

| Mode | Joints | Floats |
|---|---|---|
| 1 copy | a | a, set ones only |
| 2 overlay | b, else a | b if valid, else a |
| 4 blend | lerp and slerp by w | Mixed by w. If one is unset, the other |
| 8 add | a + weighted b | a + weight(b) · b. If b is unset, a |
| 0x10 add, swapped | As 8 with a and b swapped | same |
| 0x20 weighted blend | Weight a and b each, then as 4 | As 4 |
| 0x40 weighted combine | Weight each, then add | **See the quirk below** |

- **Weighting** a transform by k: position × k. Scale (s − 1)·k + 1. The rotation angle × k, by acos and sin. Angles above π/2 use the other half. An angle at or below 3A83126E gives the identity.
- **Add**: positions add, scales multiply, quaternions multiply as a · b.
- **A joint present in one pose only** is taken from it. Modes 8 and 0x10 take it only from the base pose.
- Modes 4 and 0x20: w < 3A83126E copies a, w > 3F7FBE76 copies b.
- Modes 8 and 0x10 copy the base pose if the added pose is invalid or its weight is below 38D1B717.

### Header of the result

- The new range is (min of both first, max of both last), the scanned range. If out was already valid, it is merged with the old range.
- If no joint was written, out is cleared. Modes 8 and 0x10 copy the base pose instead.
- Flags: mode 4 sets valid and clears bit 1. Modes 8 and 0x10 do the same. Modes 0x20 and 0x40 set both and weight = 1.0. Mode 2 keeps bit 1 only if both poses have it.

### Quirks

1. **Mode 0x40 mixes the floats of *out* with those of *a*.** The factors are (1 − w)·weight(out) and w·weight(a). weight(out) was just set to 1.0 if any joint was written. The floats of b are never read.
2. Mode 4 returns at once if neither pose is valid. Mode 0x20 has no such check.
3. In modes 0x20 and 0x40 a joint missing in both poses clears its flag byte. In the other modes the byte stays.

### Output

PUT flags a16(n), transforms a16(40n), floats a16(4m), header of out (0x30), then **PUTF** N (0x30). A PUT of size 0 is also issued. The job halts if an address is not 16-byte aligned or a size exceeds 0x4000.

## 9FDE3AD8, clip to pose

**Verified**, whole job. Models: `pose.rs`, `trs.rs`.

### Input list

J (0x20), clip unless J+8 has bit 2, P (0xB0), A (0x30), then as needed: joint tracks (108 × nj) and joint map if nj ≠ 0, curve tracks (20 × nc) and curve map if nc ≠ 0, then pose header, flags, transforms, floats, and root block X (0x70) if P+0xA0 ≠ 0. User words: the clip EA (with a clip only), then the EA of P.

| Block | Offset | Meaning |
|---|---|---|
| J | +0x00, +0x04 | Time, length of one frame |
| J | +0x08 | Flags: 1 skip vector blocks, 2 no clip, 4 curve zero is 100 instead of 55 |
| J | +0x0C | Bytes of clip that were loaded |
| P | +0x00 | Sample time |
| P | +0x04 | Event bits. The job always sets 0x400 |
| P | +0x08, +0x09 | u8 nj, u8 nc |
| P | +0x0C | Seven slots of 16 bytes: x, y, time, z |
| P | +0x7C … +0x90 | EAs: A, joint tracks, curve tracks, joint map, curve map, pose header |
| P | +0x94 | Read position in the clip. An EA again after the job |
| P | +0xA0 | EA of X |

### Clip

A clip is a list of records. Each starts with 12 bytes: float time, u16 number of track keys, u8 event bits, u8 number of curve keys, one unused word.

The loop stops if the record time is above J's time, if the curve count is 0xFF, or if the next keys start beyond J+0xC. P+0x94 then points at the record where it stopped. The parts of a record come in this order:

1. **Event bit 1**: 36 bytes. The first 8 words go to A, then A+0x20 = time, A+0x24 = last word, A+0x28 |= 3.
2. **Event bit 2**: a mask word, then 12 bytes per set bit 0–6. Bit k writes slot k of P and sets P+4 bit 64, 1, 2, 4, 8, 16, 32 for k = 0 … 6. With J flag 1 the data is skipped.
3. **Track keys**, then align to 4.
4. **Curve keys**, 4 bytes each: index, duration in frames, v0, v1. Value = (byte − zero) · 3C23D70A.

### Track key

Two bytes: header h and track index. If h = 0, an aligned u16 mask follows, and then **scale, position, quaternion** in this order. Otherwise the low two bits of h give the kind, and the upper bits are translated:

| Kind | Header bits → mask bits |
|---|---|
| 1 scale | 4 → 0x10, 8 → 0x20, 16 → 0x40, 32 → 0x80, 64 → 0x100 |
| 2 quaternion | 4 → 0x200, 8 → 0x400, 16 → 0x800 |
| 3 position | 4 → 1, 8 → 2, 16 → 4, 32 → 8, 64 → 0x2000 |

| Kind | A present | B present | Duration byte follows | Format |
|---|---|---|---|---|
| Position | 1 | 2 | 4 | 0x2000: s8 · 3B008080. Else 8: s16 · 39A00140. Else floats |
| Scale | 0x10 | 0x20 | 0x40 | 0x100: A is 1.0 with no data. 0x80: s16 · 38800200. Else floats |
| Quaternion | 0x200 | 0x400 | 0x800 | s16 · 38000100 |

If A is missing and the track had a B, the old B becomes A. The start time is the record time. The end is start + byte · frame, or start + one frame without a duration byte. s16 data is aligned to 2, floats to 4.

Joint track, 108 bytes: position A and B (+0, +0xC), its times (+0x18), quaternion A and B (+0x20, +0x30), its times (+0x40), scale A and B (+0x48, +0x54), its times (+0x60), flags (+0x68: 1 used, 2 position B, 4 scale B, 8 quaternion B). Curve track, 20 bytes: v0, v1, start, end, flags.

### Sampling

- With no B, the value is A. Otherwise k = div(t − start, end − start). If the span is not positive or k ≥ 1, the value is B.
- **Vectors use fa(fm(B − A, k), A), two roundings.** Curves use one fused step. Quaternions use slerp.
- Map entry 0xFF skips a track. Other entries give the joint or float index in the pose.
- The header gets the first and last joint written and the valid bit.

### Root block X

+0x08 factor, +0x0C u8 rotate, +0x10 joint, +0x14 current position, +0x20 last position, +0x2C current quaternion, +0x3C last quaternion, +0x4C and +0x58 results.

The job copies the joint into "current" (identity rotation if the joint is absent). Result 1 is the movement since the last call in the frame of the last quaternion, times the factor. Result 2 is a slerp by the factor from (dq.x, dq.y, dq.z, 1) to dq = conjugate(last) · current. dq is all zero if +0x0C is 0. Then current becomes last.

**Quirk:** the start of that slerp is not the identity. It keeps the xyz part of dq.

### Output

With a clip: A (0x30), joint tracks, curve tracks (also with size 0). Then X if present, flags, transforms, floats, pose header, and last **PUTF** P (0xB0). All pointers are EAs again by then. Halts as in BE9F0B01.

## 1ED5B24D, collision

**Verified**, whole job, except the cases under [Fallbacks](#fallbacks). Models: `col.rs` (frame), `col_a.rs` (triangle, sphere, capsule), `col_box.rs`, `col_hull.rs`.

### Inputs

Three inputs: header H, shapes, triangles.

| Block | Offset | Meaning |
|---|---|---|
| H | +0x00, +0x02 | u16 shape count, u16 triangle count |
| H | +0x04 | EA of the ring table |
| H | +0x08 | `far`, the largest distance that still gives a contact |
| H | +0x0C | Three words, copied to the result |
| Triangle, 52 bytes | +0x00 | Three vertices |
| Triangle | +0x24 | Flag masks: 0x02 two-sided. 0x04, 0x08, 0x10 vertex 0, 1, 2 closed. 0x20, 0x40, 0x80 edge 0, 1, 2 closed |
| Triangle | +0x28 | Mask |
| Triangle | +0x2C | Bit 0x10000: skip |
| Triangle | +0x30 | u16 id |
| Shape | +0x00, +0x04 | Type, mask |
| Shape | +0x08, +0x0C | User word, u16 id |

| Type | Shape | Size | Geometry |
|---|---|---|---|
| 0 | Sphere | 0x20 | Center +0x10, radius +0x1C |
| 1 | Capsule | 0x2C | Center +0x10, half axis +0x1C, radius +0x28 |
| 2 | Box | 0x5C | Half extents +0x10, 4×4 matrix +0x1C |
| 3 | Hull | 0x98 + data | 4×4 matrix +0x10, hull block +0x50 |

A pair is tested if the triangle has no skip bit and the masks share a bit. **Read:** after a hull the job advances only 0x98 bytes, although the hull data follows there. So a hull must be the last shape. Unknown types give no contacts and do not advance.

### Result

The result has a u16 count, two unused bytes, the three words of H, then 36 bytes per contact from +0x10: distance, normal (3), point (3), u16 shape id, u16 triangle id, shape user word. Contacts are in shape order, then triangle order. The padding up to the PUT size is undefined, so do not compare it.

Ring sequence, with size = (143 + 36 · count) & ~127:

1. GET 0x20 bytes from table + 32 · SPU number, tag 20: start, publish EA, limit, –, tail, tail EA, data EA.
2. end = start + size. The ring is full while start < tail ≤ end, or while end > 0x40000 and tail ≤ size. Then GET 4 bytes from the tail EA and check again.
3. If end > 0x40000: limit = start, start = 0, end = size.
4. PUT the result to data + start, in pieces of at most 0x4000 bytes, tag 7. **Wait for the tag.**
5. PUT 0x10 bytes {end, publish EA, limit, –} to the publish EA, tag 7. Wait.

The real descriptors have 4,096 bytes of scratch, which fits 113 contacts. The split into pieces therefore never happens with them.

### Triangle set-up

- n = unit(cross(v0 − v1, v0 − v2)), d = −dot(n, v0).
- For edge i, with q = n + v[i]: m[i] = unit(cross(q − v[i], q − v[i+1])), w[i] = −dot(q, m[i]). **q − v[i] is not exactly n.** The rounding is part of the result.
- Edge planes point outward. An "open" edge or vertex can give a contact normal that differs from n. A "closed" one keeps n, as if a neighbour continued the surface.

### Sphere

1. Signed distance s to the plane. None if |s| ≥ far + r. Behind a one-sided triangle: none. Two-sided: flip n.
2. Inside all edge planes: distance s − r, point on the plane.
3. Otherwise the edge with the largest distance. None if it exceeds r.
4. The projection on that edge selects the edge or one of its two vertices.
5. Closed vertex or edge: the distance along n to the sphere surface. Open: the true distance, with the normal toward the center.

### Capsule

The capsule gives up to two contacts. h is the axis component along n, made non-negative by flipping the axis. For a two-sided triangle, n is flipped toward the center first.

1. None if the plane or any edge plane is farther than far + r.
2. h > r/2, "steep": test the lower end. Otherwise "flat": clip the axis by the three edges and take both ends.
3. If an end lies outside, visit the affected edges. The variants are: closed or open edge, each with the axis parallel or not to a reference direction.
4. Edges mark vertices that need a test of their own. Closed vertex: a line along n through the capsule. Open vertex: the closest axis point.
5. A one-sided triangle drops the result if the first contact normal points away from n.

A later test replaces the result only if its distance is larger than the best so far.

### Box

1. Center distance minus the projected half extents. None if above far.
2. Three box face directions. **None as soon as two of them separate**, even within far.
3. Each closed edge: the 12 box edges cut by the edge plane, all cut points within 38D1B717 of the nearest one. Each open edge: the three cross products with the box axes.
4. If steps 2 and 3 gave nothing better: the box face nearest the triangle. A projection below 3D4CCCCC · (hx + hy + hz) counts as flat, so the face is a point, a segment or a quad. Clip it by the triangle and add triangle vertices that lie within the box face.

Quirks:

1. Step 2 always uses the *highest* vertex, even if the lowest one is the nearest.
2. The open-edge test does not store its new best distance. Later edges compare with the old one.
3. One-sided triangle with the box center behind it: step 4 gives nothing, steps 2 and 3 still count.

### Hull

Hull block at shape +0x50:

| Offset | Meaning |
|---|---|
| +0x00, +0x02, +0x04 | u16 counts: vertices, faces, edges |
| +0x08 | Six u16 start faces: −x, +x, −y, +y, −z, +z |
| +0x14, +0x20 | Box center, half extents |
| +0x34 | Vertices, 12 bytes each |
| +0x3C | Faces, 20 bytes: normal, w, u16 edge count, u16 first edge |
| +0x40 | Edges, 20 bytes: outward plane inside the face, w, u16 vertex, u16 neighbour face |
| +0x2C, +0x30, +0x38, +0x44 | Not used by the job |

Pointers are relocated: LS address = pointer − [+0x34] + shape + 0x98.

The job moves the triangle into hull space with a cofactor inverse and a divide by w. `tolerance` is 3DCCCCCC times the length of the half extents.

1. **Triangle plane, both sides.** Climb from a start face to the face that looks most against n. Its lowest vertex gives the distance. Above far: no contact.
2. **Hull faces.** Climb to the face with the largest minimum over the three triangle vertices. If one vertex is lowest by more than the tolerance, test that vertex against the face outline. Otherwise clip the edge of the two lowest vertices by the outline, for one or two contacts. Closed vertices are only marked. Closed edges are left to step 3.
3. **Each edge.** Closed: cut the hull with the plane through the edge along n, once in each direction, for up to two contacts. Open: test against the edges of one hull face.
4. **Marked vertices**, only if step 3 found nothing: a ray along n in both directions.
5. **Nothing better than step 1:** a patch of up to four points from the hull face of step 1. Points outside the triangle move to its edges.

A one-sided triangle that is hit from behind ends with 0 contacts.

Every climb takes the first strictly better neighbour in edge order and then restarts from that face. **The start face and the edge order decide ties, so keep both.**

Quirks:

1. The patch drops a point whose projection lies beyond a triangle corner. The corner is not used in its place.
2. In step 2, the closest point of a lone vertex and of a parallel edge uses the *position* in the face outline as a *global vertex number*. The result is therefore often geometrically wrong. The case of an edge that misses the face uses the correct vertices.
3. If the violated outline edge is the last one, the "inside" result replaces the "outside" result.
4. An edge parallel to an outline edge at distance exactly 0 counts as outside.
5. The test against the last outline edge adds in the order x, y, z. All others start with y.
6. In step 3 the cut plane has a unit normal but a w that is not scaled.
7. In step 4, if the second ray misses, the result of the first is dropped too.
8. The point of an edge that misses the face is not transformed by the hull matrix. It lies on the segment in hull space.

## Fallbacks

These are the branches that should run the lifted job.

| Job | Condition | Why | Action |
|---|---|---|---|
| 1ED5B24D | Hull step 2, parallel edges outside the face, and the two closest points are at least `tolerance` apart (squared distance against `tolerance`) | **The original leaves the normal uninitialised.** It writes the normal over the point. No correct answer exists | Drop the result *before* any PUT or ring access, then run the lifted job |
| 1ED5B24D | Shape type above 3, or a hull that is not the last shape | Read only | Run the lifted job |
| all | The rewrite would halt, or an input size does not fit the counts | The lifted job crashes or reads stale memory | Run the lifted job, or assert |

The hull case came up in 5,273 synthetic jobs, mostly from a generator that aims for parallel edges. It did not occur in the 6 real descriptors.

These blocks of 1ED5B24D were modelled, but **no test ever entered them**. Log or fall back if one is reached:

| LS | Case |
|---|---|
| 0x44BC | Open hull edge whose walk uses up its step limit |
| 0x60C8 | Capsule almost parallel to a closed edge, second point clamped |
| 0xDDE8 | Hull face with 0 edges |
| 0xE310 | Triangle corner exactly on the hull outline point |
| 0xE420 | Parallel edges with different end distances |

## Evidence

### Method

The oracle is the lifted `spu_recomp.c` of each job, compiled outside the port with a stub for DMA and mailbox. The models are separate Rust. Each run compares the DMA log (order, addresses, sizes, tags) and the bytes of the output. No game binary was started.

"Both float modes" means the default CPU mode and the truncation mode of `SPU_FLOAT_RZ`. Every row covers both. For 1ED5B24D only the defined bytes of the result are compared.

| Job | Synthetic jobs equal | Real runs equal | Differences | Planted faults caught |
|---|---|---|---|---|
| FD5B897D | 48,000, including runs of 52340253 | 76, plus 44 with repaired buffers | 0 | 13 of 13 |
| 4928F3BB | 47,998 | 632 | 0 | 10 of 10 |
| BE9F0B01 | 64,000 | 176 | 0 | 13 of 13 |
| 9FDE3AD8 | 50,000 | 116 | 0 synthetic, **10 real, see below** | 9 of 9 |
| 1ED5B24D | 981,073 | 12 (6 of 6 descriptors) | 0 | 27 of 27 |

Synthetic jobs where the lifted job halts count as equal if the model halts too: 74 in 4928F3BB, 172 in BE9F0B01, 144 in 9FDE3AD8. Two jobs of 4928F3BB did not end, because their node list was endless.

### What the real data covers

The source is the two memory dumps in `run/crash1`. A dump can hold a descriptor whose buffers were already reused.

- **FD5B897D:** 19 descriptor instances, 28 real draws, no real texture list. One stale descriptor (0x13CFA580) makes the model stop with an error.
- **4928F3BB:** all real jobs have N = 0. Curves and catch-up are covered by synthetic jobs only.
- **BE9F0B01:** 88 of 108 descriptors could be compared. None uses mode 0x20 or 0x40.
- **9FDE3AD8:** only **one** real descriptor is consistent in itself, and it matches. The 10 differences are all on descriptors whose sizes do not fit their counts, so the two sides read different leftover memory. The 35 captures that the older documents mention were not found as input data.
- **1ED5B24D:** three distinct jobs, each in both dumps. Each has one hull against 1 or 2 triangles. They give 3, 0 and 3 contacts. Spheres, capsules and boxes have no real sample.

### Shape tests of 1ED5B24D

| Shape | Shape and triangle tests | With 1 / 2 / 3 / 4 or more contacts |
|---|---|---|
| Sphere | 387,506 | 138,937 / – / – / – |
| Capsule | 465,179 | 200,254 / 39,100 / – / – |
| Box | 329,898 | Up to 7 contacts seen |
| Hull | 426,920 | 102,293 / 42,972 / 18,113 / 8,850 |

The runs include 99,368 waits for a full ring and jobs with up to 1,139 contacts, where the output is split. 19,227 generated jobs were not compared: 5,273 undefined hull cases, and the rest from a generator that skipped unsuitable hulls.

### Blocks of the lifted job that the synthetic runs entered

| Job | Entered | Not entered |
|---|---|---|
| 4928F3BB | 179 of 210 | Not analysed one by one |
| BE9F0B01 | 148 of 169 | Not analysed one by one |
| 9FDE3AD8 | 155 of 160 | Stop stubs |
| 1ED5B24D | 532 of 547 | The five blocks above, an unused reserve function (0x10A48), stop stubs and data labels |

FD5B897D was not measured.

### Files and commands

Everything is in `run/spurs_final5_scratch/`, which git ignores. **Copy the models before that folder is cleaned.** Run these from there:

```sh
sh build.sh                         # compiles the lifted jobs once
sh rc.sh col                        # builds bin/col, same for rsxab, trailsim, blend, pose
bin/rsxab synth B 11 4000 0         # seed, count, float mode 0 or 1
bin/trailsim synth 11 6000 0
bin/blend synth 11 8000 1
bin/pose synth 11 5000 1
bin/col real x g                    # dump g or b
sh colrun.sh NEWDIR 1001            # all sets of 1ED5B24D, both modes, 55 s
sh colfaults.sh NEWDIR              # its 27 planted faults, 52 s
```

`ONE=1` in front of `bin/col` reduces a job to one pair and prints a trace on a difference.

## Not covered

- The undefined hull case and the five blocks under [Fallbacks](#fallbacks).
- Jobs that run at the same time. Each job ran alone, with a simulated PPU or ring reader.
- Real hardware. The oracle is the recompiler, not an SPU.
- Speed. The models are written for exactness and were not measured.
- The other 12 of the 17 real jobs. Their evidence is in the earlier documents and in the `shattered_spurs` tests. It was not checked again here. The older document leaves module type 6 of 16900ED7 open.

## Inferred

- All names, and the purpose of flags and constants. The effect of each flag is verified.
- "Closed" and "open" edges: that a neighbour triangle continues the surface.
- "Hold", "stop" and "held-back nodes" of the trail, and "root block" of the pose job.
- The meaning of the seven vector slots in P of 9FDE3AD8.

## Tests that a rewrite needs

| Job | Required |
|---|---|
| FD5B897D | Synthetic jobs with 1, 2, 3 and more records, both texture list cases, small command blocks. Run 52340253 again after sharing code |
| 4928F3BB | N from 0 to 4, wrap of the ring, stop and hold, held-back nodes |
| BE9F0B01 | Every mode, a = out, no b, invalid poses, w at both thresholds |
| 9FDE3AD8 | Every key format, keys of unused tracks, no clip, root block |
| 1ED5B24D | All generators of `colrun.sh`, at least 100,000 hull jobs per float mode. The two exact-tie rules first showed up after 23,000 and 33,000 jobs |

Rebuild the planted faults too. A test that does not catch them is too weak.

In the port, compare each rewrite with the lifted job on a **copy** of its memory before switching it on. For 9FDE3AD8, save about 100 real descriptors with their inputs first.

## Implementation order

| Order | Job | Why |
|---|---|---|
| 1 | FD5B897D | Reuses the finished 52340253 module |
| 2 | 4928F3BB | Visual only. Best real test base |
| 3 | BE9F0B01 | Shares its maths with order 4. 88 real descriptors |
| 4 | 9FDE3AD8 | Needs new real captures before it is switched on |
| 5 | 1ED5B24D | Largest, changes physics, needs the fallback |

None of the five had a sampler hit in the 24 gameplay captures. **The gain is independence from lifted code, not speed.**

## Corrections to other documents

| Document | Says | Should be |
|---|---|---|
| [wave3_spurs_remaining.md](wave3_spurs_remaining.md) | The 52-byte records of 1ED5B24D are pair records | They are triangles |
| same | 1ED5B24D: 6 of 6 real descriptors, almost all without contacts | Two of the three distinct jobs give 3 contacts |
| same | 1ED5B24D: a support function walks from vertex to neighbour | It climbs from face to face |
| same | 4928F3BB, layout only | The last input is U. Inputs 2 and 3 are nodes and points |
| same | FD5B897D, draw path read | Verified. P, the record and the material rules are above |
| same | 92 descriptors of BE9F0B01, 122 of 9FDE3AD8 | 108 and 138 with a wider search |
| same, and [wave3_spurs_jobs.md](wave3_spurs_jobs.md) | 35 saved captures of 9FDE3AD8 can serve as tests | No input data was found |
