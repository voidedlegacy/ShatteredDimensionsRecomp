/* synthetic_boot.cpp -- starts the port's shared parts without a game, for
 * public CI. Every byte it uses is made up here: no game file, no recompiled
 * code, no saved shader list. Do not add any.
 *
 *   synthetic_boot [--work DIR] [--vulkan | --require-vulkan]
 *
 * Checks the patched RSX draw engine with a backend that draws nothing, behind
 * the Rust pass-through; controls.json and the pipeline list through the C API;
 * the platform tables without a display, a sound device or a mouse. --vulkan
 * draws one frame with the runtime's own Vulkan backend, also through Rust, and
 * --require-vulkan fails if there is no Vulkan. Files go to DIR, and the user's
 * own folders are not touched. Exit code 0: everything passed.
 *
 * port/check_cross_compile.sh --synthetic builds it. Switches:
 *   SYNTHETIC_ENGINE_ONLY    linked to the engine's files, not the whole runtime
 *   SYNTHETIC_WITH_APPLE     platform_apple.mm is linked in
 *   SYNTHETIC_WITH_CORE      libshattered_core is linked in
 *   PS3RECOMP_RSX_VULKAN     rsx_vulkan_backend.c is linked in, compiled with
 *                            -Drsx_draw_engine_set_backend=synthetic_set_backend
 *   SHATTERED_USE_SDL2       platform_sdl2.cpp on Apple systems too */
#include "rsx_draw_engine.h"
#include "rsx_test_programs.h"
#include "shattered_platform.h"
#ifdef PS3RECOMP_RSX_VULKAN
#include "rsx_vulkan_backend.h"
#endif
#ifdef SYNTHETIC_WITH_CORE
#include "shattered_rust.h"
#endif

#if !defined(__APPLE__) || defined(SHATTERED_USE_SDL2)
#define WITH_SDL2 1
#define SDL_MAIN_HANDLED
#if __has_include(<SDL2/SDL.h>)
#include <SDL2/SDL.h>
#else
#include <SDL.h>
#endif
extern "C" {     /* platform_sdl2.cpp */
const shattered_platform* shattered_sdl2_open(int argc, char** argv, const char* title, uint32_t width, uint32_t height);
void shattered_sdl2_close(void);
void shattered_sdl2_set_handlers(void* ctx, void (*picked)(void*, uint32_t), void (*open_controls)(void*));
}
#endif
#ifdef SYNTHETIC_WITH_APPLE
extern "C" {     /* platform_apple.mm */
const shattered_paths_vtable*   shattered_apple_paths(void);
const shattered_input_vtable*   shattered_apple_input(void);
const shattered_overlay_vtable* shattered_apple_overlay(void);
void shattered_apple_set_handlers(void* ctx, void (*picked)(void*, uint32_t), void (*open_controls)(void*));
}
#endif

#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <set>
#include <string>
#include <thread>
#include <vector>

namespace fs = std::filesystem;

/* A std::string in C++17 and in C++20, where u8string() has a type of its own. */
static std::string utf8(const fs::path& path) { const auto s = path.u8string(); return {s.begin(), s.end()}; }

/* ---- what the engine needs from the rest of the runtime ---------------------- */

extern "C" {
u8* vm_base;                                             /* the host's, here as in a port */
#ifndef SYNTHETIC_ENGINE_ONLY
u32 g_ppu_elf_ro_start, g_ppu_elf_ro_end;                /* from the lifter, and there is no program */
#else
u32 ppu_vm_size;
u32 cellGcmResolveLocated(int, u32) { return 0; }       /* the reader below answers instead */
u32 cellGcmResolveIO(u32) { return 0; }
void cellGcm_replay_display_buffers_to_engine(void) {}
/* Weak in the engine, but a linker on the Mac or on Windows wants them. */
int g_gcm_perf_on, g_spu_perf_on;
unsigned long long g_gcm_perf_drain_ns, g_gcm_perf_watch_ns, g_gcm_perf_words, g_gcm_perf_cmds;
unsigned long long g_spu_perf_exec_ns, g_spu_perf_fp_ns, g_spu_perf_init_ns, g_spu_perf_jobs;
#ifdef PS3RECOMP_RSX_VULKAN
static rsx_backend* s_plain_backend;
void rsx_set_backend(rsx_backend* backend) { s_plain_backend = backend; }
rsx_backend* rsx_get_backend(void) { return s_plain_backend; }
#endif
#endif
}

namespace {

/* ---- checks -------------------------------------------------------------------- */

int s_checks, s_failures;
void check(bool ok, const char* text, int line)
{
    s_checks++;
    if (ok) return;
    s_failures++;
    std::printf("FAIL %s:%d  %s\n", "synthetic_boot.cpp", line, text);
}
#define CHECK(...) check((__VA_ARGS__), #__VA_ARGS__, __LINE__)

void section(const char* name)
{
    std::printf("-- %s\n", name);
    std::fflush(stdout);
}

void set_env(const char* name, const std::string& value)
{
#ifdef _WIN32
    _putenv_s(name, value.c_str());
#else
    if (value.empty()) unsetenv(name); else setenv(name, value.c_str(), 1);
#endif
}
void write_file(const fs::path& path, const std::string& text)
{
    fs::create_directories(path.parent_path());
    std::ofstream(path, std::ios::binary) << text;
}
std::string read_file(const fs::path& path)
{
    std::ifstream in(path, std::ios::binary);
    return std::string(std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>());
}

/* ---- a backend that draws nothing ----------------------------------------------- */

struct Dummy {
    rsx_draw_backend table{};
    u32 last_handle = 0;
    std::vector<int> released;                  /* by handle */
    std::set<u32> pipelines;
    bool refuse_copy = false;                   /* color_snapshot answers 0 */
    int init = 0, shutdown = 0, draws = 0, clears = 0, rect_clears = 0, presents = 0;
    int copies = 0, textures = 0, uploads = 0, targets = 0, sync = -1;
    u32 width = 0, height = 0;
    float clear[4]{};
    u32 rect[4]{};
    u32 presented = 0;
    /* the last draw */
    u32 bound_target = 0, bound_count = 0, bound_pipeline = 0, bound_texture = 0, texture_mask = 0;
    u32 constants = 0;
    rsx_topology topology = RSX_TOPOLOGY_UNSUPPORTED;
    u32 stride = 0, vertices = 0, indices = 0;
    std::vector<float> data;
    std::string vs, ps;

