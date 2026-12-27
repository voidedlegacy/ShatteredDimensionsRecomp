/* harness.cpp -- the few runtime symbols the recompiled functions need, and the
 * recompiled functions themselves. Rust is called through the port's own bridge.
 * Built by build.rs. */
#include <algorithm>   /* what is cut from cheats.mm may use its includes */
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <initializer_list>
#include "ppu_recomp.h"
/* GameLogic's functions call each other by these names; they are defined below. */
#define GAMELOGIC_CALLED(X) X(3054ADD8) X(3054AE14) X(3054AE4C) X(3054AE70) X(3054AF48) X(3072CD8C) X(3077DA7C) \
    X(3054C528) X(3054CEB0) X(3054D210) X(3054D5C4) X(308F5214) \
    X(30873388) X(308750F4) X(30788DE8) \
    X(30753DB8) X(307550C4) X(30753E78) X(30755830) X(30752760) X(30751E58) X(30754C38) \
    X(308F73D0) X(308F97E0) \
    X(3074E5B8) X(3074E67C) X(3074E758) \
    X(30753154) X(30753A00) X(30754320) X(30754CAC) X(30776248) X(30777638) X(30787904) X(30788174) \
    X(30788624) X(3078887C) X(30789098) X(30871438) X(308732D4) X(30874D60) X(30877144) X(30877364) \
    X(30877908) X(30877C00) X(30878130) X(30878394) X(30878E88) X(3087D2C0) X(3087DC5C) X(3087DE98) \
    X(30899F98) X(3089A1BC) X(3089EB58) X(309FF3CC) X(309FF3EC) X(309FF48C) X(309FF4CC) \
    X(304DAD04) X(304DAEE4) X(304E8268) X(30787458) X(30787450) X(30463DB0) X(30467294) X(30467044) X(3084CB28) \
    X(3084CAF8) X(3018C620) X(30244B70)
/* What cameras and input call that stays as it is there: all of it is the test's. */
#define ENGINE_CALLED(X) X(30871F2C) X(30873DE8) X(308788C8) X(3077B24C) X(3089E9C0) X(3089ED3C) X(309FA884) X(3088BF08) \
    X(3088B16C) X(30899440) X(30899498) X(30899410) X(30899B60) X(308993D8) X(3089946C) X(30729A24) \
    X(3072D71C) X(3072D7D0) X(30834E7C) \
    X(308F5174) X(3083E9B4) X(304EF0D0) X(304DAB2C) X(3072D4D0) X(308381D8) X(30721BA0) X(3053DF94) X(3076D0A4) \
    X(3076B488) X(30121B48)
/* The EBOOT's acosf, cosf, powf, sinf and sqrtf, and what those call. */
#define MATHS_CALLED(X) X(0049D4F0) X(004A3510) X(004AD6A4) X(004AD8C8) X(004A64EC) X(004A6638) X(004A6724) X(004A6760) \
    X(004A79B4) X(004AF85C) X(004B0118) X(004B0184) X(004B0AA0) X(004B7814) X(004C10A0) X(004C11A4) \
    X(004C142C) X(004AB630) X(004AFFF0) X(004B02A4) X(004B07E8)
/* The audio's that others of it call, and what its categories call. */
#define AUDIO_CALLED(X) X(000738B8) X(0007CF10) X(0007D3C0) X(00089CD4) X(00089D34) X(003E5130) X(003E519C) X(00571B00) \
    X(00571B58) X(00571BB0) X(00571C00) X(00571C58)
/* What AudioMgr and the mixer call. All of it is the test's, each other too. */
#define AUDIO_ENGINE(X) \
    X(0006F150) X(00090194) X(00092860) X(002B4C80) X(002B7B18) X(002B7B40) X(004BA4AC) X(004BC040) \
    X(004D5640) X(004D5F10) X(004DECCC) X(004FAA1C) X(004FB3B4) X(004FB4C0) X(004FBA78) X(004FBC60) \
    X(004FBF40) X(004FC28C) X(004FD6F8) X(004FDA6C) X(004FE2B8) X(005004A0) X(00500960) X(00501040) \
    X(0050142C) X(00502310) X(00508794) X(00508A14) X(0050D360) X(0051C9A8) X(0051CC04) X(0051D2A4) \
    X(0051D6C8) X(0051DD0C) X(0051DFE4) X(005ACFD8) X(005ACFF8) X(005AD018) X(005AD038) X(005AD058) \
    X(005AD078) X(005AD098) X(005AD5F8) X(005AD738) X(005AD7B8)
/* Streaming's: when Rust leaves something to an original, that calls Rust again. */
#define STREAMING_CALLED(X) X(307341E8, 307341e8) X(3073384C, 3073384c) X(307347EC, 307347ec) X(30830D4C, 30830d4c) X(308BC77C, 308bc77c) \
    X(3084C9D4, 3084c9d4) X(3084D048, 3084d048) X(3084D188, 3084d188) X(3084D8D4, 3084d8d4) X(3084CE6C, 3084ce6c)
