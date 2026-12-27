/* Runs the recompiled jobs without the port: a stand-in for the parts of the
 * runtime that its code calls. build.rs compiles this as C. */
#include "shattered_spurs.h"
#include "spu_context.h"
#include "spu_helpers.h"

#include <pthread.h>
#include <setjmp.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

_Static_assert(sizeof(shattered_spurs_transfer) == 20, "the same as Transfer in Rust");
_Static_assert(sizeof(shattered_spurs_dma) == 6 * sizeof(void*), "the same as Callbacks in Rust");
_Static_assert(sizeof(shattered_spurs_host) == 12 * sizeof(void*), "the same as HostCallbacks in Rust");
_Static_assert(sizeof(shattered_spurs_job) == 40 && offsetof(shattered_spurs_job, float_rz) == 32, "the same as Job in Rust");

/* ---- what the recompiled code needs from the runtime ---- */
SPU_THREAD_LOCAL void (*g_spu_trampoline_fn)(spu_context*);
volatile int g_spu_direct = 1;
int g_spu_ls_watch_n = 0;
uint8_t g_spu_stack_reset_hint[1024];
void spu_ls_watch_slow(uint32_t a, int b, const uint8_t* c, uint32_t d, uint32_t e) { (void)a; (void)b; (void)c; (void)d; (void)e; }
void spu_img_restore(spu_context* c, int32_t s) { (void)c; (void)s; }

/* Each job has a table of functions of its own. */
#define ENTRIES 65536
enum { IMAGES = 17 };
static void (*s_functions[IMAGES][ENTRIES])(spu_context*);
static int s_registering;
static __thread int t_image;
void spu_register_function(uint32_t address, void (*f)(spu_context*)) { if (address / 4 < ENTRIES) s_functions[s_registering][address / 4] = f; }
/* Returns are C returns; only jump tables go anywhere from here. The mesh job has none. */
void spu_indirect_branch(spu_context* c)
{
    g_spu_trampoline_fn = 0;
    if (t_image && c->pc / 4 < ENTRIES) g_spu_trampoline_fn = s_functions[t_image][c->pc / 4];
}
void spu_indirect_branch_mt(spu_context* c) { spu_indirect_branch(c); }
void spu_drain_call(spu_context* c, uint32_t pc)
{
    (void)pc;
    while (g_spu_trampoline_fn) { void (*f)(spu_context*) = g_spu_trampoline_fn; g_spu_trampoline_fn = 0; f(c); }
}

enum { STOPPED = 2, HALTED = 3, OUTSIDE = 4, UNKNOWN_COMMAND = 5, TOO_MANY = 6, NO_ENTRY = 9 };
static __thread jmp_buf t_end;
void spu_stop(spu_context* c) { (void)c; longjmp(t_end, STOPPED); }
void spu_halt(spu_context* c) { (void)c; longjmp(t_end, HALTED); }

/* ---- transfers ---- */
typedef struct { uint8_t* memory; uint32_t size;
                 uint32_t watch, reads, value;               /* a read position: `value` after `reads` reads */
                 shattered_spurs_transfer* log; uint32_t capacity, count;
                 uint32_t losses, other, add;                /* so many PUTLLCs come after someone added `add` at `other` */
                 uint32_t mailbox;                           /* entries in the inbound mailbox */
                 /* What a PPU thread does when an event is sent (0xF04), or before a GET (0x40, address). */
                 void (*hook)(void* user, uint8_t* memory, uint32_t kind, uint32_t value); void* user; } oracle_memory;
static __thread oracle_memory* t_memory;
static __thread uint32_t t_channel[32], t_decrementer, t_atomic_status;
static __thread uint8_t t_reservation[128];
/* The runtime's lock around every reserved line. Rust takes it as well. */
static pthread_mutex_t s_lines = PTHREAD_MUTEX_INITIALIZER;
void oracle_get_line(uint8_t* memory, uint8_t* line)
{
    pthread_mutex_lock(&s_lines);
    memcpy(line, memory, 128);
    pthread_mutex_unlock(&s_lines);
}
/* 0 if it was stored. */
int32_t oracle_put_line(uint8_t* memory, const uint8_t* before, const uint8_t* line)
{
    pthread_mutex_lock(&s_lines);
    const int lost = memcmp(memory, before, 128) != 0;
    if (!lost) memcpy(memory, line, 128);
    pthread_mutex_unlock(&s_lines);
    return lost;
}

