/* shattered_ppu_bridge.hpp -- joins the Rust ABI to the recompiler's runtime.
 * Include the generated ppu_recomp.h first. Used by the port and by the
 * differential tests, so the tests cover the code the game runs. */
#pragma once
#include "shattered_rust.h"
#include <cstddef>

/* The same numbers are asserted in rust/shattered_core/src/guest.rs. */
static_assert(sizeof(ppu_context) == 1104 && offsetof(ppu_context, fpr) == 256 &&
              offsetof(ppu_context, vr) == 512 && offsetof(ppu_context, cr) == 1024 &&
              offsetof(ppu_context, ctr) == 1040 && offsetof(ppu_context, xer) == 1048 &&
              offsetof(ppu_context, cia) == 1064 && offsetof(ppu_context, vrsave) == 1100,
              "ppu_context changed: update PpuContext in guest.rs too");

extern "C" uint64_t ppu_timebase_now(void);
extern "C" void ps3_indirect_call(ppu_context* ctx);
extern "C" PPU_THREAD_LOCAL void (*g_trampoline_fn)(void*);   /* a tail call that is still to be made */
/* What Rust calls in GameLogic.sprx (the names are C++ in the recompiled code). */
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
void gl_func_30871F2C(ppu_context* ctx);
void gl_func_30873DE8(ppu_context* ctx);
void gl_func_308788C8(ppu_context* ctx);
void gl_func_3077B24C(ppu_context* ctx);
void gl_func_3089E9C0(ppu_context* ctx);
void gl_func_3089ED3C(ppu_context* ctx);
void gl_func_309FA884(ppu_context* ctx);
void gl_func_3088BF08(ppu_context* ctx);
void gl_func_3088B16C(ppu_context* ctx);
void gl_func_30899440(ppu_context* ctx);
void gl_func_30899498(ppu_context* ctx);
void gl_func_30899410(ppu_context* ctx);
void gl_func_30899B60(ppu_context* ctx);
void gl_func_308993D8(ppu_context* ctx);
void gl_func_3089946C(ppu_context* ctx);
void gl_func_30729A24(ppu_context* ctx);
void gl_func_3072D71C(ppu_context* ctx);
void gl_func_3072D7D0(ppu_context* ctx);
void gl_func_30834E7C(ppu_context* ctx);
void gl_func_30776248(ppu_context* ctx);
void gl_func_30777638(ppu_context* ctx);
void gl_func_30789098(ppu_context* ctx);
void gl_func_30787904(ppu_context* ctx);
void gl_func_30788624(ppu_context* ctx);
void gl_func_30788174(ppu_context* ctx);
void gl_func_3078887C(ppu_context* ctx);
/* For fights: progress, damage, clocks, emitters and what looks at a hit. */
void gl_func_308F5174(ppu_context* ctx);
void gl_func_3083E9B4(ppu_context* ctx);
void gl_func_304EF0D0(ppu_context* ctx);
void gl_func_304DAB2C(ppu_context* ctx);
void gl_func_3072D4D0(ppu_context* ctx);
void gl_func_308381D8(ppu_context* ctx);
void gl_func_30721BA0(ppu_context* ctx);
void gl_func_3053DF94(ppu_context* ctx);
void gl_func_3076D0A4(ppu_context* ctx);
void gl_func_3076B488(ppu_context* ctx);
void gl_func_30121B48(ppu_context* ctx);
/* And in the EBOOT, for the audio: turning the speakers, powf, and the sine. */
void func_00072C58(ppu_context* ctx);
void func_004AB630(ppu_context* ctx);
void func_004B0AA0(ppu_context* ctx);
/* What AudioMgr calls: itself, the C library, MultiStream, and imports from 005ACFD8 on. */
void func_0006F150(ppu_context* ctx);
void func_00090194(ppu_context* ctx);
void func_00092860(ppu_context* ctx);
void func_002B4C80(ppu_context* ctx);
void func_002B7B18(ppu_context* ctx);
void func_002B7B40(ppu_context* ctx);
void func_004BA4AC(ppu_context* ctx);
void func_004BC040(ppu_context* ctx);
void func_004D5640(ppu_context* ctx);
void func_004D5F10(ppu_context* ctx);
void func_004DECCC(ppu_context* ctx);
void func_004FAA1C(ppu_context* ctx);
void func_004FB3B4(ppu_context* ctx);
void func_004FB4C0(ppu_context* ctx);
void func_004FBA78(ppu_context* ctx);
void func_004FBC60(ppu_context* ctx);
void func_004FBF40(ppu_context* ctx);
void func_004FC28C(ppu_context* ctx);
void func_004FD6F8(ppu_context* ctx);
void func_004FDA6C(ppu_context* ctx);
void func_004FE2B8(ppu_context* ctx);
void func_005004A0(ppu_context* ctx);
void func_00500960(ppu_context* ctx);
void func_00501040(ppu_context* ctx);
void func_0050142C(ppu_context* ctx);
void func_00502310(ppu_context* ctx);
void func_00508794(ppu_context* ctx);
void func_00508A14(ppu_context* ctx);
void func_0050D360(ppu_context* ctx);
void func_0051C9A8(ppu_context* ctx);
void func_0051CC04(ppu_context* ctx);
void func_0051D2A4(ppu_context* ctx);
void func_0051D6C8(ppu_context* ctx);
void func_0051DD0C(ppu_context* ctx);
void func_0051DFE4(ppu_context* ctx);
void func_005ACFD8(ppu_context* ctx);
void func_005ACFF8(ppu_context* ctx);
void func_005AD018(ppu_context* ctx);
void func_005AD038(ppu_context* ctx);
void func_005AD058(ppu_context* ctx);
void func_005AD078(ppu_context* ctx);
void func_005AD098(ppu_context* ctx);
void func_005AD5F8(ppu_context* ctx);
void func_005AD738(ppu_context* ctx);
void func_005AD7B8(ppu_context* ctx);
/* The originals of functions that Rust replaces, but not for everything. */
extern "C" {
void recomp_gl_func_307355D4(ppu_context* ctx);
void recomp_gl_func_307341E8(ppu_context* ctx);
void recomp_gl_func_3073384C(ppu_context* ctx);
void recomp_gl_func_307347EC(ppu_context* ctx);
}