#define DECLARE(address) void gl_func_##address(ppu_context* ctx);
GAMELOGIC_CALLED(DECLARE)
#define DECLARE_EITHER(address, rust) DECLARE(address)
STREAMING_CALLED(DECLARE_EITHER)
ENGINE_CALLED(DECLARE)
/* What is behind an import's jump in the file. Nothing gets there. */
#define NOWHERE(X) X(309FF40C) X(309FF4AC) X(309FF4EC)
NOWHERE(DECLARE)
/* What is behind the end of some of the audio's: the recompiler goes on there. */
#define PAST_THE_END(X) X(0007320C) X(00073A94) X(0007D03C) X(0007D2C4) X(0007E55C) X(0008AACC)
#define DECLARE_MATHS(address) void func_##address(ppu_context* ctx);
MATHS_CALLED(DECLARE_MATHS)
AUDIO_CALLED(DECLARE_MATHS)
AUDIO_ENGINE(DECLARE_MATHS)
PAST_THE_END(DECLARE_MATHS)
void gl_func_307873F4(ppu_context* ctx);
void gl_func_30829338(ppu_context* ctx);
void gl_func_308D3E00(ppu_context* ctx);
void gl_func_3072CDE4(ppu_context* ctx);
void gl_func_30829ACC(ppu_context* ctx);
void gl_func_30829CB0(ppu_context* ctx);
void gl_func_3083867C(ppu_context* ctx);
void gl_func_308387E8(ppu_context* ctx);
void gl_func_3072FA30(ppu_context* ctx);
void gl_func_30730EEC(ppu_context* ctx);
void gl_func_30730370(ppu_context* ctx);
void gl_func_30750204(ppu_context* ctx);
void gl_func_307872C4(ppu_context* ctx);
void gl_func_308F6DC0(ppu_context* ctx);
void gl_func_308F7008(ppu_context* ctx);
void gl_func_308F63E8(ppu_context* ctx);
void gl_func_308F70C8(ppu_context* ctx);
void gl_func_308F4EA8(ppu_context* ctx);
void gl_func_308F4FE4(ppu_context* ctx);
void gl_func_3072D758(ppu_context* ctx);
void gl_func_3072D810(ppu_context* ctx);
void gl_func_30833F4C(ppu_context* ctx);
void gl_func_309FF50C(ppu_context* ctx);
#include "originals.inc"   /* cut from the local recompiler output, in OUT_DIR */
#include "costume_filter.inc"
#undef vm_read8
#undef vm_read16
#undef vm_read32
#undef vm_read64
#undef vm_write8
#undef vm_write16
#undef vm_write32
#undef vm_write64
#include "shattered_ppu_bridge.hpp"

extern "C" {
uint8_t* vm_base = nullptr;
int vm_inline_ok = 1, vm_inline_st_ok = 1;
uint32_t ppu_vm_size = 0, ppu_hle_inject_base = 0;
uint32_t g_barrier_sync_watch = 0, g_null_sweep_hi = 0;
const unsigned char* g_spu_coh_bits = nullptr;
}

/* The out-of-line accessors: 0 past the end, like the runtime's. Each access is
 * folded into a trace, so the test also sees the order and the addresses. */
