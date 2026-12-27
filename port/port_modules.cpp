/* Title-specific glue: hosts the statically recompiled GameLogic module and
 * answers the handful of firmware calls the shared runtime does not have. */
#include "ppu_recomp.h"
#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>
#ifdef _WIN32
#include <algorithm>
#include <chrono>
#include <thread>
#else
#include <unistd.h>
#endif

extern "C" {
extern uint8_t* vm_base;
void ppu_register_function(uint64_t addr, void (*fn)(ppu_context*));
void ps3_hle_register_ctx(uint32_t nid, const char* name, void (*fn)(ppu_context*));
void ps3_hle_register(uint32_t nid, const char* name, void* handler);
int32_t cellSpursAddUrgentCommand(uint64_t jc_ea, uint64_t cmd);
int cellSpurs_jobchain_settle(uint32_t jc_ea, int max_ms);
uint64_t ppu_guest_call(uint32_t, uint64_t, uint64_t, uint64_t, uint64_t,
                        uint64_t, uint64_t, uint64_t, uint64_t);
}


namespace {
constexpr uint32_t kBase     = 0x30000000u;
constexpr uint32_t kStartOpd = 0x30A5B3C4u;
constexpr uint32_t kStopOpd  = 0x30A5B3BCu;
constexpr uint32_t kMemSize  = 0x00AB9AACu;   /* file image + bss */
constexpr uint32_t kModuleId = 0x23000001u;
constexpr uint32_t kErrUnknownModule = 0x8001112Eu;
constexpr uint32_t kErrNoEntry       = 0x80010006u;

struct Link { uint32_t nid, slot, opd; };
const Link kLinks[] = {
#include <gamelogic_links.inc>
};

std::vector<uint8_t> g_image;

uint32_t rd32(uint32_t a) { uint32_t v; memcpy(&v, vm_base + a, 4); return __builtin_bswap32(v); }
void     wr32(uint32_t a, uint32_t v) { v = __builtin_bswap32(v); memcpy(vm_base + a, &v, 4); }
uint32_t arg(const ppu_context* c, int n) { return (uint32_t)c->gpr[3 + n]; }
void     ret(ppu_context* c, uint32_t v) { c->gpr[3] = (uint64_t)(int64_t)(int32_t)v; }

/* A fresh image each time, as the console gives a module on every load. */
void place_image()
{
    memset(vm_base + kBase, 0, kMemSize);
    memcpy(vm_base + kBase, g_image.data(), g_image.size());
    for (const Link& l : kLinks) wr32(l.slot, l.opd);
}

void prx_load(ppu_context* c)
{
    const char* path = (const char*)vm_base + arg(c, 0);
    const bool ours = strstr(path, "GameLogic") != nullptr;
    fprintf(stderr, "[port] load module '%s' -> %s\n", path, ours ? "recompiled" : "unknown");
    if (!ours || g_image.empty()) { ret(c, kErrUnknownModule); return; }
    place_image();
    ret(c, kModuleId);
}

/* (id, args, argp, int* modres, flags, opt) */
void prx_start(ppu_context* c)
{
    if (arg(c, 0) != kModuleId) { ret(c, kErrUnknownModule); return; }
    const uint32_t res = arg(c, 3);
    const uint32_t r = (uint32_t)ppu_guest_call(kStartOpd, arg(c, 1), arg(c, 2), 0, 0, 0, 0, 0, 0);
    fprintf(stderr, "[port] GameLogic start -> 0x%08X\n", r);
    if (res) wr32(res, r);
    ret(c, 0);
}

/* The game's job queue (func_0044745C, object in r31) starts a frame by zeroing
 * its count of finished lists (+0x34) and restarting its job chain (+0x10). The
 * old list's last job, right behind the one the game waits for, still adds one
 * to that count. A worker thread that is late there added it to the new frame:
 * the queue then handed over a list too early, its guard notify was spent on
 * the old list or refused, and the game waited for the new one for ever. So let
 * the worker finish the old list, then zero the count again. */
void add_urgent(ppu_context* c)
{
    const uint32_t jc = arg(c, 0), queue = (uint32_t)c->gpr[31];
    if ((uint32_t)c->lr == 0x004475DCu && (c->gpr[4] & 7) == 1 && rd32(queue + 0x10) == jc) {
        if (!cellSpurs_jobchain_settle(jc, 100))
            fprintf(stderr, "[port] job chain %08X still busy at its restart\n", jc);
        static unsigned late = 0;
        if (rd32(queue + 0x34) && (late++ < 4 || (late & 1023) == 0))
            fprintf(stderr, "[port] job chain %08X: late list end kept out of the new frame (#%u)\n", jc, late);
        vm_write32(queue + 0x34, 0);
    }
    ret(c, (uint32_t)cellSpursAddUrgentCommand(c->gpr[3], c->gpr[4]));
}

/* The game copies its packages to /dev_hdd1/cache. func_0041B334 opens such a copy
 * and gives it the original's header (func_0041E514): size and "compressed" flag
 * first, block tables and inflate state after them. The streaming thread asks the
 * same object for its size (func_0041DBDC) as soon as it exists. In that gap it
 * reads the header itself, through tables that are not there, takes the file for an
 * uncompressed one of 32 KB, and the package never loads: "Loading" for ever, about
 * one start in 150. So whoever asks for a copy waits until its opener is done. */
std::atomic<int> g_openers{0};
thread_local bool t_opener = false;

bool package_ready(uint32_t o)
{
    if (!rd32(o + 0x10C)) return false;                                      /* size */
    if (!vm_base[o + 0x110]) return true;                                    /* not compressed */
    return rd32(o + 0x13C) && rd32(o + 0x140) && rd32(o + 0x16C);            /* tables, inflate state */
}

/* Sleeps for 50 us and returns the microseconds to count for it. Windows rounds
 * such a short sleep up to a millisecond or more, so there it is measured. */
int nap()
{
#ifdef _WIN32
    const auto t = std::chrono::steady_clock::now();
    std::this_thread::sleep_for(std::chrono::microseconds(50));
    return std::max(50, (int)std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - t).count());
#else
    usleep(50);
    return 50;
#endif
}