namespace shattered {
/* The names without parentheses are the runtime's functions, not the macros. */
inline constexpr ShatteredMemoryOps kMemoryOps = {
    vm_read8, vm_read16, vm_read32, vm_read64, vm_write8, vm_write16, vm_write32, vm_write64,
    ppu_stwcx32,
};

inline constexpr ShatteredSystemOps kSystemOps = { ppu_timebase_now, lv2_syscall };
inline constexpr ShatteredStoreGuards kStoreGuards = { &g_barrier_sync_watch, &g_null_sweep_hi, &g_spu_coh_bits };

/* The same as DRAIN_TRAMPOLINE after a call in the recompiled code. */
inline void finish_tail_calls(ppu_context* ctx)
{
    while (auto next = g_trampoline_fn) { g_trampoline_fn = nullptr; next(ctx); }
}
inline void call_indirect(ppu_context* ctx)
{
    ps3_indirect_call(ctx);
    finish_tail_calls(ctx);
}
inline void call_direct(ppu_context* ctx, uint32_t address)
{
    switch (address) {
    case 0x307873F4u: gl_func_307873F4(ctx); break;
    case 0x30829338u: gl_func_30829338(ctx); break;
    case 0x308D3E00u: gl_func_308D3E00(ctx); break;
    case 0x3072CDE4u: gl_func_3072CDE4(ctx); break;
    case 0x30829ACCu: gl_func_30829ACC(ctx); break;
    case 0x30829CB0u: gl_func_30829CB0(ctx); break;
    case 0x3083867Cu: gl_func_3083867C(ctx); break;
    case 0x308387E8u: gl_func_308387E8(ctx); break;
    case 0x3072FA30u: gl_func_3072FA30(ctx); break;
    case 0x30730EECu: gl_func_30730EEC(ctx); break;
    case 0x30730370u: gl_func_30730370(ctx); break;
    case 0x30750204u: gl_func_30750204(ctx); break;
    case 0x307872C4u: gl_func_307872C4(ctx); break;
    case 0x308F6DC0u: gl_func_308F6DC0(ctx); break;
    case 0x308F7008u: gl_func_308F7008(ctx); break;
    case 0x308F63E8u: gl_func_308F63E8(ctx); break;
    case 0x308F70C8u: gl_func_308F70C8(ctx); break;
    case 0x308F4EA8u: gl_func_308F4EA8(ctx); break;
    case 0x308F4FE4u: gl_func_308F4FE4(ctx); break;
    case 0x3072D758u: gl_func_3072D758(ctx); break;
    case 0x3072D810u: gl_func_3072D810(ctx); break;
    case 0x30833F4Cu: gl_func_30833F4C(ctx); break;
    case 0x30871F2Cu: gl_func_30871F2C(ctx); break;
    case 0x30873DE8u: gl_func_30873DE8(ctx); break;
    case 0x308788C8u: gl_func_308788C8(ctx); break;
    case 0x3077B24Cu: gl_func_3077B24C(ctx); break;
    case 0x3089E9C0u: gl_func_3089E9C0(ctx); break;
    case 0x3089ED3Cu: gl_func_3089ED3C(ctx); break;
    case 0x309FA884u: gl_func_309FA884(ctx); break;
    case 0x3088BF08u: gl_func_3088BF08(ctx); break;
    case 0x3088B16Cu: gl_func_3088B16C(ctx); break;
    case 0x30899440u: gl_func_30899440(ctx); break;
    case 0x30899498u: gl_func_30899498(ctx); break;
    case 0x30899410u: gl_func_30899410(ctx); break;
    case 0x30899B60u: gl_func_30899B60(ctx); break;
    case 0x308993D8u: gl_func_308993D8(ctx); break;
    case 0x3089946Cu: gl_func_3089946C(ctx); break;
    case 0x30729A24u: gl_func_30729A24(ctx); break;
    case 0x3072D71Cu: gl_func_3072D71C(ctx); break;
    case 0x3072D7D0u: gl_func_3072D7D0(ctx); break;
    case 0x30834E7Cu: gl_func_30834E7C(ctx); break;
    case 0x308F5174u: gl_func_308F5174(ctx); break;
    case 0x3083E9B4u: gl_func_3083E9B4(ctx); break;
    case 0x304EF0D0u: gl_func_304EF0D0(ctx); break;
    case 0x304DAB2Cu: gl_func_304DAB2C(ctx); break;
    case 0x3072D4D0u: gl_func_3072D4D0(ctx); break;
    case 0x308381D8u: gl_func_308381D8(ctx); break;
    case 0x30721BA0u: gl_func_30721BA0(ctx); break;
    case 0x3053DF94u: gl_func_3053DF94(ctx); break;
    case 0x3076D0A4u: gl_func_3076D0A4(ctx); break;
    case 0x3076B488u: gl_func_3076B488(ctx); break;
    case 0x30121B48u: gl_func_30121B48(ctx); break;
    case 0x30776248u: gl_func_30776248(ctx); break;
    case 0x30777638u: gl_func_30777638(ctx); break;
    case 0x30789098u: gl_func_30789098(ctx); break;
    case 0x30787904u: gl_func_30787904(ctx); break;
    case 0x30788624u: gl_func_30788624(ctx); break;
    case 0x30788174u: gl_func_30788174(ctx); break;
    case 0x3078887Cu: gl_func_3078887C(ctx); break;
    case 0x00072C58u: func_00072C58(ctx); break;
    case 0x004AB630u: func_004AB630(ctx); break;
    case 0x004B0AA0u: func_004B0AA0(ctx); break;
    case 0x0006F150u: func_0006F150(ctx); break;
    case 0x00090194u: func_00090194(ctx); break;
    case 0x00092860u: func_00092860(ctx); break;
    case 0x002B4C80u: func_002B4C80(ctx); break;
    case 0x002B7B18u: func_002B7B18(ctx); break;
    case 0x002B7B40u: func_002B7B40(ctx); break;
    case 0x004BA4ACu: func_004BA4AC(ctx); break;
    case 0x004BC040u: func_004BC040(ctx); break;
    case 0x004D5640u: func_004D5640(ctx); break;
    case 0x004D5F10u: func_004D5F10(ctx); break;
    case 0x004DECCCu: func_004DECCC(ctx); break;
    case 0x004FAA1Cu: func_004FAA1C(ctx); break;
    case 0x004FB3B4u: func_004FB3B4(ctx); break;
    case 0x004FB4C0u: func_004FB4C0(ctx); break;
    case 0x004FBA78u: func_004FBA78(ctx); break;
    case 0x004FBC60u: func_004FBC60(ctx); break;
    case 0x004FBF40u: func_004FBF40(ctx); break;
    case 0x004FC28Cu: func_004FC28C(ctx); break;
    case 0x004FD6F8u: func_004FD6F8(ctx); break;
    case 0x004FDA6Cu: func_004FDA6C(ctx); break;
    case 0x004FE2B8u: func_004FE2B8(ctx); break;
    case 0x005004A0u: func_005004A0(ctx); break;
    case 0x00500960u: func_00500960(ctx); break;
    case 0x00501040u: func_00501040(ctx); break;
    case 0x0050142Cu: func_0050142C(ctx); break;
    case 0x00502310u: func_00502310(ctx); break;
    case 0x00508794u: func_00508794(ctx); break;
    case 0x00508A14u: func_00508A14(ctx); break;
    case 0x0050D360u: func_0050D360(ctx); break;
    case 0x0051C9A8u: func_0051C9A8(ctx); break;
    case 0x0051CC04u: func_0051CC04(ctx); break;
    case 0x0051D2A4u: func_0051D2A4(ctx); break;
    case 0x0051D6C8u: func_0051D6C8(ctx); break;
    case 0x0051DD0Cu: func_0051DD0C(ctx); break;
    case 0x0051DFE4u: func_0051DFE4(ctx); break;
    case 0x005ACFD8u: func_005ACFD8(ctx); break;
    case 0x005ACFF8u: func_005ACFF8(ctx); break;
    case 0x005AD018u: func_005AD018(ctx); break;
    case 0x005AD038u: func_005AD038(ctx); break;
    case 0x005AD058u: func_005AD058(ctx); break;
    case 0x005AD078u: func_005AD078(ctx); break;
    case 0x005AD098u: func_005AD098(ctx); break;
    case 0x005AD5F8u: func_005AD5F8(ctx); break;
    case 0x005AD738u: func_005AD738(ctx); break;
    case 0x005AD7B8u: func_005AD7B8(ctx); break;
    default: ctx->ctr = address; ps3_indirect_call(ctx); break;   /* no symbol here: by address */
    }
    finish_tail_calls(ctx);
}
inline void call_original(ppu_context* ctx, uint32_t address)
{
    switch (address) {
    case 0x307355D4u: recomp_gl_func_307355D4(ctx); break;
    case 0x307341E8u: recomp_gl_func_307341E8(ctx); break;
    case 0x3073384Cu: recomp_gl_func_3073384C(ctx); break;
    case 0x307347ECu: recomp_gl_func_307347EC(ctx); break;
    }
    finish_tail_calls(ctx);
}
inline constexpr ShatteredCallOps kCallOps = { call_indirect, call_direct, call_original };

/* The direct ranges are the ones recompiled loads and stores use (ppu_mm_take),
 * and so are the guards (vm_mm_st_ok). */
inline ShatteredGuestMemory guest_memory()
{
    const ppu_mm m = ppu_mm_take();
    return { m.vb, m.ld_span, m.st_span, m.poll, m.put, &kMemoryOps, kStoreGuards };
}
}