static thread_local uint64_t trace, slow_calls;
static thread_local bool recording;            /* keep where stores went? */
static thread_local uint64_t *stored, stores_made, stores_room;   /* bytes << 32 | address */
static void record(uint32_t ea, size_t bytes)
{
    if (stores_made == stores_room) {
        stores_room = stores_room ? stores_room * 2 : 1024;
        stored = (uint64_t*)realloc(stored, stores_room * sizeof *stored);
    }
    stored[stores_made++] = (uint64_t)bytes << 32 | ea;
}
static thread_local unsigned stwcx_failures;   /* how many of the next conditional stores fail */
template <typename T> static T load(uint64_t a)
{
    const uint32_t ea = (uint32_t)a;
    trace = (trace ^ ea ^ (uint64_t)sizeof(T) << 32) * 0x100000001B3ull; slow_calls++;
    T v = 0;
    if ((uint64_t)ea + sizeof(T) <= ppu_vm_size)
        for (size_t i = 0; i < sizeof(T); i++) v = (T)(v << 8 | vm_base[ea + i]);
    return v;
}
template <typename T> static void store(uint64_t a, T v)
{
    const uint32_t ea = (uint32_t)a;
    /* The value is not in the trace: its effect on memory is compared. */
    trace = (trace ^ ea ^ (uint64_t)(sizeof(T) + 8) << 32) * 0x100000001B3ull; slow_calls++;
    if (recording) record(ea, sizeof(T));
    if ((uint64_t)ea + sizeof(T) <= ppu_vm_size)
        for (size_t i = sizeof(T); i--; v = (T)((uint64_t)v >> 8)) vm_base[ea + i] = (uint8_t)v;
}
extern "C" {
uint8_t  vm_read8 (uint64_t a) { return load<uint8_t>(a); }
uint16_t vm_read16(uint64_t a) { return load<uint16_t>(a); }
uint32_t vm_read32(uint64_t a) { return load<uint32_t>(a); }
uint64_t vm_read64(uint64_t a) { return load<uint64_t>(a); }
void vm_write8 (uint64_t a, uint8_t v)  { store(a, v); }
void vm_write16(uint64_t a, uint16_t v) { store(a, v); }
void vm_write32(uint64_t a, uint32_t v) { store(a, v); }
void vm_write64(uint64_t a, uint64_t v) { store(a, v); }

/* stwcx.: a compare-and-swap on the word, as in the runtime, and part of the
 * trace. The test can make the next few fail, as a lost reservation does. */
int ppu_stwcx32(uint64_t a, uint32_t expected, uint32_t value)
{
    const uint32_t ea = (uint32_t)a;
    trace = (trace ^ ea ^ 16ull << 32) * 0x100000001B3ull; slow_calls++;
    if (stwcx_failures) { stwcx_failures--; return 0; }
    if ((uint64_t)ea + 4 > ppu_vm_size || (ea & 3)) return 1;   /* nowhere to store: do not loop */
    uint32_t old = __builtin_bswap32(expected);
    return __atomic_compare_exchange_n((uint32_t*)(vm_base + ea), &old, __builtin_bswap32(value), 0,
                                       __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);
}
void harness_fail_stwcx(unsigned count) { stwcx_failures = count; }

void harness_set_memory(uint8_t* base, uint32_t size, int direct)
{
    vm_base = base; ppu_vm_size = size; vm_inline_ok = vm_inline_st_ok = direct;
}

/* What can turn an inline store away: a watch, a sweep, SPU-reserved lines (a
 * bitmap for the whole address space, or null), and the two words the graphics
 * thread is watched through, 0x2008 and 0x2000 bytes past `graphics`. */
void harness_set_guards(uint32_t watch, uint32_t sweep, const unsigned char* reserved, uint32_t graphics)
{
    g_barrier_sync_watch = watch; g_null_sweep_hi = sweep; g_spu_coh_bits = reserved; ppu_hle_inject_base = graphics;
}

/* The timebase: each look at it gives the next of these, then 1 more each time.
 * It and system calls are part of the trace, and so is every register the guest
 * could see during the call. The result is `syscall_result`. */
static thread_local const uint64_t* times;
static thread_local unsigned times_left;
static thread_local uint64_t time_now, syscall_result, syscalls;
/* The engine, and the parts of the game that stay recompiled: a function of the
 * test's, told which guest address was called, or that it is a system call. */
static thread_local void (*engine)(ppu_context*, uint32_t target);
static constexpr uint32_t kSystemCall = 0xFFFFFFFFu;
uint64_t ppu_timebase_now(void)
{
    if (times_left) { time_now = *times++; times_left--; } else time_now++;
    trace = (trace ^ 17ull << 32) * 0x100000001B3ull; slow_calls++;
    return time_now;
}
void lv2_syscall(ppu_context* ctx)
{
    if (engine) return engine(ctx, kSystemCall);
    /* Field by field from cr on: the bytes between fields are anything. */
    uint64_t words[offsetof(ppu_context, cr) / 8];
    memcpy(words, ctx, sizeof words);
    for (uint64_t w : words) trace = (trace ^ w) * 0x100000001B3ull;
    for (uint64_t w : { (uint64_t)ctx->cr, ctx->lr, ctx->ctr, (uint64_t)ctx->xer, (uint64_t)ctx->fpscr, (uint64_t)ctx->vscr,
                        ctx->cia, ctx->thread_id, ctx->reserve_addr, ctx->reserve_value, (uint64_t)ctx->reserve_valid,
                        (uint64_t)ctx->vrsave })
        trace = (trace ^ w) * 0x100000001B3ull;
    slow_calls++; syscalls++;
    ctx->gpr[3] = syscall_result;
}
void harness_set_system(const uint64_t* values, unsigned count, uint64_t result)
{
    times = values; times_left = count; syscall_result = result; syscalls = 0;
}
uint64_t harness_syscalls(void) { return syscalls; }

PPU_THREAD_LOCAL void (*g_trampoline_fn)(void*) = nullptr;
void ps3_indirect_call(ppu_context* ctx)
{
    switch ((uint32_t)ctx->ctr) {
    case 0x0049D4F0u: func_0049D4F0(ctx); break;
    case 0x004A3510u: func_004A3510(ctx); break;
    case 0x004AD6A4u: func_004AD6A4(ctx); break;
    case 0x004AD8C8u: func_004AD8C8(ctx); break;
    default: engine(ctx, (uint32_t)ctx->ctr);
    }
}
}
#define PLAY(address) void gl_func_##address(ppu_context* ctx) { engine(ctx, 0x##address##u); }
ENGINE_CALLED(PLAY)
#define STOP(address) void gl_func_##address(ppu_context*) { fputs("ran into " #address "\n", stderr); abort(); }
NOWHERE(STOP)
#define DEFINE_MATHS(address) void func_##address(ppu_context* ctx) { recomp_func_##address(ctx); }
MATHS_CALLED(DEFINE_MATHS)
AUDIO_CALLED(DEFINE_MATHS)
#define STOP_MATHS(address) void func_##address(ppu_context*) { fputs("ran into " #address "\n", stderr); abort(); }
PAST_THE_END(STOP_MATHS)
void func_00072C58(ppu_context* ctx) { engine(ctx, 0x00072C58u); }
#define PLAY_AUDIO(address) void func_##address(ppu_context* ctx) { engine(ctx, 0x##address##u); }
AUDIO_ENGINE(PLAY_AUDIO)
void gl_func_307873F4(ppu_context* ctx) { engine(ctx, 0x307873F4u); }
void gl_func_30829338(ppu_context* ctx) { engine(ctx, 0x30829338u); }
void gl_func_308D3E00(ppu_context* ctx) { engine(ctx, 0x308D3E00u); }
void gl_func_3072CDE4(ppu_context* ctx) { engine(ctx, 0x3072CDE4u); }
void gl_func_30829ACC(ppu_context* ctx) { engine(ctx, 0x30829ACCu); }
void gl_func_30829CB0(ppu_context* ctx) { engine(ctx, 0x30829CB0u); }
void gl_func_3083867C(ppu_context* ctx) { engine(ctx, 0x3083867Cu); }
void gl_func_308387E8(ppu_context* ctx) { engine(ctx, 0x308387E8u); }
void gl_func_3072FA30(ppu_context* ctx) { engine(ctx, 0x3072FA30u); }
void gl_func_30730EEC(ppu_context* ctx) { engine(ctx, 0x30730EECu); }
void gl_func_30730370(ppu_context* ctx) { engine(ctx, 0x30730370u); }
void gl_func_30750204(ppu_context* ctx) { engine(ctx, 0x30750204u); }
void gl_func_307872C4(ppu_context* ctx) { engine(ctx, 0x307872C4u); }
void gl_func_308F6DC0(ppu_context* ctx) { engine(ctx, 0x308F6DC0u); }
void gl_func_308F7008(ppu_context* ctx) { engine(ctx, 0x308F7008u); }
void gl_func_308F63E8(ppu_context* ctx) { engine(ctx, 0x308F63E8u); }
void gl_func_308F70C8(ppu_context* ctx) { engine(ctx, 0x308F70C8u); }
void gl_func_308F4EA8(ppu_context* ctx) { engine(ctx, 0x308F4EA8u); }
void gl_func_308F4FE4(ppu_context* ctx) { engine(ctx, 0x308F4FE4u); }
void gl_func_3072D758(ppu_context* ctx) { engine(ctx, 0x3072D758u); }
void gl_func_3072D810(ppu_context* ctx) { engine(ctx, 0x3072D810u); }
void gl_func_30833F4C(ppu_context* ctx) { engine(ctx, 0x30833F4Cu); }
/* The import of memcpy: r3 = to, r4 = from, r5 = bytes. As with any other module's
 * functions the caller gets its r2 back from its frame, and nothing in the scratch
 * registers that it could count on. */
