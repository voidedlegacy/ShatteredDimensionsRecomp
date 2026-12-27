/* shattered_rust.h -- the C ABI of the Rust code (rust/shattered_core).
 *
 * Written by hand; the Rust side is src/ffi.rs and src/guest.rs. Plain C with no
 * dependencies. C++ code that also has the generated ppu_recomp.h should use
 * shattered_ppu_bridge.hpp, which fills ShatteredGuestMemory from the runtime. */
#ifndef SHATTERED_RUST_H
#define SHATTERED_RUST_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

struct ppu_context;   /* the PPU registers: ppu_recomp.h */

/* The runtime's accessors: 32-bit guest addresses, values in host byte order. */
typedef struct ShatteredMemoryOps {
    uint8_t  (*read8)(uint64_t address);
    uint16_t (*read16)(uint64_t address);
    uint32_t (*read32)(uint64_t address);
    uint64_t (*read64)(uint64_t address);
    void (*write8)(uint64_t address, uint8_t value);
    void (*write16)(uint64_t address, uint16_t value);
    void (*write32)(uint64_t address, uint32_t value);
    void (*write64)(uint64_t address, uint64_t value);
    /* stwcx.: stores value if the word still holds expected and the calling
     * thread's reservation stands. Nonzero if it was stored. */
    int (*store_conditional32)(uint64_t address, uint32_t expected, uint32_t value);
} ShatteredMemoryOps;

/* What sends an ordinary write to ops from one moment to the next. The runtime
 * changes these at any time: Rust looks again before every direct write. */
typedef struct ShatteredStoreGuards {
    const uint32_t* store_watch;                /* nonzero: every write uses ops */
    const uint32_t* null_sweep;                 /* the same */
    const unsigned char* const* reserved_lines; /* null, or a bit per 128 bytes: set lines use ops */
} ShatteredStoreGuards;

/* Guest memory for one call. Rust keeps no copy after the call returns. */
typedef struct ShatteredGuestMemory {
    uint8_t* base;              /* host address of guest address 0, 8-byte aligned */
    int64_t  direct_read_span;  /* bytes from 0x10000 that Rust may read directly; 0: none */
    int64_t  direct_write_span; /* the same for writes, unless a guard says no */
    uint32_t gcm_ref_address;   /* 32-bit reads of this word always use ops */
    uint32_t gcm_put_address;   /* 32-bit writes of this word always use ops */
    const ShatteredMemoryOps* ops;
    ShatteredStoreGuards guards;
} ShatteredGuestMemory;

/* What the game asks of the system besides memory. */
typedef struct ShatteredSystemOps {
    uint64_t (*timebase)(void);                 /* the PPU's timebase register */
    void (*syscall)(struct ppu_context* ctx);   /* lv2: number in r11, result in r3 */
} ShatteredSystemOps;

/* Calls from Rust into guest code. All return when the callee, and the tail
 * calls it asked for, are done. The callee runs on ctx and on the game's memory,
 * and may enter Rust again. None may unwind through Rust. */
typedef struct ShatteredCallOps {
    /* Calls the guest function whose address is in CTR. What that runs has to be
     * looked up on every call: cheats.mm puts wrappers around engine functions
     * while the game runs. Rust has set r1, r2, LR and the arguments. */
    void (*indirect)(struct ppu_context* ctx);
    /* Calls a function of GameLogic.sprx, or for the audio of the EBOOT, by its
     * symbol, as recompiled code does. */
    void (*direct)(struct ppu_context* ctx, uint32_t address);
    /* Runs the recompiled original of one of the functions below, for what Rust
     * does not do itself: 0x307355D4, 0x307341E8, 0x3073384C or 0x307347EC. */
    void (*original)(struct ppu_context* ctx, uint32_t address);
} ShatteredCallOps;

/* Replacements, named after the guest address they replace. Each one takes its
 * arguments from the registers in ctx and leaves its result there. */

/* 0x4BDE18, strlen: r3 = guest string -> r3 = length. Only reads guest memory. */
void shattered_ppu_004bde18(struct ppu_context* ctx, const ShatteredGuestMemory* memory);

/* 0x24C718, the vblank handler: adds one to the word at 0x7071E4 under a
 * reservation, through ops->store_conditional32. ctx must be the calling
 * thread's own. -> r3 = 0, r4 = 0x7071E4, r5 = new count, CR0, XER carry clear. */
void shattered_ppu_0024c718(struct ppu_context* ctx, const ShatteredGuestMemory* memory);

/* The rest of the C library. The scratch registers, condition fields, CTR and
 * the order of all accesses are the original's too. */
