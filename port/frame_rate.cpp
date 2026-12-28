/* frame_rate.cpp -- the game's own frame rate: 30 (original) / 60 / 120 / uncapped.
 *
 * What the game does (EBOOT, checked by disassembly):
 *   - Its vblank handler (0x24C718) adds one to a counter at 0x7071E4. At the end
 *     of every frame, func_0024A7A4 waits until that counter is 2 or more, waits
 *     for the previous flip, zeroes the counter and queues the new flip. Two
 *     vblanks of 1/60 s: 30 fps. Nothing else reads the counter.
 *   - Game time is MEASURED, not counted: func_00474FF0 turns the timebase ticks
 *     since its last call into seconds (kept raw at app+0x2D0), sleeps if that is
 *     under 1/120 s, and hands max(1/120, min(0.1, dt)) to the whole frame. So the
 *     engine runs at any rate below 120 with the right step; from there on its
 *     floor (a float at 0x474FE4) has to come down, or the game would run fast.
 *
 * So for a rate other than 30 the handler stops counting, and the counter is set
 * to 2 here when the next frame is due: at once (uncapped), or one period after
 * the frame before. The check runs on guest threads, from ppu_gcm_pump, which the
 * game's own wait loop reaches through its sys_timer_usleep(30).
 *
 * Also here: the measurements (PORT_FPS_LOG), and a file to switch the rate while
 * running (PORT_FPS_FILE), both for tests. */
#include "ppu_recomp.h"
#include "port_extension.h"
#include <atomic>
#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <thread>
#include <vector>
#if defined(__APPLE__)
#include <mach/mach.h>   /* CPU time per thread, see thread_cpu */
#endif
#if defined(__APPLE__) || defined(__linux__)
#include <pthread.h>     /* pthread_setname_np */
#endif

extern "C" {
extern uint8_t* vm_base;
void cellGcm_debug_flip_state(char* buf, int n);
extern volatile unsigned long long g_gcm_flip_period_ns;   /* cellGcmSys.c */
extern void (*g_gcm_pump_hook)(void);
extern void (*g_gcm_flip_hook)(void);
#if defined(__APPLE__)
extern volatile int g_rsx_frame_gen_want;                  /* rsx_frame_gen.h */
extern volatile int g_rsx_metal_display_sync;              /* rsx_metal_backend.m */
extern unsigned long long g_rsx_stat_gpu_wait_ns, g_rsx_stat_gpu_exec_ns, g_rsx_stat_commits;
#endif
extern unsigned long long g_rsx_draw_total;                /* rsx_draw_engine.c */
extern unsigned long long g_port_stat_ns[4];               /* main.cpp: the picture thread's idle, walk, present */
void ppu_register_function(uint64_t addr, void (*fn)(ppu_context*));

/* 30, 60, 120, or 0 for uncapped. */
volatile int g_port_fps = 30;
void port_set_fps(int fps);
int  port_get_fps(void) { return g_port_fps; }
/* Completed guest flips so far, and the measured rate over the last second. */
unsigned long long port_real_frames(void);
double port_real_fps(void);
}

#if !defined(__APPLE__)
/* Only the Metal backend has these. No other one reads the two switches or counts anything, so the
 * GPU figures in the log stay 0. Static: a backend that brings its own later does not collide. */
static volatile int g_rsx_frame_gen_want = 0, g_rsx_metal_display_sync = 1;
static const unsigned long long g_rsx_stat_gpu_wait_ns = 0, g_rsx_stat_gpu_exec_ns = 0, g_rsx_stat_commits = 0;
#endif
#if defined(PORT_SDL2)
extern "C" void rsx_vulkan_backend_set_display_sync(int on);
#endif