void gl_func_309FF50C(ppu_context* ctx)
{
    vm_write64(ctx->gpr[1] + 0x28, ctx->gpr[2]);
    ctx->gpr[2] = 0xBADBAD;
    const uint32_t to = (uint32_t)ctx->gpr[3], from = (uint32_t)ctx->gpr[4], bytes = (uint32_t)ctx->gpr[5];
    if ((uint64_t)to + bytes <= ppu_vm_size && (uint64_t)from + bytes <= ppu_vm_size) memcpy(vm_base + to, vm_base + from, bytes);
    if (recording) record(to, bytes);
    ctx->gpr[0] = ctx->ctr = 0xBADBADBADull;
    for (int i = 4; i < 13; i++) ctx->gpr[i] = 0xBADBADBADull * i;
    for (int i = 0; i < 14; i++) ctx->fpr[i] = -i;
}
/* An original calls the originals. */
#define DEFINE(address) void gl_func_##address(ppu_context* ctx) { recomp_gl_func_##address(ctx); }
GAMELOGIC_CALLED(DEFINE)
/* But for streaming's, in Rust's run. */
static thread_local bool running_rust;
static thread_local uint64_t originals;   /* how often Rust left something to one */
static void count_original(ppu_context* ctx, uint32_t address) { originals++; shattered::call_original(ctx, address); }
static constexpr ShatteredCallOps kCallOps = { shattered::call_indirect, shattered::call_direct, count_original };
static void enter_rust(void (*f)(ppu_context*, const ShatteredGuestMemory*, const ShatteredCallOps*), ppu_context* ctx)
{
    const ShatteredGuestMemory memory = shattered::guest_memory();
    f(ctx, &memory, &kCallOps);
}
static void enter_rust(void (*f)(ppu_context*, const ShatteredGuestMemory*), ppu_context* ctx)
{
    const ShatteredGuestMemory memory = shattered::guest_memory();
    f(ctx, &memory);
}
#define DEFINE_EITHER(address, name) \
    void gl_func_##address(ppu_context* ctx) { if (running_rust) enter_rust(shattered_ppu_##name, ctx); else recomp_gl_func_##address(ctx); }
STREAMING_CALLED(DEFINE_EITHER)

/* The port's God Mode, with what it uses of cheats.mm. It is put around one
 * version or the other the way cheats.mm does it: it calls what it has found. */
namespace cheats {
constexpr uint32_t kDamage = 0x3EC;
static thread_local bool god;
constexpr int trace = 0;
static thread_local void (*real_health)(ppu_context*);
static uint32_t rd(uint32_t a) { return vm_read32(a); }
#include "health_hook.inc"
}
/* The port's cheats for the challenges, the same way. What they find through
 * gl_function_table is the version under test, and the engine's own Send is the
 * test's. They look the functions up only once, so those look what runs now. */
