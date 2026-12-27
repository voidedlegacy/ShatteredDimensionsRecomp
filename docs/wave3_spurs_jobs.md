# Wave 3 · SPURS job catalog and job_84AB28ABEF1E4A21 rewrite spec

**Start with Step 3A: write the clip and cull kernels of job_84AB28ABEF1E4A21 in Rust and compare them with the lifted functions.** Three kernels (clip, backface cull, frustum cull) take 53% of that job's sampled time. The job itself takes 81% of the sampled job code during play.

| Step | Scope | Nature |
|---|---|---|
| 3A | 13 kernels, the per-segment sequence, the draw-word writer | Pure functions on buffers. No DMA, no shared memory. Testable offline |
| 3B | The whole job as one Rust entry behind `spu_run_spurs_job` | Adds ring reservation, streaming, output and the command hole |
| 3C | The same work without a local store | Reads guest memory directly and writes into the ring. Only after 3B has run in the game |
| Later | The other 16 real jobs | See [Priority](#priority) |

A complete model of 3A and 3B exists and matched the lifted job in every run. See [Evidence](#evidence).

Eight rules that are easy to break:

1. Arithmetic is SPU arithmetic: **truncation, no infinity, no NaN**, fused multiply-add. Host `f32` operators give different bits.
2. The backface cull works in **batches of 8 triangles and does not compact them**. Culled indices become FFFF in place. Only the last 0 to 7 triangles are compacted.
3. The visible index count **includes the FFFF entries**. The RSX draw words are built from that count.
4. The command hole is written last. Its first bytes replace a parked JUMP that the RSX is waiting on. **Publish them last, with release order.**
5. One output ring per SPU number. Two jobs with the same number must never run at once.
6. A replacement UV stream stays active for all **later** UV sets. That is original behavior.
7. The reciprocal and the reciprocal square root start from SPU table estimates. The exact host result is wrong.
8. An empty segment still advances the vertex write address, but not the index address.

## Conventions

- "LS" is the 256 KB local store. LS addresses such as 0x24A8 are entry points in the job image. EA is a guest main-memory address.
- All multibyte values are big-endian. Offsets are hex, counts are decimal.
- `a16(x)` and `a128(x)` round up to 16 and 128.
- Float constants are bit patterns.
- **Verified** means read from the image and matched by a test. **Read** means taken from the image, log or source without a differential test. **Inferred** means the meaning is proposed.
- All names in this document are proposed. The images carry no symbols.

## Job catalog

The port registers 19 fingerprints as images 300 to 318, in hash order. **Two of them are not programs.** 08AD9F6FDEA58043 and EF8AAD0D1AE4CB83 are all zero bytes. They have the sizes of 659A236B and F65B77DD, so they are probably captures taken before the binary was loaded. That leaves 17 real jobs.

"Functions" counts lifted C functions. Most are branch targets, not original functions. "Hits" counts dispatch lines in the saved logs in `run/*.log`, 2.26 million in total and mostly from one long session. "CPU" is the share of 16,140 sampler hits in lifted job code, from 24 gameplay captures.

| Job | Bytes | Functions | Hits | CPU | Role | Status of the role |
|---|---|---|---|---|---|---|
| 08AD9F6FDEA58043 | 1808 | 1 | 0 | 0 | None. Zero image | Verified |
| 106D6DD68BC02B5F | 29792 | 500 | 9,131 | loading only | Streaming: zlib inflate of package blocks | Read: zlib error texts, launch site |
| 16900ED71ADEE8FB | 28432 | 188 | 6,295 | 1.9% | Particles: spawn, age, integrate, bounding box | Inferred |
| 1744C81F428BDBC3 | 768 | 15 | 146,120 | 0 | Job chain: event plus atomic counter increment | Read |
| 1ED5B24DFAC008C2 | 69504 | 546 | 128 | 0 | Physics: collision between shape pairs | Inferred |
| 2FED1CAA52E7242F | 7056 | 100 | 59,080 | 8.4% | Rendering: visibility tests against planes and distance | Inferred, four modes read |
| 491C48D07270C793 | 2960 | 37 | 106,137 | 0 | Streaming: memory copy in 16 KB pieces | Read |
| 4928F3BBDBAC320E | 17632 | 209 | 3,840 | 0 | Effects: trail or ribbon simulation | Inferred |
| 5234025349DF0019 | 38576 | 476 | 241,609 | 5.1% | Rendering: RSX state and draw command builder | Inferred from RSX methods |
| 659A236BCFC590AA | 1808 | 29 | 6,526 | 0 | Frame end: countdown, then notify another object | Read, purpose inferred |
| **84AB28ABEF1E4A21** | 24960 | 267 | 996,878 | **81.2%** | Rendering: skin, transform, cull, pack, draw | Verified |
| 8BA47F484E132159 | 640 | 11 | 9,674 | 0 | Job chain: atomic store of one word | Read |
| 9811847F86E76455 | 8064 | 92 | 0 | 0 | Effects: trail or ribbon geometry plus draw | Inferred |
| 989F9A6695EF5333 | 3088 | 56 | 238 | 0.1% | Effects: camera-facing sprite quads from particles | Inferred |
| 9FDE3AD8DBE5FF8C | 16272 | 159 | 23,326 | 0 | Animation: evaluate a clip into a pose | Inferred, output sizes read |
| BE9F0B01B96E74CD | 17936 | 168 | 10,366 | 0 | Animation: combine poses | Inferred, output sizes read |
| EF8AAD0D1AE4CB83 | 9728 | 1 | 0 | 0 | None. Zero image | Verified |
| F65B77DD2E07DE88 | 9728 | 74 | 607,329 | 3.4% | Rendering: fragment program constants | Read |
| FD5B897D86EC5628 | 41904 | 529 | 29,023 | 0 | Rendering: RSX command builder, second variant | Inferred from RSX methods |

A CPU value of 0 means no hit in those captures. The sampler drops symbols with fewer than 5 hits, so small jobs can be missing.

### Where the game launches them

Each image is embedded in the EBOOT. These are the image address and the function that writes it into a job descriptor. All were found by scanning the EBOOT for the address.

| Job | Image EA | Launch function | Reached from |
|---|---|---|---|
| 106D6DD6 | 0x005F9600 | 0x0042E268 | StreamThread_ProcessRequest |
| 16900ED7 | 0x00603300 | 0x00154D18 | EngineMgr_RunAnimationStage |
| 1744C81F | 0x00628200 | 0x00446AA8 JobChain_Initialize | Every named job chain |
| 1ED5B24D | 0x00612000 | 0x0039FDF8 | 0x00451780 |
| 2FED1CAA | 0x0060A280 | 0x0018FAC0, 0x00191FE8, 0x00192438 | Chain owner near the text "ClipObj" |
| 491C48D0 | 0x00622F80 | 0x0042E028 | Package block readers |
| 4928F3BB | 0x005F5100 | 0x001CB910 | GraphicsMgr_PrepareFrame |
| 52340253 | 0x00632900 | 0x0020C5C8 | 0x001ECF98 |
| 659A236B | 0x005F4980 | 0x0024A7A4 EndFrameWait | Renderer_Present |
| 84AB28AB | 0x0060BE80 | 0x001DB558, 0x0020C5C8, 0x00238308 | World rendering, three passes |
| 8BA47F48 | 0x00603080 | 0x00447F14 | JobChain_SubmitWithGuard area, frame and physics stages |
| 9811847F | 0x005F1D80 | 0x001CA2C8 | World rendering |
| 989F9A66 | 0x005F3D00 | 0x00156B98 | World rendering |
| 9FDE3AD8 | 0x0063C000 | 0x0006B158 | Animation code |
| BE9F0B01 | 0x00623B80 | 0x0006A6D8 | Animation code |
| F65B77DD | 0x00600A80 | 0x001DB558, 0x0020C5C8, 0x0022C178 | Next to 84AB28AB |
| FD5B897D | 0x00628500 | 0x001DAAB0 | 0x001DB558 |

### DMA patterns

All jobs get their inputs from the descriptor's input list, gathered before the job starts. The table shows what the job itself transfers. Every row was read from the image. Only 84AB28AB has a differential test.

| Job | Transfers by the job |
|---|---|
| 106D6DD6 | One transfer helper, chunked output with a tag wait. Two input entries of 32,768 bytes in total, scratch 114,272 bytes |
| 16900ED7 | PUT of the particle array, 96 bytes each. PUT of 0x20 bytes, the bounding box |
| 1744C81F | Event through the outbound mailbox, unless the port byte at descriptor +0x38 is FF. **Then** a GETLLAR and PUTLLC loop that adds 1 to the u32 at the EA in +0x30 |
| 1ED5B24D | GET of more shape data. PUT of results in pieces of up to 0x4000 bytes with a tag wait |
| 2FED1CAA | Two PUTs, chosen by the mode word 0 to 3: result list and result data. One sample had inputs of 0x20, 0xC00 and 0x430 bytes and a 0x300-byte cache buffer |
| 491C48D0 | GET and PUT in pieces of up to 0x4000 bytes, a tag wait after each. Scratch 65,600 bytes. Handles source and target with different 16-byte alignment |
| 4928F3BB | Four PUTs: 0x170 bytes of state, two point arrays (12 bytes and 24 bytes per entry), 0x20 bytes of result |
| 52340253, FD5B897D | Many PUTs of command words, GETs of data by pointer, a mailbox request to the PPU. Inferred: that request asks for a new command block, served by the thread "CB Async Alloc (SPU%i)" |
| 659A236B | GETLLAR, subtract 1, PUTLLC. At zero it follows a second line and either stores or notifies |
| 84AB28AB | See [DMA order](#dma-order) |
| 8BA47F48 | GETLLAR and PUTLLC loop that stores the u32 from descriptor +0x3C at the EA in +0x34 |
| 9811847F | Ring reservation, vertex PUT, read-back, command hole. Same scheme as 84AB28AB |
| 989F9A66 | Two PUTs of generated vertices |
| 9FDE3AD8 | With n joints and m curves: PUT a16(n) flag bytes, a16(40n) joint transforms, a16(4m) floats, small headers, and last a **PUTF of 0xB0 bytes** |
| BE9F0B01 | Same pose outputs as 9FDE3AD8, two headers of 0x30 bytes, and last a PUTF |
| F65B77DD | Ring reservation, PUT of the patched program, 4-byte read-back, then two command holes |

The 9FDE3AD8 sizes fit two saved captures: 9 joints gave 0x10 and 0x170 bytes, 107 joints gave 0x70 and 0x10C0.

F65B77DD writes constants into a copy of a fragment program at listed offsets, with the two halfwords of each word swapped. Its first hole holds the L2 invalidate and the program address with bit 0 set. Its second hole releases the ring.

16900ED7 and 989F9A66 use the same 96-byte particle record: age, lifetime, velocity, position. 4928F3BB and 9811847F use the same 12-byte and 24-byte point arrays. That is the main evidence for both pairs.

52340253 and FD5B897D share code: 409 of 602 blocks of 64 bytes in the first also occur in the second. Port them as one unit.

### Priority

| Order | Jobs | Reason |
|---|---|---|
| 1 | 84AB28AB | 81% of sampled job code, 44% of all dispatches. Fully specified below |
| 2 | F65B77DD | 3.4%, 607,000 dispatches. Reuses the ring and hole code of step 3B |
| 3 | 2FED1CAA | 8.4%. Small, plain math, no ring |
| 4 | 106D6DD6, 491C48D0 | Loading time. 96 to 98% of job samples in two captures that look like loading. A host inflate gives the same bytes by definition |
| 5 | 52340253 with FD5B897D | 5.1%, but large, with virtual calls and a PPU handshake |
| 6 | 16900ED7 with 989F9A66, then 4928F3BB with 9811847F | Under 2% together. Port each producer with its consumer |
| 7 | 9FDE3AD8 with BE9F0B01 | No sampled time. Pose bits feed gameplay, so the test effort is high |
| 8 | 1ED5B24D | Rare and the largest. Changes physics |
| With 3B | 8BA47F48, 1744C81F, 659A236B | Tiny. **Use 8BA47F48 as the first job behind the dispatcher**, to prove registration and atomics before 84AB28AB |
| Never | 08AD9F6F, EF8AAD0D | Zero images. Not worth porting |

## job_84AB28ABEF1E4A21

It takes one mesh, split into segments, and produces vertices, indices and RSX commands. For every segment it unpacks, skins, transforms, culls and packs.

Share of the job's own 13,101 samples:

| Kernel | LS entry | Share |
|---|---|---|
| clip | 0x24A8 | 25.0% |
| cull_back | 0x0C10 | 15.1% |
| cull_frustum | 0x1658 | 12.9% |
| write_xyz | 0x1C28 | 12.2% |
| world | 0x4040 | 11.2% |
| skin, three variants | 0x4458, 0x4658, 0x2148 | 10.7% |
| passthrough | 0x0758 | 4.3% |
| unpack | 0x1830 | 1.9% |
| binormal | 0x1A38 | 1.3% |
| normal_only | 0x3EA8 | 1.2% |
| pack_pos | 0x1318 | 0.1% |
| Sequence and index copy | 0x4A60 | 1.3% |
| Setup, DMA, commands | others | 2.7% |

delta (0x13A8) and morph (0x1430) had no samples.

### Entry and staging

`spu_run_spurs_job` builds the local store, then calls LS 0 with r3 = context and r4 = descriptor. Layout, in order, every region rounded to 1024 bytes: binary at 0, input buffer, output buffer, scratch plus stack, cache buffers. The stack default is 8192 bytes.

| Field | Meaning |
|---|---|
| Context +0x00 | LS address of the input buffer |
| Context +0x1C | LS address of the output buffer |
| Context +0x20 | LS address of the scratch buffer |
| Context +0x24 | DMA tag for the job's output, 20 in this port |
| Descriptor +0x0A, u16 | Bytes in the input list, 8 per entry |
| Descriptor +0x18 | Output buffer size |
| Descriptor +0x2C, **u8** | Job type. Bit 0: acknowledge a stalled list after the last segment |
| Descriptor +0x30 | Input list. Each entry: size in the low 15 bits, then EA |
| LS 0x1C8 | SPU number |

Entry i starts at the end of entry i − 1, rounded to 16. The original adds the low 4 bits of the EA. The port ignores them, so **all EAs must be 16-byte aligned**.

### Input list

Fixed order, optional entries are skipped without a gap:

| Entry | Present | Content |
|---|---|---|
| 0 | always | Parameters P |
| 1 | always | Mesh header G with the segment table |
| 2 | always | Indices of segment 0, u16 |
| 3 | always | Vertices of segment 0 |
| next | F bit 0x20000 | Position deltas of segment 0 |
| next | P+0x1C ≠ 0 | Replacement UV stream of segment 0 |
| next | P+0x24 ≠ 0 | Morph stream of segment 0 |
| next | F bit 0x8000 | Matrix palette, 64 bytes per matrix |

Segments 0, 2, 4 share one buffer. **Entries 2, 3 and the streams must be large enough for the largest even segment**, not only for segment 0. The job does not check. The first test runs broke this rule and overwrote the next entry.

### P, parameters

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | ptr | Ring table, 128 bytes per SPU number |
| 0x04 | ptr | Command hole |
| 0x08 | u32 | Command hole size in bytes |
| 0x0C | u32 | F, feature flags |
| 0x10 | u32 | Output vertex stride |
| 0x14 | u32 | C, cull and morph flags |
| 0x18 | ptr | Position delta stream, 12 bytes per vertex |
| 0x1C | ptr | Replacement UV stream, 4 bytes per vertex |
| 0x20 | u32 | UV set to replace |
| 0x24 | ptr | Morph stream |
| 0x28 | f32 | Morph factor |
| 0x2C | u32 | Morph bytes per vertex |
| 0x30 | 4 × vec4 | Clip matrix: factor of x, of y, of z, translation |
| 0x70 | 4 × vec4 | World matrix, same shape |
| 0xB0 | 4 × vec4 | Second matrix for directions |
| 0xF0 | u32 | Overwritten in the local store with the address of G. Never written back |

F, feature flags:

| Bit | Meaning |
|---|---|
| 0x2 | Output color |
| 0x4 | Output normal |
| 0x8 | Output tangent |
| 0x20 | Output UV sets |
| 0x4000 | Transform by the world matrix |
| 0x8000 | Skin with the palette |
| 0x20000 | Add position deltas |
| 0x40000 | Output binormal |
| 0x80000 | Directions use the second matrix |
| 0x200000 << i | Output UV set i |

Unpacking runs if F & 0x100CC000 ≠ 0. Bit 0x10000000 is also the bit of UV set 7. The original does not separate the two. Repacking of directions runs if F & 0x8C000 ≠ 0.

C, cull and morph flags: 0x1 cull on, 0x2 and 0x4 backface cull, 0x8, 0x10 and 0x20 morph positions, normals, tangents.

### G, mesh header

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | u32 | g, source attributes: 0x2 normal, 0x4 tangent, 0x10 color, bits 5 to 8 number of UV sets |
| 0x04 | u32 | Total index count |
| 0x08 | u32 | Total vertex count |
| 0x0C | u32 | Largest index count of a segment |
| 0x10 | u32 | N, largest vertex count of a segment |
| 0x14 | u32 | Largest vertex data size of a segment |
| 0x18 | u32 | Segment count |
| 0x20 + 0x20·i | record | +0x0 vertex EA, +0x4 vertex count n, +0x8 vertex bytes, +0xC index EA, +0x10 index count, +0x14 index base |

n must be a multiple of 4 and at least 4. The original loops test at the end.

### Source vertices

Positions are stored in groups of four vertices: x0 x1 x2 x3, y0 to y3, z0 to z3, 48 bytes. This is called SoA below. All other attributes follow as separate arrays, each present only if g says so:

1. Positions, 12n bytes
2. Normals, 4n, packed 11:11:10
3. Tangents, 4n, same packing, then n handedness bytes rounded to 16
4. Color, 4n
5. UV sets, 4n each
6. Skin data, 32 bytes per four vertices: 16 matrix indices, then 16 weights. Influence k of vertex v is byte 4k + v

### Output vertex

| Offset | Attribute | Vertex array slot |
|---|---|---|
| 0x00 | Position, 3 × f32 | 0 |
| 0x0C | Normal, if F has 0x4 | 2 |
| 0x10 | Tangent, if F has 0x8 | 14 |
| 0x14 | Binormal, if F has 0x40000 | 15 |
| next | Color, if F has 0x2 | 3 |
| next | UV set i, if enabled | 8 + i |

With tangents, color starts at 0x18 even if no binormal is written. With F & 0x2E = 0 the vertex is the position alone, 12 bytes.

### Buffer sizes

- Output buffer, per slot: a16(N·stride + 16) for vertices, a16(2·maxIndices + 16) for indices. One slot for one segment, two for more. Then 16 bytes, then a16(hole + 0x100).
- If the output buffer is too small, the allocator writes its content to EA 0 and starts over. The flush address is never set. **Treat this as an error in Rust.** A drop-in for tests must copy it.
- Scratch: clip data at 12N, 16 bytes per vertex. Normals at 28N if F has 0x4, tangents 12n after them. With several segments the second set of input buffers follows, each rounded to 16.

## Arithmetic contract

These rules apply to every float operation below. Verified: 13 operations, 0 differences.

- Exponent field 255 is an ordinary value range. There is no infinity and no NaN. The largest value is 7FFFFFFF.
- An operand with exponent field 0 is zero. A result that is too small is **+0**, also for negative results.
- Every result is truncated toward zero. Overflow gives 7FFFFFFF with the sign.
- `fma(a,b,c)` is a·b + c with one truncation. `fms` is a·b − c. `fnms` is c − a·b. If a or b is zero, the result is c.
- x − x is +0.
- Comparisons treat +0, −0 and denormals as equal.
- `recip(x)` is the SPU table estimate with its interpolation step and **no** Newton step.
- `rsqrt(x)`: e = estimate, r = fnms(e, fm(e,x), **3F800001**), result fma(r, fm(e, 3F000000), e).
- `to_i31(x)` scales by 2^31, truncates and saturates.

The estimate tables are in `spu_helpers.h` of ps3recomp, functions `spu_frest`, `spu_frsqest` and `spu_fi`.

### Fixed vectors

Produced by the lifted helpers. Use them as the first unit test.

| Operation | Result |
|---|---|
| fma(3F800001, 3F800001, 0) | 3F800002 |
| fma(3F800001, 3F800001, BF800000) | 34800000 |
| fma(0, 7FFFFFFF, 40000000) | 40000000 |
| fma(7F800000, 3F800000, 0) | 7F800000 |
| fma(7FFFFFFF, 40000000, 0) | 7FFFFFFF |
| fma(00800000, BF000000, 0) | 00000000 |
| 3F800000 + B3800000 | 3F7FFFFF |
| 7F7FFFFF + 7F7FFFFF | 7FFFFFFF |
| 80000000 + 80000000 | 00000000 |
| recip(3F800000), recip(40400000) | 3F7FF800, 3EAAA800 |
| recip(C0000000), recip(0) | BEFFF800, 7FFFF800 |
| rsqrt(3F800000), rsqrt(40000000) | 3F800000, 3F3504F3 |
| rsqrt(40800000), rsqrt(0) | 3F000000, 7FFFFFFF |

### Implementing it in Rust

**Scalar form.** Works with integers and f64 only:

1. Take the fast path if all operands have an exponent field from 1 to 254.
2. Multiply in f64. The product of two f32 values is exact.
3. Add in f64, compute the rounding error with the two-sum method, and step one bit toward zero if the sum was rounded away from zero.
4. Cut to f32 by clearing the low 29 bits. If the exponent leaves 1 to 254, redo the operation in integers.

This form gave the same bits with the CPU in its default mode and in the job threads' mode.

**Speed.** The scalar form is not the end state. Time of the model divided by time of the lifted code, `SPU_FLOAT_RZ` mode, one run on a busy machine:

| Kernel | Model ÷ lifted |
|---|---|
| clip, world | 3.0 |
| skin | 2.0 |
| Whole segment | 1.8 |
| cull_back, write_xyz | 0.8 |
| passthrough | 0.4 |

So port the culls and the copy kernels in scalar Rust, and give clip, world and skin a NEON path. The scalar form stays as the reference and as the fallback.

**SPU_FLOAT_RZ.** With this setting, the port's default, the job runner puts the CPU into truncation with flush-to-zero around each job. Rust code called from there inherits that mode. Rules:

- Rust assumes the default mode when it folds constants. Keep all contract constants as bit patterns.
- A NEON path may rely on the truncating mode only if it sets or checks it itself.
- The hardware still has infinities, and flush-to-zero can give −0. Check each group of lanes for exponent field 255, and turn −0 results into +0. Fall back to the scalar form otherwise.
- Any other Rust work called from a job, such as logging, must not depend on rounding.

The lifted job gave the same bytes with the setting on and off.

### Bit-exact or epsilon

| Data | 3A and 3B | 3C |
|---|---|---|
| Visible count, index bytes, FFFF positions | Exact | Exact |
| Clip flags and the sign of the triangle area | Exact | Exact |
| DMA list, ring state, command words, label | Exact | Command words and label exact |
| Positions | Exact | Exact by default |
| Packed directions | Exact | Exact by default |

There is no epsilon in 3A and 3B. The contract is cheap to meet and every tolerance hides real errors: replacing the fused operation, the truncation or the estimate changed the result in the tests.

If 3C ever relaxes this (proposed, not tested): at most 1 step in each packed direction component and 4 units in the last place for positions. All passes that draw the same mesh must then use the same code, or depth-equal tests will flicker.

## Step 3A: kernels

Every kernel takes the state S and a slot. Read only the fields named here.

| Slot field | Meaning |
|---|---|
| +0x00, +0x04, +0x08 | Index buffer, index count, index base |
| +0x0C | Visible index count |
| +0x10, +0x14 | Vertex buffer, vertex count n |
| +0x18, +0x1C, +0x20 | Delta, replacement UV and morph buffers |
| +0x24 | Positions. The same address as +0x10, transformed in place |
| +0x28, +0x2C | Handedness bytes, skin data. Set by the kernels |
| +0x30, +0x34 | Output vertices, bytes used |
| +0x38, +0x3C | Output indices, bytes used |

S+0x08 is P, S+0x28 the clip buffer, S+0x2C the direction buffer, S+0x48 the palette. S+0x50 and S+0x54 are the running EAs of the UV and morph streams.

Suggested Rust shape: one struct of slices per segment instead of S and slot. The differential harness maps it to these offsets.

### Segment sequence, 0x4A60

1. unpack.
2. delta, if F has 0x20000.
3. skin, if F has 0x8000.
4. world, if F has 0x4000. **Otherwise** normal_only, if F has 0x80000.
5. morph, if the morph stream is present.
6. If C has 0x1: clip, then cull_back if C & 6 ≠ 0, else cull_frustum. If the visible count is 0, add n·stride to +0x34 and return.
7. If C does not have 0x1: visible count = index count.
8. Append 2·visible bytes of indices to the output indices and advance +0x3C.
9. If F & 0x2E = 0: pack_pos and advance +0x34 by 12n. Otherwise write_xyz, passthrough, binormal if F has 0x40000, and advance by n·stride.

Morph runs **after** the transform, so morph data is in world space.

### unpack, 0x1830

Runs if F & 0x100CC000 ≠ 0 and F has 0x4 or 0x8. Each source word q holds x in bits 0 to 10, y in 11 to 21, z in 22 to 31, signed.

- x = fma(s(q << 21), 3F801002, 3A001002). y the same from bits 11 to 21 moved to the top.
- z = fma(s(q & FFC00000), 3F802008, 3A802008).
- s(v) reads v as a signed integer divided by 2^31.

Writes SoA to the direction buffer. With F bit 0x8 it also unpacks the tangents to +12n, and sets slot +0x28 to vertices + 20n.

### delta, 0x13A8

position = position + delta, per component. The delta stream is SoA.

### skin, 0x4900

Skin data starts after all arrays present in g. The offset is 12n, plus 4n each for normal, tangent and color, plus a16(n) for handedness, plus 4n per UV set. Stored in slot +0x2C.

| Condition | Skinned |
|---|---|
| g has 0x4 and F has 0x8 | Position, normal, tangent |
| Otherwise g has 0x2 and F has 0x4 | Position, normal |
| Otherwise | Position |

For influence k = 0 to 3, in this order, starting from 0:

- w = fm(weight byte as float, **3B808080**).
- p = fma(x, M0, fma(y, M1, fma(z, M2, M3))), sum = fma(p, w, sum).
- Directions use fma(x, M0, fma(y, M1, fm(z, M2))) with the same weight.

M0 to M3 are the four vec4 of the matrix. The weights are not normalized. Afterwards each direction is multiplied by rsqrt of its squared length, fma(z,z, fma(y,y, fm(x,x))). Positions are not divided.

### world, 0x4040

- position = fma(x, W0, fma(y, W1, fma(z, W2, W3))) with the matrix at P+0x70.
- If F has 0x4: transform the normals too, and the tangents if F has 0x8, with three normalized rows R0 to R2: fma(x, R0, fma(y, R1, fm(z, R2))).
- Row source without F bit 0x80000: the first three vec4 of the world matrix.
- With it, for world row w and second matrix B0 to B3: fa(fma(B2, w.z, fm(B0, w.x)), fma(B3, w.w, fm(B1, w.y))).

**Row normalization includes the fourth component** and has its own rounding order:

1. u[k] = fma(v[k+1], v[k+1], fm(v[k], v[k])), with k+1 modulo 4.
2. s[k] = fa(u[k], u[k+2]), modulo 4.
3. x and z are multiplied by rsqrt(s[0]), **y by rsqrt(s[1])**.

### normal_only, 0x3EA8

The direction part of world, with the normalized rows of the second matrix at P+0xB0. Positions stay.

### morph, 0x1430

a = fma(fs(m, a), factor, a). The stream holds the parts that are enabled, one after the other, 12n bytes each:

1. Positions, if C has 0x8.
2. Stop unless F has 0x4 and C has 0x10. Normals.
3. Stop unless F has 0x8 and C has 0x20. Tangents.

### clip, 0x24A8

For each vertex: c = fma(x, C0, fma(y, C1, fma(z, C2, C3))) for all four components, with the matrix at P+0x30. Then r = recip(c.w).

Writes 16 bytes: fm(c.x, r), fm(c.y, r), flags, 0.

| Flag | Condition |
|---|---|
| 0x01, 0x02 | c.x > c.w, −c.w > c.x |
| 0x04, 0x08 | c.y > c.w, −c.w > c.y |
| 0x10, 0x20 | c.z > c.w, 0 > c.z |
| 0x80000000 | 0 > c.z |

If c.w is zero, the six low flags are cleared. The high flag stays.

### cull_back, 0x0C10

T = index count / 3, rounded down. Vertex i of the clip buffer is (index − base) & FFFF.

A triangle is culled if either holds:

- The six low flags of its three vertices have a common bit.
- No vertex has the high flag, and the area sign says so. With e1 = V2 − V0 and e2 = V2 − V1, area = fms(e1.x, e2.y, fm(e1.y, e2.x)). With C bit 0x2 it is culled if the sign bit is clear, otherwise if the sign bit is set.

Zero area has a clear sign bit: culled with C bit 0x2, kept with only 0x4.

Output, in place in the index buffer:

1. Triangles 0 to 8·⌊T/8⌋ − 1: a culled triangle becomes FFFF FFFF FFFF. A visible one stays.
2. The write position is the end of the batches if any batch triangle is visible, else the buffer start.
3. The remaining T mod 8 triangles: **always write the three indices**, advance only if visible.
4. Visible count = (write position − start) / 2.

An implementation that skips the write of an invisible remainder triangle gives the same picture, but different bytes. The strict test sees it.

### cull_frustum, 0x1658

Only the first condition. All T triangles are compacted, with the same "always write" rule. No FFFF is produced. The original never ends if T is 0. Return count 0 in Rust.

### pack_pos, 0x1318

SoA to 12-byte positions at slot +0x30. It ignores +0x34. That is safe because 12n is a multiple of 48.

### write_xyz, 0x1C28

Writes the position at the output, stride P+0x10. If F & 0x8C000 ≠ 0 and F has 0x4 or 0x8, it also packs the normal to +0xC, and the tangent to +0x10 if F has 0x8.

Packing:

- x: to_i31(fma(3F7FE000, x, BA000000)), top 11 bits into bits 0 to 10.
- y: the same, into bits 11 to 21.
- z: to_i31(fma(3F7FC000, z, BA800000)), top 10 bits into bits 22 to 31.

### passthrough, 0x0758

Copies source words that need no change. The source starts at a16(12n) and the target offset at 0xC.

1. g has 0x2: if F has 0x4, copy the normal unless F & 0x8C000 ≠ 0, target offset = 0x10. Skip a16(4n) of source.
2. g has 0x4: if F has 0x8, copy the tangent under the same condition, target offset + 8. Skip a16(4n) + a16(n).
3. g has 0x10: if F has 0x2, copy the color, target offset + 4. Skip a16(4n).
4. If F has 0x20, for each UV set i: if i = P+0x20 and the replacement stream exists, continue reading from slot +0x1C. If the set is enabled, copy it, target offset + 4. Then advance the source by 4n.

The source does not return to the vertex data after a replacement. So only the last set can be replaced safely. A UV count of 0 with F bit 0x20 is not safe in the original.

### binormal, 0x1A38

cross(N, T) at +0x14, packed as in write_xyz. x = fms(N.y, T.z, fm(N.z, T.y)), y = fms(N.z, T.x, fm(N.x, T.z)), z = fms(N.x, T.y, fm(N.y, T.x)). Flip the sign of all three if the top bit of the handedness byte is set.

### draw_words, 0x5188

Input: visible count c, index offset o. All words are RSX command words.

1. 00041714 0, 0008181C (o & 1FFFFFFF) 00000010, 00041808 5. That is 16-bit indices and triangles.
2. k = indices up to the next 128-byte boundary of o. If k ≠ 0 and c > k: 00041824 (k − 1) << 24. Continue at index k.
3. While more than 0x7FF00 indices remain: 5FFC1824 and 2,047 words of 256 indices each.
4. Header 40001824 with the number of groups in bits 18 and up. One word per group: (length − 1) << 24 | first index, up to 256 indices.
5. 00041808 0.

## Step 3A test matrix

Compare the full buffer contents, not only the results. Run each row in both float modes.

| # | Test | Input | Expected |
|---|---|---|---|
| A1 | Arithmetic | The fixed vectors above | Listed bits |
| A2 | Arithmetic, random | 20 million values per operation, one quarter each: small, wide range, raw bits, edge values | 0 differences |
| A3 | Near cancellation | c = −(a·b) with the last bits changed | 0 differences |
| K1 | unpack | 00000000 | 3A001002, 3A001002, 3A802008 |
| K2 | unpack | 7FDFF800 | 3A001002, 3F7FFFFF, 3F7FFFFF |
| K3 | unpack | 80200400 | BF7FFFFF three times |
| K4 | pack | (0,0,0), (1,0,0) | FFFFFFFF, FFFFFBFF |
| K5 | pack | (−1,1,−1), (0,0,1) | 801FFC00, 7FFFFFFF |
| K6 | clip, position (0.5, 0.25, 2) | Matrix that keeps x, y, z and sets w = z | 3E7FF800, 3DFFF800, 0, 0 |
| K7 | clip, position (3, −3, 1) | Same matrix | 403FFA00, C03FFA00, 9, 0 |
| K8 | clip, position (1, 1, −1) | Same matrix | BF7FF800, BF7FF800, 80000025, 0 |
| K9 | clip | w = 0 and z < 0 | Low flags 0, high flag set |
| B1 | cull_back, C = 5, triangles 012, 021 | V0 (0,0), V1 (1,0), V2 (0,1) | Count 3, buffer 0 1 2 0 2 1 |
| B2 | Same with C = 3 | | Count 3, buffer 0 2 1 0 2 1 |
| B3 | Zero area 0 1 1 | C = 3, then C = 5 | Count 0, then 3 |
| B4 | 9 triangles, 1 to 7 culled | C = 5 | **Count 27**, 21 entries FFFF |
| B5 | 9 triangles, 0 to 7 culled | C = 5 | Count 3, triangle 8 at the start, then FFFF up to entry 23 |
| B6 | Index count 0, 1, 2 | cull_back | Count 0, buffer unchanged |
| B7 | Index count not a multiple of 3 | cull on and off | Off copies all, on drops the rest |
| B8 | Index base ≠ 0 | base up to FFFF | Same visibility as base 0 |
| B9 | cull_frustum, one triangle outside, one inside | | Count 3, compacted |
| D1 | draw_words, c = 3, o = 100h | | 11 words, 40041824 02000000 |
| D2 | c = 300, o = 102h | | 13 words, 00041824 3E000000, then 40041824 EC00003F |
| D3 | c = 600, o = 180h | | 400C1824, FF000000, FF000100, 57000200 |
| D4 | c = 7FF00h and 7FF01h, o = 0 | | 2,057 and 2,059 words. Exactly 7FF00h does **not** split |
| P1 | Whole segment | Random F, C, g, stride, n = 4 to 64 | 0 differences |

D4 needs care: 7FF00h indices use a normal header with 2,047 groups, which has the same bits as the split header.

Faults to inject. Each one must fail at least one test:

- Host rounding, multiply then add, exponent 255 as infinity, exact 1/x, exact 1/√x, constant 3F800000 in place of 3F800001.
- Weight 3B808081, three influences, one shared length for the row, second matrix ignored.
- Compacting the batches, counting only visible indices, keeping the write position after empty batches, ignoring the high flag, ignoring the base.
- Area from other edges, no handedness, no alignment draw, wrong split limit.

## Step 3B: whole job

### DMA order

This order is part of the contract. "ctx" is the tag from the context.

| # | Command | Size | Tag | Content |
|---|---|---|---|---|
| 1 | GETLLAR | 128 | | Ring line of this SPU number |
| 2 | GET, wait, repeated while the ring is full | 4 | ctx | Read position |
| 3 | PUTLLUC | 128 | | Ring line with the new write position |
| 4 | GET, up to 5 | varies | 10 | Next segment: vertices, indices, deltas, UV, morph |
| 5 | Process the current segment | | | |
| 6 | Wait, if the last segment sent data | | ctx | |
| 7 | PUT | a16 | ctx | Vertices, then indices |
| 8 | Back to 4. From the second round on, wait for tag 10 first | | | |
| 9 | GETF | 4 | ctx | Read-back of the start of the output |
| 10 | PUT, only if the hole is larger than 128 | size − 128 | ctx | Hole from byte 128 on |
| 11 | **PUTF** | min(128, size) | ctx | Start of the hole |

There is no wait after step 11. The job ends while the last transfer may still run on real hardware. In the port every transfer is done at once.

### Ring reservation, 0x59E8

Line at ring table + 128·SPU number:

| Offset | Meaning |
|---|---|
| 0x00 | RSX offset of the ring start |
| 0x04 | EA of the ring start |
| 0x08 | Write position |
| 0x0C | Last known read position |
| 0x10 | EA where the RSX publishes the read position |
| 0x14 | Label index |

1. vb = a128(total vertices · stride). size = a128(vb + a128(2 · total indices + 12 · segments)).
2. new = write + size. The ring holds 0x800000 bytes.
3. Blocked if read > write **and read ≤ new**. Also blocked if new > 0x800000 and read ≤ size.
4. While blocked: read 4 bytes from the EA at +0x10, store them at +0x0C, test again. The first poll is immediate, later ones wait for 25 timer reads.
5. If new > 0x800000: start at 0 and new = size.
6. Store new at +0x08 and write the line back.
7. Results: offset = start + line+0x00, EA = start + line+0x04, label index = line+0x14, label value = new.

Vertices go to EA, indices to EA + vb.

The write in step 6 is unconditional. It is only correct because one SPU number runs one job at a time. In the port, keep the lock-line lock and the notification of other reservations, as `spu_dma.h` does.

### Segment streaming, 0x0080

- One segment: no streaming at all.
- Slot = segment number & 1. Slot 0 uses the staged inputs, slot 1 the scratch buffers.
- Preparing segment i + 1 sets count, base and n from the table and clears +0x0C, +0x28, +0x2C, +0x34 and +0x3C.
- Index bytes a16(2 · count). Deltas 12n, UV 4n, morph n · P+0x2C. The three stream EAs advance by the bytes read and start behind segment 0.
- After the last segment, bit 0 of the job type byte makes the job acknowledge a stalled list tag.

### Segment output, 0x3920

1. For vertices, then indices: copy the last (used mod 16) bytes to the start of the **other** slot's output buffer and set its used size to that remainder. The next segment continues there.
2. If the visible count is 0: add the used vertex bytes to the vertex EA. Stop.
3. PUT vertices to EA & ~15, size a16(used). Advance the EA by used & ~15. The same for the indices.
4. Add the visible count to the total.

A 16-byte unit that two segments share is sent twice. The second time it is complete.

### Command hole, 0x2678

Build the words in a buffer with the same offset within 128 bytes as the hole:

1. If the total visible count is not 0:
   1. 00041710 0, then 00041714 0 three times.
   2. 00041680 and the vertex offset. Then one offset word per enabled attribute, in this order: normal 00041688, tangent 000416B8, binormal 000416BC, color 0004168C, UV set i 00041680 + 4·(8 + i).
   3. draw_words with the total count and offset + vb.
2. Always: 00041D6C (label index & FF) << 4, 00041D74 label value. This is how the RSX publishes the read position.
3. Fill the rest of the hole with 0.

With tangents the binormal word is always written, also if F lacks 0x40000. The job does not check that the words fit. **Check it in Rust and stop loudly.** A mesh with no visible triangle must still release the label, or the ring fills up and every later job waits forever.

### Publishing the hole

The PPU parks a JUMP to itself at the start of the hole. The RSX thread waits there. `spu_put_copy` in `spu_dma.h` does this:

- It looks at the first byte of the transfer and of each later 128-byte line. A high nibble of 2 means a parked JUMP.
- If one is found, it copies the lines **from last to first**. In a parked line it writes bytes 8 and up first, and the first 8 bytes last, as one 64-bit release store.
- If none is found, it is a plain copy. Ordering every PUT cost 3 to 4% of the frame rate, says the project handoff.

A Rust version needs the same: everything else first, vertices and indices included, then one aligned `AtomicU64` store with `Release` at the hole start. The RSX side reads it with acquire. An ordinary slice copy of the hole is a data race and can show the new first word with old words behind it.

If the hole start is not 128-byte aligned, the last 128-byte transfer covers two lines. The rule above still works.

### Drop-in shape

- Register the Rust function for fingerprint 84AB28ABEF1E4A21 in place of the lifted entry. It has the lifted entry signature: one pointer to the SPU context. Read r3 and r4, work on the staged local store, return.
- Add a runtime switch that selects the lifted entry again.
- Send ring lines, GETs and PUTs through the existing MFC functions. They also run the RSX put hook and the reservation checks. A direct copy skips both.
- Do not copy the local store afterwards. The port already turns that off by default (`g_spurs_job_keep_ls`, `PORT_KEEPLS`).
- Registers after the return do not matter to the job runner. The strict test still compares r1 and r80 to r127.

### Step 3B test matrix

Compare the local store outside the stack, the state block, every PUT target, and the ordered transfer list with command, LS address, EA, size and tag.

| # | Test | Expected |
|---|---|---|
| J1 | 1 segment | No tag 10 transfers |
| J2 | 2 to 5 segments, different n | Streams advance, slots alternate |
| J3 | Stride and n that leave a remainder in the index stream | Shared unit sent twice, second copy complete |
| J4 | One segment fully culled, in the middle | Vertex EA advances, index EA does not, no PUT |
| J5 | All segments culled | No draw words. The label words are still there |
| J6 | Ring wrap: new just above and exactly 0x800000 | Exactly 0x800000 does not wrap |
| J7 | Ring full, then free after 0 to 3 polls | Poll count and order match |
| J8 | Read position = new | Blocked |
| J9 | Hole start at every multiple of 16 within 128 bytes | Same offset in the local copy |
| J10 | Hole of 128 bytes or less | One PUTF, no PUT |
| J11 | Job type byte with bit 0 set and clear | Acknowledge present and absent |
| J12 | Output buffer too small | Test mode copies the original. Release mode reports an error |
| J13 | Parked JUMP, reader thread polling the hole | The reader never sees a new head with old data |
| J14 | Six jobs with six SPU numbers | Same bytes per ring as one at a time |

J10, J13 and J14 are **not** covered by the runs below.

Faults to inject: read < new in place of ≤, remainder dropped, vertex EA not advanced for an empty segment, tag wait removed, GET in place of GETF, hole sent in one PUT, label value = old position.

## Step 3C: without the local store

Do this only when 3B has run in the game with no difference.

| Today | Replace with |
|---|---|
| Copy of the binary, inputs gathered into the store | Slices over guest memory from the input list |
| Two input slots, tag 10 | Direct access to each segment |
| Positions transformed in place | A thread-local work buffer. **Never write to the source mesh** |
| Two output slots, 16-byte remainder | Write straight to the ring |
| GETF read-back | Nothing. The release store orders the earlier writes |
| Command words in the store, two transfers | Build locally, then publish as above |

What must stay:

1. One ring per SPU number, with the same line format. F65B77DD and 9811847F contain the same reservation scheme. Whether they use the same table is inferred. Change the format only when all users are ported.
2. The vertex gap of an empty segment, because the indices of later segments count on it.
3. The index bytes, FFFF included, and the RSX restart index setting that skips them.
4. The label release, also for an empty mesh.
5. The RSX put hook call for the hole, and job completion only after the hole is published.

Compacting the batches is a possible gain in 3C. The handoff counted 47% restart entries at 90:13. It changes the command words, so test it as a separate step.

## Order of work

1. Arithmetic module with A1 to A3.
2. cull_back and cull_frustum in scalar Rust, B1 to B9.
3. clip, scalar first, then NEON against the scalar form.
4. write_xyz, passthrough, pack_pos, unpack, binormal.
5. world, skin, normal_only, delta, morph, then P1.
6. draw_words, D1 to D4.
7. 8BA47F48 behind the dispatcher, as a pilot.
8. 3B with the runtime switch, J1 to J14.
9. In the game: compare mode first, with both versions on the same staged input. Then measure 90:13 and 600:3.

## Evidence

### Runs

The oracle was the lifted C of the job, compiled outside the port, with a stub for the DMA channels. The model is separate safe Rust. Inputs were synthetic and random. Each kernel comparison covers local store 0 to 0x3DFFF and registers r1 and r80 to r127.

| Subject | Cases | Differences |
|---|---|---|
| 13 arithmetic operations, default CPU mode | 23,592,960 each | 0 |
| The same, model in truncation and flush-to-zero mode | 4,718,592 each | 0 |
| 13 kernels, lifted code in default mode | 60,000 each | 0 |
| 13 kernels, `SPU_FLOAT_RZ` mode | 60,000 each | 0 |
| Segment sequence | 60,000 per mode | 0 |
| draw_words | 3,000 per mode, 1,162 with a split | 0 |
| **Whole job** | 60,000 per mode, plus 120,000 per mode with another seed | 0 |
| Injected faults | 40 | 39 caught |

The fault that was not caught leaves +0x34 uncleared when the next segment is prepared. It has no effect: the output step always overwrites that field before use.

Branches reached by the 60,000 whole-job cases, per mode:

| Situation | Cases |
|---|---|
| More than one segment | 39,946 |
| Ring full, at least one poll | 15,140 |
| Ring wrap | 11,917 |
| Output buffer overflow | 6,004 |
| Nothing visible | 1,674 |

The tests found two errors in the first reading of the code. The job type is a byte, not a word. And the input entries must fit the largest even segment.

The files are in `run/phase2/spec_spurs/h`, which git ignores. `model.rs` is the model, `soft.rs` the arithmetic, `main.rs` the tests, `build.sh` builds them.

### Not covered

- **No real input of this job was available.** The 35 saved captures are all from 9FDE3AD8. Save about 100 real descriptors with inputs before switching 3B on.
- Segments with more than 64 vertices, and more than 8 UV sets.
- Indices outside the segment. An FFFF in the source would read a foreign clip entry.
- The parked JUMP order and parallel jobs. Read from the source only.
- Command words that do not fit into the hole.
- Real hardware. The oracle is the recompiler, not an SPU.
- The other jobs. Their roles and transfers were read, not tested.
- 37 other fingerprints that the logs report as not found, 31 of them once.

### Inferred

- All names, and the meaning of the F bits as features. The effect of each bit is verified.
- Tangent, binormal, color and UV as attribute meanings. They follow from the math and the array slots.
- The CPU shares come from captures of several builds and scenes. They rank the jobs. They do not predict a frame rate.

## Corrections to other documents

| Document | Says | Should be |
|---|---|---|
| [symbols_eboot.toml](symbols_eboot.toml) | 0x0042E028 StreamJobs_QueueDecompress | It launches the copy job 491C48D0. Name StreamJobs_QueueMemCopy |
| [symbols_eboot.toml](symbols_eboot.toml) | 0x0042E268 StreamJobs_QueueMemCopy | It launches the inflate job 106D6DD6. Name StreamJobs_QueueDecompress |
| [subsystems.md](subsystems.md), Wave 3 item 2 | The other 18 jobs have no rank | 16 are real and ranked above, 2 are zero images |
| Task brief | 69% of the time is in job_84AB28AB | 69% is all job code. 84AB28AB is 81% of the sampled job code, so about 56% of job-thread time. That is an estimate from two sources |

The ZoneNext correction from [wave3_audio.md](wave3_audio.md) is applied in [symbols_gamelogic.toml](symbols_gamelogic.toml). `tomllib` loads the file.