namespace {
constexpr uint32_t kVblankCount   = 0x007071E4u;
constexpr uint32_t kVblankHandler = 0x0024C718u;
constexpr uint32_t kApp           = 0x0073EC80u;
constexpr uint32_t kRawDt         = kApp + 0x2D0u;
constexpr uint32_t kFrameNo       = kApp + 0x2D4u;
constexpr uint32_t kMinDt         = 0x00474FE4u;   /* float 1/120 */
constexpr float    kMinDtOrig     = 1.0f / 120.0f;
constexpr float    kMinDtLow      = 1.0f / 1000.0f;

uint64_t now_ns()
{
    return (uint64_t)std::chrono::duration_cast<std::chrono::nanoseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
}
uint32_t rd32(uint32_t a) { uint32_t v; memcpy(&v, vm_base + a, 4); return __builtin_bswap32(v); }
float rdf(uint32_t a) { uint32_t v = rd32(a); float f; memcpy(&f, &v, 4); return f; }
void wrf(uint32_t a, float f) { uint32_t v; memcpy(&v, &f, 4); v = __builtin_bswap32(v); memcpy(vm_base + a, &v, 4); }
std::atomic<uint32_t>* guest_word(uint32_t a) { return reinterpret_cast<std::atomic<uint32_t>*>(vm_base + a); }

std::atomic<uint64_t> g_sched{0};          /* when the last frame was let through */
std::atomic<bool>     g_started{false};    /* the game has registered its vblank handler */

/* The game's vblank handler. At 30 it is the original; otherwise the gate below
 * decides, and the handler must not open it early. */
void vblank_handler(ppu_context* c)
{
    g_started.store(true, std::memory_order_relaxed);
    if (g_port_fps == 30) func_0024C718(c);
}

void gate()
{
    const int fps = g_port_fps;
    if (fps == 30 || !g_started.load(std::memory_order_relaxed)) return;
    auto* cnt = guest_word(kVblankCount);
    if (__builtin_bswap32(cnt->load(std::memory_order_relaxed)) >= 2) return;   /* open, not taken yet */
    const uint64_t now = now_ns();
    uint64_t sched = g_sched.load(std::memory_order_relaxed), next = now;
    if (fps > 0) {
        const uint64_t period = 1000000000ull / (unsigned)fps;
        if (now < sched + period) return;
        /* On time: keep the beat. Late: do not save the lost time up for a burst. */
        next = std::max(sched + period, now > period ? now - period : 0);
    } else if (now < sched + 2000000ull) {
        /* Uncapped still keeps 2 ms between frames (500 a second): below the
         * engine's smallest time step the game sleeps and rounds the step up,
         * and its clock ran 6-8% fast in menus (measured at 400-660 fps). */
        return;
    }
    if (!g_sched.compare_exchange_strong(sched, next, std::memory_order_relaxed)) return;
    cnt->store(__builtin_bswap32(2u), std::memory_order_release);
}

/* ---- measurements ------------------------------------------------------- */
constexpr unsigned kRing = 1u << 16;
uint64_t g_flip_ns[kRing];                 /* written by the FIFO thread only */
std::atomic<uint64_t> g_flips{0};
std::atomic<uint32_t> g_seen_frame{0};
std::atomic<uint64_t> g_game_us{0}, g_game_raw_us{0}, g_game_frames{0};

void on_flip()
{
    const uint64_t n = g_flips.load(std::memory_order_relaxed);
    g_flip_ns[n & (kRing - 1)] = now_ns();
    g_flips.store(n + 1, std::memory_order_release);
}

/* The game's clock: every main-loop pass adds the step it was given. */
void game_clock()
{
    const uint32_t f = rd32(kFrameNo);
    uint32_t seen = g_seen_frame.load(std::memory_order_relaxed);
    if (f == seen || !g_seen_frame.compare_exchange_strong(seen, f, std::memory_order_relaxed)) return;
    const float raw = rdf(kRawDt), floor = rdf(kMinDt);
    if (!(raw >= 0.0f) || raw > 100.0f) return;
    const float dt = std::max(floor, std::min(0.1f, raw));
    g_game_us.fetch_add((uint64_t)(dt * 1e6f), std::memory_order_relaxed);
    g_game_raw_us.fetch_add((uint64_t)(raw * 1e6f), std::memory_order_relaxed);
    g_game_frames.fetch_add(1, std::memory_order_relaxed);
}

void pump_hook() { game_clock(); gate(); }

struct ThreadCpu { uint64_t id; uint64_t us; std::string name; };
std::vector<ThreadCpu> thread_cpu()   /* empty where it is not known: anywhere but on Apple */
{
    std::vector<ThreadCpu> out;
#if defined(__APPLE__)
    thread_act_array_t th; mach_msg_type_number_t n = 0;
    if (task_threads(mach_task_self(), &th, &n) != KERN_SUCCESS) return out;
    for (mach_msg_type_number_t i = 0; i < n; i++) {
        thread_identifier_info_data_t id; mach_msg_type_number_t c = THREAD_IDENTIFIER_INFO_COUNT;
        thread_extended_info_data_t ex; mach_msg_type_number_t ce = THREAD_EXTENDED_INFO_COUNT;
        if (thread_info(th[i], THREAD_IDENTIFIER_INFO, (thread_info_t)&id, &c) == KERN_SUCCESS &&
            thread_info(th[i], THREAD_EXTENDED_INFO, (thread_info_t)&ex, &ce) == KERN_SUCCESS)
            out.push_back({id.thread_id, (ex.pth_user_time + ex.pth_system_time) / 1000ull, ex.pth_name});
        mach_port_deallocate(mach_task_self(), th[i]);
    }
    vm_deallocate(mach_task_self(), (vm_address_t)th, n * sizeof(thread_act_t));
#endif
    return out;
}

int   g_log_secs = 0;
FILE* g_log = nullptr;
const char* g_fps_file = nullptr;

/* Names the calling thread, for debuggers and the log. Linux takes 15 characters at most. */
void name_this_thread(const char* name)
{
#if defined(__APPLE__)
    pthread_setname_np(name);
#elif defined(__linux__)
    pthread_setname_np(pthread_self(), name);
#else
    (void)name;
#endif
}

void stats_thread()
{
    name_this_thread("port fps stats");
    uint64_t f0 = g_flips.load(), t0 = now_ns(), g0 = g_game_us.load(), gr0 = g_game_raw_us.load(), gf0 = g_game_frames.load();
    auto cpu0 = thread_cpu();
    uint64_t d0 = g_rsx_draw_total;
    uint64_t s0[7] = {g_port_stat_ns[0], g_port_stat_ns[1], g_port_stat_ns[2], g_rsx_stat_gpu_wait_ns, g_rsx_stat_gpu_exec_ns, g_rsx_stat_commits, 0};
    int mode0 = g_port_fps; double waited = 0;
    for (;;) {
        std::this_thread::sleep_for(std::chrono::milliseconds(100)); waited += 0.1;
        if (g_fps_file) {
            if (FILE* f = fopen(g_fps_file, "r")) { char b[32] = {0}; if (fgets(b, sizeof b, f)) {
                    const int v = !strncmp(b, "unc", 3) ? 0 : atoi(b);
                    if ((b[0] == 'u' || (b[0] >= '0' && b[0] <= '9')) && v != g_port_fps) port_set_fps(v); }
                fclose(f); }
        }
        {   /* TEST: no finished frame for 3 s in play: say where the flip is stuck, once per stall */
            static uint64_t lastf = 0, since = 0; static bool told = false;
            const uint64_t fn = g_flips.load(std::memory_order_acquire), tn = now_ns();
            if (fn != lastf) { lastf = fn; since = tn; told = false; }
            else if (!told && fn > 600 && tn - since > 3000000000ull) {
                told = true; char b[400]; cellGcm_debug_flip_state(b, sizeof b);
                char line[700]; snprintf(line, sizeof line, "[fps] STALL mode=%d flips=%llu vblank_count=%u sched_age_ms=%.1f %s\n", (int)g_port_fps, (unsigned long long)fn,
                         __builtin_bswap32(guest_word(kVblankCount)->load()), (tn - g_sched.load()) / 1e6, b);
                fputs(line, stderr);
                if (g_log) { fputs(line, g_log); fflush(g_log); }
            }
        }
        const bool changed = g_port_fps != mode0;
        if (!g_log_secs || (waited < g_log_secs && !changed)) continue;
        const uint64_t f1 = g_flips.load(std::memory_order_acquire), t1 = now_ns();
        const uint64_t g1 = g_game_us.load(), gr1 = g_game_raw_us.load(), gf1 = g_game_frames.load();
        auto cpu1 = thread_cpu();
        const uint64_t n = std::min<uint64_t>(f1 - f0, kRing - 2);
        const double wall = (t1 - t0) / 1e9;
        std::vector<double> ft;
        for (uint64_t k = f1 - n + 1; n > 1 && k < f1; k++)
            ft.push_back((g_flip_ns[k & (kRing - 1)] - g_flip_ns[(k - 1) & (kRing - 1)]) / 1e6);
        std::sort(ft.begin(), ft.end());
        auto pct = [&](double p) { return ft.empty() ? 0.0 : ft[std::min(ft.size() - 1, (size_t)(p * ft.size()))]; };
        double sum = 0; for (double v : ft) sum += v;
        fprintf(g_log, "[fps] mode=%d secs=%.2f flips=%llu real_fps=%.2f ft_avg=%.2f p50=%.2f p95=%.2f p99=%.2f max=%.2f "
                       "loops=%llu game_s=%.3f game_raw_s=%.3f speed=%.4f draws=%.0f\n",
                mode0, wall, (unsigned long long)(f1 - f0), (f1 - f0) / wall, ft.empty() ? 0.0 : sum / ft.size(),
                pct(0.50), pct(0.95), pct(0.99), ft.empty() ? 0.0 : ft.back(),
                (unsigned long long)(gf1 - gf0), (g1 - g0) / 1e6, (gr1 - gr0) / 1e6, (g1 - g0) / 1e6 / wall,
                (double)(g_rsx_draw_total - d0) / std::max<uint64_t>(1, f1 - f0));
        d0 = g_rsx_draw_total;
        { const uint64_t s1[7] = {g_port_stat_ns[0], g_port_stat_ns[1], g_port_stat_ns[2], g_rsx_stat_gpu_wait_ns, g_rsx_stat_gpu_exec_ns, g_rsx_stat_commits, 0};
          const double nf = (double)std::max<uint64_t>(1, f1 - f0);
          fprintf(g_log, "[fps-pic] mode=%d per frame ms: idle=%.2f walk=%.2f present=%.2f (gpu_wait=%.2f gpu_exec=%.2f commits=%.1f)\n", mode0,
                  (s1[0] - s0[0]) / 1e6 / nf, (s1[1] - s0[1]) / 1e6 / nf, (s1[2] - s0[2]) / 1e6 / nf, (s1[3] - s0[3]) / 1e6 / nf,
                  (s1[4] - s0[4]) / 1e6 / nf, (s1[5] - s0[5]) / nf);
          for (int i = 0; i < 7; i++) s0[i] = s1[i]; }
        /* CPU time per thread, in ms per real frame and as a share of one core. */
        struct Row { double ms, core; std::string name; uint64_t id; };
        std::vector<Row> rows; double total = 0;
        for (auto& b : cpu1) {
            uint64_t before = 0;
            for (auto& a : cpu0) if (a.id == b.id) { before = a.us; break; }
            const double us = (double)(b.us - before);
            if (us <= 0) continue;
            total += us;
            rows.push_back({us / 1000.0 / std::max<uint64_t>(1, f1 - f0), us / 1e6 / wall, b.name, b.id});
        }
        std::sort(rows.begin(), rows.end(), [](const Row& a, const Row& b) { return a.ms > b.ms; });
        if (!cpu1.empty()) fprintf(g_log, "[fps-cpu] mode=%d total_ms_per_frame=%.2f cores=%.2f |", mode0,
                total / 1000.0 / std::max<uint64_t>(1, f1 - f0), total / 1e6 / wall);
        for (size_t i = 0; i < rows.size() && i < 14; i++)
            fprintf(g_log, " %s#%llx=%.2fms/%.0f%%", rows[i].name.empty() ? "?" : rows[i].name.c_str(),
                    (unsigned long long)(rows[i].id & 0xFFFFF), rows[i].ms, rows[i].core * 100);
        if (!cpu1.empty()) fprintf(g_log, "\n");
        fflush(g_log);
        f0 = f1; t0 = t1; g0 = g1; gr0 = gr1; gf0 = gf1; cpu0 = std::move(cpu1); mode0 = g_port_fps; waited = 0;
    }
}

void start(const char*)
{
    ppu_register_function(kVblankHandler, vblank_handler);
    g_gcm_pump_hook = pump_hook;
    g_gcm_flip_hook = on_flip;
    int fps = 30;
    if (const char* e = getenv("PORT_FPS")) fps = !strncmp(e, "unc", 3) ? 0 : atoi(e);
    port_set_fps(fps);
    g_fps_file = getenv("PORT_FPS_FILE");
    if (const char* e = getenv("PORT_FPS_LOG")) {
        g_log_secs = std::max(1, atoi(e));
        const char* p = getenv("PORT_FPS_LOG_FILE");
        g_log = p ? fopen(p, "a") : nullptr;
        if (!g_log) g_log = stderr;
    }
    if (g_log_secs || g_fps_file) std::thread(stats_thread).detach();
}
const bool registered = [] { PortExtensionCallbacks c{}; c.start = start; return port_extension_register(&c) == 0; }();
}   // namespace

