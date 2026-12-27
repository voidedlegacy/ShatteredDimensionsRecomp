# Wave 3 · Sony MultiStream audio and AudioMgr rewrite spec

**Start with Step 3A: replace 0x00094768, 0x000947E0, 0x00073218 and 0x000738B8 in Rust.** They build the gain matrices, pan to the speakers and read the curves. They need no operating system, no SPU and no engine object beyond guest memory. Step 3B then moves the output device, and only after that the AudioMgr functions.

| Step | Functions | Nature |
|---|---|---|
| 3A | 45 | Gain, pan, pitch, fades, curves, indices. No system call. One optional guest call in SpeakerPan, guest `powf` or sine in three others |
| 3B | 10, plus 7 cellAudio imports | AudioMgr start, mixer loop, shutdown, and the MultiStream functions that drive the block ring |
| Stay behind the SPU boundary | Mixer SPU image, DSP plugin at 0x00650100, cellMS stream state | See [DSP and CRI boundary](#dsp-and-cri-boundary) |
| Stay behind the CRI boundary | Movie decoder and its audio thread | It feeds an ordinary MultiStream stream |

All functions are in the EBOOT. Seven rules that are easy to break:

1. The game registers **no notify event queue**. It paces itself by polling the read index. If the index stops, the mixer thread never ends and shutdown hangs.
2. The mixer writes **two blocks per round**, and the first slot is always block 0, whatever the read index says.
3. All cellAudio results are ignored. A backend that reports an error leaves AudioMgr with garbage from the stack. **Succeed and stay silent instead.**
4. Output 3 (LFE) is always 0 for panned sounds. Only streams with 6 or 8 channels and movies can fill it.
5. `powf` and the sine are guest code. Do not swap in the host's: the last bit is not guaranteed to match.
6. Setters raise a u16 revision only if the value differs. A NaN always differs.
7. Two original bugs are part of the behavior: the [envelopes](#envelopes) never ramp as intended, and the pitch envelope can write to the volume target.

## Conventions

- Addresses are guest addresses. All multibyte values are big-endian. Intervals are half-open. Offsets are from the object in r3 unless said otherwise.
- `low32(x)` is the low 32 bits. Integer fields wrap at their size. A pointer of 0 is "none", −1 is FFFFFFFF.
- `f32(x)` rounds a double to single precision. Every `+ − · /` on fields is one such rounding, in the order written, left to right.
- `fma(a,c,b)` is a·c+b, fused in double precision and then rounded to single. `fms(a,c,b)` is a·c−b the same way.
- Hex floats without 0x are f32 bit patterns. FLT_MAX is 7F7FFFFF.
- **Comparisons are false on NaN.** "not (a < b)" is not the same as "a ≥ b". The steps use the form the code has.
- `sel(t, a, b)` is a if t ≥ 0, else b. A NaN t gives b.
- `clamp01(x)`: y = sel(1 − x, x, 1), result sel(x − 0, y, 0). NaN gives 0.
- `len2(v)` is fma(z,z, fma(x,x, y·y)).
- `invlen(d2)`: e = 1/sqrt(d2) in **double**, not rounded. Then three times: a = f32(d2·e), h = f32(0.5·e), r = −fms(a,e,1), e = fma(r,h,e). The recompiler computes the first e exactly. A real PPU starts from an estimate, see [Evidence](#evidence).
- `db(x)`: x ≤ −100 gives 0, else guest `powf`(2, x·3DCCCCCD). So +10 doubles and −10 halves.
- `bump(rev, value, v)`: if the f32 at value equals v, do nothing. Otherwise write v and add 1 to the u16 at rev.

Evidence labels: **verified** means read from the code and matched by a test run. **Inferred** means the access is certain and the meaning is proposed. **All names in the 3A tables are proposed.** The catalog has no names for these functions.

### Registers

All 107 direct call sites of the 3A functions were scanned. None reads a volatile register after the call, except the declared result. Rust does not have to reproduce scratch registers.

Compare in tests:

- r1, r2, r13 to r31, f14 to f31, CR2 to CR4 and the return address.
- The declared result, r3 or f1.
- All guest memory except the stack.
- For 3B, the ordered list of outgoing calls and system calls with their arguments.

Integer arguments can carry garbage in the upper half. Use low32. The exception is the speaker count of SpeakerPan, which must be a clean u32. The tests never passed garbage there.

Float arguments also use up an integer slot. `(p, f1, q, f2, out1, out2)` has q in r5 and the outputs in r7 and r8.

## Data

### AudioMgr, static object at 0x0075D260

| Offset | Type | Meaning |
|---|---|---|
| 0x000 | ptr | vtable: 0x005E5518 in the base class, 0x005E5330 after construction |
| 0x004 | u32 | Output channel count: ConfigureSysUtilEx(15) & 15 |
| 0x008 | block | Master volume: u16 revision, +4 master, +8 used by cues with flag 0x200, +0xC used by the others |
| 0x018 | block | Master pitch, same shape |
| 0x034 | f32 | Time accumulator |
| 0x038, 0x03C | ptr, u32 | Cue hash: buckets, bucket count |
| 0x054 | u32 | Listener count |
| 0x058 | u8 | A listener moved |
| 0x05C | 4 × 0x40 | Listener matrices. The position of listener i is at 0x8C + 0x40·i |
| 0x15C | 4 × f32 | Listener speed |
| 0x16C | 4 × vec3 | Previous listener positions |
| 0x19C | 4 × vec3 | Listener velocities |
| 0x330 | 4 × 7 × vec3 | Speaker directions per listener, 0x54 bytes each |
| 0x480 | object | Stream parsing thread |
| 0x4E4 | 4 × 0x14 | Listener environments: u16 revision, +4 ID |
| 0x740 | u8 | Speaker directions are out of date |
| 0x754 | array | Active cues in order: count at 0x758, data at 0x768 |
| 0x770 | lwmutex | |
| **0x788** | u32 | cellAudio port number |
| **0x78C** | u32 | Mixer rounds since start |
| **0x790** | object | Mixer thread object, vtable 0x005E5530. Its method in slot +0x8 is the loop |
| 0x798 | u8 | Stop flag |
| 0x799 | u8 | Running flag |
| 0x7A0 | char[64] | "AudioMgr Thread", the last byte is always 0 |
| 0x7E0 | u64 | Thread ID. FFFFFFFF means none |
| 0x7E8 | ptr | MultiStream memory |
| 0x7F0 | table | Wave banks |

The seven speakers are (−s,0,s), (s,0,s), (0,0,1), (−s,0,−s), (s,0,−s), (−1,0,0) and (1,0,0) with s = 3F34FDF4, rotated by the listener. 0x00072C58 rebuilds them. The order is left, right, center, rear left, rear right, side left, side right. There is no LFE.

### Cue

| Offset | Type | Meaning |
|---|---|---|
| 0x000 | u32 | Flags, see below |
| 0x004 | u32 | State: 4 fades in, 8 fades out, 0xC00 inaudible |
| 0x010, 0x014 | u32, ptr | Stream count, array of stream pointers |
| 0x01C | ptr | Next cue in the hash bucket |
| 0x024 | ptr | Owner. Its direction is at +0x40 |
| 0x038, 0x068, 0x074 | vec3 | Position, previous position, velocity |
| 0x08C | u16 | Volume revision. Factors 0x90, 0x94, 0x98, 0x9C, 0xA4, 0xA8 |
| 0x0CE | u16 | Wet revision. Wet level at 0xE0 |
| 0x0E8 | u16 | Pitch revision. Octaves 0xEC, 0xF0, 0xF4. Doppler 0xF8 |
| 0x0FC, 0x100, 0x104 | u32, f32, f32 | Fade type, start, end |
| 0x10C, 0x118 | u32 | Cue ID, category ID |
| 0x11C, 0x120 | ptr | Sound settings (doppler factor at +0x34), category owner (category at +0x58) |
| 0x150 | f32 | Cue time |
| 0x158, 0x178 | envelope | Volume envelope, pitch envelope |
| 0x198 | u32 | Listener index, −1 for none |
| 0x1B8, 0x1BC, 0x1C0 | ptr | Variable lists: volume in dB, pitch in octaves, other |
| 0x1DC | f32 | Speed along the owner's direction |
| 0x1E0 | ptr | Override object. Its category is at +8 |

Flags used here: 0x2 velocity changed, 0x40, 0x80 and 0x100 variable lists changed, 0x200 not affected by SetAllVolume, 0x200000 absolute velocity, 0x400000 velocity along the owner, 0x01000000 silent.

### Stream

| Offset | Type | Meaning |
|---|---|---|
| 0x004 | u32 | State |
| 0x00C, 0x010 | u32, ptr | Flags, asset |
| 0x01C to 0x026 | u16 | Volume revisions already seen: master 0x1C, own 0x1E, wet 0x20, cue 0x22, category 0x26 |
| 0x028 to 0x02E | u16 | Pitch revisions already seen: own 0x28, cue 0x2A, category 0x2C, master 0x2E |
| 0x034, 0x038, 0x03C | f32 | Dry gain, wet gain, frequency in Hz |
| 0x040 | ptr | Cue |
| 0x080, 0x084, 0x088 | ptr, ptr, u32 | Sync table, region object, region index |
| 0x090 | block | Own volume: u16 revision, factors 0x94, 0x98, 0x9C, 0xA0, 0xA4 |
| 0x0B0 | block | Own pitch: u16 revision, octaves 0xB4, 0xB8, 0xBC |
| 0x0C0, 0x0C4 | u32 | Last play position, last buffer address |
| 0x0C8, 0x0CC | u32 | MultiStream handle, wet slot or −1 |

A revision of FFFF in 0x1E or 0x28 marks a stream that was never computed.

### Small records

| Record | Fields |
|---|---|
| Curve | +0x0 flags, +0x4 point count, +0x18 f32 cutoff, +0x1C xs, +0x20 ys |
| Variable | +0x0 ID, +0x4 value, +0x8 result, +0xC cursor, +0x14 curve, +0x18 next |
| Envelope | +0x0 u8 active, +0x4 target, +0x8 start, +0xC end, +0x10 count, +0x14 cursor, +0x18 xs, +0x1C ys |
| Category | +0x28 parent, +0x40 u16 volume cache revision, +0x42 u16 own revision, +0x48 factor, +0x4C and +0x54 own factors, +0x50 and +0x58 products up the tree, +0x64 u16 pitch cache revision, +0x66 u16 own revision, +0x68 octaves, +0x6C sum, +0x70 flags |
| Portal node, 0x2C bytes | +0x0 position, +0x18 flags (1 visited, 0x10000 open), +0x1C distance, +0x20 gain, +0x24 parent, +0x28 first edge |
| Portal edge | +0x0 node, +0x4 cost, +0xC next |

## Step 3A · Gain and pan

| Address, end | Name | Called by | In | Out |
|---|---|---|---|---|
| 0x00094768, 0x000947E0 | DryMatrixDiagonal | 0x00095E70 | r3 f32[64], r4 channels, f1 gain | none |
| 0x000947E0, 0x00094860 | WetVectorFill | 0x00095E70 | r3 f32[8], r4 channels, f1 gain | none |
| 0x00073218, 0x000734EC | SpeakerPan | 0x00078828, 0x00084C10 | r3 AudioMgr, r4 f32[7] out, r5 position, r6 listener, r7 channels | none |
| 0x000738B8, 0x00073AA0 | CurveEvaluate | 0x00073AA0, 0x0007A0D4, 0x0007E3B8 | r4 curve, r5 cursor, f1 x | f1 |
| 0x00073848, 0x000738B8 | BlendPaths | 0x00073AA0 | r3 A, f1 gain A, r5 B, f2 gain B, r7 position out, r8 gain out | none |
| 0x000720C0, 0x00072240 | NearestPortal | 0x00073AA0 | r4 position, r5 room, r6 list, r7 distance out, r8 position out, r9 gain out | r3 found |
| 0x00081AA4, 0x00081C9C | PortalDistances | 0x00072968 | r3 graph, r4 position | none |
| 0x00071F50, 0x00071FB0 | FindListenerEnvironment | 0x000929E0, 0x00092FF8 | r3 AudioMgr, r4 out, r5 ID, r6 u16 revision | r3 changed |
| 0x0007E868, 0x0007E920 | CueAudibleGain | 0x000BB360 | r3 cue | f1 |
| 0x0008A7C0, 0x0008AAD8 | StreamGain | 0x00095E70 | r3 stream | r3 changed |
| 0x003E5130, 0x003E519C | CategoryVolume | 0x0008A7C0 | r3 category | r3 = category + 0x40 |

**DryMatrixDiagonal** writes the gain to a matrix with 8 columns and leaves everything else alone: 1 channel → entries 0 and 1, 2 → 0 and 9, 6 → 0, 9 … 45, 8 → 0, 9 … 63. Any other count writes nothing.

**WetVectorFill** writes the gain to the first 2, 2, 6 or 8 entries for 1, 2, 6 or 8 channels. Any other count writes nothing.

**SpeakerPan:**

1. Listener −1: return. If the byte at +0x740 is not 0, call 0x00072C58 with r3. That function can change listener data, so read it afterwards.
2. d = position − listener position. If not (|d.x| > 0.01) and not (|d.z| > 0.01), with 0.01 = 3C23D70A, write 1.0 to the first n outputs and return. The height is ignored.
3. n̂ = d · invlen(len2(d)). For i below max(n, 5): g = clamp01(fma(n̂.z, S.z, fma(n̂.x, S.x, S.y·n̂.y))) with speaker S. Write g. top = sel(g − top, g, top), starting at 0.
4. Multiply all of them by f32(1/top). If no speaker faces the source, top is 0 and the results are NaN. The stereo case then turns them into 0.
5. n = 2: left = clamp01(fma(g2, 0.5, g0 + g3)), right = clamp01(fma(g2, 0.5, g1 + g4)). Zero outputs 2 to 6, then write left and right. n = 5: zero outputs 5 and 6.

**CurveEvaluate,** last = count − 1. `seg(i, j)`: t = (x − xs[i]) / (xs[j] − xs[i]), value fma(1 − t, ys[i], ys[j]·t).

1. Flag 0x10000000 set and not (x < cutoff): return −96, cursor untouched.
2. not (x > xs[0]): cursor 0, return ys[0]. NaN ends here.
3. not (x < xs[last]): cursor = last, return ys[last].
4. k = cursor, lo = max(k − 1, 0), hi = min(k + 1, last). x between xs[k] and xs[hi], both ends included: seg(k, hi), cursor untouched.
5. x between xs[lo] and xs[k]: cursor = lo, seg(lo, k).
6. Otherwise the first i with not (x ≥ xs[i+1]): cursor = i. Return ys[i] if x = xs[i] or xs[i+1] = xs[i], else seg(i, i+1).

Two points with the same x give 0/0 in step 4. The result then depends on the cursor, see the tests.

**BlendPaths:** t = gB/(gB + gA), u = 1 − t. Write the gain fma(gB, t, gA·u) first, then each coordinate fma(B, t, A·u). Two zero gains give NaN.

**NearestPortal:** room −1 returns 0 and writes nothing. Write FLT_MAX to the distance. The list has its count at +4 and an array at +0x14 of 8-byte rows with the node at +4.

1. For each node: stop at the first with node distance ≥ best. d = f32(sqrt(len2(position − node))) + node distance. If not (d ≥ best), take it and write d.
2. best ≥ FLT_MAX: return 0.
3. gain = 1, written. While the node has a parent: gain = gain · node gain, written, and go to the parent.
4. Write the position of the last node before the root. Return 1.

A chosen node without a parent makes the original read address 0. The game's graphs always give one (inferred). The Rust version may assert.

**PortalDistances** is Dijkstra's algorithm on the graph {+0x18 nodes, +0x24 count}. Node number `count` is the source.

1. Source: the position from r4, distance 0, parent 0, gain 1. All others: visited bit cleared, distance FLT_MAX, parent 0.
2. Each edge of the source gets a new cost: the distance to its node if that is open, else FLT_MAX.
3. From the current node, over its edges, skipping visited nodes: d = cost + current distance. If not (d ≥ node distance), store d and the parent.
4. Mark the current node visited. Next is the unvisited node with the smallest distance below FLT_MAX. On a tie the **first** in the array wins.

**FindListenerEnvironment:** the first of the four records whose ID matches is written to out, and r3 is 1 if its revision differs from r6. No match returns 0 and leaves out alone.

**CueAudibleGain:** 0 if flag 0x01000000 is set, if there is no stream array, or if state & 0xC00. If any stream has state & 0x1100 = 0, return the product 0x90 · 0x94 · 0x98 · 0x9C · 0xA4. Otherwise 0.

**CategoryVolume:** s = u16 sum of +0x42 over the category and its parents. If it differs from +0x40, store it, then +0x50 = product of +0x4C and +0x58 = product of +0x54. Products are formed from the root down: own · (parent · (… · 1)).

**StreamGain:**

1. No cue: return 0. Category = [cue+0x1E0]+8 if both exist, else [cue+0x120]+0x58 if it exists. With a category, run CategoryVolume.
2. If category flag 0x10000 is set, the stream state is neither 0x100 nor 0x1000, and not (old dry gain ≤ 3CA3D70A): set category flag 0x40000. This happens even if nothing else changes.
3. Compare the revisions of master, cue 0x8C, stream 0x90, cue 0xCE and category 0x40 with the stream's copies. If all are equal and the stream's copy at 0x1E is not FFFF, return 0.
4. own = 0xA4 · 0x9C · 0x98 · 0xA0 · 0x94 of the stream. c = 0x90 · 0xA8 · 0x94 · 0x9C · 0xA4 of the cue. g = own · c. With a category: g = (0x50 · 0x48 · 0x58) · g. Then g = (master+4 · (master+8 if cue flag 0x200, else master+0xC)) · g. All left to right.
5. Store the revisions. dry = clamp01(g · cue 0x98). w = cue 0xE0.
6. Not first, old dry = dry and old wet = **w**: return 0. The comparison uses w alone, not the product, so it seldom matches. Keep it.
7. Write dry, and wet = w · g without a clamp. Return 1.

## Step 3A · Time, pitch and fades

| Address, end | Name | Called by | In | Out |
|---|---|---|---|---|
| 0x0007CD98, 0x0007CF10 | CueDoppler | 0x0007DC00 | r3 cue | none |
| 0x0007CF10, 0x0007D048 | CueVelocity | 0x0007DC00 | r3 cue, f1 dt | none |
| 0x0007ECC8, 0x0007EDE4 | CueSetVelocity | 0x0006F690, 0x000BB184 | r3 cue, f1 f2 f3 vector, low byte of r7 relative | none |
| 0x0007D238, 0x0007D2D0 | CuePitchSum | 0x0007DC00 | r3 cue | none |
| 0x0007D2D0, 0x0007D3C0 | CueVolumeProduct | 0x0007DC00 | r3 cue | none |
| 0x0007D3C0, 0x0007D470 | EnvelopeEvaluate | 0x0007D470, 0x0007D500, 0x0007DC00 | r3 cue, r4 envelope | f1 |
| 0x0007D470, 0x0007D500 | EnvelopePitchStep | None. Same logic inline in 0x0007DC00 | r3 cue | none |
| 0x0007D500, 0x0007D598 | EnvelopeVolumeStep | None. Same logic inline in 0x0007DC00 | r3 cue | none |
| 0x00077768, 0x00077900 | CueFade | 0x00077900 | r3 cue, r4 gain out | r3 finished |
| 0x0008AAD8, 0x0008AD48 | StreamPitch | 0x00096168 | r3 stream, r4 sample rate | r3 changed |
| 0x003E519C, 0x003E51F8 | CategoryPitch | 0x0008AAD8 | r3 category | r3 = category + 0x64 |

**CueDoppler:** return if the listener is −1 or +0x1E0 is set. d = listener position − cue position, n̂ = d · invlen(len2(d)), v = listener velocity − cue velocity. s = −(n̂.y·v.y), then fma(−n̂.x, v.x, s), then fma(−n̂.z, v.z, s). s = s · 3B46980C · factor, where 3B46980C is 1/330 and factor is [cue+0x11C]+0x34. If s equals +0xF8 or is infinite or NaN, write nothing. Otherwise write it and raise the revision at +0xE8.

**CueVelocity:** return if flag 0x200000 or 0x2 is set, if neither 0x1 nor 0x1000 is set, or if dt = 0.

1. Flag 0x400000: velocity = owner direction · +0x1DC. No owner: return.
2. Otherwise velocity = (position − previous position) · f32(1/dt).
3. Copy the position to the previous position. If any component differs from the stored velocity, write all three and set flag 0x2.

**CueSetVelocity,** low byte of r7 not 0 (relative): no owner returns. speed = z if x = 0 and y = 0, else f32(sqrt(len2)). A lone z therefore keeps its sign. velocity = owner direction · speed, +0x1DC = speed, set flag 0x400000. Absolute: velocity = (x, y, z), set flag 0x200000. Set flag 0x2 if the stored velocity changed.

**CuePitchSum:** only if flag 0x100 is set. Sum of the results in list +0x1BC, from 0, in list order. bump(0xE8, 0xF0, sum), clear the flag. **CueVolumeProduct:** only if flag 0x80 is set. Product of db(result) over list +0x1B8, from 1. bump(0x8C, 0x94, product), clear the flag.

### Envelopes

0x0007C130 starts them with start = now and end = now + duration.

**EnvelopeEvaluate:** t = cue time − start. Advance the cursor while t > xs[cursor], and store it. Let i be the cursor: k = (t − xs[i]) / (xs[i+1] − xs[i]), value fma(ys[i+1], k, (1 − k)·ys[i]). Here t ≤ xs[i], so k is ≤ 0: the function extends the **next** segment backwards. A NaN t raises the cursor by 2.

**The step functions:**

1. If **not (end ≤ cue time)**, so while the envelope still runs: write the last ys value to the target and clear the active byte.
2. Otherwise bump the target with EnvelopeEvaluate.

An envelope therefore jumps to its last value on the first step and never ramps. That looks like a reversed comparison in the original (inferred). Keep it bit for bit.

EnvelopeVolumeStep uses revision 0x90 and value 0xA0 of its target. EnvelopePitchStep uses 0xB0 and 0xBC. In step 2 the pitch version takes the target of the **volume** envelope (cue+0x15C).

### CueFade

T = cue time, S = start, E = end, el = T − S, d = E − S.

1. T ≥ E or S = E: state 4 writes 1.0, state 8 writes 0.0, any other state writes nothing. Return 1.
2. State 4 is "in", everything else is "out".
3. Type 0: in db((1 − el/d) · −100), out db((el · −100)/d). Type 1: in el/d, out 1 − el/d. Type 2: a = (el · 3FC90FDB)/d, in guest sine, out guest cosine. Other types write nothing.
4. Return 0.

### StreamPitch

1. No cue: return 0. Find the category as in StreamGain and run CategoryPitch.
2. Compare the revisions of master pitch, cue 0xE8, stream 0xB0 and category 0x64 with the copies. All equal: return 0. Unlike StreamGain, a FFFF copy does not force the computation.
3. p = (0xB8 + 0xB4 + 0xBC of the stream) + (0xEC + 0xF0 + 0xF4 of the cue). With a category p = p + 0x6C. Then p = (master+4 + (master+8 or +0xC, by cue flag 0x200)) + p.
4. q = sel(1 − p, p, 1), then q = sel(p + 12, q, −12). The range is −12 to +1 octaves. NaN gives −12.
5. Store the revisions. rate = f32(r4). frequency = fma(rate, cue 0xF8, rate · `powf`(2, q)).
6. If it equals +0x3C and the copy at 0x28 was not FFFF, return 0. Otherwise write it and return 1.

**CategoryPitch** works like CategoryVolume: u16 sum of +0x66 against +0x64, then +0x6C = sum of +0x68 over the parents, formed from the root down.

## Step 3A · Variables and volume commands

| Address, end | Name | Called by | In | Out |
|---|---|---|---|---|
| 0x0007E4D8, 0x0007E568 | CueGetVariable | 0x000B9DE0 | r3 cue, r4 ID | f1 |
| 0x0007E3B8, 0x0007E4D8 | CueSetVariable | 0x00070A58, 0x000B9C8C | r3 cue, r4 ID, f1 value | none |
| 0x0006F5D0, 0x0006F620 | FindCue | 0x00017DD0, 0x0008EA88, the APIAudio functions from 0x000B8A3C on | r3 AudioMgr, r4 ID | r3 cue or 0 |
| 0x0006F4B4, 0x0006F5D0 | SetAllVolume | 0x000719B8 | r3 AudioMgr, r4 → f32 | none |
| 0x0006F388, 0x0006F4B4 | SetCategoryVolume | 0x000719B8 | r3 AudioMgr, r4 → {u32 category, f32} | none |
| 0x000709E0, 0x00070A58 | SetCueVolume | 0x000719B8 | r3 AudioMgr, r4 → {+4 cue ID}, r5 → f32 | none |
| 0x00070968, 0x000709E0 | SetCuePitch | 0x000719B8 | r3 AudioMgr, r4 → {+4 cue ID}, r5 → f32 | none |
| 0x00087A04, 0x00087AD4 | PushVolumePitch | 0x00087AD4 | r4 source | none |
| 0x00089C94, 0x00089CB4 | StreamSet_98 | 0x00079D10 | r3 stream, f1 | none |
| 0x00089CB4, 0x00089CD4 | StreamSet_9C | 0x00079298, 0x0007B6E0 | r3 stream, f1 | none |
| 0x00089CD4, 0x00089CF4 | StreamSet_A0 | 0x0007D500, 0x0007DC00 | r3 stream, f1 | none |
| 0x00089CF4, 0x00089D14 | StreamSet_B4 | None | r3 stream, f1 | none |
| 0x00089D14, 0x00089D34 | StreamSet_B8 | 0x00079298, 0x0007B6E0 | r3 stream, f1 | none |
| 0x00089D34, 0x00089D54 | StreamSet_BC | 0x0007D470, 0x0007DC00 | r3 stream, f1 | none |

- **CueGetVariable:** the value (+4) of the first match in the lists 0x1B8, 0x1BC and 0x1C0. No match gives 0.0.
- **CueSetVariable:** for **every** match in the three lists: result = CurveEvaluate(curve, cursor at +0xC, value), then store the value. Set flag 0x80, 0x100 or 0x40 for the list. Flags are written once at the end.
- **FindCue:** bucket = low32(ID) mod count. Follow +0x1C until +0x10C matches.
- **SetAllVolume, SetCategoryVolume:** for each cue in the hash, skip it if flag 0x200 is set or +0x1E0 is not 0, and for the category version if +0x118 differs. bump(0x8C, 0x90, volume).
- **SetCueVolume, SetCuePitch:** bump(0x8C, 0x90) or bump(0xE8, 0xEC) on the cue, if it exists.
- **PushVolumePitch:** if the f32 at +0x20 differs from the last sent at +0x18, bump(0x8C, 0x90) on the objects at +0xC and +0x10, if present, and store it at +0x18. The same for +0x24, +0x14 and bump(0xE8, 0xEC).
- **StreamSet_X:** bump(revision, X, f1). The revision is 0x90 for 98, 9C and A0 (volume) and 0xB0 for B4, B8 and BC (pitch).

## Step 3A · Positions, priorities and layout

| Address, end | Name | Called by | In | Out |
|---|---|---|---|---|
| 0x00089E8C, 0x00089EDC | SelectRegion | 0x00087530, 0x00087EE8, 0x00094860 | r3 stream, r4 index, f1, f2 | none |
| 0x00096444, 0x0009647C | PlayPositionDelta | 0x0009ABF0, 0x0009D110 | r3 stream, r5 buffer, r6 position, r7 size | r3 signed bytes |
| 0x0008A02C, 0x0008A0D8 | NextSyncPoint | 0x00099120 | r3 stream, r4 count, r6 end, r7 position | r3 |
| 0x00090868, 0x00090A60 | StreamsInStep | 0x00090A60 | r3 group, r4 first, r5 tables | r3 in step |
| 0x0008DF60, 0x0008E150 | VoicePriority | 0x0008E150 | r4 rule, r5 a, r6 b | r3: 0 a first, 1 equal, 2 b first |
| 0x005036BC, 0x00503724 | RouteClear | 0x00503724 and 7 cellMSStream routing functions | r3 bit, r4 row | none |
| 0x00503808, 0x00503870 | RouteSet | 0x00503870 and the same 7 | r3 bit, r4 row | none |
| 0x0050A160, 0x0050A2D8 | SpuImageLayout | 0x004FD26C, 0x004FD548, 0x0050AE24 | r3 SPU ELF, r4 out | r3 0 or an error |
| 0x00510644, 0x00510660 | ClampFloat | 0x00514B20 | f1 x, f2 low, f3 high | f1 |

- **SelectRegion:** with a table at +0x10, return if index ≥ its u32 at +4. Store the index at +0x88. If the object at +0x84 exists, write f1 and f2 to its +0x20 and +0x24.
- **PlayPositionDelta:** d = s32(position − +0xC0). If d < 0, add size. Store the position at +0xC0 and the buffer at +0xC4. Return d, sign-extended.
- **NextSyncPoint:** a = the u32 array [[[stream+0x80]+0xC]+0x10], all comparisons unsigned. best = a[0]. For i from 1, only values below end: take v if v > position and best < position, or if best > v and (v > position or best < position). The result is the next point after the position, or the first one as a wrap.
- **StreamsInStep,** group {+4 count, +8 IDs, +0xC flags, +0x14 channels, +0x18 rate}: zero +0x18 and +0x14. All lookups use tables[first], a hash {buckets, count} with ID at +0 and next at +0xC. Take rate (+0x38) and channels (+0x30) from wave `first` and store them. Every wave must exist, match both and have +0x24 ≠ 0. Its length is f32(low32(bytes·28) / (16·channels)) / f32(rate), with integer division and bytes at +0x3C. If longest − shortest ≤ 3A83126F (1 ms), set bit 0 at +0xC and return 1. Everything else returns 0.
- **VoicePriority,** the higher value goes first: rule 0 u32 +0x48, rule 1 f32 +0x34, rule 2 f32 [+0x40]+0x98 or 0, rule 4 u32 +0x50, rule 5 "flags +0xC & 0x801 is not 0". Rule 3: the **lower** sample rate [+0x10]+0x38 goes first, compared unsigned, and it counts as 0 if flags & 0x801 or no asset. Other rules and NaN return 2.
- **RouteClear, RouteSet:** table = [0x00834298]. Byte at table + 64·row + (s32(bit) >> 3), bit number bit & 7. Only if the bit changes: write it and lower or raise the u32 counter at table + 0x800 + 4·row. Bit and row are not checked.
- **SpuImageLayout:** no "EL" at +1: −11. Machine at +0x12 not 0x17: −2. Look only at sections with the ALLOC flag and a size. out = {+0 base, +4 base + lowest file offset, +8 lowest address, +0xC size up to the end of the last section, rounded up to 16, +0x10 entry, +0x14 BSS offset, +0x18 BSS size}. A section type with bit 8 set is BSS. No sections at all: size 0x10. In the error cases out is not written.
- **ClampFloat:** x < low gives low, then x > high gives high. NaN passes through.

## Step 3A tests

Every value is output of the original code.

**SpeakerPan,** listener 0 at the origin, speakers with q = 3F3504F3 instead of s. Outputs that are not listed are 0:

| Channels | Position | Outputs |
|---|---|---|
| 2 | (0, 0, 5) or (0, 9, 0) | 3F800000, 3F800000 |
| 2 | (5, 0, 0) | 0, 3F800000 |
| 2 | (3, 0, 4) | 3F0C02D3, 3F800000 |
| 5 | (0, 0, 5) | 3F3504F3, 3F3504F3, 3F800000 |
| 5 | (3, 0, 4) | 3E124923, 3F7FFFFF, 3F4EE115 |
| 7 | (3, 0, 4) | 3E124923, 3F7FFFFF, 3F4EE115, 0, 0, 0, 3F1B28D0 |
| 7 | (0.01, 5, 0.01) | All seven 3F800000 |
| 7 | (0.011, 5, 0) | 0, 3F3504F3, 0, 0, 3F3504F3, 0, 3F800000 |
| 7 | (0, 5, −0.02) | 0, 0, 0, 3F800000, 3F800000, 0, 0 |

**CurveEvaluate,** xs 0, 1, 3 and ys 0, 10, −6:

| Cursor before | x | f1 | Cursor after |
|---|---|---|---|
| 0 | −1 | 0 | 0 |
| 0 | 0.25 | 40200000 | 0 |
| 2 | 0.25 | 40200000 | 0 |
| 0 or 2 | 2 | 40000000 | 1 |
| 1 | 1 | 41200000 | 1 |
| 0 | 9 | C0C00000 | 2 |
| 1 | NaN | 0 | 0 |
| 0, cutoff flag, cutoff 2.5 | 2.5 | C2C00000 | 0 |

With xs 0, 1, 1, 3 and ys 0, 10, 20, 30 at x = 1: cursor 0 gives 41200000, cursor 1 gives 7FC00000 and cursor 2 gives 41A00000. The cursor stays as it was in all three.

**StreamGain,** first run, all factors 1, wet 0.25, no category:

| Change | Dry | Wet |
|---|---|---|
| None | 3F800000 | 3E800000 |
| Master volume 0.5 | 3F000000 | 3E000000 |
| Cue volume 3 | 3F800000, clamped | 3F400000, not clamped |

**CueDoppler,** factor 1, listener at rest at the origin:

| Cue position | Cue velocity | +0xF8 |
|---|---|---|
| (0, 0, 10) | (0, 0, 33) | BDCCCCCC |
| (0, 0, 10) | (0, 0, −33) | 3DCCCCCC |
| (3, 0, 4) | (10, 0, 0) | BC94F209 |
| (0, 0, 0) | (1, 0, 0) | No write |

**CueFade,** S = 0, E = 2:

| Type | T = 0 | 0.5 | 1 | 1.5 | 2 |
|---|---|---|---|---|---|
| 0, in | 0 | 3BB504F3 | 3D000000 | 3E3504F3 | 3F800000, r3 = 1 |
| 1, in | 0 | 3E800000 | 3F000000 | 3F400000 | 3F800000, r3 = 1 |
| 2, in | 0 | 3EC3EF16 | 3F3504F3 | 3F6C835F | 3F800000, r3 = 1 |

Fading out gives the same values in reverse order, ending with 0 and r3 = 1.

**CueVolumeProduct,** list values in dB: 0 → 3F800000. −10 → 3F000000. 10 → 40000000. −100 → 0. −99.9 → 3A80E3E7. −6 and −6 → 3EDEDC65.

**StreamPitch,** all other terms 0:

| Octaves | Rate | Doppler | Frequency |
|---|---|---|---|
| 0 | 48000 | 0 | 473B8000 |
| 1 or 3 | 48000 | 0 | 47BB8000 |
| −1 | 44100 | 0 | 46AC4400 |
| −20 | 48000 | 0 | 413B8000 |
| 1/12 | 48000 | 0 | 4746A63B |
| 0 | 48000 | 0.1 | 474E4000 |

**EnvelopeEvaluate,** xs 0, 1, 2, 3, ys 1, 0.5, 0.25, 0, start 0, cursor 0:

| t | 0 | 0.5 | 1 | 1.5 | 2 | 2.5 | 3 |
|---|---|---|---|---|---|---|---|
| f1 | 3F800000 | 3F200000 | 3F000000 | 3EC00000 | 3E800000 | 0 | 0 |
| Cursor after | 0 | 1 | 1 | 2 | 2 | 3 | 3 |

A correct ramp would give 0.75 at t = 0.5, not 0.625. The last two columns read the point after the last one, which was 0 in this test.

**BlendPaths,** A = (0, 0, 0), B = (4, 8, −4):

| Gain A, gain B | Position | Gain |
|---|---|---|
| 1, 1 | 40000000, 40800000, C0000000 | 3F800000 |
| 1, 0.25 | 3F4CCCCD, 3FCCCCCD, BF4CCCCD | 3F59999A |
| 0, 0 | NaN | NaN |

**Integers:**

| Function | In | Out |
|---|---|---|
| NextSyncPoint, points 100, 200, 300, 400 | end 1000, position 0, 250, 400 | 100, 300, 100 |
| NextSyncPoint, same points | end 300, position 250 | 100 |
| NextSyncPoint, same points | end 1000, position 100 | 100 |
| PlayPositionDelta, size 0x4000 | 0 → 0x800, 0x3F00 → 0x100, 0x100 → 0x100 | 0x800, 0x200, 0 |
| SpuImageLayout, plugin at 0x00650100 | | 0, base 0x00650100, data 0x00650180, address 0x80, size 0x27C0, entry 0x98, no BSS |

The fifth case is surprising. With the position exactly on the first point, NextSyncPoint keeps that point although 200 is next, because the replacement needs best < position.

**Guest `powf`** with exponent 3FD49A78 (1.660964), used for every amplitude: 0.25 → 3DCCCCCD, 0.5 → 3EA1E89B, 0.75 → 3F1EC0B3. Half the volume is −10 dB.

### Faults a 3A test must catch

Each of these was put into the model on purpose, and the tests found all 49:

- **Pan:** height counted in the near test, only n speakers, no normalization, wrong stereo fold, one Newton step instead of three.
- **Curves:** no cursor shortcut, cursor not stored on the way back, cutoff ignored.
- **Gain and pitch:** no clamp, wet compared with the product, parents ignored, no doppler, wrong lower limit, revision not raised or raised on equal values.
- **Time:** envelope target fixed, cursor not stored, NaN step ignored, fade out linear or with sine, previous position not copied.
- **Indices:** no wrap, only the first variable, wrong tie rule, route counter unchanged, size not rounded, BSS missed.

## Step 3B · AudioMgr and the mixer loop

| Address, end | Name | Called by | In | Out |
|---|---|---|---|---|
| 0x00090380, 0x000906B0 | AudioMgr_Initialize | 0x000749F4 | r3 AudioMgr | r3 1 or 0 |
| 0x00090010, 0x000900AC | AudioMgr_MixerThreadRun | Thread entry 0x00492F20, slot +0x8 | r3 thread object, AudioMgr + 0x790 | r3 = 0 |
| 0x00090194, 0x00090314 | AudioMgr_Destructor | Both wrappers | r3 AudioMgr | none |
| 0x00090314, 0x00090358 | AudioMgr_DeletingDestructor | vtable 0x005E5518 | r3 AudioMgr or 0 | none |
| 0x00090358, 0x00090380 | AudioMgr_DestroyThunk | 0x0007476C | r3 AudioMgr | none |
| 0x00095CF0, 0x00095E70 | ApplyStreamGains | 0x00095E70 | r3 stream, r4 f32[7], f1 dry, f2 wet | none |
| 0x004FBA78, 0x004FBB50 | cellMSSystemConfigureLibAudio | 0x00090380 | r3 port parameters, r4 port config | r3 |
| 0x004FBC60, 0x004FBEB8 | cellMSSystemGetNeededMemorySize | 0x00090380, 0x004FC784 | r3 → 4 × u32 | r3 bytes |
| 0x004FDA6C, 0x004FE220 | cellMSSystemSignalSPU | 0x00090010 | none | r3 output address or 0 |
| 0x004FBF40, 0x004FC0B4 | cellMSSystemGenerateCallbacks | 0x00090010 | none | none |

### Which part to replace, in order

1. **The seven cellAudio imports,** in a Rust backend. This is the only step the cross-platform output needs. Everything above keeps running recompiled, and no guest struct changes.
2. MixerThreadRun, Initialize, the destructor group and ApplyStreamGains, with calls through `ShatteredCallOps`.
3. The four cellMS functions stay recompiled until the SPU mixer itself is replaced. Their rules below are the contract of the backend and the oracle for its tests.

| Import | Stub | NID | r3, r4 |
|---|---|---|---|
| cellAudioInit | 0x005ACFD8 | 0x0B168F92 | none |
| cellAudioPortClose | 0x005ACFF8 | 0x4129FE2D | port |
| cellAudioPortStop | 0x005AD018 | 0x5B1E2C73 | port |
| cellAudioGetPortConfig | 0x005AD038 | 0x74A66AF0 | port, config out |
| cellAudioPortStart | 0x005AD058 | 0x89BE28F2 | port |
| cellAudioQuit | 0x005AD078 | 0xCA5AC370 | none |
| cellAudioPortOpen | 0x005AD098 | 0xCD7BC431 | parameters, port out |

No other cellAudio function is imported. In particular `cellAudioCreateNotifyEventQueue` and `cellAudioSetNotifyEventQueue` are missing, so the backend needs no event queue for this game.

### AudioMgr_Initialize

1. +0x4 = ConfigureSysUtilEx(15) & 15.
2. cellAudioInit().
3. cellAudioPortOpen({u64 channels 8, u64 blocks 8, u64 attributes 0, f32 level 0}, self + 0x788). +0x78C = 0.
4. cellAudioGetPortConfig(port, config on the stack).
5. cellMSSystemConfigureLibAudio(parameters, config).
6. cellMSSystemGetNeededMemorySize({236 streams, 5 buses, 5 DSP slots, flags 0x8A}) = 0x3418E1 (3,414,241).
7. +0x7E8 = Allocate(heap [0x006A0538], size, alignment 0x80, −1, 0, 0, 0) at 0x002B4C80.
8. cellMSSystemInitSPURS (0x004FE2B8) with the memory, the same four numbers, [[0x006A088C]+4] and priorities {1, 0, 0, 0, 0, 0, 0, 0}. Not 0: **return 0**.
9. Master and movie bus: SetVolume64 (0x0050142C) with an 8 × 8 identity matrix on bus 0x80000 and on 0x80005. SetBypass (0x00500960) on 0x80005 with (1, 1) and (0, 0). BypassDSP (0x005004A0) on 0x80005 with (0, 1). SetRouting (0x00502310) from 0x80005 to 0x80000 with (1, 0) and (0, 1), both with f1 = 1.0 and f2 = 0.0.
10. ReverbMgr_LoadDspPlugin (0x00092860) with 0x0075DA60. Result 0: **return 0**.
11. Stop flag = 0. Copy the name, 0x40 bytes with a 0 at the end. Running flag = 1.
12. Create the thread: ID to +0x7E0, entry OPD 0x006944E0, argument self + 0x790, priority 0, stack [0x0078D108] + 0x4000, flags 1 (joinable).
13. ID FFFFFFFF: running flag = 0, return 0. Otherwise return 1 if the create call returned 0, else 0.

Results of steps 2 to 5 are ignored. The failure paths do not close the port and do not free the memory.

### AudioMgr_MixerThreadRun

1. cellAudioPortStart(port).
2. If the stop flag is already set, go to step 4.
3. Repeat until the stop flag is set: call cellMSSystemSignalSPU. **Only if it returns 0,** sleep 1000 µs. Call cellMSSystemGenerateCallbacks. Add 1 to +0x78C.
4. cellAudioPortStop(port). Return 0.

The flag is read after each full round, so one more packet can be mixed after a stop. The thread entry then detaches the thread, clears the running flag and exits (read, not run).

### AudioMgr_Destructor

1. Set the vtable to 0x005E5518 and the stop flag to 1.
2. If the running flag is set: join the thread. If the join returns 0x80010002, sleep 0 µs until the running flag is 0.
3. cellMSSystemClose (0x004FD6F8).
4. Free +0x7E8 (0x002B7B40).
5. cellAudioPortClose(port), then cellAudioQuit().
6. Thread object: stop flag 1. If it still runs, join it again. Set its vtable to 0x005E5220.
7. Base destructor 0x0006F150.

The order matters: **stop, join, close MultiStream, free, close the port, quit.** PortStop is called by the mixer thread itself, before the join returns. The ring memory must stay valid until PortClose, because the SPU mixer can write to it until step 3.

DeletingDestructor does nothing for 0, otherwise it runs the destructor and frees the object at 0x002B7B18. DestroyThunk only runs the destructor.

### ApplyStreamGains

This is where the 3A results enter MultiStream.

1. dry = {g0, g1, g2, **0**, g3, g4, g5, g6}, each g · f1. wet = eight times f2, with **0** at index 3.
2. SetVolume8 (0x00501040) for the handle at +0xC8, input channel 0, dry.
3. If +0xCC is not −1: the same with wet as the wet volume.
4. Unless the asset is mono: SetVolume8 for input channel 1, dry.

Mono means one of these: the asset pointer is −2. Flag 0x1 is set and asset+0x30 is 1. Flag 0x1 is not set and asset+0x3C is 1. Flag 0x800 is set and [[+0x84]+8]+0x30 is 1. A null asset counts as stereo.

### cellMSSystemGetNeededMemorySize

For s streams (1 to 512), b buses (up to 31), d DSP slots (up to 7) and flags f. Flags 0x10, 0x20 and 0x40 are refused.

| Part | Bytes |
|---|---|
| Base | 0x10000 + 0x5980 + 0x1000 + 0x10000 − 0x2F17 |
| Per stream | 0xDC8 · s + 2 · s |
| Per bus | 0xC40 · (b + 1) + 0x10000 · b |
| Per DSP slot | 0x30C0 · d |
| f & 1 | 8 · (s rounded up to even) + 0x1A0 |
| f & 2 | 0x2000 · s |
| f & 4 | 0x8000 |
| f & 0x80 | (64 · b + 64) · (s + 1 + b) |

### cellMSSystemSignalSPU

One call mixes one packet of two blocks. n is the block count.

1. Return 0 with error 7A1201 if MultiStream is paused, or 7A1203 if it is not configured.
2. Every 95 calls, check two guard areas of 128 bytes that must hold 0x55.
3. Drain the instruction queue. Bits 28 and 29 are the operation: 0 set pitch, 1 play, 2 clear the callback flag, 3 nothing. The low 11 bits are the stream.
4. slot = cursor, output address = port address + slot · 256 frames · channels · 4. **On the first call,** the cursor is set to the read index only after this, so the slot is 0.
5. lag = (read index − cursor) mod n. While lag < 2: sleep **800 µs** and read again. **This is the normal pacing of the game.** It has no timeout.
6. cursor = cursor + 2, minus n if ≥ n.
7. Hand slot, block count, port address and channel count to the SPU task, send the signal at 0x00834400 and wait for the event flag at 0x00835D80.
8. While user callbacks still run, sleep 1000 µs. Update the streams (0x004FC28C). Return the output address.

### cellMSSystemGenerateCallbacks

Sleep 10 µs while the stream update is busy. For each stream with a flag byte that is not 0: call its callback OPD, if there is one, with the stream index, a user word, the flag as a **signed** byte and two more words of the stream. Clear the flag byte. Set the last error to 0.

## Block ring

| Property | Value |
|---|---|
| Sample | f32, big-endian, interleaved |
| Block | 256 frames × 8 channels = 0x2000 bytes, 5.333 ms at 48 kHz |
| Ring | 8 blocks = 0x10000 bytes, 42.667 ms |
| Channel order | L, R, C, LFE, rear L, rear R, side L, side R |
| Read index | u64 big-endian, always below 8. The game reads the low word, at +4 |
| Packet | 2 blocks, 10.667 ms, 93.75 per second |

**Port config,** 0x20 bytes, written by GetPortConfig:

| Offset | Type | Field |
|---|---|---|
| 0x00 | u32 | Address of the read index |
| 0x04 | u32 | Status: 0 closed, 1 ready, 2 running |
| 0x08 | u64 | Channels |
| 0x10 | u64 | Blocks |
| 0x18 | u32 | Ring size in bytes |
| 0x1C | u32 | Address of the ring |

The game uses only +0x00 and +0x1C. Channels and blocks come from its own parameters. The current runtime puts the ring of port p at 0x58000000 + 0x200000 · p, and its read index at +0x100000.

### Timing invariants

R is the total number of blocks consumed, c the total cursor.

| # | Invariant |
|---|---|
| T1 | In steady state the packet for slots c and c + 1 starts when R = c + 2. The reported lag is always 2 |
| T2 | Slot c is copied in the step that moves R from c + 8 to c + 9. For a packet started at R = c + 2 that is the seventh step, 37.3 ms later |
| T3 | A packet must be complete before its slot's turn: lag at the start + blocks consumed during the render ≤ 8 |
| T4 | The true backlog R − c must stay ≤ 7. A backlog of 8 reads as 0 and looks like "nothing to do" |
| T5 | From the moment a packet is due, the mixer thread may start up to **32.0 ms** late. Counted from its previous start, that is about 42 ms |
| T6 | A missed deadline costs a **whole ring** of silence, 8 blocks or 42.7 ms. Order is kept and nothing is lost. All later sound shifts by the gap |
| T7 | The average time per round, mixing plus callbacks, must be below 10.667 ms. 8 ms gave no gap, 16 ms broke |
| T8 | The first packet goes to slot 0. With a read index R0 other than 0 at the start, R0 silent blocks follow the first packet |

T6 holds only if the consumer clears a block after playing it, and only together with T3. In 3,000 random timelines, 1,631 had gaps, and all followed T6 except the 4 that also broke T3. Those 4 all lost or damaged sound.

| R0 | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
|---|---|---|---|---|---|---|---|---|
| First sound at block, from 0 | 8 | 7 | 6 | 5 | 4 | 3 | 2 | 9 |
| Silent blocks after packet 0 | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |

A backend that starts every port at R0 = 0 avoids the start-up gap.

## Contract of the Rust backend

The guest side must see exactly this:

1. **Always succeed.** With no device, run a silent device with the same clock. A failing PortOpen or GetPortConfig leaves the port number and config undefined, and the game uses them anyway.
2. One consumer step is: copy the block at R mod 8, clear it, then publish (R + 1) mod 8 as a u64 with release ordering. Never publish before the clear.
3. Between PortStart and PortStop the index moves on average 187.5 times per second, device or not. A device change, a sleeping laptop or a closed audio session must not stop it.
4. After a host stall, drop the backlog. A burst of index steps beyond 7 breaks T4 and costs a ring of silence.
5. PortStop returns only when the consumer no longer touches the ring. PortClose sets the status to 0. Quit releases the device.

Recommended shape, a design proposal and not original behavior:

- One consumer thread owns R. It writes finished stereo blocks to a lock-free queue. The device callback only reads that queue and plays silence if it is empty.
- The pacing decision is a pure function of (now, blocks queued, device present). `audio_pace.h` already works this way and is a good oracle.
- The guest memory view is passed in once at PortOpen. The device layer never sees guest addresses.

### Current host behavior to match

| Item | Value |
|---|---|
| Pacing | Deadline k = start + k · 16,000,000 / 3 ns, computed from k so nothing drifts |
| 6 or more blocks queued at a deadline | Skip this period |
| Fewer than 2 queued before a deadline | Mix now and restart the cadence |
| More than 4 periods late | Restart the cadence at now |
| Port level | 0 or less, or more than 1: use 1.0. The game sends 0 |
| Left | c0 + (((0.707·c2 + 0.5·c3) + 0.5·c4) + 0.3·c6) |
| Right | c1 + (((0.707·c2 + 0.5·c3) + 0.5·c5) + 0.3·c7) |
| Limits | Clip to −1 … 1 after the sum of all ports. NaN passes |
| Device | Stereo f32 at 48 kHz |

The C compiler may fuse these operations. Compare the mix with a tolerance of a few ulp, or build both sides without contraction. `PS3_NO_AUDIO` makes cellAudioInit return "not initialized" today, which rule 1 replaces with a silent device. `AUDIO_WAV` writes the final mix to a file and is the easiest way to capture an oracle.

Error codes, for completeness:

| Code | Meaning |
|---|---|
| 0x80310701 | Already initialized |
| 0x80310702 | Audio system |
| 0x80310703 | Not initialized |
| 0x80310704 | Parameter |
| 0x80310705 | No free port |
| 0x80310706 | Already running |
| 0x80310707 | Port not open |
| 0x80310708 | Port not running |

## Step 3B tests

### Start, loop and shutdown

Compare the ordered call list.

| # | Case | Expected |
|---|---|---|
| L1 | Everything succeeds | All 13 steps, r3 = 1, stop 0, running 1 |
| L2 | cellAudioInit and PortOpen return 0x80310701 | Same calls and same result as L1 |
| L3 | InitSPURS returns 5 | Stops after step 8, r3 = 0 |
| L4 | Plugin load returns 0 | Stops after step 10, r3 = 0, no thread |
| L5 | Thread ID FFFFFFFF | r3 = 0, running 0 |
| L6 | Create returns 7, valid ID | r3 = 0, running stays 1 |
| L7 | ConfigureSysUtilEx returns 0x108 | +0x4 = 8 |
| M1 | Stop flag set before the thread runs | PortStart, PortStop, nothing between |
| M2 | SignalSPU returns 0, address, 0 | Sleep 1000 µs in rounds 1 and 3 only. Counter + 3 |
| M3 | Counter at FFFFFFFE, 3 rounds | Counter 1 |
| D1 | Not running | No join, then steps 3 to 7 |
| D2 | Join returns 0 | One join, no sleep |
| D3 | Join returns 0x80010002, thread ends after k sleeps | k times sleep 0 µs |
| D4 | Join returns another error, running stays 1 | A second join after cellAudioQuit |
| D5 | DeletingDestructor with 0 | No call at all |

### Ring

Slots are given as slot(lag). n = 8 and the port address is 0x58000000.

| # | Read index | Expected |
|---|---|---|
| R1 | Starts at 0, one step per 5.333 ms | Slots 0, 2, 4, 6, 0 …, lag always 2. Addresses 0x58000000, 0x58004000, 0x58008000, 0x5800C000 |
| R2 | Starts at 5 | First slot 0, cursor then 7 |
| R3 | Starts at 7 | First slot 0, cursor then 1 |
| R4 | Cursor 6, index 7 | One or more 800 µs sleeps until the index is 0 |
| R5 | Cursor 6, index 1 | Lag 3, no sleep |
| R6 | Cursor 2, index 2 after a full turn | Lag 0, sleeps. This is the whole-ring gap |
| R7 | n = 16, 32, 9 and 7 | Same rules with that n |
| R8 | 2 channels | Address step 0x800 per block |
| R9 | Paused, or not configured | r3 = 0, no signal, no sleep inside |

### Backend

Run these with a fake clock and a fake device. The producer writes the packet number into every sample.

| # | Case | Expected |
|---|---|---|
| B1 | 60 packets, render 1 ms | First sound at block 8, then 120 blocks without a gap |
| B2 | Thread starts packet 20 less than 32 ms after it is due | No gap |
| B3 | The same, 32 to 74 ms after | Exactly 8 silent blocks. All 120 blocks arrive in order |
| B4 | Stall of 86 ms after a finished packet | 16 silent blocks, nothing lost |
| B5 | No device | The index still makes 1,875 steps in 10 s, ± 1 |
| B6 | Device removed during play, back after 2 s | No index pause above 5 blocks. No PortStop hang |
| B7 | Host frozen for 1 s | No burst: at most one block per decision, cadence restarted |
| B8 | Stop flag during play | The thread ends within one round. Calls: PortStop, join, SystemClose, free, PortClose, Quit |
| B9 | Block holds 0.5 on each single channel | Downmix as in the table above, block is all zero before the index moves |
| B10 | Samples 2.0, −2.0, −0.0 | 1.0, −1.0, 0 after the mix |
| B11 | Device clock 0.1 % slow, then 0.1 % fast, 10 minutes each | Queue stays between 0 and 6 blocks |

B1 to B4 come from a ring simulator built on the checked SignalSPU model. B5 to B11 are requirements for new code and have not been run.

**One soak test in the game** should follow: 30 minutes with a level change and a movie, `AUDIO_WAV` on, and no run of 8 silent blocks inside a sound.

## DSP and CRI boundary

### What crosses into the SPU mixer

| Input | Written by | Where |
|---|---|---|
| Dry and wet volumes, 8 per input channel | SetVolume8, SetVolume64 | Stream record [0x00833BA0] + 0x490 · s: dry +0x58, wet +0x38, 0x20 bytes per channel. Bus record [0x00834294] + 0xC40 · b: dry +0x928, wet +0x828 |
| Frequency, sample addresses, play state | cellMSStream functions, instruction queue | Stream record |
| Routing bits | RouteSet, RouteClear | [0x00834298], 64 bytes per row |
| Reverb parameters | ReverbMgr, 0x00092C48 | Parameter memory of the DSP slot, address at slot + 0x88 |
| Slot, block count, ring address, channels | SignalSPU | Parameter block at 0x00834100 |

| Output | Read by |
|---|---|
| Two blocks of f32 in the ring | The cellAudio backend |
| Play positions and callback flags | The stream update 0x004FC28C and GenerateCallbacks |
| The event flag 0x00835D80 | SignalSPU |

So Rust can own everything above this line with no knowledge of the SPU code. **The ring is the only audio data that comes back.**

### What stays behind it

| Part | Identity | Note |
|---|---|---|
| Mixer SPU program | Image ID 502249483, entry 0x3050, registered by `audio_mixer_register.c` for the workloads "audio mixer" and "audio mixer.text" | Statically recompiled SPU code. No PPU caller besides the SPURS task |
| DSP plugin | SPU ELF at 0x00650100, image ID 900, 0x27C0 bytes from address 0x80, entry 0x98 | The mixer copies it to its own memory and calls it for the reverb buses. The runtime finds the copy by its 16-byte signature, because the address changes |
| Reverb setup | ReverbMgr_LoadDspPlugin 0x00092860, 0x00092C48 | Loads the plugin once, gives the buses 0x80001 to 0x80004 to four reverb slots and writes their parameters |

`port/fmod_dsp/` holds this plugin. The game has no FMOD code, so the name is wrong.

Bus numbers: 0x80000 master, 0x80001 to 0x80004 reverb, 0x80005 movies.

To replace the mixer later, compare whole packets: the same stream records, sample data and parameter block in, and the two ring blocks, positions and flags out.

### CRI movie audio

Read from the code, not run.

1. MovieAudioOutput_Start (0x002CBB78) allocates three buffers of channels · 0x8000 bytes, opens one MultiStream stream on bus 0x80005 and sets its wet routes to the buses 0x80001 to 0x80005 to 0. Movies have no reverb.
2. Its own thread (0x002CD210) pulls up to 0x800 frames of **planar f32** through a function pointer at +0x6C, with the handle from +0x70.
3. 0x002CC178 interleaves them, and 0x002CC050 or 0x002CCC6C gives the next half of the double buffer to the stream.
4. 0x002CBA90 sets the volume. Six movie channels L, R, Ls, Rs, C, LFE go to the outputs 0, 1, 4, 5, 2 and 3. One channel goes to 0 and 1.

**The boundary is the function pointer at +0x6C.** In: handle, channel count, channel pointers, 0x800. Out: frames written, as planar f32 at the movie's rate. A Rust movie decoder replaces only that. In Step 3B nothing changes for movies, because their sound arrives in the ring like all other sound.

## Order of work

1. Put the guest `powf` (0x004AB630) and sine (0x004B0AA0, r4 = 0 sine, 1 cosine) behind the direct-call bridge, or prove a Rust port of them bit for bit.
2. DryMatrixDiagonal, WetVectorFill, the six StreamSet functions, ClampFloat, PlayPositionDelta, SelectRegion.
3. CurveEvaluate, SpeakerPan, BlendPaths, then StreamGain and StreamPitch with their category functions.
4. The other 3A functions. Leave the envelope step functions to the end, they have no caller.
5. The backend with tests B1 to B11 on a fake clock. Keep the C backend behind a build switch as oracle.
6. MixerThreadRun, the destructor group, Initialize, ApplyStreamGains, with the L, M and D tests.

## Functions that stay as they are

| Functions | Why |
|---|---|
| 0x0007E568 | Vector unit code, needs its own rules |
| 0x0006F720, 0x00089D54 | Atomic memory operations |
| 0x00073AA0, 0x00072304, 0x00072508, 0x00072968, 0x00072C58, 0x00082794 | Walk engine objects or call many others |
| 0x0007D048, 0x0007DC00 | Per-cue update with engine calls. They call the 3A functions |
| 0x00095E70, 0x000929E0, 0x00092900, 0x0009319C | Apply results through cellMS |
| 0x00099120, 0x0009ABF0, 0x0009D110 | Stream refill and loop points |
| Reverb parameter math from 0x00510C40 on | Belongs to the plugin. Move it with the SPU mixer |
| Surround library from 0x0050B000 to 0x0050FD00 | No static caller |

## Evidence

The originals ran in an offline PPC interpreter. The models were written from the meaning of each function, not translated. The game was not started, no Rust code was tested and no SPU code was run.

**Step 3A:** 45 functions, three passes with different seeds.

| Group | Functions | Cases | Differences |
|---|---|---|---|
| Gain and pan | 11 | 69,600 | 0 |
| Time, pitch and fades | 11 | 61,800 | 0 |
| Variables and volume commands | 14 | 28,500 | 0 |
| Positions, priorities and layout | 9 | 35,700 | 0 |
| Total | 45 | 195,600 | 0 |

- Compared: every guest memory write, the declared result, r1, r2, r13 to r31, f14 to f31, CR2 to CR4 and the return address.
- About 0.2 % of the cases stopped in both the original and the model at the same kind of bad address. They count as equal.
- All 49 deliberate faults were caught.
- 2,522 instructions can be reached and 3 were not: one in CurveEvaluate that needs a NaN in xs, and two in StreamGain that are dead code.

**Step 3B:** 10 functions, 107,671 checks in four passes, 0 differences.

| Function | Checked |
|---|---|
| Initialize | Call order, arguments and the 4 failure paths |
| MixerThreadRun | Call order, sleeps, counter |
| Destructor group | Call order, 3 join results, null pointer |
| ApplyStreamGains | All 8 values per call, all mono cases |
| ConfigureLibAudio, GetNeededMemorySize | Stored globals, size for random inputs |
| SignalSPU, GenerateCallbacks | Slot, cursor, sleeps and signals over random read index timelines, n = 7, 8, 9, 16 and 32 |

13 deliberate faults were caught: sleep after every round, wrong wrap, first slot, lag wrap, minimum lag, LFE, mono rule, null callback, memory size, destructor order, bypass, thread ID and delete.

### Not covered

- **Signaling NaN inputs.** The interpreter makes them quiet on load.
- **The first step of `invlen`.** The recompiled code computes 1/sqrt exactly. A real PPU gives an estimate with a small error. After three Newton steps the last bit can differ from a console. The Rust code should match the recompiler.
- Two threads at once. Locks and memory ordering were read, not tested.
- Error paths of the cellMS functions outside the 10 above.
- Sound quality, device behavior and the real run time of the SPU mixer.

### Inferred

- All proposed names, and the meaning of fields that no test distinguishes.
- That the SPU mixer writes the two blocks by DMA to the slot address. The PPU side only passes the address.
- That the envelope comparison and the pitch envelope target are original mistakes.
- That the envelope step functions have no caller. No static one exists.
- That the pointer at +0x6C is CRI's PCM getter.

### Corrections to other documents, not edited here

| Document | Says | Correct |
|---|---|---|
| Task brief | cellAudio notify event queue | The game imports none. It polls the read index |
| [symbols_eboot.toml](symbols_eboot.toml), findings.audio, loop | Signal, sleep 1000 µs, callbacks | The 1000 µs sleep happens only if SignalSPU returns 0. Normal pacing is the 800 µs poll inside SignalSPU |
| [subsystems.md](subsystems.md), Wave 3, item 1 | The same | The same |
| [wave2_streaming.md](wave2_streaming.md), corrections | symbols.toml calls 1E0CD921h ZoneNext | Fixed in symbols.toml, the row can go |
| [symbols_gamelogic.toml](symbols_gamelogic.toml) | catalog_name ZoneNext | PackageLoaded |
| [symbols_eboot.toml](symbols_eboot.toml) | No row for the 3A functions and 0x00095CF0 | Names proposed above |