    u32 make() { released.push_back(0); return ++last_handle; }
    void drop(u32 h) { check(h && h <= last_handle, "a handle that was handed out", __LINE__); if (h && h <= last_handle) released[h - 1]++; }
};
Dummy& me(void* user) { return *static_cast<Dummy*>(user); }

/* All 46 callbacks. The ones without a use here only have to be there. */
void fill(Dummy& d)
{
    rsx_draw_backend& t = d.table;
    t = rsx_draw_backend{};
    t.user = &d;
    t.init = [](void* u, u32 w, u32 h) { me(u).init++; me(u).width = w; me(u).height = h; return 0; };
    t.shutdown = [](void* u) { me(u).shutdown++; };
    t.submit_and_wait = [](void*, u32) {};
    t.texture_create = [](void* u, rsx_be_format, u32, u32, u32, u32, u32, u32) { me(u).textures++; return me(u).make(); };
    t.texture_upload = [](void* u, u32, u32, u32, u32, u32, const void*, u32, u32) { me(u).uploads++; };
    t.texture_release = [](void* u, u32 h) { me(u).drop(h); };
    t.color_target_create = [](void* u, rsx_be_format, u32, u32, const void*, u32) { me(u).targets++; return me(u).make(); };
    t.color_target_release = [](void* u, u32 h) { me(u).drop(h); };
    t.color_target_write = [](void*, u32, u32, u32, u32, u32, const void*, u32) {};
    t.surface_view = [](void*, u32 h, u32, u32) { return h; };
    t.depth_target_create = [](void* u, u32, u32) { return me(u).make(); };
    t.depth_target_release = [](void* u, u32 h) { me(u).drop(h); };
    t.depth_snapshot = [](void* u, u32, u32, u32) { return me(u).make(); };
    t.pipeline_create = [](void* u, const char* vs, const char* ps, const rsx_be_render_state*, const rsx_vertex_layout_plan*, u32, rsx_be_format, u32) {
        me(u).vs = vs; me(u).ps = ps;
        const u32 h = me(u).make();
        me(u).pipelines.insert(h);
        return h;
    };
    t.pipeline_release = [](void* u, u32 h) { me(u).drop(h); };
    t.bind_targets = [](void* u, const u32* s, u32 n, u32) { me(u).bound_target = n ? s[0] : 0; me(u).bound_count = n; };
    t.bind_pipeline = [](void* u, u32 h) { me(u).bound_pipeline = h; };
    t.bind_vs_constants = [](void* u, const void* p, u32 n) { me(u).constants = p ? n : 0; };
    t.bind_ps_constants = [](void*, const void*, u32) {};
    t.bind_textures = [](void* u, const u32* h, const rsx_be_sampler_desc*, u32 mask) { me(u).texture_mask = mask; me(u).bound_texture = mask & 1 ? h[0] : 0; };
    t.bind_vertex_textures = [](void*, const u32*, const rsx_be_sampler_desc*, u32) {};
    t.set_viewport = [](void*, float, float, float, float) {};
    t.set_scissor = [](void*, u32, u32, u32, u32) {};
    t.set_stencil_ref = [](void*, u32) {};
    t.set_depth_bounds = [](void*, float, float) {};
    t.set_blend_color = [](void*, const float*) {};
    t.set_depth_bias = [](void*, float, float, u32) {};
    t.draw = [](void* u, rsx_topology topology, const void* v, u32 count, u32 stride, const u32*, u32 indices) {
        Dummy& b = me(u);
        b.draws++;
        b.topology = topology; b.vertices = count; b.stride = stride; b.indices = indices;
        b.data.assign(count * stride / 4, 0);
        if (v && !b.data.empty()) std::memcpy(b.data.data(), v, b.data.size() * 4);
    };
    t.clear_color = [](void* u, u32, const float* c) { me(u).clears++; std::memcpy(me(u).clear, c, 16); };
    t.clear_depth_stencil = [](void*, u32, u32, float, u8) {};
    t.present = [](void* u, u32 h) { me(u).presents++; me(u).presented = h; };
    t.readback = [](void*, u32, u32, u32, u32 w, u32 h, void* out, u32 pitch) {
        for (u32 y = 0; y < h; y++) for (u32 x = 0; x < w; x++) {
            const u8 rgba[4] = {0x11, 0x22, 0x33, 0x44};
            std::memcpy(static_cast<u8*>(out) + y * pitch + x * 4, rgba, 4);
        }
    };
    t.depth_readback = [](void*, u32, u32, u32, u32, u32, float*, u32) { return -1; };
    t.color_snapshot = [](void* u, u32) -> u32 { me(u).copies++; return me(u).refuse_copy ? 0 : me(u).make(); };
    t.texture_create_3d = [](void* u, rsx_be_format, u32, u32, u32, u32, u32, u32) { return me(u).make(); };
    t.texture_upload_3d = [](void*, u32, u32, u32, u32, u32, const void*, u32) {};
    t.texture_upload_ordered = 1;
    t.depth_as_color = [](void*, u32, u32, u32, u32) -> u32 { return 0; };
    t.depth_pair_as_color = [](void*, u32, u32, u32, u32, u32, u32) -> u32 { return 0; };
    t.clear_color_rect = [](void* u, u32, const float*, u32 x, u32 y, u32 w, u32 h) {
        me(u).rect_clears++;
        const u32 r[4] = {x, y, w, h};
        std::memcpy(me(u).rect, r, sizeof r);
    };
    t.clear_depth_stencil_rect = [](void*, u32, u32, float, u8, u32, u32, u32, u32) {};
    t.depth_snapshot_into = [](void*, u32, u32) -> u32 { return 0; };
    t.draw_reserve = [](void*, u32, u32, u8**, u16**) { return 0; };
    t.draw_reserved = [](void*, u32, u32, u32) {};
    t.bind_vs_constant_rows = [](void*, const void*, u32, const u64*) {};
    t.render_scale2 = [](void*) -> u32 { return 3; };
    t.depth_tail_as_color = [](void*, u32, u32, u32, u32, u32, u32) -> u32 { return 0; };
}

/* ---- the engine ------------------------------------------------------------------- */

constexpr u32 kGuestBytes = 4u << 20;                /* each of the two memories */
std::vector<u8> s_guest;

const u8* guest(void*, u32 location, u32 offset, u32 bytes)
{
    if (offset > kGuestBytes || bytes > kGuestBytes - offset) return nullptr;
    return s_guest.data() + (location == RSX_LOCATION_MAIN ? 0 : kGuestBytes) + offset;
}
void guest_float(u32 offset, float value)
{
    u32 bits;
    std::memcpy(&bits, &value, 4);
    for (int i = 0; i < 4; i++) s_guest[offset + static_cast<u32>(i)] = static_cast<u8>(bits >> (24 - 8 * i));
}

constexpr u32 kVertices = 0x10000, kTarget = 0x40000, kSize = 256;
constexpr u32 kColorDma = 0x0194, kClipH = 0x0200, kClipV = 0x0204, kFormat = 0x0208, kPitch = 0x020C, kOffset = 0x0210;
constexpr u32 kScissorH = 0x08C0, kScissorV = 0x08C4;
constexpr u32 kArrayOffset = 0x1680, kArrayFormat = 0x1740, kBeginEnd = 0x1808, kDrawArrays = 0x1814, kTexture = 0x1A00;
constexpr u32 kClearColor = 0x1D90, kClear = 0x1D94;

void m(u32 method, u32 value) { rsx_draw_engine_method(method, value); }

/* One 256 x 256 surface in the RSX's own memory. */
void declare_target()
{
    m(kColorDma, 0xFEED0000u);
    m(kClipH, kSize << 16);
    m(kClipV, kSize << 16);
    m(kFormat, 0x148);                               /* A8R8G8B8, Z24S8, linear */
    m(kPitch, kSize * 4);
    m(kOffset, kTarget);
}
/* Position and colour, four floats each, big-endian as a PS3 has them. */
const float kTriangle[3][8] = {{-1, -1, 0, 1, 0, 0, 1, 1}, {3, -1, 0, 1, 0, 0, 1, 1}, {-1, 3, 0, 1, 0, 0, 1, 1}};
void declare_vertices()
{
    for (u32 v = 0; v < 3; v++) for (u32 k = 0; k < 8; k++) guest_float(kVertices + v * 32 + k * 4, kTriangle[v][k]);
    for (u32 slot : {0u, 3u}) {
        m(kArrayOffset + slot * 4, 0x80000000u | (kVertices + (slot ? 16 : 0)));       /* main memory */
        m(kArrayFormat + slot * 4, 2u | (4u << 4) | (32u << 8));                       /* 4 floats, 32 bytes apart */
    }
}
void draw_triangle()
{
    m(kBeginEnd, RSX_PRIMITIVE_TRIANGLES);
    m(kDrawArrays, 2u << 24);
    m(kBeginEnd, 0);
}
/* Unit 0 reads the surface that is being drawn into. */
void bind_own_target()
{
    m(kTexture + 0x00, kTarget);
    m(kTexture + 0x04, 1u | (2u << 4) | (0xA5u << 8) | (1u << 16));
    m(kTexture + 0x0C, 0x80000000u);
    m(kTexture + 0x10, 0xAAE4);
    m(kTexture + 0x18, (kSize << 16) | kSize);
    m(0x1840, kSize * 4);
}

const rsx_draw_backend* engine_up(Dummy& d)
{
    shattered_backend_extras extras{};
    extras.user = &d;
    extras.set_display_sync = [](void* u, int on) { me(u).sync = on; };
    const rsx_draw_backend* pass = shattered_render_passthrough(&d.table, &extras);
    CHECK(pass && pass != &d.table);
    rsx_draw_engine_set_backend(pass);
    rsx_draw_engine_set_guest_memory(guest, nullptr);
    CHECK(rsx_draw_engine_init(1280, 720) == 0);
    declare_target();
    declare_vertices();
    return pass;
}
/* `lost`: how many draws the pass-through may have dropped, always 0. */
void engine_down(Dummy& d, const rsx_draw_backend* pass)
{
    CHECK(shattered_render_dropped_draws(pass) == 0);
    rsx_draw_engine_shutdown();
    CHECK(d.shutdown == 1);
    rsx_draw_engine_set_backend(nullptr);
    shattered_render_free(pass);
    CHECK(d.shutdown == 1);
    CHECK(std::all_of(d.released.begin(), d.released.end(), [](int n) { return n == 1; }));
}

void test_engine()
{
    section("draw engine, Rust pass-through, dummy backend");
    Dummy d;
    fill(d);
    const rsx_draw_backend* pass = engine_up(d);
    CHECK(d.init == 1 && d.width == 1280 && d.height == 720);

    m(kClearColor, 0xFF804020);
    m(kClear, 0xF0);
    CHECK(d.targets == 1 && d.clears == 1);
    CHECK(d.clear[0] > 0.50f && d.clear[0] < 0.51f && d.clear[1] > 0.25f && d.clear[1] < 0.26f && d.clear[3] == 1);

    draw_triangle();
    CHECK(d.draws == 1 && d.topology == RSX_TOPOLOGY_TRIANGLES && d.vertices == 3);
    CHECK(d.bound_count == 1 && d.bound_target != 0 && d.pipelines.count(d.bound_pipeline) == 1);
    CHECK(d.vs.find("main") != std::string::npos && d.ps.find("main") != std::string::npos);
    CHECK(d.constants >= RSX_DSP_NUM_CONSTANTS * 16);
    /* Without a vertex program every one of the 16 attributes is fetched. */
    CHECK(d.stride == 16 * 16 && d.data.size() == 3 * 64);
    for (size_t v = 0; v < 3 && d.data.size() == 3 * 64; v++) {
        CHECK(std::memcmp(&d.data[v * 64], &kTriangle[v][0], 16) == 0);
        CHECK(std::memcmp(&d.data[v * 64 + 3 * 4], &kTriangle[v][4], 16) == 0);
    }
    const size_t pipelines = d.pipelines.size();
    for (int i = 0; i < 1389; i++) draw_triangle();          /* the most the game was seen to need in a frame */
    CHECK(d.draws == 1390 && d.pipelines.size() == pipelines);

    rsx_draw_engine_set_display_buffer(0, RSX_LOCATION_LOCAL, kTarget, kSize * 4, kSize, kSize);
    rsx_draw_engine_present_buffer(0);
    CHECK(d.presents == 1 && d.presented == d.bound_target);
    CHECK(rsx_draw_engine_readback_center() == 0x44112233);
    shattered_render_set_display_sync(pass, 0);
    rsx_draw_engine_present_buffer(0);                       /* the change travels with a frame */
    CHECK(d.sync == 0 && d.presents == 2);
    engine_down(d, pass);
}

/* NULL picks a fallback in the engine, 0 is an answer. They must not mix. */
void test_caps()
{
    section("NULL and 0 are two answers");
    Dummy full;
    fill(full);

    /* Every callback left out once. Pairs go together: one alone is no use. */
    constexpr size_t kWords = sizeof(rsx_draw_backend) / sizeof(void*);
    const auto word = [](const rsx_draw_backend& t, size_t i) {
        void* p;
        std::memcpy(&p, reinterpret_cast<const char*>(&t) + i * sizeof p, sizeof p);
        return p;
    };
    const size_t ordered = offsetof(rsx_draw_backend, texture_upload_ordered) / sizeof(void*);
    const auto pair_of = [](size_t i) -> size_t {
        const size_t pairs[][2] = {
            {offsetof(rsx_draw_backend, texture_create_3d), offsetof(rsx_draw_backend, texture_upload_3d)},
            {offsetof(rsx_draw_backend, clear_color_rect), offsetof(rsx_draw_backend, clear_depth_stencil_rect)}};
        for (const auto& p : pairs) {
            if (i == p[0] / sizeof(void*)) return p[1] / sizeof(void*);
            if (i == p[1] / sizeof(void*)) return p[0] / sizeof(void*);
        }
        return 0;
    };
    /* The pass-through opens and closes for itself. To the engine a missing one
     * of these two is a success, and it is the same here. */
    const auto always = [](size_t i) { return i == offsetof(rsx_draw_backend, init) / sizeof(void*) || i == offsetof(rsx_draw_backend, shutdown) / sizeof(void*); };
    /* Shortcuts around draw and bind_vs_constants, which the pass-through takes
     * whole: it never offers them, and the engine draws without. */
    const auto never = [](size_t i) {
        return i == offsetof(rsx_draw_backend, draw_reserve) / sizeof(void*)
            || i == offsetof(rsx_draw_backend, draw_reserved) / sizeof(void*)
            || i == offsetof(rsx_draw_backend, bind_vs_constant_rows) / sizeof(void*)
            || i == offsetof(rsx_draw_backend, depth_tail_as_color) / sizeof(void*);
    };
    int seen = 0, wrong = 0;
    for (size_t off = 0; off < kWords; off++) {              /* 0 is `user`: nothing left out */
        if (off == ordered) continue;
        rsx_draw_backend part = full.table;
        void* const none = nullptr;
        if (off) std::memcpy(reinterpret_cast<char*>(&part) + off * sizeof none, &none, sizeof none);
        const rsx_draw_backend* pass = shattered_render_passthrough(&part, nullptr);
        if (!pass) { wrong++; continue; }
        for (size_t i = 1; i < kWords; i++) {
            if (i == ordered || (off && i == pair_of(off))) continue;
            const bool there = word(*pass, i) != nullptr;
            if (there != ((i != off || always(i)) && !never(i))) { wrong++; std::printf("  callback %zu with %zu left out: %s\n", i, off, there ? "there" : "NULL"); }
        }
        if (!pass->texture_upload_ordered) wrong++;
        shattered_render_free(pass);
        seen++;
    }
    CHECK(seen == 47 && wrong == 0);
    rsx_draw_backend unordered = full.table;
    unordered.texture_upload_ordered = 0;
    const rsx_draw_backend* pass = shattered_render_passthrough(&unordered, nullptr);
    CHECK(pass && !pass->texture_upload_ordered);
    shattered_render_free(pass);
    CHECK(shattered_render_passthrough(nullptr, nullptr) == nullptr);

    /* The same through the engine, with a draw that reads its own target. */
    enum { Copies, Refuses, Missing };
    for (int mode : {Copies, Refuses, Missing}) {
        Dummy d;
        fill(d);
        d.refuse_copy = mode == Refuses;
        if (mode == Missing) d.table.color_snapshot = nullptr;
        pass = engine_up(d);
        draw_triangle();
        CHECK(d.draws == 1);
        bind_own_target();
        draw_triangle();
        if (mode == Copies) CHECK(d.copies == 1 && d.draws == 2 && d.textures == 0 && d.bound_texture != d.bound_target);
        if (mode == Refuses) CHECK(d.copies == 1 && d.draws == 1 && d.textures == 0);       /* this draw is lost */
        if (mode == Missing) CHECK(d.copies == 0 && d.draws == 2 && d.textures == 1);       /* guest memory instead */
        m(kTexture + 0x0C, 0);
        draw_triangle();                                                                    /* and only this one */
        CHECK(d.draws == (mode == Refuses ? 2 : 3));
        engine_down(d, pass);
    }
    /* And a clear of the right half. */
    for (bool rects : {true, false}) {
        Dummy d;
        fill(d);
        if (!rects) { d.table.clear_color_rect = nullptr; d.table.clear_depth_stencil_rect = nullptr; }
        pass = engine_up(d);
        m(kScissorH, ((kSize / 2) << 16) | (kSize / 2));
        m(kScissorV, kSize << 16);
        m(kClear, 0xF0);
        if (rects) CHECK(d.rect_clears == 1 && d.clears == 0 && d.rect[0] == 128 && d.rect[1] == 0 && d.rect[2] == 128 && d.rect[3] == 256);
        else CHECK(d.rect_clears == 0 && d.clears == 1);
        engine_down(d, pass);
    }
}

/* ---- Vulkan ------------------------------------------------------------------------- */

#ifdef PS3RECOMP_RSX_VULKAN
const rsx_draw_backend* s_vulkan_pass;
u64 s_vulkan_dropped;

/* A blue triangle whose fragment program swaps red and blue. Red in the middle
 * means: vertex fetch, both decompilers, HLSL to SPIR-V, pipeline and draw. */
bool test_vulkan(bool required)
{
    section("one frame with Vulkan, through Rust");
    set_env("PS3RECOMP_RSX_ENGINE", "dispatch");
    set_env("PS3RECOMP_VK_GUEST_PROGRAMS", "1");
    if (rsx_vulkan_backend_init(kSize, kSize, "synthetic boot") != 0) {
        std::printf("   %s: no Vulkan driver\n", required ? "FAIL" : "SKIPPED");
        return !required;
    }
    if (!rsx_vulkan_backend_guest_programs()) {
        std::printf("   %s: built without glslang, a device was opened and nothing drawn\n", required ? "FAIL" : "SKIPPED");
        rsx_vulkan_backend_shutdown();
        return !required;
    }
    CHECK(s_vulkan_pass != nullptr);
    rsx_draw_engine_set_guest_memory(guest, nullptr);
    declare_target();
    declare_vertices();
    constexpr u32 kPrograms = 0x20000, kViewportH = 0x0A00, kViewportV = 0x0A04;
    m(kViewportH, kSize << 16);
    m(kViewportV, kSize << 16);
    m(kClearColor, 0xFF00FF00);
    m(kClear, 0xF0);
    rsx_draw_engine_set_display_buffer(0, RSX_LOCATION_LOCAL, kTarget, kSize * 4, kSize, kSize);
    rsx_draw_engine_present_buffer(0);
    CHECK((rsx_vulkan_backend_readback_center() & 0xFFFFFF) == 0x00FF00);

    u8 vp[32];
    rsx_test_vp_mov_out(vp, 0, RSX_TEST_VP_SWZ_IDENT, 0, 0);
    rsx_test_vp_mov_out(vp + 16, 3, RSX_TEST_VP_SWZ_IDENT, 1, 1);
    m(0x1E9C, 0);
    for (u32 i = 0; i < sizeof vp / 4; i++)
        m(0x0B80 + i * 4, static_cast<u32>(vp[i * 4]) | static_cast<u32>(vp[i * 4 + 1]) << 8 | static_cast<u32>(vp[i * 4 + 2]) << 16 | static_cast<u32>(vp[i * 4 + 3]) << 24);
    m(0x1EA0, 0);
    rsx_test_fp_mov_r0_col0(s_guest.data() + kPrograms, RSX_TEST_FP_SWZ(2, 1, 0, 3));
    m(0x08E4, kPrograms | 2u);
    m(0x1D60, 0x40);
    draw_triangle();
    rsx_draw_engine_present_buffer(0);
    const u32 center = rsx_vulkan_backend_readback_center();
    std::printf("   center %08X, %u draw with the guest's programs\n", center, rsx_vulkan_backend_guest_draws());
    CHECK((center & 0xFFFFFF) == 0xFF0000);
    CHECK(rsx_vulkan_backend_guest_draws() == 1);
    rsx_vulkan_backend_shutdown();
    CHECK(s_vulkan_pass == nullptr && s_vulkan_dropped == 0);
    return true;
}
#endif

/* ---- controls.json ---------------------------------------------------------------------- */

void test_controls(const fs::path& work)
{
    section("controls.json, version 1 to 2");
    /* W, Escape, the left mouse button and nothing, as input_map.mm writes them. */
    const std::string v1 =
        "{\n  \"bindings\" : {\n"
        "    \"move_forward\" : [ { \"code\" : 13, \"type\" : \"key\" }, null ],\n"
        "    \"start\" : [ { \"code\" : 53, \"type\" : \"key\" }, null ],\n"
        "    \"square\" : [ { \"code\" : 0, \"type\" : \"mouse\" }, null ]\n"
        "  },\n  \"invert_y\" : true,\n  \"mouse_sensitivity\" : 1.25,\n  \"version\" : 1\n}";
    const auto migrate = [](const std::string& in, std::string& out) {
        size_t n = 0;
        const auto* p = reinterpret_cast<const uint8_t*>(in.data());
        int r = shattered_controls_migrate(p, in.size(), nullptr, 0, &n);
        if (r < 0) return r;
        std::vector<uint8_t> room(n + 1, 0x55);
        size_t again = 0;
        r = shattered_controls_migrate(p, in.size(), room.data(), room.size(), &again);
        CHECK(again == n && room[n] == 0);
        out.assign(reinterpret_cast<char*>(room.data()), n);
        return r;
    };
    std::string v2, same;
    CHECK(migrate(v1, v2) == 1);
    std::string want = v1;
    want.replace(want.find("13"), 2, "26");
    want.replace(want.find("53"), 2, "41");
    want.replace(want.rfind(": 1"), 3, ": 2");
    CHECK(v2 == want);                                       /* and every other byte as it was */
    CHECK(migrate(v2, same) == 0 && same == v2);
    CHECK(migrate("{ \"version\": 1, ", same) == -2);
    CHECK(migrate("{ \"version\": 99 }", same) == -3);

    const fs::path file = work / "controls.json", old = work / "controls.json.v1";
    write_file(file, v1);
    fs::remove(old);
    CHECK(shattered_controls_migrate_file(utf8(file).c_str()) == 1);
    CHECK(read_file(file) == v2 && read_file(old) == v1);
    CHECK(shattered_controls_migrate_file(utf8(file).c_str()) == 0 && read_file(old) == v1);
    CHECK(shattered_controls_migrate_file(utf8(work / "nowhere.json").c_str()) == -4);

    int there_and_back = 0;
    for (uint16_t code = 0; code < 128; code++) {
        const uint16_t usage = shattered_key_mac_to_usb(code);
        if (usage) there_and_back += shattered_key_usb_to_mac(usage) == code ? 1 : -1000;
    }
    CHECK(there_and_back > 100);
}

/* ---- the pipeline list ---------------------------------------------------------------------- */

void test_pipeline_list()
{
    section("pipeline list, RPC2");
    const std::string vs = "float4 main(float4 p : ATTR0) : SV_Position { return p; }";
    const std::string ps = "float4 main() : SV_Target0 { return 1; }";
    rsx_be_render_state state, state2;
    std::memset(&state, 0, sizeof state);
    std::memset(&state2, 0, sizeof state2);
    state.color_mask = 0x01010101;
    state.depth_func = 0x203;
    state.bs_zpass = 7;
    rsx_vertex_layout_plan layout, layout2;
    rsx_vertex_layout_plan_init(&layout, 0x9);
    std::memset(&layout2, 0, sizeof layout2);

    shattered_rpc2* list = shattered_rpc2_new();
    const uint64_t v = shattered_rpc2_add_program(list, 0, vs.data(), vs.size());
    const uint64_t f = shattered_rpc2_add_program(list, 1, ps.data(), ps.size());
    CHECK(v && f && v != f && shattered_rpc2_add_program(list, 0, vs.data(), vs.size()) == v);
    const auto add = [&](uint32_t topology, uint64_t fragment) {
        return shattered_rpc2_add_pipeline(list, v, fragment, &state, &layout, layout.stride, RSX_BE_FMT_R16G16B16A16F, 1, topology);
    };
    CHECK(add(RSX_TOPOLOGY_TRIANGLES, f) == 1);
    CHECK(add(RSX_TOPOLOGY_TRIANGLES, f) == 0);
    CHECK(add(RSX_TOPOLOGY_TRIANGLES, f + 1) < 0);           /* a program that is not there */
    size_t n = 0;
    const uint8_t* bytes = shattered_rpc2_take_new(list, &n);
    std::vector<uint8_t> file(bytes, bytes + n);
    CHECK(n > vs.size() + ps.size() && std::memcmp(file.data(), "RPC2", 4) == 0);
    const size_t first = file.size();
    CHECK(add(RSX_TOPOLOGY_TRIANGLE_STRIP, f) == 1);
    bytes = shattered_rpc2_take_new(list, &n);
    file.insert(file.end(), bytes, bytes + n);               /* a journal: only the new part */
    CHECK(n > 0 && n < first);
    shattered_rpc2_take_new(list, &n);
    CHECK(n == 0);
    shattered_rpc2_free(list);

    size_t good = 0;
    int error = 1;
    list = shattered_rpc2_read(file.data(), file.size(), 1, &good, &error);
    CHECK(list && good == file.size() && error == 0 && shattered_rpc2_pipeline_count(list) == 2);
    if (list) {
        uint64_t hashes[2] = {};
        uint32_t numbers[4] = {};
        CHECK(shattered_rpc2_pipeline(list, 1, hashes, &state2, &layout2, numbers) == 0);
        CHECK(hashes[0] == v && hashes[1] == f && std::memcmp(&state, &state2, sizeof state) == 0);
        CHECK(layout2.mask == 0x9 && layout2.stride == layout.stride && layout2.count == layout.count);
        CHECK(numbers[0] == layout.stride && numbers[1] == RSX_BE_FMT_R16G16B16A16F && numbers[2] == 1 && numbers[3] == RSX_TOPOLOGY_TRIANGLE_STRIP);
        const char* text = shattered_rpc2_program(list, 1, f, &n);
        CHECK(text && std::string(text, n) == ps && !shattered_rpc2_program(list, 0, f, &n));
        shattered_rpc2_free(list);
    }
    /* A crash while writing: the first part is still good. */
    CHECK(!shattered_rpc2_read(file.data(), file.size() - 3, 1, &good, &error) && error == -4);
    list = shattered_rpc2_read(file.data(), file.size() - 3, 0, &good, &error);
    CHECK(list && good == first && shattered_rpc2_pipeline_count(list) == 1);
    shattered_rpc2_free(list);
    std::vector<uint8_t> bad = file;
    bad[first / 2] ^= 1;
    CHECK(!shattered_rpc2_read(bad.data(), bad.size(), 1, &good, &error) && error < 0);
    CHECK(!shattered_rpc2_read(reinterpret_cast<const uint8_t*>("RPC1"), 4, 0, &good, &error) && error < 0);
}

/* ---- the platform tables ------------------------------------------------------------------------ */

#if defined(WITH_SDL2) || defined(SYNTHETIC_WITH_APPLE)

using Text = size_t (*)(void*, char*, size_t);
/* Also checks the rule for texts: the length always, the bytes only if they fit. */
std::string ask(Text f, void* user)
{
    char small[2] = {0x55, 0x55};
    const size_t n = f(user, small, 1);
    CHECK(small[1] == 0x55 && (n == 0 || small[0] == 0x55));
    std::vector<char> room(n + 1, 0x55);
    CHECK(f(user, room.data(), room.size()) == n && room[n] == 0);
    std::string text(room.data(), n);
    std::replace(text.begin(), text.end(), '\\', '/');
    return text;
}
std::string plain(const fs::path& path) { const auto s = path.generic_u8string(); return {s.begin(), s.end()}; }

fs::path make_disc(const fs::path& folder, const char* id)
{
    fs::create_directories(folder / "PS3_GAME" / "USRDIR" / "Data");
    write_file(folder / "PS3_GAME" / "PARAM.SFO", std::string("made up, not a real one: ") + id);
    return folder / "PS3_GAME";
}

struct Menu {
    const shattered_overlay_vtable* overlay;
    uint32_t rate = 30, picks = 0, last = 0, opened = 0;
    void show()
    {
        const auto choice = [this](uint32_t fps, const char* label) {
            return shattered_menu_item{1000 + fps, SHATTERED_ITEM_CHOICE, "Picture", label, rate == fps, 1, 0};
        };
        const shattered_menu_item items[] = {
            {0, SHATTERED_ITEM_HEADING, "Picture", "Frame Rate", 0, 0, 0},
            choice(30, "30 (Original)"), choice(60, "60"), choice(120, "120"), choice(0, "Uncapped"),
            {0, SHATTERED_ITEM_SEPARATOR, "Picture", "", 0, 0, 0},
            {2000, SHATTERED_ITEM_CHECK, "Picture", "Smooth Motion", 0, 0, 0x0A},
        };
        overlay->set_items(overlay->user, items, sizeof items / sizeof items[0]);
    }
    static void picked(void* ctx, uint32_t id)
    {
        Menu& menu = *static_cast<Menu*>(ctx);
        menu.picks++;
        menu.last = id;
        if (id >= 1000 && id < 2000) menu.rate = id - 1000;
        menu.show();                                         /* from inside the callback, as the port will */
    }
    static void controls(void* ctx) { static_cast<Menu*>(ctx)->opened++; }
};

#endif

#ifdef WITH_SDL2

struct Seen { std::vector<shattered_event> events; };
void on_event(void* ctx, const shattered_event* e) { static_cast<Seen*>(ctx)->events.push_back(*e); }

void push_key(Uint32 type, SDL_Scancode code, int mod)
{
    SDL_Event e{};
    e.type = type;
    e.key.keysym.scancode = code;
    e.key.keysym.sym = SDL_GetKeyFromScancode(code);
    e.key.keysym.mod = static_cast<Uint16>(mod);
    e.key.state = type == SDL_KEYDOWN ? SDL_PRESSED : SDL_RELEASED;
    CHECK(SDL_PushEvent(&e) == 1);
}

void test_sound(const shattered_audio_vtable& a)
{
    using Clock = std::chrono::steady_clock;
    const std::vector<float> block(SHATTERED_AUDIO_FRAMES * SHATTERED_AUDIO_CHANNELS, 0.0f);
    for (int i = 0; i < 8; i++) a.submit(a.user, block.data());
    const uint32_t queued = a.queued_frames(a.user);
    CHECK(queued > 0 && queued <= 8 * SHATTERED_AUDIO_FRAMES);
    const auto start = Clock::now();
    const auto limit = start + std::chrono::seconds(3);
    uint32_t last = queued;
    bool falls = true;
    while (last && Clock::now() < limit) {
        std::this_thread::sleep_for(std::chrono::milliseconds(1));
        const uint32_t now = a.queued_frames(a.user);
        falls = falls && now <= last;
        last = now;
    }
    const double ms = std::chrono::duration<double, std::milli>(Clock::now() - start).count();
    std::printf("   %u frames were gone after %.0f ms\n", queued, ms);
    CHECK(last == 0 && falls && ms > 15);                    /* 8 blocks last 43 ms */
    for (int i = 0; i < 1000; i++) a.submit(a.user, block.data());
    CHECK(a.queued_frames(a.user) <= 16 * SHATTERED_AUDIO_FRAMES);   /* never more than 85 ms behind */
}

void test_sdl2(const fs::path& work, char* program)
{
    const fs::path home = work / "home";
#if defined(_WIN32)
    const fs::path config = home / "Roaming" / "Shattered Dimensions", data = config;
    const fs::path cache = home / "Local" / "Shattered Dimensions" / "Cache";
#elif defined(__APPLE__)
    const fs::path config = home / "Library" / "Application Support" / "Shattered Dimensions", data = config;
    const fs::path cache = home / "Library" / "Caches" / "Shattered Dimensions";
#else
    const fs::path config = home / "config" / "shattered-dimensions", data = home / "data" / "shattered-dimensions";
    const fs::path cache = home / "cache" / "shattered-dimensions";
#endif
    const fs::path disc = make_disc(work / "disc \xC3\xA4", "BLUS30499"), other = make_disc(work / "other", "BLES00000");
    /* shattered_sdl2_open expects argv in the system code page, like main(). */
    const std::string disc_text = disc.string(), other_text = other.string();
    const fs::path settings = config / "settings.json";
    write_file(settings, "{ // mine\n  \"volume\": 0.50, \"frame_rate\": 60 }");

    section("SDL2 tables, SDL's dummy drivers");
    set_env("SDL_VIDEODRIVER", "dummy");
    set_env("SDL_AUDIODRIVER", "dummy");
    std::string option = "--game-dir=" + disc_text;
    char* args[] = {program, &option[0], nullptr};
    const shattered_platform* p = shattered_sdl2_open(2, args, "synthetic boot", 640, 360);
    const char* wrong = shattered_platform_check(p);
    if (wrong) std::printf("   %s\n", wrong);
    CHECK(wrong == nullptr);
    if (wrong) return;

    const auto& w = *p->window;
    shattered_native_window native{99, nullptr, nullptr, 0};
    w.native_handle(w.user, &native);
    CHECK(native.kind == SHATTERED_WINDOW_NONE || native.kind == SHATTERED_WINDOW_SDL2);
    uint32_t width = 0, height = 0;
    w.drawable_size(w.user, &width, &height);
    CHECK(width == 640 && height == 360);
    CHECK(w.refresh_hz(w.user) >= 0);
    w.set_fullscreen(w.user, 0);

    /* Escape is the game's Start button and no way out. */
    const auto& in = *p->input;
    Seen seen;
    const auto pump = [&] { seen.events.clear(); return w.pump(w.user, on_event, &seen); };
    CHECK(pump() == 1);
    push_key(SDL_KEYDOWN, SDL_SCANCODE_ESCAPE, 0);
    CHECK(pump() == 1 && seen.events.size() == 1 && seen.events[0].kind == SHATTERED_EVENT_KEY && seen.events[0].code == 0x29 && seen.events[0].on == 1);
    CHECK(in.key_down(in.user, 0x29) == 1 && in.key_down(in.user, 0x2A) == 0 && in.key_down(in.user, 0xFFFF) == 0);
    push_key(SDL_KEYUP, SDL_SCANCODE_ESCAPE, 0);
    CHECK(pump() == 1 && in.key_down(in.user, 0x29) == 0);
    CHECK(shattered_key_mac_to_usb(13) == SDL_SCANCODE_W && shattered_key_mac_to_usb(53) == SDL_SCANCODE_ESCAPE);

    /* Motion counts once, and only while the game has the pointer. */
    const auto move = [](int x, int y) { SDL_Event e{}; e.type = SDL_MOUSEMOTION; e.motion.xrel = x; e.motion.yrel = y; SDL_PushEvent(&e); };
    float x = 9, y = 9;
    move(50, 50);
    pump();
    in.take_mouse_delta(in.user, &x, &y);
    CHECK(x == 0 && y == 0);
    in.set_pointer_captured(in.user, 1);
    pump();
    move(3, -2);
    move(4, -1);
    pump();
    in.take_mouse_delta(in.user, &x, &y);
    CHECK(x == 7 && y == -3);
    in.take_mouse_delta(in.user, &x, &y);
    CHECK(x == 0 && y == 0);
    in.set_pointer_captured(in.user, 0);
    pump();
    SDL_Event button{};
    button.type = SDL_MOUSEBUTTONDOWN;
    button.button.button = SDL_BUTTON_RIGHT;
    SDL_PushEvent(&button);
    CHECK(pump() == 1 && in.button_down(in.user, 1) == 1 && in.button_down(in.user, 2) == 0 && in.button_down(in.user, 77) == 0);

    char name[32] = {};
    CHECK(in.key_name(in.user, 0x04, name, sizeof name) == 1 && std::string(name) == "A");
    CHECK(in.key_name(in.user, 0x2C, name, sizeof name) == 5 && std::string(name) == "Space");
    CHECK(in.key_name(in.user, 0x2C, name, 5) == 5 && in.key_name(in.user, 0x4000, name, sizeof name) == 0);

    test_sound(*p->audio);

    /* Folders. The argument is kept in the settings for the next start. */
    const auto& f = *p->paths;
    CHECK(ask(f.saves, f.user) == plain(data / "vfs"));
    CHECK(ask(f.cache, f.user) == plain(cache));
    CHECK(!ask(f.logs, f.user).empty() && !ask(f.resources, f.user).empty());
    CHECK(ask(f.game_dir, f.user) == plain(disc));
    std::string text = read_file(settings);
    CHECK(text.find("// mine") != std::string::npos && text.find("\"volume\": 0.50") != std::string::npos && text.find("\"game_dir\"") != std::string::npos);
    CHECK(ask(f.pick_game_dir, f.user).empty() || native.kind == SHATTERED_WINDOW_SDL2);      /* nobody there to ask */

    /* Menus: the saved rate comes back, a hot key changes it and the file. */
#ifdef __APPLE__
    const uint16_t kMenuKey = KMOD_LGUI;
#else
    const uint16_t kMenuKey = KMOD_LCTRL;
#endif
    Menu menu{p->overlay};
    shattered_sdl2_set_handlers(&menu, Menu::picked, Menu::controls);
    menu.show();
    CHECK(menu.picks == 0);
    pump();
    CHECK(menu.picks == 1 && menu.last == 1060 && menu.rate == 60);
    push_key(SDL_KEYDOWN, SDL_SCANCODE_F3, kMenuKey);      /* the third item without a key: 120 */
    CHECK(pump() == 1 && menu.picks == 2 && menu.rate == 120 && seen.events.empty() && in.key_down(in.user, SDL_SCANCODE_F3) == 0);
    text = read_file(settings);
    CHECK(text.find("\"frame_rate\": 120 }") != std::string::npos && text.find("// mine") != std::string::npos);
    push_key(SDL_KEYDOWN, SDL_SCANCODE_G, kMenuKey);       /* greyed out */
    pump();
    CHECK(menu.picks == 2);
    p->overlay->open_controls(p->overlay->user);
    p->overlay->play_cue(p->overlay->user, 1);
    p->overlay->play_cue(p->overlay->user, 0);
    CHECK(menu.opened == 1);

    SDL_Event quit{};
    quit.type = SDL_QUIT;
    SDL_PushEvent(&quit);
    CHECK(pump() == 0 && seen.events.size() == 1 && seen.events[0].kind == SHATTERED_EVENT_QUIT);
    shattered_sdl2_close();

    section("SDL2 tables, no display and no sound device");
    set_env("SDL_VIDEODRIVER", "none of these");
    set_env("SDL_AUDIODRIVER", "none of these");
    std::string flag = "--game-dir", value = other_text;
    char* wrong_args[] = {program, &flag[0], &value[0], nullptr};
    p = shattered_sdl2_open(3, wrong_args, nullptr, 640, 360);
    CHECK(shattered_platform_check(p) == nullptr);
    w.native_handle(w.user, &native);
    w.drawable_size(w.user, &width, &height);
    CHECK(native.kind == SHATTERED_WINDOW_NONE && width == 640 && height == 360 && w.refresh_hz(w.user) == 0);
    in.set_pointer_captured(in.user, 1);
    w.set_fullscreen(w.user, 1);
    CHECK(pump() == 1);
    test_sound(*p->audio);
    p->overlay->play_cue(p->overlay->user, 1);
    p->overlay->open_controls(p->overlay->user);
    CHECK(ask(f.game_dir, f.user) == plain(disc));           /* the setting, behind a wrong argument */
    write_file(settings, "{}");
    CHECK(ask(f.game_dir, f.user).empty());
#ifndef _WIN32                                               /* the test's own _putenv_s is not Unicode */
    set_env("SHATTERED_GAME_DIR", utf8(disc.parent_path()));
    CHECK(ask(f.game_dir, f.user) == plain(disc));
    set_env("SHATTERED_GAME_DIR", "");
#endif
    shattered_sdl2_close();
}
#endif  /* WITH_SDL2 */

#ifdef SYNTHETIC_WITH_APPLE
void test_apple(const fs::path& work)
{
    section("Apple tables, no application");
    const shattered_paths_vtable& f = *shattered_apple_paths();
    const shattered_input_vtable& in = *shattered_apple_input();
    const shattered_overlay_vtable& o = *shattered_apple_overlay();
    /* The window and the sound have no table on the Mac yet. */
    const shattered_platform part = {nullptr, &in, nullptr, &f, &o};
    CHECK(std::string(shattered_platform_check(&part)) == "window: no table");
    CHECK(f.size == sizeof f && in.size == sizeof in && o.size == sizeof o);

    const fs::path library = work / "home" / "Library";
    CHECK(ask(f.saves, f.user) == plain(library / "Application Support" / "Shattered Dimensions" / "vfs"));
    CHECK(ask(f.cache, f.user) == plain(library / "Caches" / "Shattered Dimensions"));
    CHECK(ask(f.logs, f.user) == plain(library / "Logs" / "Shattered Dimensions"));
    CHECK(!ask(f.resources, f.user).empty());
    const fs::path disc = make_disc(work / "disc \xC3\xA4", "BLUS30499");
    const fs::path link = library / "Application Support" / "Shattered Dimensions" / "vfs" / "PS3_GAME";
    fs::remove(link);
    CHECK(ask(f.game_dir, f.user).empty() && ask(f.pick_game_dir, f.user).empty());
    fs::create_directories(link.parent_path());
    fs::create_directory_symlink(fs::absolute(disc), link);
    CHECK(ask(f.game_dir, f.user) == plain(link));
    set_env("SHATTERED_GAME_DIR", utf8(disc.parent_path()));
    CHECK(ask(f.game_dir, f.user) == plain(disc));
    set_env("SHATTERED_GAME_DIR", "");

    /* The name depends on this machine's keyboard, that there is one does not. */
    char name[32] = {};
    CHECK(in.key_name(in.user, 0x04, name, sizeof name) >= 1 && name[0]);
    CHECK(in.key_name(in.user, 0x2C, name, sizeof name) == 0 && in.key_name(in.user, 0x4000, name, sizeof name) == 0);
    CHECK(in.key_down(in.user, 0x04) == 0 && in.button_down(in.user, 0) == 0 && in.button_down(in.user, 200) == 0);
    float x = 9, y = 9;
    in.set_pointer_captured(in.user, 1);
    in.take_mouse_delta(in.user, &x, &y);
    in.set_pointer_captured(in.user, 0);
    CHECK(x == 0 && y == 0);
    Menu menu{&o};
    shattered_apple_set_handlers(&menu, Menu::picked, Menu::controls);
    menu.show();
    o.open_controls(o.user);
    o.play_cue(o.user, 1);
    CHECK(menu.opened == 1 && menu.picks == 0);
    shattered_apple_set_handlers(nullptr, nullptr, nullptr);
}
#endif

#ifdef SYNTHETIC_WITH_CORE
/* Both Rust libraries in one program, and the game's sound clock without a game. */
void test_core()
{
    section("shattered_core, sound clock");
    std::vector<uint64_t> arena(0x1000);
    ShatteredGuestMemory memory{};
    memory.base = reinterpret_cast<uint8_t*>(arena.data());
    CHECK(shattered_audio_init() == 0 && shattered_audio_init() == 0x80310701);
    uint64_t now = 1000000000;
    int calls = 0;
    for (const uint64_t end = now + 1000000000; now < end && calls < 10000; calls++) {
        const uint64_t wait = shattered_audio_pump(&memory, now);
        CHECK(wait <= 6000000);
        now += wait;
    }
    CHECK(calls >= 187 && calls < 1000);                     /* 187.5 blocks a second, without a device */
    float out[512];
    std::fill(std::begin(out), std::end(out), 1.0f);
    shattered_audio_read(out, 256);
    CHECK(std::all_of(std::begin(out), std::end(out), [](float s) { return s == 0; }));
    CHECK(shattered_audio_quit() == 0);
}
#endif

}  // namespace