namespace extras {
typedef void (*Fn)(ppu_context*);
static bool rust;                /* all under the harness's lock */
static uint32_t send_address;
template <Fn Original, void (*Rust)(ppu_context*, const ShatteredGuestMemory*, const ShatteredCallOps*)>
static void either(ppu_context* ctx)
{
    if (!rust) return Original(ctx);
    const ShatteredGuestMemory memory = shattered::guest_memory();
    Rust(ctx, &memory, &shattered::kCallOps);
}
static Fn find(uint32_t address)
{
    switch (address) {
    case 0x308F56A4u: return either<recomp_gl_func_308F56A4, shattered_ppu_308f56a4>;
    case 0x308F97E0u: return either<recomp_gl_func_308F97E0, shattered_ppu_308f97e0>;
    default: return nullptr;
    }
}
static void send(ppu_context* ctx) { engine(ctx, send_address); }
#define fprintf(...) ((void)0)
#include "cheat_service.inc"
#undef fprintf
/* r4 = which cheats, a bit for each in the order of the menu, r5 = Send. */
static void use(ppu_context* ctx, bool with_rust)
{
    rust = with_rust;
    send_address = (uint32_t)ctx->gpr[5];
    real_send[0] = send;
    const uint32_t which = (uint32_t)ctx->gpr[4];
    /* One that had to wait must not come with the next. */
    want_essence = which & 1 ? 5000 : 0;
    want_costumes = which & 2;
    want_upgrades = which & 4;
    want_all = which & 8;
    service(ctx);
}
}
extern "C" {

/* Runs one version. Returns the trace of its accessor calls, and how many. */
uint64_t harness_strlen(ppu_context* ctx, int rust, uint64_t* calls)
{
    trace = 0; slow_calls = 0;
    if (rust) {
        const ShatteredGuestMemory memory = shattered::guest_memory();
        shattered_ppu_004bde18(ctx, &memory);
    } else {
        recomp_func_004BDE18(ctx);
    }
    *calls = slow_calls;
    return trace;
}

/* The same for the functions below, by index. */
typedef void (*Recompiled)(ppu_context*);
typedef void (*Rust)(ppu_context*, const ShatteredGuestMemory*);
static void measure_frame_time(ppu_context* ctx, const ShatteredGuestMemory* memory)
{
    shattered_ppu_00474ff0(ctx, memory, &shattered::kSystemOps);
}
/* The ones that call the engine. */
typedef void (*Calling)(ppu_context*, const ShatteredGuestMemory*, const ShatteredCallOps*);
}
template <Calling F> static void calling(ppu_context* ctx, const ShatteredGuestMemory* memory)
{
    F(ctx, memory, &kCallOps);
}
/* The ones that make system calls too. */
template <void (*F)(ppu_context*, const ShatteredGuestMemory*, const ShatteredCallOps*, const ShatteredSystemOps*)>
static void calling_system(ppu_context* ctx, const ShatteredGuestMemory* memory)
{
    F(ctx, memory, &kCallOps, &shattered::kSystemOps);
}
extern "C" {
static void rust_on_message(ppu_context* ctx)
{
    const ShatteredGuestMemory memory = shattered::guest_memory();
    shattered_ppu_3054dbe4(ctx, &memory, &shattered::kCallOps);
}
static void hooked_recompiled(ppu_context* ctx) { cheats::real_health = recomp_gl_func_3054DBE4; cheats::health_hook(ctx); }
static void hooked_rust(ppu_context* ctx, const ShatteredGuestMemory*) { cheats::real_health = rust_on_message; cheats::health_hook(ctx); }

static void cheats_recompiled(ppu_context* ctx) { extras::use(ctx, false); }
static void cheats_rust(ppu_context* ctx, const ShatteredGuestMemory*) { extras::use(ctx, true); }
/* Not replaced, so it is its own other version. */
static void costume_filter_again(ppu_context* ctx, const ShatteredGuestMemory*) { costume_filter(ctx); }
/* Parts of the Rust side that the port does not use by themselves (harness.rs). */
void harness_308f505c(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_308f5290(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_308f6f24(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_308f5f40(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_308f6330(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_308f6088(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_308f61e8(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_308f6538(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_30732114(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_3073250c(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_307327b8(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_3073263c(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_30732740(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_30732294(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_3073254c(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_307327c8(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_30732848(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_30732ab4(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_30732c94(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_30732d98(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);
void harness_308bbf88(ppu_context* ctx, const ShatteredGuestMemory* memory, const ShatteredCallOps* calls);

/* Neither: the test itself, as the engine, to play the rest of the game from. */
static void play(ppu_context* ctx) { engine(ctx, 0); }
static void play_again(ppu_context* ctx, const ShatteredGuestMemory*) { engine(ctx, 0); }

static const struct { Recompiled recompiled; Rust rust; } kFunctions[] = {
    { recomp_gl_func_3054AE14, shattered_ppu_3054ae14 },
    { recomp_gl_func_30861958, shattered_ppu_30861958 },
    { recomp_gl_func_3075D284, shattered_ppu_3075d284 },
    { recomp_gl_func_3084EFC0, shattered_ppu_3084efc0 },
    { recomp_gl_func_3087A820, shattered_ppu_3087a820 },
    { recomp_func_0024C718,    shattered_ppu_0024c718 },
    { recomp_func_004BA4AC,    shattered_ppu_004ba4ac },
    { recomp_func_004DECCC,    shattered_ppu_004deccc },
    { recomp_func_004DEDA0,    shattered_ppu_004deda0 },
    { recomp_func_004D522C,    shattered_ppu_004d522c },
    { recomp_func_004D5640,    shattered_ppu_004d5640 },
    { recomp_func_004D50D8,    shattered_ppu_004d50d8 },
    { recomp_func_004D547C,    shattered_ppu_004d547c },
    { recomp_func_004BF8EC,    shattered_ppu_004bf8ec },
    { recomp_func_00474FF0,    measure_frame_time },
    { recomp_func_002ACB48,    shattered_ppu_002acb48 },
    { recomp_gl_func_3054ADD8, shattered_ppu_3054add8 },
    { recomp_gl_func_3054AE4C, shattered_ppu_3054ae4c },
    { recomp_gl_func_3054AE70, shattered_ppu_3054ae70 },
    { recomp_gl_func_3054AF48, shattered_ppu_3054af48 },
    { recomp_gl_func_3054C280, calling<shattered_ppu_3054c280> },
    { recomp_gl_func_3054C528, calling<shattered_ppu_3054c528> },
    { recomp_gl_func_3054C8E0, calling<shattered_ppu_3054c8e0> },
    { recomp_gl_func_3054CEB0, calling<shattered_ppu_3054ceb0> },
    { recomp_gl_func_3054D1BC, calling<shattered_ppu_3054d1bc> },
    { recomp_gl_func_3054D210, calling<shattered_ppu_3054d210> },
    { recomp_gl_func_3054D5C4, calling<shattered_ppu_3054d5c4> },
    { recomp_gl_func_3054DBE4, calling<shattered_ppu_3054dbe4> },
    { hooked_recompiled,       hooked_rust },
    { recomp_gl_func_30874D60, shattered_ppu_30874d60 },
    { recomp_gl_func_30874EB0, shattered_ppu_30874eb0 },
    { recomp_gl_func_30874EF4, shattered_ppu_30874ef4 },
    { recomp_gl_func_30878E88, shattered_ppu_30878e88 },
    { recomp_gl_func_30899F98, shattered_ppu_30899f98 },
    { recomp_gl_func_3087D548, shattered_ppu_3087d548 },
    { recomp_gl_func_308732D4, shattered_ppu_308732d4 },
    { recomp_gl_func_30873388, shattered_ppu_30873388 },
    { recomp_gl_func_308750F4, shattered_ppu_308750f4 },
    { recomp_gl_func_30879FC0, shattered_ppu_30879fc0 },
    { recomp_gl_func_3087A634, shattered_ppu_3087a634 },
    { recomp_gl_func_30871F10, shattered_ppu_30871f10 },
    { recomp_gl_func_308FC858, shattered_ppu_308fc858 },
    { recomp_gl_func_30871860, shattered_ppu_30871860 },
    { recomp_gl_func_30881F7C, shattered_ppu_30881f7c },
    { recomp_gl_func_308FD7B8, shattered_ppu_308fd7b8 },
    { recomp_gl_func_30753DB8, shattered_ppu_30753db8 },
    { recomp_gl_func_307550C4, shattered_ppu_307550c4 },
    { recomp_gl_func_30753E78, shattered_ppu_30753e78 },
    { recomp_gl_func_30755830, shattered_ppu_30755830 },
    { recomp_gl_func_30754C40, shattered_ppu_30754c40 },
    { recomp_gl_func_30754BC0, shattered_ppu_30754bc0 },
    { recomp_gl_func_30754C0C, shattered_ppu_30754c0c },
    { recomp_gl_func_30752760, shattered_ppu_30752760 },
    { recomp_gl_func_30844868, shattered_ppu_30844868 },
    { recomp_gl_func_307527A4, shattered_ppu_307527a4 },
    { recomp_gl_func_30751E58, shattered_ppu_30751e58 },
    { recomp_gl_func_308433CC, shattered_ppu_308433cc },
    { recomp_gl_func_30844A98, shattered_ppu_30844a98 },
    { recomp_gl_func_30871674, shattered_ppu_30873388 },   /* the copy nobody calls */
    { recomp_gl_func_308F4EA8, shattered_ppu_308f4ea8 },
    { recomp_gl_func_308F4FE4, shattered_ppu_308f4fe4 },
    { recomp_gl_func_308F63E8, shattered_ppu_308f63e8 },
    { recomp_gl_func_308F6C10, shattered_ppu_308f6c10 },
    { recomp_gl_func_308F6DC0, shattered_ppu_308f6dc0 },
    { recomp_gl_func_308F6C74, shattered_ppu_308f6c74 },
    { recomp_gl_func_308F6CAC, shattered_ppu_308f6cac },
    { recomp_gl_func_308F62C0, shattered_ppu_308f62c0 },
    { recomp_gl_func_308F69C4, shattered_ppu_308f69c4 },
    { recomp_gl_func_308F73D0, calling<shattered_ppu_308f73d0> },
    { recomp_gl_func_308F88A4, calling<shattered_ppu_308f88a4> },
    { recomp_gl_func_308F869C, calling<shattered_ppu_308f869c> },
    { recomp_gl_func_308F7008, calling<shattered_ppu_308f7008> },
    { recomp_gl_func_308F70C8, calling<shattered_ppu_308f70c8> },
    { recomp_gl_func_308F50D4, calling<shattered_ppu_308f50d4> },
    { recomp_gl_func_308F7E1C, calling<shattered_ppu_308f7e1c> },
    { recomp_gl_func_308F71E0, calling<shattered_ppu_308f71e0> },
    { recomp_gl_func_308F97E0, calling<shattered_ppu_308f97e0> },
    { recomp_gl_func_30427608, calling<shattered_ppu_30427608> },
    { recomp_gl_func_308F5430, calling<shattered_ppu_308f5430> },
    { recomp_gl_func_308F4E40, calling<shattered_ppu_308f4e40> },
    { recomp_gl_func_308F5174, calling<shattered_ppu_308f5174> },
    { recomp_gl_func_308F5214, calling<shattered_ppu_308f5214> },
    { recomp_gl_func_308F5310, calling<shattered_ppu_308f5310> },
    { recomp_gl_func_308F53BC, calling<shattered_ppu_308f53bc> },
    { recomp_gl_func_308F56A4, calling<shattered_ppu_308f56a4> },
    { recomp_gl_func_308F6AB4, calling<shattered_ppu_308f6ab4> },
    { recomp_gl_func_308F6B28, calling<shattered_ppu_308f6b28> },
    { recomp_gl_func_308F6B9C, calling<shattered_ppu_308f6b9c> },
    { recomp_gl_func_308F6D20, calling<shattered_ppu_308f6d20> },
    { recomp_gl_func_308F505C, calling<harness_308f505c> },
    { recomp_gl_func_308F5290, calling<harness_308f5290> },
    { recomp_gl_func_308F6F24, calling<harness_308f6f24> },
    { recomp_gl_func_308F5F40, calling<harness_308f5f40> },
    { recomp_gl_func_308F6330, calling<harness_308f6330> },
    { recomp_gl_func_308F6088, calling<harness_308f6088> },
    { recomp_gl_func_308F61E8, calling<harness_308f61e8> },
    { recomp_gl_func_308F6538, calling<harness_308f6538> },
    { cheats_recompiled,       cheats_rust },
    { costume_filter,          costume_filter_again },
    { play,                    play_again },
    { recomp_gl_func_308BBED0, shattered_ppu_308bbed0 },
    { recomp_gl_func_308BC664, shattered_ppu_308bc664 },
    { recomp_gl_func_308BBEF8, shattered_ppu_308bbef8 },
    { recomp_gl_func_308BBEB8, shattered_ppu_308bbeb8 },
    { recomp_gl_func_308BBF44, shattered_ppu_308bbf44 },
    { recomp_gl_func_3082FEFC, shattered_ppu_3082fefc },
    { recomp_gl_func_3084C9D4, shattered_ppu_3084c9d4 },
    { recomp_gl_func_3084D188, shattered_ppu_3084d188 },
    { recomp_gl_func_3084D8D4, shattered_ppu_3084d8d4 },
    { recomp_gl_func_3084D048, shattered_ppu_3084d048 },
    { recomp_gl_func_3084CE6C, shattered_ppu_3084ce6c },
    { recomp_gl_func_307355D4, calling<shattered_ppu_307355d4> },
    { recomp_gl_func_307341E8, calling<shattered_ppu_307341e8> },
    { recomp_gl_func_3073384C, calling<shattered_ppu_3073384c> },
    { recomp_gl_func_307347EC, calling<shattered_ppu_307347ec> },
    { recomp_gl_func_308BC77C, calling<shattered_ppu_308bc77c> },
    { recomp_gl_func_308BCE08, calling<shattered_ppu_308bce08> },
    { recomp_gl_func_308BBFE4, calling<shattered_ppu_308bbfe4> },
    { recomp_gl_func_308BC1CC, calling<shattered_ppu_308bc1cc> },
    { recomp_gl_func_308BC29C, calling<shattered_ppu_308bc29c> },
    { recomp_gl_func_30830D4C, calling<shattered_ppu_30830d4c> },
    { recomp_gl_func_308BC594, calling<shattered_ppu_308bc594> },
    { recomp_gl_func_308BC6A4, calling<shattered_ppu_308bc6a4> },
    { recomp_gl_func_3083428C, calling<shattered_ppu_3083428c> },
    { recomp_gl_func_308BBCF0, calling<shattered_ppu_308bbcf0> },
    { recomp_gl_func_308BBD64, calling<shattered_ppu_308bbd64> },
    { recomp_gl_func_30732114, calling<harness_30732114> },
    { recomp_gl_func_3073250C, calling<harness_3073250c> },
    { recomp_gl_func_307327B8, calling<harness_307327b8> },
    { recomp_gl_func_3073263C, calling<harness_3073263c> },
    { recomp_gl_func_30732740, calling<harness_30732740> },
    { recomp_gl_func_30732294, calling<harness_30732294> },
    { recomp_gl_func_3073254C, calling<harness_3073254c> },
    { recomp_gl_func_307327C8, calling<harness_307327c8> },
    { recomp_gl_func_30732848, calling<harness_30732848> },
    { recomp_gl_func_30732AB4, calling<harness_30732ab4> },
    { recomp_gl_func_30732C94, calling<harness_30732c94> },
    { recomp_gl_func_30732D98, calling<harness_30732d98> },
    { recomp_gl_func_308BBF88, calling<harness_308bbf88> },
    { recomp_gl_func_30871438, calling<shattered_ppu_30871438> },
    { recomp_gl_func_30874FD0, calling<shattered_ppu_30874fd0> },
    { recomp_gl_func_3087500C, calling<shattered_ppu_3087500c> },
    { recomp_gl_func_30877144, calling<shattered_ppu_30877144> },
    { recomp_gl_func_30877364, calling<shattered_ppu_30877364> },
    { recomp_gl_func_30877908, calling<shattered_ppu_30877908> },
    { recomp_gl_func_30878130, calling<shattered_ppu_30878130> },
    { recomp_gl_func_30876854, calling<shattered_ppu_30876854> },
    { recomp_gl_func_30876A98, calling<shattered_ppu_30876a98> },
    { recomp_gl_func_308764A8, calling<shattered_ppu_308764a8> },
    { recomp_gl_func_30876C5C, calling<shattered_ppu_30876c5c> },
    { recomp_gl_func_30877C00, calling<shattered_ppu_30877c00> },
    { recomp_gl_func_30878394, calling<shattered_ppu_30878394> },
    { recomp_gl_func_30878D90, calling<shattered_ppu_30878d90> },
    { recomp_gl_func_308793D8, calling<shattered_ppu_308793d8> },
    { recomp_gl_func_3089A144, calling<shattered_ppu_3089a144> },
    { recomp_gl_func_3089A1BC, calling<shattered_ppu_3089a1bc> },
    { recomp_gl_func_3089EB58, calling<shattered_ppu_3089eb58> },
    { recomp_gl_func_3089F674, calling<shattered_ppu_3089f674> },
    { recomp_gl_func_308FC568, calling<shattered_ppu_308fc568> },
    { recomp_gl_func_3087DE98, calling<shattered_ppu_3087de98> },
    { recomp_gl_func_3087E378, calling<shattered_ppu_3087e378> },
    { recomp_gl_func_3087D2C0, calling<shattered_ppu_3087d2c0> },
    { recomp_gl_func_3087DC5C, calling<shattered_ppu_3087dc5c> },
    { recomp_gl_func_3087E1D0, calling<shattered_ppu_3087e1d0> },
    { recomp_gl_func_3088C6EC, calling<shattered_ppu_3088c6ec> },
    { recomp_gl_func_30754320, calling<shattered_ppu_30754320> },
    { recomp_gl_func_30754CAC, calling<shattered_ppu_30754cac> },
    { recomp_gl_func_30753154, calling<shattered_ppu_30753154> },
    { recomp_gl_func_30844414, calling<shattered_ppu_30844414> },
    { recomp_gl_func_30753A00, calling<shattered_ppu_30753a00> },
    { recomp_gl_func_30844890, calling<shattered_ppu_30844890> },
    { recomp_gl_func_3087D8E8, calling<shattered_ppu_3087e378> },   /* the copy nobody calls */
    { recomp_func_00094768,  shattered_ppu_00094768 },
    { recomp_func_000947E0,  shattered_ppu_000947e0 },
    { recomp_func_00073218,  calling<shattered_ppu_00073218> },
    { recomp_func_000738B8,  shattered_ppu_000738b8 },
    { recomp_func_00073848,  shattered_ppu_00073848 },
    { recomp_func_000720C0,  shattered_ppu_000720c0 },
    { recomp_func_00081AA4,  shattered_ppu_00081aa4 },
    { recomp_func_00071F50,  shattered_ppu_00071f50 },
    { recomp_func_0007E868,  shattered_ppu_0007e868 },
    { recomp_func_0008A7C0,  shattered_ppu_0008a7c0 },
    { recomp_func_003E5130,  shattered_ppu_003e5130 },
    { recomp_func_0007CD98,  shattered_ppu_0007cd98 },
    { recomp_func_0007CF10,  shattered_ppu_0007cf10 },
    { recomp_func_0007ECC8,  shattered_ppu_0007ecc8 },
    { recomp_func_0007D238,  shattered_ppu_0007d238 },
    { recomp_func_0007D2D0,  calling<shattered_ppu_0007d2d0> },
    { recomp_func_0007D3C0,  shattered_ppu_0007d3c0 },
    { recomp_func_0007D470,  shattered_ppu_0007d470 },
    { recomp_func_0007D500,  shattered_ppu_0007d500 },
    { recomp_func_00077768,  calling<shattered_ppu_00077768> },
    { recomp_func_0008AAD8,  calling<shattered_ppu_0008aad8> },
    { recomp_func_003E519C,  shattered_ppu_003e519c },
    { recomp_func_0007E4D8,  shattered_ppu_0007e4d8 },
    { recomp_func_0007E3B8,  shattered_ppu_0007e3b8 },
    { recomp_func_0006F5D0,  shattered_ppu_0006f5d0 },
    { recomp_func_0006F4B4,  shattered_ppu_0006f4b4 },
    { recomp_func_0006F388,  shattered_ppu_0006f388 },
    { recomp_func_000709E0,  shattered_ppu_000709e0 },
    { recomp_func_00070968,  shattered_ppu_00070968 },
    { recomp_func_00087A04,  shattered_ppu_00087a04 },
    { recomp_func_00089C94,  shattered_ppu_00089c94 },
    { recomp_func_00089CB4,  shattered_ppu_00089cb4 },
    { recomp_func_00089CD4,  shattered_ppu_00089cd4 },
    { recomp_func_00089CF4,  shattered_ppu_00089cf4 },
    { recomp_func_00089D14,  shattered_ppu_00089d14 },
    { recomp_func_00089D34,  shattered_ppu_00089d34 },
    { recomp_func_00089E8C,  shattered_ppu_00089e8c },
    { recomp_func_00096444,  shattered_ppu_00096444 },
    { recomp_func_0008A02C,  shattered_ppu_0008a02c },
    { recomp_func_00090868,  shattered_ppu_00090868 },
    { recomp_func_0008DF60,  shattered_ppu_0008df60 },
    { recomp_func_005036BC,  shattered_ppu_005036bc },
    { recomp_func_00503808,  shattered_ppu_00503808 },
    { recomp_func_0050A160,  shattered_ppu_0050a160 },
    { recomp_func_00510644,  shattered_ppu_00510644 },
    { recomp_func_00090380,  calling<shattered_ppu_00090380> },
    { recomp_func_00090010,  calling_system<shattered_ppu_00090010> },
    { recomp_func_00090194,  calling_system<shattered_ppu_00090194> },
    { recomp_func_00090314,  calling<shattered_ppu_00090314> },
    { recomp_func_00090358,  calling<shattered_ppu_00090358> },
    { recomp_func_00095CF0,  calling<shattered_ppu_00095cf0> },
    { recomp_func_004FBA78,  calling<shattered_ppu_004fba78> },
    { recomp_func_004FBC60,  calling<shattered_ppu_004fbc60> },
    { recomp_func_004FDA6C,  calling_system<shattered_ppu_004fda6c> },
    { recomp_func_004FBF40,  calling_system<shattered_ppu_004fbf40> },
    { recomp_gl_func_3050E1B4, shattered_ppu_3050e1b4 },
    { recomp_gl_func_304DAD04, shattered_ppu_304dad04 },
    { recomp_gl_func_307CD558, shattered_ppu_307cd558 },
    { recomp_gl_func_304DAD34, shattered_ppu_304dad34 },
    { recomp_gl_func_307CCF04, shattered_ppu_307ccf04 },
    { recomp_gl_func_307CCEC8, shattered_ppu_307ccec8 },
    { recomp_gl_func_3084CAF8, shattered_ppu_3084caf8 },
    { recomp_gl_func_3084CAD4, shattered_ppu_3084cad4 },
    { recomp_gl_func_3084CD18, shattered_ppu_3084cd18 },
    { recomp_gl_func_3084DAC8, shattered_ppu_3084dac8 },
    { recomp_gl_func_3084D350, shattered_ppu_3084d350 },
    { recomp_gl_func_30787458, shattered_ppu_30787458 },
    { recomp_gl_func_30787450, shattered_ppu_30787450 },
    { recomp_gl_func_307874E0, shattered_ppu_307874e0 },
    { recomp_gl_func_307CF3C8, calling<shattered_ppu_307cf3c8> },
    { recomp_gl_func_307CD3F0, calling<shattered_ppu_307cd3f0> },
    { recomp_gl_func_304E8268, calling<shattered_ppu_304e8268> },
    { recomp_gl_func_304DAEE4, calling<shattered_ppu_304daee4> },
    { recomp_gl_func_304679A0, calling<shattered_ppu_304679a0> },
    { recomp_gl_func_304678B4, calling<shattered_ppu_304678b4> },
    { recomp_gl_func_30466F08, calling<shattered_ppu_30466f08> },
    { recomp_gl_func_30466F74, calling<shattered_ppu_30466f74> },
    { recomp_gl_func_30466FDC, calling<shattered_ppu_30466fdc> },
    { recomp_gl_func_30467044, calling<shattered_ppu_30467044> },
    { recomp_gl_func_30467294, calling<shattered_ppu_30467294> },
    { recomp_gl_func_30463DB0, calling<shattered_ppu_30463db0> },
    { recomp_gl_func_30464284, calling<shattered_ppu_30464284> },
    { recomp_gl_func_304651E8, calling<shattered_ppu_304651e8> },
    { recomp_gl_func_3046455C, calling<shattered_ppu_3046455c> },
    { recomp_gl_func_3084CB28, calling<shattered_ppu_3084cb28> },
    { recomp_gl_func_3084DDCC, calling<shattered_ppu_3084ddcc> },
    { recomp_gl_func_3084D370, calling<shattered_ppu_3084d370> },
    { recomp_gl_func_306B20C0, calling<shattered_ppu_306b20c0> },
    { recomp_gl_func_3018C620, calling<shattered_ppu_3018c620> },
    { recomp_gl_func_30244F50, calling<shattered_ppu_30244f50> },
    { recomp_gl_func_30244B70, calling<shattered_ppu_30244b70> },
    { recomp_gl_func_3024ADD4, calling<shattered_ppu_3024add4> },
    { recomp_gl_func_309569F0, calling<shattered_ppu_309569f0> },
    { recomp_gl_func_30207618, calling<shattered_ppu_30207618> },
    { recomp_gl_func_304F8364, calling<shattered_ppu_304f8364> },
    { recomp_gl_func_307873F4, calling<shattered_ppu_307873f4> },
    { recomp_gl_func_307872C4, calling<shattered_ppu_307872c4> },
};
/* Runs one version, and the tail call it may end with. */
void harness_enter(unsigned function, ppu_context* ctx, int rust)
{
    running_rust = rust;
    if (rust) {
        const ShatteredGuestMemory memory = shattered::guest_memory();
        kFunctions[function].rust(ctx, &memory);
    } else {
        kFunctions[function].recompiled(ctx);
    }
    shattered::finish_tail_calls(ctx);
}
uint64_t harness_call(unsigned function, ppu_context* ctx, int rust, uint64_t* calls)
{
    trace = 0; slow_calls = 0;
    harness_enter(function, ctx, rust);
    *calls = slow_calls;
    return trace;
}
/* The same with an engine, and with God Mode on or off for the hooked handler.
 * Returns where all stores went that used the accessors, and how many. */
const uint64_t* harness_call_with_engine(unsigned function, ppu_context* ctx, int rust, void (*with)(ppu_context*, uint32_t), int god, uint64_t* stores)
{
    engine = with; cheats::god = god;
    stores_made = 0; recording = true; originals = 0;
    harness_enter(function, ctx, rust);
    recording = false; engine = nullptr;
    *stores = stores_made;
    return stored;
}
/* How often Rust's version used the original of a function, in the last of these. */
uint64_t harness_originals(void) { return originals; }
}
