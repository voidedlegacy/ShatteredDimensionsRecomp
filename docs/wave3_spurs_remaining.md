# Wave 3 · Rewrite specs for the remaining SPURS jobs

**Start with the inflate job 106D6DD6.** It is completely specified, it matched the lifted job on 6,580 real package blocks, and a table decoder in Rust ran 8 times as fast as the lifted one.

**Steps 1 to 3 cover inflate and every remaining job that had sampled CPU time.** Steps 4 to 8 had 0 hits in the 24 gameplay captures.

This document continues [wave3_spurs_jobs.md](wave3_spurs_jobs.md), which covers 84AB28AB and the job catalog.

| Step | Job | Role | Status |
|---|---|---|---|
| 1 | 106D6DD6 | zlib inflate of package blocks | **Verified**, whole job |
| 2 | 52340253 | RSX command builder | **Verified**, whole job |
| 3 | 16900ED7 | Particle update | **Verified**, whole job except module type 6 |
| 3 | 989F9A66 | Sprites from particles | **Verified**, whole job |
| 4 | 9811847F | Trail geometry and draw | **Verified**, whole job |
| 5 | FD5B897D | RSX command builder, second variant | Writer, handshake and descriptor **verified**. Draw path read |
| 6 | 4928F3BB | Trail simulation | Read, layout only. 316 real runs are ready as a test base |
| 7 | BE9F0B01, then 9FDE3AD8 | Poses | Read, layout only |
| 8 | 1ED5B24D | Collision | Read, layout only |

Ten rules that are easy to break:

1. **Package blocks never reach the end of their zlib stream.** A decoder that demands a complete stream rejects every real block.
2. Inflate output that was decoded before an error is still written to memory. The job reports no error.
3. The command buffer handshake has two parts. The mailbox reply only says that the event was queued. **The new block is ready when control word +0 is zero.**
4. The CALL word is written after the command buffer. The RSX may run the commands as soon as the CALL is there.
5. Every reserved command hole starts each 128-byte line with a parked JUMP to itself.
6. The control block table is at P+0x88 in 52340253 and at **P+0x94 in FD5B897D**.
7. The "empty" maximum of the particle bounding box is 0x00800000, the smallest positive number. It is not the most negative one.
8. Particle module types 1 and 2 overwrite the first axis of the volume before the oriented-box test.
9. Trail nodes are walked from last to first.
10. All arithmetic is SPU arithmetic. See the [arithmetic contract](wave3_spurs_jobs.md#arithmetic-contract).

## Conventions

- "LS" is the 256 KB local store. EA is a guest main-memory address. LS addresses such as 0x0D70 are entry points in the job image.
- All multibyte values are big-endian. Offsets are hex. Counts are decimal unless they start with 0x.
- `a16(x)`, `a64(x)` and `a128(x)` round up. Float constants are bit patterns.
- **Verified** means a separate Rust model matched the lifted job in a differential test. **Read** means taken from the image or from transfer logs without such a test. **Inferred** means the meaning is proposed.
- All names are proposed. The images carry no symbols.
- "Halt" means the job executes a halt instruction. The port treats that as a crash. A rewrite must never get there with valid input, so an assertion is enough.

Two arithmetic idioms occur in every float job. `fm` is multiply, `fma(a,b,c)` is a·b+c, `fnms(a,b,c)` is c−a·b, each cut toward zero once.

| Name | Steps |
|---|---|
| `sqrt(x)` | e = rsqrt estimate of x. h = fm(e,x). Result fma(fnms(e,h,3F800001), fm(h,3F000000), h) |
| `div(n,d)` | r = reciprocal of d, estimate plus interpolation. q = fm(n,r). Result fma(fnms(q,d,n), r, q) |

`1/x` is `div(1.0, x)`. The host quotient and host root give different last bits.

### Staging that all jobs share

Verified against the real descriptors. The parts are placed in this order, each rounded up to 1,024 bytes: image at 0, input list, output buffer, scratch and stack, cache entries. The job context is at LS 0x3FBC0 and the descriptor copy at 0x3FC00. The tag is 20 (0x14). The SPU number is at LS 0x1C8 and counts from 2 in the game.

## 106D6DD6, inflate

Launch site 0x0042E268. **Verified.**

### Descriptor

| Offset | Type | Value | Meaning |
|---|---|---|---|
| +0x04 | u32 | 0x005F9600 | Image EA |
| +0x08 | u16 | 0x746 | Image size / 16 |
| +0x0A | u16 | 0x10 | Bytes of input list |
| +0x14 | u32 | 0x8000 | Total input bytes |
| +0x18 | u32 | 0 | Output buffer. The job uses scratch instead |
| +0x1C | u16 | 0 | Stack, default size |
| +0x1E | u16 | 0x1BE6 | Scratch / 16, so 114,272 bytes |
| +0x30 | 2 × 8 bytes | {0x4000, EA}, {0x4000, EA+0x4000} | Input list. The two parts are contiguous in LS |
| +0x40 | u64 | 0x8000 | Compressed size. The job reads the low word at +0x44 |
| +0x48 | u64 | | Output EA |
| +0x50 | u64 | up to 0x40000 | Bytes wanted. The job reads the low word at +0x54 |

Scratch use: the first 0xA530 bytes hold the zlib state (9,520) and the window (32,768). The output buffer follows.

**The output buffer is 14,848 bytes (0x3A00), not 16 KB.** The job computes the scratch size as field × 8 instead of field × 16, so it uses 57,136 of the 114,272 bytes. This number matters only for the transfer list and for r3.

### Stream format

- A zlib stream: header of 2 bytes, deflate data, Adler-32. Window size up to 15 bits. No gzip and no raw deflate.
- The code is zlib 1.2.3, linked statically. Its rules decide which corrupt streams stop where:

| Case | zlib 1.2.3 |
|---|---|
| Header | (CMF·256+FLG) mod 31 = 0, method 8, window ≤ 15 bits |
| Preset dictionary bit | Stops with no output |
| Dynamic header | Error if more than 286 length codes or 30 distance codes |
| Incomplete code | Error, except a length or distance code with one single 1-bit symbol |
| No distance codes at all | Allowed until a match needs one |
| No end-of-block symbol | **Not checked.** Later zlib versions reject it |
| Distance beyond the start of the output | Error |
| Wrong Adler-32 | Error status, but all bytes are already out |

### Loop

1. Call inflate with 14,848 bytes of room.
2. Add the bytes produced to the total. If the total is over the wanted size, cut the piece.
3. PUT the piece and wait for the tag. The wait also happens for 0 bytes.
4. Repeat while inflate returned OK and the total is below the wanted size.

A PUT is split like this: 1, 2, 4 or 8 bytes until the LS address is 16-aligned, then pieces of up to 0x4000 bytes in multiples of 16, then 8, 4, 2, 1. With an aligned output EA there is one PUT per chunk plus the tail.

Wanted size 0 gives no transfer and r3 = 1.

### Status

**No status word is written to memory.** The job returns r3 = 1 if the last inflate call returned OK, which means the wanted size was reached. It returns 0 for stream end, error, dictionary or missing input. The job manager ignores r3. The caller only learns that the job ended.

Halts: the output EA is not 16-aligned, or a truncated stream leaves an odd number of bytes and the job tries another round.

### Package blocks

Verified on all blocks of the `.pkz` files in the cache folder.

| Offset | Meaning |
|---|---|
| +0x00 | BABEB1B0 |
| +0x04, +0x08 | 0x8000, 0x8000 |
| +0x0C | Largest output of one block |
| +0x10 | Number of blocks |
| +0x14 | Compressed size |
| +0x18 | Total output |
| +0x1C | u32 per block: end of its output, cumulative |

Block i is at file offset 0x8000·(i+1). It is a zlib stream (78 01) **cut off at 32 KB**. The decodable data is 0 to 31,600 bytes longer than the wanted size.

### Rust version

A std-only inflate gives the same bytes and the same r3 if it follows four rules:

1. Return the partial output on error and on missing input.
2. Stop at the wanted size. Success means the size was reached, not that the stream ended.
3. Apply the 1.2.3 rules in the table above. Only corrupt input needs this.
4. Compute r3 with the 14,848-byte chunk limit. Only corrupt input needs this.

The whole output can be written in one pass, without a window: the output buffer in guest memory is the window. Do not read back from guest memory if another thread may write there. Decode into a host buffer of the wanted size and copy.

Speed on 400 real blocks, one run: 518 MB/s for the Rust table decoder, 63 MB/s for the lifted job. Both include memory copies and exclude the job manager.

### Tests

| Set | Cases | Differences in bytes, transfers, r3 or halt |
|---|---|---|
| Synthetic, half in each float mode | 48,000 | 0 |
| Real package blocks, 424.7 MB of output | 6,580 | 0 |
| Injected faults | 5 | 5 caught |

The synthetic set holds about 9,700 stored-only, 9,700 fixed, 9,600 dynamic and otherwise mixed streams. 24,000 were cut by the wanted size, 12,000 had flipped bits, 6,000 were truncated and 6,000 had a wrong Adler-32. 4,929 ended in the halt. The largest output was 262,144 bytes, so 18 chunks.

Faults: bad header accepted, stored length check ignored, too-far distance accepted, no cut at the wanted size, incomplete codes accepted. The first one showed up in only 1 of 400 cases, so keep the test count high.

## 52340253 and FD5B897D, RSX command builders

**52340253 is verified as a whole job. In FD5B897D the shared writer, the handshake and the outer transfers are verified. Its draw path is read.**

The job turns a list of draw records into three things: a command buffer, a list of new SPURS jobs and a parameter area for those jobs. For each draw it creates one vertex job (84AB28AB) and, if the fragment program needs constants, one constants job (F65B77DD). The new jobs later fill the holes that this job left in the command buffer.

### Shared code

7,919 of the 9,644 instruction words of 52340253 also occur in FD5B897D (10,476 words), once branch targets are masked. That is 82%, more than the 409 of 602 blocks that a plain comparison finds.

| Function | 52340253 | FD5B897D |
|---|---|---|
| Vertex program bind | 0x01F8 | 0x28A0 |
| Reserve a command hole | 0x0640 | 0x2CE8 |
| Attribute set | 0x0948 | 0x2FF0 |
| New command block, the handshake | 0x0D70 | 0x3418 |
| Finish: RETURN, CALL, control | 0x10D0 | 0x3778 |
| Buffer full callback | 0x13A0 | 0x3A48 |
| Start: load the control block | 0x1878 | 0x3F20 |
| Program list bind | 0x1CF8 | 0x43A0 |
| Restore render state, set render state | 0x1FE0, 0x25F8 | 0x44F0, 0x4B08 |
| Fragment constants job (F65B77DD) | 0x4DD8 | 0x5B18 |
| Hole size | 0x5A18 | 0x6758 |
| Vertex job (84AB28AB) | 0x5AF8 | 0x6838 |
| Emitters | 0x7000 to 0x8AFF | +0xD40 |
| Global pointer to the writer state | 0x9690 | 0xA390 |

| | 52340253 | FD5B897D |
|---|---|---|
| Main | 0x40A8 | 0x00F8, matrix code inlined |
| Draw record | 0x610 bytes, two slots, record i in slot i & 1 | 0x300 bytes, three slots, record i in slot i mod 3 |
| Extra data per record | none | 0x10 and 0x340 bytes of animation constants. Their EAs are at record +4 and +8 |
| Program count | byte P+0xC0 | byte P+0xC8 |
| Control block table | P+0x88 | **P+0x94** |
| Shadow and light textures | 0x1E48 | not present |

### Input list

| Input | 52340253 | FD5B897D |
|---|---|---|
| 0 | P, 0x250 bytes | P, 0x250 |
| 1 | Constant block, 0x8D0 bytes, 141 vectors | the same |
| 2 | K, 0x30 bytes | K, 0x30 |
| 3 | List of u32 record EAs | the same |
| next | Record K.first. Also record K.first+1 if K.end − K.first ≠ 1 | Record K.first, its 0x10 and 0x340 blocks, then record K.first+1 if there is one |
| per program | Header 0x1A0, info 0x30, microcode, and patch data if info +0x20 ≠ 0 | the same |

K, the same in both jobs:

| Offset | Meaning |
|---|---|
| +0x00 | End index, exclusive |
| +0x04 | First index |
| +0x08, +0x0C | EA and size of the job list to fill |
| +0x10, +0x14 | EA and size of the parameter area to fill |
| +0x18 | **EA of the command hole that receives the CALL** |
| +0x1C, +0x20, +0x24 | Copied to state +0x40, +0x3C and the byte +0x44 |

Scratch layout: command buffer at +0 (0x4000 bytes), job list at +0x4000 (at most 0x2000 bytes, even if K +0x0C is larger), parameter area after it.

The control block of an SPU is at table + 128·(SPU number − 2).

### Transfers in order

1. GET of the control block, 128 bytes, tag 8.
2. Per record: draw it, then wait for tag 9. The next record is loaded ahead with tag 9 while the current one is drawn. FD5B897D also loads the two animation blocks of record i+1 and the main part of record i+2.
3. During the draws: PUT of the command buffer when it is full, tag 8, and the handshake when the block is full.
4. PUT of the last part of the command buffer. PUT of the CALL word, 4 bytes. PUT of the control block.
5. PUT of the parameter area, then PUT of the job list. Tag 7, at most 0x4000 bytes each, a wait after each.

The outer order was predicted from the descriptor alone and compared with the transfers of real descriptors:

| Job | Runs that ended | Prediction right |
|---|---|---|
| 52340253, SPU 2 and 4 | 516 | 516 |
| FD5B897D, SPU 2 and 4 | 34 | 34 |

The prediction covers the control EA, the record list, the CALL target and the ranges of the tag 7 PUTs. Descriptors with a job-list or parameter size that is not a multiple of 16 were left out. They are stale: the size is 1 byte or an address. FD5B897D had only 2 record loads in these runs, so its loop with many records is only weakly tested.

### Writer state S

| Offset | Meaning |
|---|---|
| +0x00 | base, end, cursor, overflow callback of the LS command buffer |
| +0x10 | self pointer, chunk EA, chunk bytes left, bytes used |
| +0x20 | RSX offset of the chunk |
| +0x24, +0x28, +0x2C | Attribute cache: valid byte, mask, stride |
| +0x30 | UV set count |
| +0x48 | RSX offset at the start of the job, target of the CALL |
| +0x4C, +0x50 | Control block EA, EA of the hole for the CALL |
| +0x60 | Copy of the control block, 128 bytes |
| +0x70 | Event port, which is control +0x10 |
| +0xF0, +0x130, +0x170, +0x1F0 | World, second matrix (P+0x48), view-projection (P+0x08), product |
| +0xE0 | Pointer to the constants-job settings, bound header, last loaded header, bound info |
| +0x34, +0x38 | Attribute mask and stride of the loaded vertex program |
| +0x230 | 6 bytes: texture matrix changed |
| +0x240 | The constant block |

### Control block

128 bytes in guest memory, one per SPU.

| Offset | Writer | Meaning |
|---|---|---|
| +0x00 | both | Bytes used. **Not zero in a request. The PPU sets it to 0 when the new block is ready** |
| +0x04 | PPU | EA of the block |
| +0x08 | PPU | Size, 0x3FFF0 |
| +0x0C | PPU | RSX offset of the block |
| +0x10 | PPU | Event port |

### Buffer full, 0x13A0

Called when a writer needs `words` more than the LS buffer has.

1. If used + pending + 512 + 4·words is over the block size, run the handshake.
2. Otherwise pad with zero words to 128 bytes, PUT, wait, advance EA, RSX offset and control +0, and reset the cursor.
3. The new end is base + min(0x4000, bytes left).

### Handshake, 0x0D70

1. Pad with zero words to 16 bytes and PUT the pending commands, tag 8.
2. Add the bytes to control +0. PUT the control block, 128 bytes. Wait for tag 8.
3. Send an event: port from S+0x70, data 0, value 1. That is one write of 1 to the outbound mailbox, one write of port << 24 to the interrupt mailbox, and a blocking read of the inbound mailbox.
4. Poll: GET 4 bytes from control +0, tag 8, wait. Repeat with a pause of 25 loop turns until the word is 0.
5. GET the control block, wait. Take the new EA, size and RSX offset. Bytes used is 0.

Read, not reached in tests: the event call returns 0x80010002 for a port above 63 and 0x8001000A if the inbound mailbox is not empty. The job ignores both.

The old block needs a jump to the new one. The PPU side writes it: the thread function `CommandBufferAllocThread_Run` at 0x0023B018 waits on its event queue, passes {EA, end, EA + used} to 0x00240F60 and gets a new block. Then it writes +4, +0xC and +8, executes a lightweight sync, and **writes 0 to +0 last**. The threads are named "CB Async Alloc (SPU%i)". This side is read, not tested.

A host version may replace steps 3 and 4 by a direct call of the allocator only if the PPU thread is replaced too. The first version should keep the event and the poll.

### Command hole, 0x0640

`reserve(S, bytes)`:

1. It needs bytes + 124 of room, else the callback runs with bytes/4 + 31 words.
2. Zero words until the RSX offset is 128-aligned.
3. Fill with a JUMP to itself (0x20000000 | RSX offset) at the start of every 128-byte line and zeros in between.
4. Return the EA of the hole. The vertex job or the constants job fills it later.

### Finish, 0x10D0

1. RETURN (0x00020000), zero words to 16 bytes, PUT, wait.
2. PUT the CALL word (start offset | 2) to the EA in K +0x18.
3. Add the bytes to control +0. PUT the control block, wait.

### RSX methods

A method word is count << 18 | method. All emitters call the callback first if the buffer is too full.

| Purpose | Words |
|---|---|
| Vertex format | 0x1740 + 4·slot: frequency << 16, stride << 8, size << 4, type |
| Vertex constants | 0x1EFC: index and 32 words, 8 vectors per packet. The rest is one shorter packet |
| Vertex program | 0x1E9C start twice. 0x0B80 in blocks of 32 words. 0x1FF0 attribute mask. 0x1EF8 with 0x0020FFFF, or 0x0030FFFF above 32 registers |
| Fragment program | 0x08E4 offset with the location bits: **2 for a plain program, 1 for a program that a constants job patches**. 0x1FF4 mask. 0x0B40 + 4·i per texture coordinate. 0x1D60 control with max(registers, 2) << 24 |
| Texture | 0x1A0C, 0x1A14, 0x1A08, 0x1A00 (2 words), 0x1A18, 0x1840, 0x1A10. Plus 32·unit, but 0x1840 + 4·unit |
| Blend | 0x0310 enable, 0x0314 factors, 0x0320 equation |
| Alpha test | 0x0304 enable, 0x0308 function and reference |
| Depth and color | 0x0A6C function, 0x0A70 write, 0x0A74 enable, 0x0324 color mask |
| Flow | RETURN 0x00020000, CALL offset \| 2, JUMP 0x20000000 \| offset |

The method headers carry bit 0x40000 per word, for example 0x00041FF0 for one word to 0x1FF0.

Attribute set, 0x0948, for a mask and a stride:

| Slot | Size and type | On if |
|---|---|---|
| 0 position | 3, type 2 | always |
| 2 normal | 1, type 6 | mask & 4 |
| 3 color | 4, type 4 | mask & 2 |
| 8 + i UV | 2, type 5 | mask & 0x20 and mask & (1 << (21+i)) |
| 14, 15 | 1, type 6 | mask & 8 |

The stride is forced to 12 if mask & 0x2E is 0. A disabled slot has size 0 and type 2, but **a disabled UV slot has type 5**. Only changed slots are written, unless the stride changed.

Hole size for the vertex job, 0x5A18: start with w = 10 words. Add 12 for mask & 4, or 16 if mask & 8 is also set. Add 2 for mask & 2 and 2 per enabled UV set. c is 10 words plus 10 for each further block of 0x7FF00 indices, and n is the index count left after those blocks. The size is (4c + 4w + 4·((n+255) >> 8) + 143) rounded down to 128.

### Parameter block P of 52340253

| Offset | Meaning |
|---|---|
| +0x00, +0x04 | Global flags f1, f2 |
| +0x08, +0x48 | View-projection, second matrix. 4×4 each |
| +0x88 | EA of the control block table |
| +0x90 | Vertex job: u64 image EA, u16 size at +0x98, word for the parameter block at +0x9C, descriptor size code at +0xA0, bytes at +0xA4 |
| +0xA8 | The same six fields for the constants job, up to +0xBC |
| +0xC0, +0xC1, +0xC2 | Program count, default program id, flag "records choose their program". **With the flag set, the default is id 0, not +0xC1** |
| +0xC3 | One id byte per program |
| +0xD0 | Defaults D0, see below |
| +0x1F4 + 4·id, +0x21C + 4·id | LS pointers to program header and info. The job fills them |

Descriptor size codes: 0 is 64 bytes, 1 is 128, 2 is 256. The game uses 1 with 0x80 bytes.

D0, the defaults for render state:

| Offset | Meaning |
|---|---|
| +0x00 | Flags. 0x04000000 allows constant 58 |
| +0x04 | Number of colors, up to 4 |
| +0x08 | Default alpha reference |
| +0x0C, +0x10 | Shadow texture unit, word for the vertex job |
| +0x14, +0x18, +0x1C | Factors for constant 23 |
| +0x20 | Default of constant 58 |
| +0x24 | Bias per color, 4 floats |
| +0x34 to +0x40 | Four factors for constant 57 |
| +0x44 | Default colors, 4 vectors |
| +0x84 | Default of constant 56 |

### Draw record, 0x610 bytes

| Offset | Meaning |
|---|---|
| +0x000 | Flags: 1 unused, 2 transform, 4 render state, 8 own program and extra constants, 0x10 shadow, 0x20 shadow texture filter |
| +0x004 | Mesh G: UV sets << 5 and other bits, index count for the hole, a word this job does not read, indices, vertices, source bytes, segments, then EAs of source, indices, segment headers |
| +0x02C | World matrix, 4×4 |
| +0x06C | w of constant 55 |
| +0x070, +0x074, +0x080 | Shadow texture on, 3 floats for constant 80, texture record |
| +0x098 | EA of an extra stream, 4 bytes per vertex |
| +0x09C | Constant 14 |
| +0x0B0 | Render state R |
| +0x320 | Program id, used if P+0xC2 is set and flag 8 is set |
| +0x324 | Count n, then n entries of 20 bytes: index at +0x328, vector at +0x32C |

Render state R:

| Offset | Meaning |
|---|---|
| +0x000 | Flags: 1 material, 2 constants 40 to 43, 8 constant 54, 0x10 constant 16, 0x20 constant 62, 0x40 no color write, 0x80 no depth write, 0x100 write all channels |
| +0x004 | Blend mode 0 to 4. 5 leaves it alone, 6 and more do nothing |
| +0x008 | Four colors |
| +0x048 | Six texture matrices, 4×4 |
| +0x1C8 | Constant 56 |
| +0x1D8 | Alpha reference |
| +0x1DC, +0x1E0, +0x1E4 | Constant 58, two factors for constant 57 |
| +0x1E8 | Material mask m |
| +0x1EC | Constants 40 to 43 |
| +0x230, +0x234, +0x244, +0x254 | Factor for constant 23, vectors for constants 54, 16 and 62 |

m: bits 0 to 3 colors, bits 4 to 9 texture matrices, 0x1000 alpha, 0x2000 constant 58, 0x4000 and 0x8000 the two factors of constant 57, 0x10000 constant 56.

### Draw, step by step

"Constant" means the software constant block at S+0x240. Its values reach the RSX only through a constants job. "Vertex constant" is written into the command buffer.

1. Before the first draw, set the world matrix to identity and write vertex constants 0 to 3 and 12 to 15.
2. Constant 14 = record +0x9C. With flag 8, copy the extra constants.
3. With flag 4, set the render state, see below.
4. Bind the program. The vertex program, its constants and its attribute mask are written **only if the header differs from the last one**. The fragment program is written every time. If info +0x20 is not 0, reserve a 16-byte hole after it.
5. With flag 2, set the world matrix. Product row r, column c = fma(M[r][3], V[3][c], fma(M[r][2], V[2][c], fma(M[r][0], V[0][c], M[r][1]·V[1][c]))). **The product starts with column 1.** Vertex constants 0 to 3 are the transposed world matrix, 12 to 15 the transposed product. Constant 55 = (1, 1, 1, record +0x6C).
6. With flags 2 and 0x10, pass record +0x98 and D0+0x10 to the vertex job. If record +0x70 is not 0, bind the shadow texture and set constant 80.
7. Create the vertex job.
8. Create the constants job, if info +0x20 is not 0.
9. With flag 4, restore the defaults.

Without flag 2, the draw keeps the matrix of the draw before it.

### Render state

Set, in this order. f1 and f2 are the words at P+0 and P+4.

1. Blend mode, unless it is 5.
2. f2 & 0x800: depth test on.
3. f2 & 0x600, or R flag 0x80: depth state. 0x200 turns the test off, 0x400 turns the write off.
4. f1 & 0x400: vertex constant 23 = (x·(x·D0+0x14)·3A9D4951, D0+0x18, D0+0x1C, 0), x = R+0x230.
5. f2 & 0x80000 or R flag 0x40: color mask 0.
6. R flag 2: vertex constants 40 to 43.
7. R flag 1, by the bits of m: colors to constants 9 to 12, texture matrices to vertex constants 44 + 2·i, alpha, constants 58, 57 and 56.
8. R flags 8, 0x10, 0x20, 0x100.

| Blend mode | Factors, source and destination | Equation |
|---|---|---|
| 0 | off, 1 and 0 | 0x8006 add |
| 1 | 0x302 and 0x303 | 0x8006 |
| 2 | 0x302 and 1 | 0x8006 |
| 3 | 0x302 and 1 | 0x800B reverse subtract |
| 4 | 1 and 1 | 0x8006 |

Depth state: test and write on is function 0x203. Test off with write on is function 0x207 with the test left enabled. Both off is function 0x203 with the test disabled.

Color i: t = 2·c + bias, per channel. **If t < 1, t = t to the power 2.2.** Alpha is copied. The power uses the same polynomials for logarithm and exponent as the image at 0x2FF4. The model function `pow22` in `whole.rs` holds the constants.

Alpha: with f1 & 8, constant 76 = (0, reference / 255, 0, 0). Otherwise alpha test off for 0, else function 0x206 with the reference. If S+0x44 is set, the reference is a 16-bit half float of reference / 255, rounded to nearest at bit 12.

Restore writes the defaults from D0 for everything that the same record changed. A texture matrix returns to identity only if its changed byte is set. **The restored color mask is 0x00010101, without alpha.** Constant 54 is 0 during the draw and R+0x234 after it. Constants 16 and 62 and the vertex constants 23 and 40 to 43 are not restored.

### Vertex job that a draw creates

A 256-byte block in the parameter area, then a job descriptor in the job list.

| Block | Content |
|---|---|
| +0x00 | P+0x9C |
| +0x04, +0x08 | EA and size of the command hole |
| +0x0C, +0x10 | Attribute mask & 0xFFFD7FFF, stride |
| +0x14 | Primitive: 1 if S+0x40 is 0. Else 5 if S+0x3C is 0x405, else 3 |
| +0x18, +0x24, +0x2C | 0 |
| +0x1C, +0x20 | Extra stream EA, D0+0x10 |
| +0x28 | 1.0 |
| +0x30, +0x70, +0xB0 | Second matrix, world, view-projection |
| +0xF0 | 0. The 12 bytes after it are not written |

| Descriptor | Content |
|---|---|
| +0x00, +0x08 | Image EA (u64), image size (u16) |
| +0x0A | 8 · inputs |
| +0x14 | Sum of the input sizes |
| +0x18 | Output size: v + i + hole + 272, with v = a16(vertices·stride + 16) and i = a16(2·indices + 16). Add v + i once more if there is more than one segment |
| +0x1C, +0x1E | 0, scratch / 8 |
| +0x2C | Byte 1 if there is more than one segment |
| +0x30 | Inputs: block 256. Segment headers 32·segments + 32. Indices a16(2n). Source data. Extra stream a16(4·vertices), if there is one |

Scratch is vertices · 16, 28 (mask & 4) or 40 (mask & 8). With more than one segment add a16(source bytes), a16(2·indices) and, with an extra stream, a16(4·vertices).

An input entry is written only if size and address fit a DMA: at most 0x4000 bytes, aligned. Otherwise **the entry keeps old stack data and still counts**. Real data never does this. Treat it as an error.

### Constants job that a draw creates

1. 16 bytes per patch record in the parameter area: the constant whose index is the u16 at +0x3E of the 64-byte patch record.
2. A 32-byte block: count, microcode size, EA of the first hole, 16, EA of a second 16-byte hole reserved now, 16, P+0xB4, 0.
3. A descriptor: inputs are block 32, microcode, patch data 64·n and the constants 16·n. +0x10 = 1, +0x18 = 0x400.

Both areas are LS streams of at most 0x2000 bytes. Before an entry that does not fit, the stream is written out with tag 7 and a wait, and starts again.

**Limit:** the command buffer holds 0x4000 bytes and `reserve` does not check a larger request. A draw with more than about 1,000,000 indices would write past the buffer.

### Still open in FD5B897D

- The main function, 0x00F8 to 0x26D8: inlined matrix code, the animation blocks and three rotating records.
- Whether its descriptor builders write the same fields. The code at 0x5B18 and 0x6838 matches after masking branch targets, except for the LS addresses of globals.

Its draw kernels can reuse the Rust code of 52340253. Its main needs a model of its own first.

### Tests

The lifted functions ran with a simulated PPU that answers a request after 0 to 3 polls. Random sequences of calls were compared for local store, transfers, mailbox traffic, guest memory and return values.

| Set | 52340253 | FD5B897D | Differences |
|---|---|---|---|
| Sequences of writer calls, both float modes | 18,000 | 18,000 | 0 |
| Calls in them | 567,000 | 567,000 | |
| Handshakes in them | 9,800 | 9,800 | |
| Flushes without handshake | 4,400 | 4,400 | |
| Earlier set, other seeds | 16,000 | | 0 |
| Hole size, event send, program bind, start | 72,000 | 72,000 | 0 |
| Injected faults | 6 of 6 caught | | |

Faults: poll ends too early, no 0x4000 limit, no 512-byte margin, only one parked JUMP, wrong type for a disabled UV slot, register limit 31. **The missing margin showed up in only 3 of 200 sequences.** A test must fill many blocks completely.

Whole job 52340253. Compared were the full transfer list with mailbox traffic and every byte written to guest memory.

| Set | Jobs | Differences |
|---|---|---|
| Synthetic, 3 seeds, 4,000 per float mode | 24,000 | 0 |
| Real descriptors from two memory dumps, 243 in 3 modes | 729 | 0 |
| Injected faults | 9 | 9 caught |

The synthetic jobs held 188,420 draws, 94,084 render states, 111,428 colors through the power function, 30,772 shadow textures, 125,466 constants jobs, 17,576 stream flushes and 1,382 handshakes. A third of them used small command blocks.

The third mode of the real set also used small command blocks. Real draws: 1,155 per mode, with only 38 render states and no shadow texture. **The render state and shadow code is therefore verified by synthetic input only.**

Faults, with catches out of 400: power function skipped 45, texture matrix not restored 304, shadow texture skipped 219, output size 394, unwritten descriptor bytes compared 282, other order in the matrix product 342, constant 54 not restored 24, own program without flag 102, half float not rounded 32.

## 16900ED7, particle update

**Verified**, except module type 6.

### Inputs and outputs

| Part | Content |
|---|---|
| Input 0 | Particles, 96 bytes each. Updated in place |
| Input 1 | Emitter E, 0xF0 bytes |
| Input 2, only if E+0xBC ≠ 0 | UV table, 36 bytes per frame |
| Last input | Bounding box, 0x20 bytes |
| Cache 0 | System P, 0x2B0 bytes |
| Cache 1, only if P+0x50 ≠ 0 | Plane list |
| User data after the lists | u64 emitter slot, u64 particle count, u64 EA of the particles, u64 EA of the box |

PUT of 96 · count bytes, then PUT of the 32-byte box. No wait. The job halts above 0x4000 bytes, so **at most 170 particles per job**.

### Particle, 96 bytes

989F9A66 reads the same record.

| Offset | Meaning |
|---|---|
| +0x00 | Age. −1.0 (BF800000) after death |
| +0x04 | Life |
| +0x08 | Velocity, 3 floats |
| +0x14 | Position, 3 floats |
| +0x20 | Four UV pairs |
| +0x40 | Axis S, 3 floats |
| +0x4C | Axis T, 3 floats |
| +0x58 | Color factor |

A particle is alive if age ≥ 0 and age ≤ life.

### Emitter E and system P

| Offset | Meaning |
|---|---|
| E+0x00 | Flags. 4: UV frame follows the life fraction. 8: loop |
| E+0x44 | Age limit for modules |
| E+0x4C, E+0x5C | Size, and four pairs of size keys. The largest of the 8 counts |
| E+0xBC, +0xC0, +0xC4 | UV frames, frames per second, cycles per life |
| E+0xDC, +0xE0 | Two gravity factors |
| P+0x00, +0x04 | Flags, time step |
| P+0x0C | 4×4 matrix, translation at P+0x3C |
| P+0x4C | Module enable mask |
| P+0x50 | Plane count |
| P+0x54 | Four modules of 108 bytes |
| P+0x204 | Gravity, 3 floats |
| P+0x210 | Emitter slots of 20 bytes: flags, three extents, scale |

Emitter slot flags: 2 box from a radius, 4 oriented box from extents, 16 start with an empty box, 64 particles are in local space.

### Order of work

1. Start the bounds from the emitter slot.
2. Add gravity · factors · dt to the velocity, if the product of the factors is not 0. Rotate it first if flag 64 is set.
3. Apply the enabled modules.
4. Integrate: age += dt. If age > life, age = −1.0. Else position = fma(dt, velocity, position), grow the bounds, count the particle.
5. Copy the UV pairs: 32 bytes from table + 36·frame + 4.
6. Rotate and translate the bounds if flag 64 is set.
7. Write the box.

Box, 0x20 bytes: +0 live count, +4 center, +0x10 half extents plus size, +0x1C size. Size = largest key · (E+0x4C · 0.5) · scale. The box is not updated if the bounds are still empty (low x = 7FFFFFFF).

**Original behavior to keep:** the empty maximum is 0x00800000, about +0. A cloud that lies completely in negative space gets a box that reaches to 0.

### Modules, 108 bytes

| Offset | Meaning |
|---|---|
| +0x00, +0x04 | Type, emitter mask |
| +0x08 | Volume: 1 box, 2 sphere, 4 oriented box. 0 means everywhere |
| +0x0C, +0x18 | Box center, half extents |
| +0x24, +0x30 | Center for sphere and oriented box, radius |
| +0x34 | Space: 0 local, 1 world |
| +0x38, +0x44, +0x50 | Position, direction, second axis |
| +0x5C to +0x68 | k0 to k3 |

The module is transformed by the matrix if it is local and the particles are not, and by the inverse in the opposite case.

| Type | Effect |
|---|---|
| 1 | Constant force: k0·dt·scale along the direction. The direction is normalized only if it was transformed |
| 2 | Radial force with falloff between k2·scale and k3·scale. Speed limit k1 |
| 3 | Drag: velocity · max(0, 1 − dt·k) per axis |
| 4 | Attraction: −k0·dt·scale / distance |
| 5 | Vortex: k0 tangential, k1 pull, speed limit k2·scale |
| 6 | Collision with the planes of cache 1, with random numbers from a linear generator. LS 0x3860, state at image 0x6E10. **Read only** |

**Original behavior to keep:** drag takes the local-space flag from P+0 bit 64, not from the emitter slot. Types 1 and 2 store the force vector where the first volume axis is, so an oriented-box test after that uses the scaled force as an axis.

In the two memory dumps only type 1 occurs: in 14 of the 17 descriptors with a readable P. Its volumes were 3 and 4. The first Rust version can fall back to the lifted job for type 6.

### Tests

| Set | Cases | Differences |
|---|---|---|
| Synthetic, types 1 to 5 alone and mixed, both float modes | 48,000 | 0 |
| Real descriptors, 5 in both modes | 10 | 0 |
| Injected faults | 5 | 5 caught |

Faults, with catches out of 400: volume ignored 193, no speed limit 45, "correct" empty maximum 12, drag flag from the emitter 8, axis not overwritten 5.

## 989F9A66, sprites

**Verified.** Input 0 is the particle array. Cache 0 is the parameter block P, 0xA0 bytes. The output buffer has 0x4000 bytes.

User data: +0x44 live count, +0x4C particles to scan, +0x54 EA of array A, +0x5C EA of array B. The job writes A (48 · live bytes) and then B (64 · live). No wait. It halts or writes to EA 0 above 146 sprites, so treat that as an error.

| P offset | Meaning |
|---|---|
| +0x00 | 4×4 matrix, translation row at +0x30 |
| +0x40 | Center for the distance fade |
| +0x4C | Eye |
| +0x58, +0x64 | Default axes T and S |
| +0x70, +0x80 | Two colors: c1, c2 |
| +0x90, +0x94 | Flags, mode |
| +0x98, +0x9C | Fade near, fade far |

**The job does not write four corners.** It writes a center and two half axes. The vertex program expands the quad.

| Array A, 48 bytes | Array B, 64 bytes |
|---|---|
| +0x00 position | +0x00 uv0, c1.xy · k |
| +0x0C age / life | +0x10 uv3, c2.zw · k |
| +0x10 axis S | +0x20 uv2, c2.xy · k |
| +0x1C fade | +0x30 uv1, c1.zw · k |
| +0x20 axis T | k is the color factor at particle +0x58 |
| +0x2C not written. The port has 0 here | |

Per particle:

1. Skip it if it is not alive.
2. distance = sqrt(z² + (x² + y²)) from the center. If far > distance: skip unless distance > near, fade = div(distance − near, far − near), skip if 0. Else fade = 1.
3. Axes from the particle if flags & 3 is 0, else from P.
4. If flags & 0x400, use the velocity: v, or (1,0,0) if its squared length is not above 3727C5AC. u = v / |v|. S = u · 0.5. T = 0.5 · cross(view / |view|, u). View is position − eye. With mode & 0x40, v and the position go through the matrix first.

| Set | Cases | Differences |
|---|---|---|
| Synthetic, half in each float mode | 42,000 jobs, 552,120 sprites | 0 |
| Real descriptors, one per dump, both modes | 4 | 0 |
| Injected faults | 4 | 4 caught (36 to 298 of 300) |

## 9811847F, trail draw

**Verified.**

| Input | Content |
|---|---|
| 0 | H, 0x10 bytes: command hole EA, hole bytes, vertex count, u16 node count in the low half |
| 1 | B, 0x70 bytes |
| 2 | Trail parameters, 0x1D0 bytes |
| 3 | Nodes, 24 bytes each |
| 4 | Positions, 12 bytes · points · nodes |

| B offset | Meaning |
|---|---|
| +0x00 | EA of the ring table |
| +0x04, +0x08 | Scale for RGB, scale for alpha |
| +0x0C | RSX offset of the index buffer |
| +0x10 | u16 points per node |
| +0x12, +0x14 | u16: v from the node, u16: v from the length |
| +0x58, +0x64, +0x68 | Eye, half width, total length |

Node, 24 bytes: +0 time left, +4 v coordinate, +8 flags (2 = gap), +0xC distance, +0x10 and +0x14 pointers.

Parameters, 0x1D0 bytes: per point j four RGBA keys at 64·j + 16·k and three deltas at 0x100 + 48·j + 16·k. +0x1C0 life, +0x1C4 three key times.

Vertex, 36 bytes: +0 position, +0xC RGBA, +0x1C u, +0x20 v.

Per node, last to first:

1. t = 1 − time / life. Find the key. Color = fma(fraction, delta, key) · scale.
2. v is node +4, or t minus the lower key time, or distance / total length.
3. With 2 or more points, u is the running sum of squared segment lengths over the total.
4. With 1 point, write two vertices: position ± width · cross(direction, eye ray), u 0 and 1. A direction that is too short (3727C5AC) repeats the last one.
5. A gap node ends the strip. A strip with one row is not drawn.

### Ring and command hole

Same scheme as [84AB28AB](wave3_spurs_jobs.md). Ring block = table + 128 · SPU number: +0 RSX offset, +4 EA, +8 head, +0xC cached tail, +0x10 label EA, +0x14 semaphore index. The ring has 0x800000 bytes.

1. Reserve a128(a64(36 · vertices)) bytes with GETLLAR. If the ring is full, read the 4-byte label again and again. Wrap to 0 if the end does not fit. Store with PUTLLUC.
2. PUT the vertices, then a 4-byte read-back with a fence.
3. Add the ring release to the commands: 0x1D6C with 16 · index, 0x1D74 with the new head.
4. PUT the hole from byte 128 on. **PUT the first 128 bytes last**, with a fence.

Strip commands: 0x1710 and 0x1714 three times with 0, arrays 0x1680 for slots 0 (+0), 3 (+0xC) and 8 (+0x1C), 0x1714 with 0, 0x181C with the index offset and 16, 0x1808 with 6 (triangle strip), 0x1824 batches of 256, 0x1808 with 0. The first batch is shorter, to align the index fetch. A zero word goes before a pair that would cross a 128-byte line. Index count of a strip = (2·max(points,2) − 2)·(rows − 1) + 4·rows − 6.

| Set | Cases | Differences |
|---|---|---|
| Synthetic, both float modes | 31,000 jobs, about 84,000 strips | 0 |
| Of these: polls on a full ring, wraps | 11,444 polls, about 4,000 wraps | |
| Real descriptors, 16 in both modes | 32 | 0 |
| Injected faults | 3 | 3 caught (201 to 300 of 300) |

In the real runs the ring EA was moved into the range of the dump. Strips with more than 0x7FF00 indices were not tested.

## 4928F3BB, trail simulation

**Read.** Only the layout and the transfers. The kernels are not specified yet.

| Part | Content |
|---|---|
| Input 0 | Parameters, 0x200 bytes |
| Input 1 | Trail state, 0x170 bytes. Its first word is one of the two EAs of the double buffer |
| Inputs 2, 3 | Two blocks of 0x1D0 bytes in the samples: the double buffer |
| Last input | 0x250, 0x290 or more bytes. The first 0x20 are the result: a bounding box (inferred) |
| PUTs in order | State 0x170, second block, first block, result 0x20. All tag 20, no wait |
| Output, scratch, cache | none |

Functions reached by the real runs: 0x30, 0x2C0, 0x338, 0x488, 0x880, 0x9E8, 0xE10, 0x16A0, 0x2528 in part, 0x2928, 0x2E50, 0x3270, 0x3990. Not reached: 0x678, 0x6C0, 0x1AB0.

All 158 real descriptors run to the end in the lifted job, in both float modes. That is the best real test base of all open jobs. Next step: model the functions above against those 316 runs, then write a generator for the three functions that were not reached.

## Map for orders 7 and 8

All **read**. Layouts come from descriptors and transfer logs of runs in the lifted job.

### 9FDE3AD8, clip to pose. Main 0x33E8

| Part | Content |
|---|---|
| Inputs, 9 or 10 | Job header 0x20 with EAs. Clip and curve header 0x30 to 0x50. Player state 0xB0. Pose header 0x30. Joint data 0x70 to 0x300 and more. 0x10 flag bytes. Pose data: 0x30, 0x10, a16(40n), 4m |
| Which inputs exist | Depends on bits in the job header |
| PUTs in order | Optional 0x70 block. a16(n) flags. a16(40n) transforms. a16(4m) floats. Pose header 0x30. Optional second pose. **Last a PUTF of the 0xB0 player state** |

n is the joint count, m the float count. The pose header has LS pointers during the job. The job puts the EAs back before the PUT. Halts: an address that is not 16-aligned, a size above 0x4000, a tag above 31.

### BE9F0B01, combine poses. Main 0x3778

| Part | Content |
|---|---|
| Inputs, 10 | Node header 0x30. Pose A and pose B, each header 0x30, a16(n), a16(40n), floats. Output pose header 0x30 |
| Output buffer | a16(n) + a16(40n) + a16(4m) |
| PUTs in order | Flags, transforms, floats, pose header 0x30, **PUTF of the node header 0x30** |
| Pose header | +4 joints, +8 floats, +0x18 weight, +0x1C, +0x20, +0x24 pointers to flags, transforms, floats |
| Modes | Weighted sum, linear blend, additive, fill missing joints. Quaternions use slerp with an arc cosine polynomial |

A float channel that is not set holds −1000.0 (C47A0000).

### 1ED5B24D, collision. Main 0x100E8

| Part | Content |
|---|---|
| Input header 0x20 | u16 shape count A, u16 shape count B, EA of the output ring, pointers |
| Shape records | Type 0, 1, 2, 3 with 0x20, 0x2C, 0x5C, 0x98 bytes |
| Pair records | 52 bytes, masks at +0x28 and +0x2C, id at +0x30 |
| Handlers by type | 0xEC70, 0xEB08, 0xEDC0, 0xF960. Each returns a contact count |
| Result | u16 count and 3 words, then contacts of 36 bytes from +0x10 |
| Transfers | GET 0x20 of the ring control. PUT a128(16 + 36·count), tag 7. PUT 0x10 ring header |

The support function of a convex hull walks from vertex to neighbour. That makes the result depend on the start vertex, so the order of the walk must be kept.

### Test needs

| Job | Real descriptors that end in the oracle | Needed before a rewrite |
|---|---|---|
| BE9F0B01 | 79 of 92 | Enough to start. Add synthetic cases per blend mode |
| 9FDE3AD8 | 13 of 122. Most are stale | Use the 35 saved captures too. Generator for each curve type |
| 1ED5B24D | 6 of 6, almost all without contacts | New captures with contacts, and a generator per shape pair |

**These three jobs change gameplay.** Compare bits, not tolerances: a different last bit in a pose or contact can send a recorded run on another path.

## Evidence

### Method

The oracle is the lifted `spu_recomp.c` of each job, compiled outside the port with a stub for the DMA and mailbox channels. The models are separate safe Rust. All runs were offline.

"Both float modes" means the default CPU mode and the truncation mode of `SPU_FLOAT_RZ`.

| Job | Synthetic | Real | Differences | Faults caught |
|---|---|---|---|---|
| 106D6DD6 | 48,000 | 6,580 blocks | 0 | 5 of 5 |
| 52340253, whole job | 24,000 | 729 runs | 0 | 9 of 9 |
| 52340253, writer only | 34,000 sequences | | 0 | 6 of 6 |
| FD5B897D, writer only | 18,000 sequences | 34 outer predictions | 0 | |
| 16900ED7 | 48,000 | 10 runs | 0 | 5 of 5 |
| 989F9A66 | 42,000 | 4 runs | 0 | 4 of 4 |
| 9811847F | 31,000 | 32 runs | 0 | 3 of 3 |

The real descriptors come from two memory dumps in `run/crash1`. Many are stale: their inputs had been reused by the game. They are valid tests of equality, but weak evidence for the meaning of a field.

The files are in `run/spurs_rem_scratch`, which git ignores.

| Subject | Program | Command |
|---|---|---|
| Inflate | `inflate.rs` | `bin/inflate synth SEED COUNT RZ` |
| 52340253, whole job | `whole.rs` | `bin/whole synth SEED COUNT RZ`, `bin/whole real g`, `bin/whole faults` |
| Writer of both RSX jobs | `rsx2.rs` | `bin/rsx2 synth SEED COUNT RZ`, `bin/rsx2 faults` |
| Outer order of both | `desc.rs` | `bin/desc g` |
| Particles, sprites, trails | `parts.rs`, `sprites.rs`, `trail.rs` | `bin/parts synth SEED COUNT RZ TYPE` |

`sh rc.sh NAME` builds a program. Eight parallel runs of `whole` took 15 seconds.

### Not covered

- Module type 6 of 16900ED7.
- The draw path of FD5B897D and all kernels of 4928F3BB, BE9F0B01, 9FDE3AD8 and 1ED5B24D.
- The PPU side of the handshake. The test uses a simulated PPU that follows the code at 0x0023B018.
- Render state and shadow code of 52340253 with real input. The dumps hold almost none.
- Trail strips with more than 0x7FF00 indices.
- Jobs that run at the same time. Each job ran alone.
- Real hardware. The oracle is the recompiler, not an SPU.

### Inferred

- All names, and the purpose of flags and constants. The effect of each flag is verified where the table says so.
- "Shadow texture": the texture that flag 0x10 binds. The code shows only a texture and three floats.
- The role of the second matrix at P+0x48.

### Tests that a rewrite needs

| Job | Required |
|---|---|
| 106D6DD6 | All package blocks, plus corrupt and cut streams. At least 400 cases per kind |
| 52340253 | Synthetic whole jobs with small command blocks. Render state in at least half of the draws |
| 16900ED7 | Each module type alone, in local and world space. Clouds entirely in negative space |
| 989F9A66 | Both flag words. Zero and denormal velocities |
| 9811847F | Full ring, wrap, gaps, strips with one row, 1 to 4 points |

Before a job is switched on in the port, run the Rust version and the lifted job on the same descriptor in the game and compare their output. The jobs with an output ring or a PPU handshake cannot run twice on live memory. Compare them on a copy.

## Implementation order

| Order | Job | Why now |
|---|---|---|
| 1 | 106D6DD6 | Complete. Small and separate. Shortens loading |
| 2 | 52340253 | Complete. 5.1% of sampled job code, the largest open share |
| 3 | 16900ED7 with 989F9A66 | Complete except type 6. 2.0% together |
| 4 | 9811847F | Complete. Reuses the ring code of 84AB28AB |
| 5 | FD5B897D | Reuses order 2. Its main needs a model first |
| 6 | 4928F3BB | Needs a specification. Good real test base |
| 7 | BE9F0B01, 9FDE3AD8 | Gameplay risk. Need generators |
| 8 | 1ED5B24D | Gameplay risk. Needs new captures |

Orders 1 to 3 cover every job that had sampled CPU time and was still open. Orders 4 to 8 had no hits.

## Corrections to other documents

| Document | Says | Should be |
|---|---|---|
| [wave3_spurs_jobs.md](wave3_spurs_jobs.md), DMA patterns | 4928F3BB PUTs two point arrays | In the samples it PUTs two blocks of 0x1D0 bytes, the double buffer |
| [wave3_spurs_jobs.md](wave3_spurs_jobs.md), Priority | A host inflate gives the same bytes by definition | Only if it returns partial output. Real blocks never end |
| [wave3_spurs_jobs.md](wave3_spurs_jobs.md), Not covered | No real input of 84AB28AB was available | The two dumps in `run/crash1` hold 982 descriptors of 84AB28AB and 7,759 of F65B77DD whose inputs all lie inside the dump. Found by a scan, not run yet. Some will be stale |
| [wave3_spurs_jobs.md](wave3_spurs_jobs.md), catalog | 989F9A66 makes quads | It writes a center and two half axes per sprite |