/* A job with more than there is room for waits for something that never comes. */
static void note(shattered_spurs_transfer t)
{
    if (t_memory->count >= t_memory->capacity) longjmp(t_end, TOO_MANY);
    t_memory->log[t_memory->count++] = t;
}
void spu_wrch(spu_context* c, uint32_t channel, u128 v)
{
    const uint32_t x = v._u32[0];
    if (channel < 32) t_channel[channel] = x;
    if (channel == MFC_WrListStallAck) note((shattered_spurs_transfer){ 0xF00, 0, 0, 0, x });
    if (channel == MFC_WrTagUpdate) note((shattered_spurs_transfer){ 0xF01, 0, 0, 0, t_channel[MFC_WrTagMask] });
    if (channel == SPU_WrOutMbox) note((shattered_spurs_transfer){ 0xF03, 0, 0, 0, x });
    if (channel == SPU_WrOutIntrMbox) {
        note((shattered_spurs_transfer){ 0xF04, 0, 0, 0, x });
        if (t_memory->hook) t_memory->hook(t_memory->user, t_memory->memory, 0xF04, x);
    }
    if (channel != MFC_Cmd) return;
    shattered_spurs_transfer t = { x, t_channel[MFC_LSA] & 0x3FFFF, t_channel[MFC_EAL], t_channel[MFC_Size], t_channel[MFC_TagID] };
    if (x == 0xD0 || x == 0xB0 || x == 0xB4) { t.size = 128; t.tag = 0; t.address &= ~127u; t.local &= ~127u; }
    note(t);
    oracle_memory* const m = t_memory;
    if ((uint64_t)t.address + t.size > m->size || t.local + t.size > 0x40000) longjmp(t_end, OUTSIDE);
    if (x == 0x40 && t.address == m->watch && t.size == 4) {
        if (!m->reads) { const uint32_t be = __builtin_bswap32(m->value); memcpy(m->memory + t.address, &be, 4); }
        m->reads--;
    }
    if (x == 0x40 && m->hook) m->hook(m->user, m->memory, x, t.address);
    if (x == 0xD0) { oracle_get_line(m->memory + t.address, t_reservation); memcpy(c->ls + t.local, t_reservation, 128); }
    else if (x == 0xB4) {
        if (m->losses) {
            uint32_t v; memcpy(&v, m->memory + m->other, 4); v = __builtin_bswap32(__builtin_bswap32(v) + m->add); memcpy(m->memory + m->other, &v, 4);
            m->losses--;
        }
        t_atomic_status = oracle_put_line(m->memory + t.address, t_reservation, c->ls + t.local);
        /* With other threads a job can lose any number of times: that must not fill the log. */
        if (t_atomic_status && m->count > m->capacity / 2 && m->log[m->count - 2].command == 0xD0) m->count -= 2;
    }
    else if (x == 0x40 || x == 0x42) memcpy(c->ls + t.local, m->memory + t.address, t.size);
    else if (x == 0x20 || x == 0x21 || x == 0x22 || x == 0xB0) memcpy(m->memory + t.address, c->ls + t.local, t.size);
    else longjmp(t_end, UNKNOWN_COMMAND);
}
u128 spu_rdch(spu_context* c, uint32_t channel)
{
    u128 r; memset(&r, 0, sizeof r); (void)c;
    if (channel == MFC_RdTagStat) r._u32[0] = t_channel[MFC_WrTagMask];
    else if (channel == MFC_RdListStallStat) r._u32[0] = 1u << 5;
    else if (channel == SPU_RdDec) r._u32[0] = t_decrementer--;
    else if (channel == MFC_RdAtomicStat) r._u32[0] = t_atomic_status;
    else if (channel == SPU_RdInMbox) note((shattered_spurs_transfer){ 0xF05, 0, 0, 0, 0 });
    return r;
}

uint32_t spu_rchcnt(spu_context* c, uint32_t channel)
{
    (void)c;
    if (channel != SPU_RdInMbox) return 0;
    note((shattered_spurs_transfer){ 0xF02, 0, 0, 0, 0 });
    return t_memory->mailbox;
}

/* ---- entry ---- */
/* In the order of `Image` in support/oracle.rs. */
#define EACH_JOB(X) X(84AB28ABEF1E4A21) X(8BA47F484E132159) X(1744C81F428BDBC3) X(659A236BCFC590AA) \
                    X(491C48D07270C793) X(F65B77DD2E07DE88) X(2FED1CAA52E7242F) X(106D6DD68BC02B5F) \
                    X(5234025349DF0019) X(16900ED71ADEE8FB) X(989F9A6695EF5333) X(9811847F86E76455) \
                    X(FD5B897D86EC5628) X(4928F3BBDBAC320E) X(BE9F0B01B96E74CD) X(9FDE3AD8DBE5FF8C) \
                    X(1ED5B24DFAC008C2)
#define DECLARE(hash) extern void job_##hash##_spu_recomp_register(void);
#define REGISTER(hash) job_##hash##_spu_recomp_register(); s_registering++;
EACH_JOB(DECLARE)
__attribute__((constructor)) static void setup(void) { EACH_JOB(REGISTER) }

