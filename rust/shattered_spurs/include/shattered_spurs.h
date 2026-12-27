/* Handwritten Rust replacements for the recompiled SPU jobs. */
#ifndef SHATTERED_SPURS_H
#define SHATTERED_SPURS_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The programs this library replaces, as the port's job registry names them. */
#define SHATTERED_SPURS_84AB28AB 0x84AB28ABEF1E4A21ull /* draws a mesh */
#define SHATTERED_SPURS_8BA47F48 0x8BA47F484E132159ull /* stores a word */
#define SHATTERED_SPURS_1744C81F 0x1744C81F428BDBC3ull /* sends an event, counts a job */
#define SHATTERED_SPURS_659A236B 0x659A236BCFC590AAull /* counts a job guard down */
#define SHATTERED_SPURS_491C48D0 0x491C48D07270C793ull /* copies memory */
#define SHATTERED_SPURS_F65B77DD 0xF65B77DD2E07DE88ull /* fragment program constants */
#define SHATTERED_SPURS_2FED1CAA 0x2FED1CAA52E7242Full /* visibility */
#define SHATTERED_SPURS_106D6DD6 0x106D6DD68BC02B5Full /* inflates a block of a package */
#define SHATTERED_SPURS_52340253 0x5234025349DF0019ull /* RSX state and draws, makes other jobs */
#define SHATTERED_SPURS_16900ED7 0x16900ED71ADEE8FBull /* moves particles */
#define SHATTERED_SPURS_989F9A66 0x989F9A6695EF5333ull /* sprites from particles */
#define SHATTERED_SPURS_9811847F 0x9811847F86E76455ull /* draws a trail */
#define SHATTERED_SPURS_FD5B897D 0xFD5B897D86EC5628ull /* 52340253 for another kind of draw */
#define SHATTERED_SPURS_4928F3BB 0x4928F3BBDBAC320Eull /* moves the trails that 9811847F draws */
#define SHATTERED_SPURS_BE9F0B01 0xBE9F0B01B96E74CDull /* blends poses */
#define SHATTERED_SPURS_9FDE3AD8 0x9FDE3AD8DBE5FF8Cull /* plays an animation clip into a pose */
#define SHATTERED_SPURS_1ED5B24D 0x1ED5B24DFAC008C2ull /* finds where shapes touch triangles */

/* Results. Below SHATTERED_SPURS_STARTED nothing outside the local store has
 * changed, so the recompiled job can still run instead. */
enum {
    SHATTERED_SPURS_OK                = 0,
    SHATTERED_SPURS_BAD_DESCRIPTOR    = 1,
    SHATTERED_SPURS_MISSING_INPUT     = 2,
    SHATTERED_SPURS_BAD_MESH          = 3,
    SHATTERED_SPURS_LOCAL_STORE_FULL  = 4,
    SHATTERED_SPURS_OUTPUT_TOO_SMALL  = 5,
    SHATTERED_SPURS_HOLE_TOO_SMALL    = 6,
    SHATTERED_SPURS_NEEDS_HOST        = 7,     /* no mailboxes, no SPURS address, or half of a pair of callbacks */
    SHATTERED_SPURS_HALTS             = 8,     /* the original stops the SPU on these addresses or sizes */
    SHATTERED_SPURS_UNKNOWN_JOB       = 9,
    SHATTERED_SPURS_NOT_SUPPORTED     = 10,    /* 16900ED7: particles with a collision module. BE9F0B01: a pose that
                                                * is not there. 9FDE3AD8: inputs whose sizes do not agree. 1ED5B24D:
                                                * unknown shapes, and where the original leaves a normal unset */
    SHATTERED_SPURS_STARTED           = 100,
    SHATTERED_SPURS_TRANSFER_REFUSED  = 100,   /* a callback did not return 0 */
    SHATTERED_SPURS_COMMANDS_TOO_LONG = 101,   /* not drawn, but the ring is released */
    SHATTERED_SPURS_BAD_LATE_INPUT    = 102,   /* the PPU's answer, or a draw that changed, is of no use */
};

/* One MFC command. `command` is the MFC opcode: 0x20 PUT, 0x22 PUTF, 0x40 GET,
 * 0x42 GETF, 0xB0 PUTLLUC, 0xD0 GETLLAR. 491C48D0 also has 0x21 PUTB, which must not
 * overtake the GET before it. */
typedef struct shattered_spurs_transfer {
    uint32_t command, local, address, size, tag;
} shattered_spurs_transfer;

/* How to do transfers. `ls` is the job's local store, 256 KB. A transfer has to be
 * complete when its callback returns; 0 means it is, anything else ends the job.
 * Commands come in the order, and with the sizes and tags, of the recompiled job:
 * a mesh with a large segment has some of more than 16 KB.
 *
 * All but `transfer` may be NULL. */