extern "C" void port_set_fps(int fps)
{
    if (fps != 0 && fps != 60 && fps != 120) fps = 30;
    /* The engine's own floor on a frame's time step: 1/120 s as shipped. It goes
     * down at 120 too: frames there are 1/120 s only on average, the early ones
     * were rounded up, and the game's clock ran 1.3-2.8% fast (measured). */
    if (vm_base) wrf(kMinDt, fps == 0 || fps == 120 ? kMinDtLow : kMinDtOrig);
    /* At 30 a flip completes one 60 Hz period after the last, as before. Otherwise
     * the gate does the pacing and a flip is done as soon as it is executed. */
    g_gcm_flip_period_ns = fps == 30 ? 16666667ull : 0ull;
    /* 120 and uncapped do not wait for the display. The game rarely reaches 120 in play (about 80 fps in a normal
     * scene), so the gate does the pacing anyway, and waiting made a mouse turn appear later: 71 ms against 61 ms
     * from the event to the screen in a 3600x2196 window (bench/lat.py, scene 300:1), at the same frame rate. */
    g_rsx_metal_display_sync = fps == 30 || fps == 60;
#if defined(PORT_SDL2)
    rsx_vulkan_backend_set_display_sync(fps == 30 || fps == 60);
#endif
    /* Real frames only above 30: no generated ones on top. The player's Smooth
     * Motion choice is kept and comes back with 30. */
    static int smooth_saved = -1;
    if (fps != 30) { if (smooth_saved < 0) smooth_saved = __atomic_load_n(&g_rsx_frame_gen_want, __ATOMIC_RELAXED); __atomic_store_n(&g_rsx_frame_gen_want, 0, __ATOMIC_RELAXED); }
    else if (smooth_saved >= 0) { __atomic_store_n(&g_rsx_frame_gen_want, smooth_saved, __ATOMIC_RELAXED); smooth_saved = -1; }
    g_sched.store(now_ns(), std::memory_order_relaxed);
    g_port_fps = fps;
    fprintf(stderr, "[port] frame rate: %s\n", fps == 0 ? "uncapped" : fps == 30 ? "30 (original)" : fps == 60 ? "60" : "120");
}

extern "C" unsigned long long port_real_frames(void) { return g_flips.load(std::memory_order_acquire); }
extern "C" double port_real_fps(void)
{
    const uint64_t f = g_flips.load(std::memory_order_acquire), now = now_ns();
    uint64_t n = 0;
    while (n + 1 < f && n < kRing - 2 && now - g_flip_ns[(f - 1 - n) & (kRing - 1)] < 1000000000ull) n++;
    return (double)n;
}