void wait_for_opener(uint32_t o)
{
    if (t_opener || package_ready(o) || strncmp((const char*)vm_base + o + 4, "/dev_hdd1/cache/", 16)) return;
    int us = 0;
    for (; g_openers.load(std::memory_order_acquire) && us < 500000; ) us += nap();
    static std::atomic<unsigned> n{0};
    if (us && (us >= 500000 || n++ < 4))
        fprintf(stderr, "[port] package copy %s: waited %d us for its opener%s\n",
                (const char*)vm_base + o + 4, us, us >= 500000 ? ", gave up" : "");
}

void package_open_cached(ppu_context* c)
{
    const bool outer = t_opener;
    t_opener = true; g_openers.fetch_add(1, std::memory_order_acq_rel);
    func_0041B334(c);
    g_openers.fetch_sub(1, std::memory_order_acq_rel); t_opener = outer;
}
void package_size(ppu_context* c)  { wait_for_opener(arg(c, 0)); func_0041DBDC(c); }
void package_block(ppu_context* c) { wait_for_opener(arg(c, 0)); func_0041DEA4(c); }

void ok(ppu_context* c)       { ret(c, 0); }
void no_store(ppu_context* c) { ret(c, kErrNoEntry); }
}  // namespace

extern "C" int g_spurs_joblist_parallel;            /* cellSpurs.c */
extern "C" int g_spurs_jobchain_broadcast_events;   /* cellSpurs.c */
extern "C" int g_spurs_job_keep_ls;                 /* spurs_job.c */
#ifdef __APPLE__
extern "C" int g_pad_keys_wasd;                     /* cellPad.c, its Apple keyboard code */
#endif
extern "C" int g_gcm_fifo_watch;                    /* cellGcmSys.c */
extern "C" int g_gcm_title_owns_ring;               /* cellGcmSys.c */
extern "C" uint32_t g_spu_dma_ro_end;               /* spurs_job.c */
void port_register_gamelogic();   /* gamelogic_table.cpp */

extern "C" void ps3_load_prx_modules(void)
{
    const char* path = getenv("PORT_GAMELOGIC");
    FILE* f = path ? fopen(path, "rb") : nullptr;
    if (!f) { fprintf(stderr, "[port] GameLogic image not found (PORT_GAMELOGIC)\n"); exit(2); }
    fseek(f, 0, SEEK_END); g_image.resize((size_t)ftell(f)); rewind(f);
    const size_t got = fread(g_image.data(), 1, g_image.size(), f); fclose(f);
    if (got != g_image.size() || got > kMemSize) { fprintf(stderr, "[port] bad GameLogic image\n"); exit(2); }
    place_image();
    /* The game's jobs name the port they signal. Its "CB Async Alloc" threads
     * allocate a 256 KB command buffer for every event they receive. */
    g_spurs_jobchain_broadcast_events = 0;
    /* The draw lists: up to 1000 jobs each, on the three SPUs the game allows. */
    g_spurs_joblist_parallel = getenv("PORT_SERIAL_JOBS") ? 0 : 1;
    g_gcm_fifo_watch = getenv("PORT_NOWATCH") ? 0 : 1;
    g_gcm_title_owns_ring = 1;   /* two buffers swapped every frame, recycled by the title */
    g_spurs_job_keep_ls = getenv("PORT_KEEPLS") ? 1 : 0;
#ifdef __APPLE__
    g_pad_keys_wasd = 1;
#endif
    g_spu_dma_ro_end = 0x5C5EB0;   /* end of EBOOT code */
    port_register_gamelogic();

    ps3_hle_register_ctx(0x26090058u, "sys_prx_load_module", prx_load);
    ps3_hle_register_ctx(0x9F18429Du, "sys_prx_start_module", prx_start);
    ps3_hle_register_ctx(0x42B23552u, "sys_prx_register_library", ok);
    ps3_hle_register_ctx(0x45FE2FCEu, "_sys_spu_printf_initialize", ok);
    ps3_hle_register_ctx(0xDD3B27ACu, "_sys_spu_printf_finalize", ok);
    ps3_hle_register_ctx(0xE0DA8EFDu, "sys_spu_image_close", ok);
    ps3_hle_register_ctx(0xEEF51BE0u, "sceNpCommerce2ExecuteStoreBrowse", no_store);
    ps3_hle_register_ctx(0xE7FA820Bu, "cellSaveDataEnableOverlay", ok);
    ps3_hle_register_ctx(0x17001000u, "cellSpursAddUrgentCommand", add_urgent);
    if (!getenv("PORT_NO_OPENER_WAIT")) {   /* called through the file objects' tables */
        ppu_register_function(0x0041B334u, package_open_cached);
        ppu_register_function(0x0041DBDCu, package_size);
        ppu_register_function(0x0041DEA4u, package_block);
    }
    (void)rd32; (void)kStopOpd;
}