/* 0x4BA4AC, memcpy: r3 = to, r4 = from, r5 = bytes -> r3. */
void shattered_ppu_004ba4ac(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x4DECCC, memset: r3 = to, r4 = byte, r5 = bytes -> r3. */
void shattered_ppu_004deccc(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x4DEDA0, memcmp: r3, r4, r5 = bytes -> r3 = -1, 0, 1. Only reads guest memory. */
void shattered_ppu_004deda0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x4D522C, strcpy: r3 = to, r4 = from -> r3. */
void shattered_ppu_004d522c(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x4D5640, strncpy: r3 = to, r4 = from, r5 = bytes -> r3. */
void shattered_ppu_004d5640(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x4D50D8, strcmp: r3, r4 -> r3 = -1, 0, 1. Only reads guest memory. */
void shattered_ppu_004d50d8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x4D547C, strncmp: r3, r4, r5 = bytes -> r3 = -1, 0, 1. Only reads guest memory. */
void shattered_ppu_004d547c(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x4BF8EC, wcslen: r3 = 16-bit characters -> r3 = how many. Only reads guest memory. */
void shattered_ppu_004bf8ec(struct ppu_context* ctx, const ShatteredGuestMemory* memory);

/* 0x474FF0: f1 = the frame's time step in seconds. r3 = application object. Reads
 * the shortest step from 0x474FE4 on every call, may sleep through system. Writes
 * [r3+0x2B0, r3+0x2C0), [r3+0x2D0, r3+0x2D4) and its stack, [r1-0xA0, r1+0x18). */
void shattered_ppu_00474ff0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredSystemOps* system);

/* 0x2ACB48: r3 = input manager, r4 = controller: pad data to 24 singles at the
 * controller's output. Writes those and its stack, [r1-0x50, r1). */
void shattered_ppu_002acb48(struct ppu_context* ctx, const ShatteredGuestMemory* memory);

/* GameLogic.sprx. Offsets are from r3, words are 32 bits unless said otherwise. */

/* HealthBar, 0x24 bytes: +4 limit, +0xC current, +0x10 drain and +0x14
 * regeneration per second, +0x18 time since damage, +0x1C delay, +0x20 fraction.
 * All registers are the original's, and so is the stack, [r1-0x120, r1+0x18). */
/* 0x3054ADD8: takes r4 from the bar. -> r3 = what it did not have. */
void shattered_ppu_3054add8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3054AE14: adds r4. -> r3 = what did not fit. */
void shattered_ppu_3054ae14(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3054AE4C: sets it to r4. -> r3 = what did not fit. */
void shattered_ppu_3054ae4c(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3054AE70: drains it for f1 seconds. -> r3 = 1: empty, or the game is frozen. */
void shattered_ppu_3054ae70(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3054AF48: regenerates it for f1 seconds. -> r3 = 1: it did. */
void shattered_ppu_3054af48(struct ppu_context* ctx, const ShatteredGuestMemory* memory);

/* 0x30861958: f1 = the single at +0x70. Only reads guest memory. */
void shattered_ppu_30861958(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3075D284: r3 = bit 1 of the 16-bit word at +4. Only reads guest memory. */
void shattered_ppu_3075d284(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084EFC0: adds one to the word at +0x350 (not atomic); scratch r9. */
void shattered_ppu_3084efc0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3087A820: copies the single at +0x1D8 to +0x90; scratch f0. */
void shattered_ppu_3087a820(struct ppu_context* ctx, const ShatteredGuestMemory* memory);

/* HealthManager: r3 = the object, its state is at 0x30A95F70. These call the
 * engine, so never run one next to its original on the running game: every
 * message would be sent twice. Only the registers the ABI keeps, r3 and memory
 * outside the stack are the original's. */
/* 0x3054C280: sets up the bars. */
void shattered_ppu_3054c280(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3054C528: heals r4. -> r3 = what did not fit, sign-extended. */
void shattered_ppu_3054c528(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3054C8E0: f1 seconds pass. */
void shattered_ppu_3054c8e0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3054CEB0: applies the regeneration upgrades. */
void shattered_ppu_3054ceb0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3054D1BC: enters state 1. */
void shattered_ppu_3054d1bc(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3054D210: sets all health to r4. */
void shattered_ppu_3054d210(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3054D5C4: damage. r4 = {u32 amount, u8 died}, read after entry and rewritten. */
void shattered_ppu_3054d5c4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3054DBE4: the message handler. r4 = message, r5 = payload -> r3 = the base
 * class's answer. God Mode (cheats.mm) is a wrapper around this one, found
 * through gl_function_table: replace the symbol, never register the address. */
void shattered_ppu_3054dbe4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);

/* Cameras and input managers. They call nothing, and write only what they say.
 * Of the registers, only the ones the ABI keeps and the result are the
 * original's; none is written but the result. They do not use the stack. All
 * are called directly, through a vtable, or both: like the message handler
 * above, never register their addresses. */
/* Cameras: r3 = the camera. */
/* 0x30874D60: r3 turns to its target orientation for f1 seconds: yaw, pitch,
 * roll, +0x288 and the flags +0x2BC and +0x2BE. */
void shattered_ppu_30874d60(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30874EB0: wraps the yaw of r3 into -pi..pi, by one turn at most. */
void shattered_ppu_30874eb0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30874EF4: clamps the pitch of r3 to +0x1F8..+0x1FC and stops it there. */
void shattered_ppu_30874ef4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30878E88: Camera3rdCombat, the distance for how far the enemy is. */
void shattered_ppu_30878e88(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30899F98: CameraRubberBand, the distance f1 seconds later. */
void shattered_ppu_30899f98(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3087D548: CameraCrawl, takes the normal at r4. */
void shattered_ppu_3087d548(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308732D4: slot +0x18, loads the configuration from the prefab at +4. */
void shattered_ppu_308732d4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30873388: slot +0x28, resets a camera to its prefab. */
void shattered_ppu_30873388(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308750F4: the same for Camera3rd. */
void shattered_ppu_308750f4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30879FC0: the same for Camera3rdLoose. */
void shattered_ppu_30879fc0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3087A634: the same for Camera3rdTransition. */
void shattered_ppu_3087a634(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30871F10: slot +0x44, the vector at +0x50 to r4. */
void shattered_ppu_30871f10(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308FC858: the same for Camera3rdCrawl, plus the one at +0x44. */
void shattered_ppu_308fc858(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30871860: slot +0x58, if the word at r4 is 5, it becomes the one at +0x88. */
void shattered_ppu_30871860(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30881F7C: slot +0x30 of CameraCrawlDrop, r4 = where it starts from. */
void shattered_ppu_30881f7c(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308FD7B8: slot +0x78 of Camera3rdFinisher. -> r3 = 0. */
void shattered_ppu_308fd7b8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* Input managers: the state is at 0x30A9AA38, and r3 is only used where it says so. */
/* 0x30753DB8: a group with one binding for entry r4 of player r3: kind r5,
 * index r6, flags r7, dead zone f1, scale f2. */
void shattered_ppu_30753db8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x307550C4: a group with copies of the r6 bindings at r5 for entry r4 of
 * player r3, which gets the flags r7. */
void shattered_ppu_307550c4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30753E78: sets the mask of entry r3 to r4, for all players. */
void shattered_ppu_30753e78(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30755830: takes the game's bindings from player r3. */
void shattered_ppu_30755830(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30754C40: a text for the buttons r5 and r6 to r4, r7 = with spaces, r8 =
 * separator. -> r3 = r4. */
void shattered_ppu_30754c40(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30754BC0: slot +0x38, takes the pads from all players. */
void shattered_ppu_30754bc0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30754C0C: slot +0x1C. -> f1 = 0. */
void shattered_ppu_30754c0c(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30752760: slot +0x24. -> r3 = the button of the binding at r4 + 4, or 0. */
void shattered_ppu_30752760(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30844868: the same again. */
void shattered_ppu_30844868(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x307527A4: slot +0x28. -> r3 = whether pad r5 of message r4 has any input. */
void shattered_ppu_307527a4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30751E58: slot +0x40, the masks of the menus' entries. */
void shattered_ppu_30751e58(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308433CC: slot +0x40, those and the game's. */
void shattered_ppu_308433cc(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30844A98: slot +0x3C, the controls of player r4 in layout r5. */
void shattered_ppu_30844a98(struct ppu_context* ctx, const ShatteredGuestMemory* memory);

/* SkillsManager, the Web of Destiny: its state is at 0x30AB4BB8. Of the
 * registers, only the ones the ABI keeps and the result are the original's.
 * The cheats find 0x308F56A4 and 0x308F97E0 through gl_function_table and
 * reach the message handler through the engine: replace the symbols, never
 * register an address. */
/* These call nothing, and do not use the stack. */
/* 0x308F4EA8: loads all rows from record A. r3 = 0: all of it, otherwise as
 * the save modes say. */
void shattered_ppu_308f4ea8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308F4FE4: stores all rows into record A. */
void shattered_ppu_308f4fe4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308F63E8: stores which rows are tracked into both records, and the rows
 * of save mode 0. */
void shattered_ppu_308f63e8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308F6C10: tracks challenge r3, or not: r4. */
void shattered_ppu_308f6c10(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308F6C74: -> r3 = whether challenge r3 is tracked. */
void shattered_ppu_308f6c74(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308F6CAC: -> r3 = whether it is, and of this level. */
void shattered_ppu_308f6cac(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308F6DC0: starts level r3 again. */
void shattered_ppu_308f6dc0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308F62C0: -> r3 = 0 if upgrade r3 is a character upgrade, otherwise 1. */
void shattered_ppu_308f62c0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308F69C4: -> r3 = the tier of thing r3 = 1 to 4. */
void shattered_ppu_308f69c4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* These call the engine, and may be entered again while they do. r3 = the manager
 * for the first three. They use the stack like the originals. */
/* 0x308F73D0: sets the state of challenge r4 to r5. r6 = flags: 1 banner,
 * 2 records and autosave, 4 force, 10h records. Quiet is 2 without 1. */
void shattered_ppu_308f73d0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F88A4: the message handler. r4 = message, r5 = payload -> r3 = the base
 * class's answer. The case at 0x308F9028 is inside: nothing to hook there. */
void shattered_ppu_308f88a4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F869C: f1 seconds pass for the running challenges. */
void shattered_ppu_308f869c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F7008: makes the rows the checkpoint. */
void shattered_ppu_308f7008(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F70C8: goes back to the checkpoint. */
void shattered_ppu_308f70c8(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F50D4: writes the save file's records to r3, the upgrades' flags to r4. */
void shattered_ppu_308f50d4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F7E1C: loads them from there. */
void shattered_ppu_308f7e1c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F71E0: a new game. */
void shattered_ppu_308f71e0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F97E0: adds level r3 at difficulty r4 to the gallery -> r3 = which of
 * the three lists had anything new. */
void shattered_ppu_308f97e0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30427608: the gallery and the videos of all completed levels. */
void shattered_ppu_30427608(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F5430: writes how far challenge r3 is to r4. */
void shattered_ppu_308f5430(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F4E40: sends the manager 0x3F2. */
void shattered_ppu_308f4e40(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F5174: 0x3E8. r3 = challenge, r4 = amount. */
void shattered_ppu_308f5174(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F5214: 0x3E9. r3 = challenge, r4 = keep the records. */
void shattered_ppu_308f5214(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F5310: 0x3EF. r3 = challenge, r4 = state, r5 = flags, 8 = anywhere. */
void shattered_ppu_308f5310(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F53BC: 0x3EE. r3 = challenge. */
void shattered_ppu_308f53bc(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F6AB4: 0x3EC. r3 = challenge. */
void shattered_ppu_308f6ab4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F6B28: 0x3EB. r3 = challenge. */
void shattered_ppu_308f6b28(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F6B9C: 0x3ED. r3 = challenge. */
void shattered_ppu_308f6b9c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F6D20: 0x3EA. r3 = challenge, r4 = from zero. */
void shattered_ppu_308f6d20(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308F56A4: 0x3F0. r3 = upgrade, r4 = owned. */
void shattered_ppu_308f56a4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);

/* Streaming: the zones of a level, checkpoints, and starting again. */
/* 0x308BBED0: r3 = the checkpoint the hero starts from, or 255. Only reads guest memory. */
void shattered_ppu_308bbed0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308BC664: the same, but 0 for none. Only reads guest memory. */
void shattered_ppu_308bc664(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308BBEF8: r3 = 1 if there is one. Only reads guest memory. */
void shattered_ppu_308bbef8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308BBEB8: r3 = who is told about checkpoints. */
void shattered_ppu_308bbeb8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x308BBF44: r3 = whether the display shows checkpoints. */
void shattered_ppu_308bbf44(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3082FEFC: r3 = a word about the level. */
void shattered_ppu_3082fefc(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084C9D4: forgets the statistics of the level. r3 = 0. */
void shattered_ppu_3084c9d4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084D188: takes the statistics at a checkpoint. */
void shattered_ppu_3084d188(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084D8D4: the same, for the start of the level as well. */
void shattered_ppu_3084d8d4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084D048: goes back to the checkpoint's. */
void shattered_ppu_3084d048(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084CE6C: goes back to those of the start of the level. */
void shattered_ppu_3084ce6c(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* The rest call the engine. Zones are not checked, as in the originals: one above
 * 19 goes to calls->original. */
/* 0x307355D4: the level streaming manager's message handler. r3 = this, r4 = message,
 * r5 = payload -> r3 = the answer. */
void shattered_ppu_307355d4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x307341E8: r3 = the manager, r4 = the zone to enter. */
void shattered_ppu_307341e8(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3073384C: r3 = the manager -> r3 = 0 if its zone has to wait, or 1. */
void shattered_ppu_3073384c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x307347EC: r3 = the manager, r4 = a package that is in memory now. */
void shattered_ppu_307347ec(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308BC77C: r3 = the checkpoint the hero reached, r4 = the level's table. */
void shattered_ppu_308bc77c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308BCE08: r3 = the area the hero is in, r4 = the table, r5 = its length
 * -> r3 = 1 if that led to a checkpoint. */
void shattered_ppu_308bce08(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308BBFE4: r3 = a zone, r4 = the table, r5 = its length. */
void shattered_ppu_308bbfe4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308BC1CC: r3 = the table, r4 = its length. */
void shattered_ppu_308bc1cc(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308BC29C: what comes and goes with checkpoints. r3 = rows, r4 = how many. */
void shattered_ppu_308bc29c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30830D4C: r3 = the zone the level starts in next, r4 = the checkpoint. */
void shattered_ppu_30830d4c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308BC594: back to the start of the level. */
void shattered_ppu_308bc594(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308BC6A4: no checkpoints, for a new level. */
void shattered_ppu_308bc6a4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3083428C: back to the checkpoint. r3 = a word for the fade, or 0, r4 = 1 if there is
 * nothing to go back to. */
void shattered_ppu_3083428c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308BBCF0: tells the level's control that the hero reached checkpoint r3. */
void shattered_ppu_308bbcf0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308BBD64: tells everybody who listens. */
void shattered_ppu_308bbd64(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);

/* Cameras and input managers that call the engine. */
/* 0x30871438: r3, r4 = where to write the right stick's position -> r3 = 1 unless it is in the middle. */
void shattered_ppu_30871438(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30874FD0: r3 = Camera3rd, r4 = a vector -> f1 = the yaw that looks along it. */
void shattered_ppu_30874fd0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3087500C: the same -> f1 = the pitch. */
void shattered_ppu_3087500c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30877144: r3 = Camera3rd, r4 = the vector to turn along, r5 = flags, f1 = speed. */
void shattered_ppu_30877144(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30877364: r3 = Camera3rd, f1 = seconds -> r3 = 0 if it may also turn by itself. */
void shattered_ppu_30877364(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30877908: r3 = Camera3rd, r4 = a vector, f1 = pitch, f2 = yaw, f3 = speed. */
void shattered_ppu_30877908(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30878130: r3 = Camera3rd, f1 = seconds. */
void shattered_ppu_30878130(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30876854: r3 = Camera3rd, f1 = seconds. */
void shattered_ppu_30876854(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30876A98: r3 = Camera3rd, f1 = seconds. */
void shattered_ppu_30876a98(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308764A8: r3 = Camera3rd, f1 = seconds. */
void shattered_ppu_308764a8(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30876C5C: r3 = Camera3rd. */
void shattered_ppu_30876c5c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30877C00: r3 = Camera3rd, r4 = message, r5 = payload -> r3 = the answer. */
void shattered_ppu_30877c00(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30878394: r3 = Camera3rd, f1 = seconds. */
void shattered_ppu_30878394(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30878D90: r3 = Camera3rdCombat, r4 = message, r5 = payload -> r3 = the answer. */
void shattered_ppu_30878d90(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308793D8: r3 = Camera3rdCombat, f1 = seconds. */
void shattered_ppu_308793d8(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3089A144: r3 = CameraRubberBand, r4 = message, r5 = payload -> r3 = the answer. */
void shattered_ppu_3089a144(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3089A1BC: r3 = CameraRubberBand, f1 = seconds. */
void shattered_ppu_3089a1bc(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3089EB58: r3 = CameraWebSwing, f1 = seconds. */
void shattered_ppu_3089eb58(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3089F674: r3 = CameraWebSwing, f1 = seconds. */
void shattered_ppu_3089f674(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x308FC568: r3 = Camera3rdCrawl. */
void shattered_ppu_308fc568(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3087DE98: r3 = CameraCrawl, f1 = seconds. */
void shattered_ppu_3087de98(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3087E378: r3 = CameraCrawl. */
void shattered_ppu_3087e378(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3087D2C0: r3 = CameraCrawl. */
void shattered_ppu_3087d2c0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3087DC5C: r3 = CameraCrawl. */
void shattered_ppu_3087dc5c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3087E1D0: r3 = CameraCrawl, f1 = seconds. */
void shattered_ppu_3087e1d0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3088C6EC: r3 = CameraFocus, f1 = seconds. */
void shattered_ppu_3088c6ec(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30754320: r3 = the input manager, r4 = the message's payload. */
void shattered_ppu_30754320(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30754CAC: r3 = the input manager, r4 = message, r5 = payload -> r3 = the answer. */
void shattered_ppu_30754cac(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30753154: the same, for the menus. */
void shattered_ppu_30753154(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30844414: the same, for the game. */
void shattered_ppu_30844414(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30753A00: r3 = the input manager, r4 = player, r5 = payload, r6 = binding, r7 = ID -> f1 = its value. */
void shattered_ppu_30753a00(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30844890: the same, one class down. */
void shattered_ppu_30844890(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);

/* Audio, all of it in the EBOOT. */
/* 0x00094768: r3 = 8x8 gains, r4 = channels, f1 = gain. */
void shattered_ppu_00094768(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x000947E0: r3 = gains, r4 = channels, f1 = gain. */
void shattered_ppu_000947e0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00073218: r3 = AudioMgr, r4 = gains, r5 = a position, r6 = listener, r7 = speakers. */
void shattered_ppu_00073218(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x000738B8: r4 = a curve, r5 = its cursor, f1 = where -> f1 = the value there. */
void shattered_ppu_000738b8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00073848: r3, r5 = positions, f1, f2 = their gains, r7, r8 = where to write the one between. */
void shattered_ppu_00073848(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x000720C0: r4 = a position, r5 = room, r6 = its nodes, r7, r8, r9 = results -> r3 = 1 if there is one. */
void shattered_ppu_000720c0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00081AA4: r3 = a graph, r4 = the listener's position. */
void shattered_ppu_00081aa4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00071F50: r3 = AudioMgr, r4 = where to write it, r5 = ID, r6 = revision -> r3 = 1 if it changed. */
void shattered_ppu_00071f50(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0007E868: r3 = a cue -> f1 = its gain, 0 if it is not heard. */
void shattered_ppu_0007e868(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0008A7C0: r3 = a stream -> r3 = 1 if it has new gains. */
void shattered_ppu_0008a7c0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x003E5130: r3 = a category -> r3 = where its volume is. */
void shattered_ppu_003e5130(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0007CD98: r3 = a cue. */
void shattered_ppu_0007cd98(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0007CF10: r3 = a cue, f1 = seconds. */
void shattered_ppu_0007cf10(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0007ECC8: r3 = a cue, f1, f2, f3 = velocity, r7 = 1 if its owner has the direction. */
void shattered_ppu_0007ecc8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0007D238: r3 = a cue. */
void shattered_ppu_0007d238(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0007D2D0: r3 = a cue. */
void shattered_ppu_0007d2d0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x0007D3C0: r3 = a cue, r4 = an envelope -> f1 = its value. */
void shattered_ppu_0007d3c0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0007D470: r3 = a cue. */
void shattered_ppu_0007d470(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0007D500: r3 = a cue. */
void shattered_ppu_0007d500(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00077768: r3 = a cue, r4 = where to write the gain -> r3 = 1 if the fade is over. */
void shattered_ppu_00077768(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x0008AAD8: r3 = a stream, r4 = samples a second -> r3 = 1 if it has a new frequency. */
void shattered_ppu_0008aad8(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x003E519C: r3 = a category -> r3 = where its pitch is. */
void shattered_ppu_003e519c(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0007E4D8: r3 = a cue, r4 = ID -> f1 = the variable. */
void shattered_ppu_0007e4d8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0007E3B8: r3 = a cue, r4 = ID, f1 = value. */
void shattered_ppu_0007e3b8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0006F5D0: r3 = AudioMgr, r4 = ID -> r3 = the cue, or 0. */
void shattered_ppu_0006f5d0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0006F4B4: r3 = AudioMgr, r4 = the volume's address. */
void shattered_ppu_0006f4b4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0006F388: r3 = AudioMgr, r4 = a category's ID and the volume, in memory. */
void shattered_ppu_0006f388(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x000709E0: r3 = AudioMgr, r4 = a message with the cue's ID, r5 = the volume's address. */
void shattered_ppu_000709e0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00070968: r3 = AudioMgr, r4 = a message with the cue's ID, r5 = the pitch's address. */
void shattered_ppu_00070968(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00087A04: r4 = what has a volume, a pitch and two cues. */
void shattered_ppu_00087a04(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00089C94: r3 = a stream, f1 = a factor of its volume. */
void shattered_ppu_00089c94(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00089CB4: The next factor. */
void shattered_ppu_00089cb4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00089CD4: The envelope's. */
void shattered_ppu_00089cd4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00089CF4: r3 = a stream, f1 = a part of its pitch, in octaves. */
void shattered_ppu_00089cf4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00089D14: The next part. */
void shattered_ppu_00089d14(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00089D34: The envelope's. */
void shattered_ppu_00089d34(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00089E8C: r3 = a stream, r4 = region, f1, f2 = its start and end. */
void shattered_ppu_00089e8c(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00096444: r3 = a stream, r5 = buffer, r6 = position, r7 = the buffer's size -> r3 = bytes since the last time. */
void shattered_ppu_00096444(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0008A02C: r3 = a stream, r4 = points, r6 = end, r7 = position -> r3 = the next point. */
void shattered_ppu_0008a02c(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00090868: r3 = a group of waves, r4 = the first, r5 = tables -> r3 = 1 if all are alike. */
void shattered_ppu_00090868(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0008DF60: r4 = rule, r5, r6 = streams -> r3 = 0, 1 or 2: the first, neither, or the second. */
void shattered_ppu_0008df60(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x005036BC: r3 = bit, r4 = row of the mixer's routes. */
void shattered_ppu_005036bc(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00503808: The same, to make it. */
void shattered_ppu_00503808(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x0050A160: r3 = an SPU program, r4 = where to write its layout -> r3 = 0, or an error. */
void shattered_ppu_0050a160(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x00510644: f1 = a number, f2, f3 = limits -> f1. */
void shattered_ppu_00510644(struct ppu_context* ctx, const ShatteredGuestMemory* memory);

/* Starting, running and ending the audio. These call the rest of the EBOOT, and
 * the system through the stubs of its imports. */
/* 0x00090380: r3 = AudioMgr: opens the port, the mixer, the effects and the thread -> r3 = 1, or 0. */
void shattered_ppu_00090380(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x00090010: r3 = AudioMgr's thread: runs the mixer until it is told to stop -> r3 = 0. */
void shattered_ppu_00090010(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls,
                            const ShatteredSystemOps* system);
/* 0x00090194: r3 = AudioMgr: ends the thread, the mixer, the port and the library. */
void shattered_ppu_00090194(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls,
                            const ShatteredSystemOps* system);
/* 0x00090314: The same, then frees it. Nothing for 0. */
void shattered_ppu_00090314(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x00090358: 0x00090194 again. */
void shattered_ppu_00090358(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x00095CF0: r3 = a stream, r4 = 7 gains, f1, f2 = its dry and wet gain: gives them to the mixer. */
void shattered_ppu_00095cf0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x004FBA78: r3 = a port's parameters, r4 = its configuration -> r3 = 0, or -1. */
void shattered_ppu_004fba78(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x004FBC60: r3 = streams, buses, effect slots and flags -> r3 = bytes, or -1. Never returns if there are too many. */
void shattered_ppu_004fbc60(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x004FDA6C: waits for room in the ring and mixes two blocks -> r3 = where, or 0. */
void shattered_ppu_004fda6c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls,
                            const ShatteredSystemOps* system);
/* 0x004FBF40: calls the game back for the streams that need data. */
void shattered_ppu_004fbf40(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls,
                            const ShatteredSystemOps* system);

/* Combat, the messages of it, and the statistics of a level. */
/* 0x3050E1B4: r3 = an actor's block of numbers, r4 = numbers, r5 = modifiers: applies them. */
void shattered_ppu_3050e1b4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x304DAD04: r3 = the Scorpion, r4 = damage -> r3 = what it is to him. */
void shattered_ppu_304dad04(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x307CD558: r3 = the Scorpion, r4 = a round: he begins it. */
void shattered_ppu_307cd558(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x304DAD34: r3 = the Scorpion -> f1 = a value of his configuration. */
void shattered_ppu_304dad34(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x307CCF04: r3 = the Scorpion -> f1 = another one, or 5 once. */
void shattered_ppu_307ccf04(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x307CCEC8: r3 = the Scorpion -> r3 = the state for his next attack. */
void shattered_ppu_307ccec8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084CAF8: r3 = a rank, r4 = a combo meter: its best one is at least that. */
void shattered_ppu_3084caf8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084CAD4: r3 = a handle, r4 = a number: that combo meter's. */
void shattered_ppu_3084cad4(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084CD18: r3 = a copy of a level's statistics: empties it. */
void shattered_ppu_3084cd18(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084DAC8: Empties the statistics of the level. */
void shattered_ppu_3084dac8(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x3084D350: Keeps the essence for when the level starts again. */
void shattered_ppu_3084d350(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30787458: r3 = an object -> r3 = its state. */
void shattered_ppu_30787458(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x30787450: r3 = an object -> r3 = the state it was asked for. */
void shattered_ppu_30787450(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x307874E0: The same. */
void shattered_ppu_307874e0(struct ppu_context* ctx, const ShatteredGuestMemory* memory);
/* 0x307CF3C8: r3 = the Scorpion, r4 = a hit -> r3 = 1 if he does something about it. */
void shattered_ppu_307cf3c8(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x307CD3F0: r3 = the Scorpion, r4 = health he lost: counts it for his round. */
void shattered_ppu_307cd3f0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x304E8268: r3 = the Scorpion, r4 = a hit -> r3 = 1 if he does something. Without his shield. */
void shattered_ppu_304e8268(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x304DAEE4: r4 = a message: to all that are near. */
void shattered_ppu_304daee4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x304679A0: r3 = ComboScoreManager, r4 = message, r5 = payload -> r3 = its answer. */
void shattered_ppu_304679a0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x304678B4: r3 = a move: pays for the sequence, and begins one with it. */
void shattered_ppu_304678b4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30466F08: r3 = a move: adds it to the sequence. */
void shattered_ppu_30466f08(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30466F74: Forgets the sequence. */
void shattered_ppu_30466f74(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30466FDC: Pays for the sequence. */
void shattered_ppu_30466fdc(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30467044: All combos are worth what they were at first. */
void shattered_ppu_30467044(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30467294: The last move landed. */
void shattered_ppu_30467294(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30463DB0: Ends the combo if it is over, and shows the meter. */
void shattered_ppu_30463db0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30464284: The combo's time runs anew. */
void shattered_ppu_30464284(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x304651E8: r3 = ComboManager, r4 = message, r5 = payload -> r3 = its answer. */
void shattered_ppu_304651e8(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3046455C: r3 = a move, r4 to r6 = what is known -> r3 = 0 if the hero can do it. */
void shattered_ppu_3046455c(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3084CB28: r3 = hits, r4 = a combo meter: a combo is over. */
void shattered_ppu_3084cb28(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3084DDCC: r3 = whether it counts, r4 = its kind, r6 = a combo meter: a hit got somebody. */
void shattered_ppu_3084ddcc(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3084D370: r3 = an emblem, r4 = a table: marks it as found. */
void shattered_ppu_3084d370(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x306B20C0: r3 = the metro, r4 = {?, damage, what is left}. */
void shattered_ppu_306b20c0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3018C620: r3 = a handle, r4 = a list of classes -> r3 = 1 if it is of one. */
void shattered_ppu_3018c620(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30244F50: r3 = a sand enemy, r4 = a hit -> r3 = 0 if it takes health. */
void shattered_ppu_30244f50(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30244B70: r3 = a sand enemy: gives it its looks, wet or dry. */
void shattered_ppu_30244b70(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x3024ADD4: r3 = a big sand enemy, r4 = a hit -> r3 = 0 if it takes health. */
void shattered_ppu_3024add4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x309569F0: r3 = the hero, r4 = a hit -> r3 = not 0 if it was the last one. */
void shattered_ppu_309569f0(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x30207618: r3 = a dam worker, r4 = a hit. */
void shattered_ppu_30207618(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x304F8364: r3 = a civilian, r4 = a hit. */
void shattered_ppu_304f8364(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x307873F4: r3 = an object, r4 = a state: asks for it. */
void shattered_ppu_307873f4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
/* 0x307872C4: r3 = an object, r4 = message, r5 = payload -> r3 = 0. */
void shattered_ppu_307872c4(struct ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);

/* ---- The audio device ----
 * What is behind the game's seven imports from cellAudio, and what a host's device
 * needs. port/rust_hooks.cpp connects it with PORT_RUST_AUDIO=1; without that the
 * game uses the runtime's own.
 *
 * What a host does:
 * 1. Make 8 * 0x200000 bytes of guest memory at 0x58000000 usable.
 * 2. Let the seven imports call the functions named like them. They return 0 or
 *    the library's error, and work without a device.
 * 3. Run a thread: for (;;) sleep_ns(shattered_audio_pump(&memory, now_ns())).
 *    Give it a high priority. It has to go on while there is no device.
 * 4. Open a device, stereo floats at 48000 Hz with at most 512 frames at a time,
 *    and call shattered_audio_read from its callback. Say when it comes and goes.
 *    A device that just stops asking is noticed after 3 blocks. */
uint32_t shattered_audio_init(void);
uint32_t shattered_audio_quit(void);
/* parameters and number, and config below, are guest addresses. */
uint32_t shattered_audio_port_open(const ShatteredGuestMemory* memory, uint32_t parameters, uint32_t number);
uint32_t shattered_audio_port_config(const ShatteredGuestMemory* memory, uint32_t number, uint32_t config);
uint32_t shattered_audio_port_start(uint32_t number);
/* When this returns, nothing uses the port's ring any more. */
uint32_t shattered_audio_port_stop(uint32_t number);
uint32_t shattered_audio_port_close(uint32_t number);
/* now: nanoseconds of a clock that never goes back. Takes at most one block out of
 * each ring. -> nanoseconds until the next call, 0: at once. One thread only. */
uint64_t shattered_audio_pump(const ShatteredGuestMemory* memory, uint64_t now);
/* Writes 2 * frames floats, silence where there is nothing -> frames that were
 * there. Never waits. One thread only. */
uint32_t shattered_audio_read(float* out, uint32_t frames);
void shattered_audio_set_device(int32_t present);
/* For a log: how often a running port's read index moved so far, and the loudest
 * sample since the last call. From any thread. */
uint64_t shattered_audio_blocks(void);
float shattered_audio_take_peak(void);

#ifdef __cplusplus
}
#endif
#endif