uint64_t oracle_fpcr(void)
{
    uint64_t v = 0;
#if defined(__aarch64__)
    __asm__ volatile("mrs %0, fpcr" : "=r"(v));
#endif
    return v;
}
void oracle_set_fpcr(uint64_t v)
{
#if defined(__aarch64__)
    __asm__ volatile("msr fpcr, %0" :: "r"(v));
#endif
    (void)v;
}
/* SPU_FLOAT_RZ for the whole process: never while another thread is in the job. */
void oracle_mode(int rz)
{
#if HAS_FLOAT_RZ_FLAG
    g_spu_float_rz = rz;
#endif
    (void)rz;
}
/* Not CLOCK_MONOTONIC: on macOS that counts whole microseconds. */
#ifdef CLOCK_UPTIME_RAW
#define ORACLE_CLOCK CLOCK_UPTIME_RAW
#else
#define ORACLE_CLOCK CLOCK_MONOTONIC
#endif
static uint64_t now(void) { struct timespec t; clock_gettime(ORACLE_CLOCK, &t); return t.tv_sec * 1000000000ull + t.tv_nsec; }

/* Runs the function at `entry` in the local store `ls`, in place. `gpr` holds the
 * first word of each register, before and after; the other words start as
 * recognisable numbers, and a register that must be kept whole and is not comes
 * back changed. Returns 0, or why it stopped. */
int oracle_call(int image, uint8_t* ls, oracle_memory* memory, uint32_t entry, uint32_t* gpr, int rz, uint64_t* ns)
{
    static __thread spu_context* c;
    if (!c) c = calloc(1, sizeof *c + 256), c = (spu_context*)(((uintptr_t)c + 255) & ~(uintptr_t)255);
    memset(c, 0, offsetof(spu_context, ls_store));
    c->ls = ls;
    for (int i = 0; i < 128; i++) for (int k = 0; k < 4; k++) c->gpr[i]._u32[k] = gpr[i] + 0x11111111u * k;
    c->steps = 1;
    c->image_id = 310;
    t_memory = memory;
    t_image = image;
    g_spu_trampoline_fn = 0;
    memset(t_channel, 0, sizeof t_channel);
    const uint64_t outer = oracle_fpcr();
    if (rz) oracle_set_fpcr(0x01C00000ull);
    const uint64_t t0 = ns ? now() : 0;
    int why = setjmp(t_end);
    if (!why) {
        if (!s_functions[image][entry / 4]) why = NO_ENTRY;
        else { s_functions[image][entry / 4](c); spu_drain_call(c, 0); }
    }
    if (ns) *ns += now() - t0;
    oracle_set_fpcr(outer);
    for (int i = 0; i < 128; i++) {
        gpr[i] = c->gpr[i]._u32[0];
        if (i == 1 || i >= 80) for (int k = 1; k < 4; k++) if (c->gpr[i]._u32[k] != gpr[i] + 0x11111111u * k) { gpr[i] ^= 0x5A5A5A5A; break; }
    }
    return why;
}

/* ---- the helpers' arithmetic, whole vectors ---- */
#define OPERATION(name, expression)                                                                  \
    void name(const uint32_t* a, const uint32_t* b, const uint32_t* c, uint32_t* r, uint32_t count) \
    {                                                                                               \
        for (uint32_t i = 0; i + 4 <= count; i += 4) {                                              \
            u128 x, y, z, o;                                                                        \
            memcpy(&x, a + i, 16); memcpy(&y, b + i, 16); memcpy(&z, c + i, 16);                    \
            (void)y; (void)z;                                                                       \
            o = expression;                                                                         \
            memcpy(r + i, &o, 16);                                                                  \
        }                                                                                           \
    }
/* In the job's mode: what the recompiled code runs. */
OPERATION(oracle_fma, spu_fma(x, y, z))
OPERATION(oracle_fnms, spu_fnms(x, y, z))
OPERATION(oracle_fms, spu_fms(x, y, z))
OPERATION(oracle_fa, spu_fa(x, y))
OPERATION(oracle_fs, spu_fs(x, y))
OPERATION(oracle_fm, spu_fm(x, y))
OPERATION(oracle_recip, spu_fi(x, spu_frest(x)))
OPERATION(oracle_rsqrt_estimate, spu_fi(x, spu_frsqest(x)))
OPERATION(oracle_from_i31, spu_csflt(x, 124))
OPERATION(oracle_from_u32, spu_cuflt(x, 155))
OPERATION(oracle_to_i31, spu_cflts(x, 142))
OPERATION(oracle_gt, spu_fcgt(x, y))
OPERATION(oracle_eq, spu_fceq(x, y))
/* The runtime's slow references for the first six. */
OPERATION(oracle_fma_ref, spu_fma_ref(x, y, z))
OPERATION(oracle_fnms_ref, spu_fnms_ref(x, y, z))
OPERATION(oracle_fms_ref, spu_fms_ref(x, y, z))
OPERATION(oracle_fa_ref, spu_fa_ref(x, y))
OPERATION(oracle_fs_ref, spu_fs_ref(x, y))
OPERATION(oracle_fm_ref, spu_fm_ref(x, y))