typedef struct shattered_spurs_dma {
    void* user;
    int32_t (*transfer)(void* user, uint8_t* ls, const shattered_spurs_transfer* t);
    /* A transfer into the command buffer, where the RSX may be waiting on a jump at
     * its first bytes. Everything else has to be visible before those are: store
     * them last, 8 at once, with release order. NULL: `transfer` does that. */
    int32_t (*ordered_put)(void* user, uint8_t* ls, const shattered_spurs_transfer* t);
    void (*wait)(void* user, uint32_t tag_mask);
    void (*acknowledge_stall)(void* user, uint32_t tag);
    /* The job waits for somebody: the output ring is still full after `reads` reads of
     * its read position, or, in 52340253 and FD5B897D, the PPU has not given the next block for
     * commands after `reads` looks. NULL: gives up the rest of the time slice. The job waits as long as it takes,
     * like the original. To end it, for example when the game closes, let the next
     * `transfer` return other than 0. */
    void (*ring_full)(void* user, uint32_t reads);
} shattered_spurs_dma;

/* Runs one job 84AB28ABEF1E4A21 from its descriptor in guest memory, in a local
 * store of its own.
 *
 *   vm_base, vm_size  guest memory; vm_base aligned to 128
 *   job_ea, job_size  the descriptor, and its size (0: 256)
 *   spu_number        which output ring; no two jobs with the same at once
 *   dma               NULL: copies directly, and publishes the commands itself
 *   float_rz          the thread truncates and flushes to zero during the job
 *                     (SPU_FLOAT_RZ=1), also in callbacks. Faster, same results.
 *                     Either way the thread's mode is put back.
 *
 * Returns one of the results above. */
int32_t shattered_spurs_run_84ab28ab(uint8_t* vm_base, uint64_t vm_size, uint32_t job_ea, uint32_t job_size,
                                     uint32_t spu_number, const shattered_spurs_dma* dma, bool float_rz);

/* The same for a job that is already set up in `ls`, as spu_run_spurs_job does it:
 * `context`, `descriptor` and `stack` are what it puts into r3, r4 and r1. Needs
 * `dma`. */
int32_t shattered_spurs_run_84ab28ab_staged(uint8_t* ls, uint32_t context, uint32_t descriptor, uint32_t stack,
                                            const shattered_spurs_dma* dma, bool float_rz);

/* ---- all jobs ---- */

/* One job to run.
 *
 *   vm_base, vm_size, job_ea, job_size, spu_number, float_rz: as above
 *   spurs_ea   the SPURS object of the job; only 659A236B needs it */
typedef struct shattered_spurs_job {
    uint8_t* vm_base;
    uint64_t vm_size;
    uint32_t job_ea, job_size, spu_number, spurs_ea;
    bool float_rz;
} shattered_spurs_job;

/* What belongs to the port. Everything may be NULL, and so may a pointer to this;
 * `dma.user` goes to every function.
 *
 * Without `dma.transfer` the library copies directly, and `dma` is not used.
 *
 * Without `get_line` and `put_line_conditional` it changes words with atomic
 * instructions. That is only right if everybody does so. ps3recomp's PUTLLC and its
 * PPU reservations compare and store under a lock instead, so give these two in the
 * port, and let them take that lock. */
typedef struct shattered_spurs_host {
    shattered_spurs_dma dma;
    /* GETLLAR: loads the 128 bytes at `ea`, with a reservation for this thread. 0. */
    int32_t (*get_line)(void* user, uint32_t ea, uint8_t line[128]);
    /* PUTLLC: stores them if the reservation still holds. 0 stored, 1 not stored.
     * Anything else for either ends the job. */
    int32_t (*put_line_conditional)(void* user, uint32_t ea, const uint8_t line[128]);
    /* The mailboxes, for 1744C81F, 52340253 and FD5B897D: rchcnt SPU_RdInMbox, wrch SPU_WrOutMbox, wrch
     * SPU_WrOutIntrMbox, rdch SPU_RdInMbox.
     *
     * The last two ask the PPU thread "CB Async Alloc" for memory this way. The reply in
     * the inbound mailbox only says that the event was sent. The memory is there when
     * the first word of the control block is 0, and the job reads that itself. They are
     * refused without mailboxes, also when they would not have needed them. */
    uint32_t (*in_mbox_count)(void* user);
    void (*out_mbox)(void* user, uint32_t value);
    void (*out_intr_mbox)(void* user, uint32_t value);
    uint32_t (*in_mbox)(void* user);
} shattered_spurs_host;

/* Runs a job if the library has a program with this hash: 1. It returns 0 if it has
 * none, or cannot run this one. Then nothing outside has changed, and the recompiled
 * job has to run. `result`, if not NULL, gets one of the results above either way;
 * with 1 it can be SHATTERED_SPURS_STARTED or more, if the job ended halfway. */
int32_t shattered_spurs_try_run(uint64_t job_hash, const shattered_spurs_job* job, const shattered_spurs_host* host,
                                int32_t* result);

/* The same one by one. They return the result. */
int32_t shattered_spurs_run_8ba47f48(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_1744c81f(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_659a236b(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_491c48d0(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_f65b77dd(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_2fed1caa(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_mesh(const shattered_spurs_job* job, const shattered_spurs_host* host); /* 84AB28AB */
int32_t shattered_spurs_run_106d6dd6(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_52340253(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_16900ed7(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_989f9a66(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_9811847f(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_fd5b897d(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_4928f3bb(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_be9f0b01(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_9fde3ad8(const shattered_spurs_job* job, const shattered_spurs_host* host);
int32_t shattered_spurs_run_1ed5b24d(const shattered_spurs_job* job, const shattered_spurs_host* host);

#ifdef __cplusplus
}
#endif

#endif