#ifdef PS3RECOMP_RSX_VULKAN
/* What rsx_vulkan_backend.c calls instead of rsx_draw_engine_set_backend. */
extern "C" void synthetic_set_backend(const rsx_draw_backend* backend);
extern "C" void synthetic_set_backend(const rsx_draw_backend* backend)
{
    const rsx_draw_backend* old = s_vulkan_pass;
    s_vulkan_pass = backend ? shattered_render_passthrough(backend, nullptr) : nullptr;
    rsx_draw_engine_set_backend(s_vulkan_pass);
    if (!old) return;
    s_vulkan_dropped += shattered_render_dropped_draws(old);
    shattered_render_free(old);
}
#endif

int main(int argc, char** argv)
{
    fs::path work = "synthetic_boot_work";
    bool vulkan = false, required = false;
    for (int i = 1; i < argc; i++) {
        const std::string a = argv[i];
        if (a == "--work" && i + 1 < argc) work = argv[++i];
        else if (a == "--vulkan") vulkan = true;
        else if (a == "--require-vulkan") vulkan = required = true;
        else { std::fprintf(stderr, "usage: %s [--work DIR] [--vulkan | --require-vulkan]\n", argv[0]); return 2; }
    }
    work = fs::absolute(work);
    /* Nothing below may read or write the user's own folders. */
    const fs::path home = work / "home";
    fs::create_directories(home);
    const auto in_home = [&](const char* folder) { return (home / folder).make_preferred().string(); };
    set_env("HOME", home.string());
    set_env("XDG_CONFIG_HOME", in_home("config"));
    set_env("XDG_DATA_HOME", in_home("data"));
    set_env("XDG_CACHE_HOME", in_home("cache"));
    set_env("XDG_STATE_HOME", in_home("state"));
    set_env("APPDATA", in_home("Roaming"));
    set_env("LOCALAPPDATA", in_home("Local"));
    for (const char* name : {"PORT_CONTROLS_FILE", "PORT_FPS", "SHATTERED_GAME_DIR"}) set_env(name, "");
    s_guest.assign(2 * kGuestBytes, 0);

    test_engine();
    test_caps();
    test_controls(work);
    test_pipeline_list();
#ifdef WITH_SDL2
    test_sdl2(work, argv[0]);
#endif
#ifdef SYNTHETIC_WITH_APPLE
    test_apple(work);
#endif
#ifdef SYNTHETIC_WITH_CORE
    test_core();
#endif
    bool vulkan_ok = true;
#ifdef PS3RECOMP_RSX_VULKAN
    if (vulkan) vulkan_ok = test_vulkan(required);
#else
    if (vulkan) { std::printf("-- Vulkan: not in this build\n"); vulkan_ok = !required; }
#endif
    std::printf("synthetic boot: %d checks, %d failures%s\n", s_checks, s_failures, vulkan_ok ? "" : ", no Vulkan");
    return s_failures || !vulkan_ok ? 1 : 0;
}
