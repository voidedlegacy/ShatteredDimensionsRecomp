/* input_hooks.cpp -- keyboard and mouse inside the game, for every system.
 *
 * Actions flow natively into GameLogic's InputManagerSM2010 logical input table
 * (fn_308431b0 / fn_30844414 / fn_30751cd8, msg 0xE) so pressed/released edges,
 * holds, and input masks (cutscenes, menus, QTEs) work identically to native
 * engine inputs.
 *
 * Mouse camera turns Camera3rd (fn_30878394 & subclasses), Camera3rdCombat
 * (fn_308793d8), CameraCrawl (fn_3087e1d0), and Camera1st (fn_3088c6ec &
 * subclasses) directly by angle in radians before their native Update runs,
 * keeping pitch limits, wall collision, lock-on, and scripted cameras intact
 * with zero frame-rate dependence or drift.
 *
 * On-screen button prompts (WEBSWING, JUMP, etc.) are updated live at run
 * time via EBOOT's text-token table (APIGfx::SetToken 0x000DA4D4 -> 0x007823E0),
 * showing the bound key/mouse name when KB/M was last used and restoring the
 * original PS3 icon glyphs when a controller is used. */
#include "recompiled_gamelogic2/ppu_recomp.h"
#include "input_host.h"

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>
#include <unordered_map>
#include <vector>

extern "C" {
void port_button_art_refresh(void);      /* the system's: prompts drawn as pictures */
extern CellPadKbmPollFn g_pad_kbm_poll;
extern uint8_t* vm_base;
void ppu_register_function(uint64_t addr, void (*fn)(ppu_context*));
extern const func_entry function_table[];
extern const uint64_t function_table_count;
}

namespace {

/* ---- Guest memory & function lookup (same pattern as cheats.mm) --------- */
typedef void (*Fn)(ppu_context*);

constexpr uint16_t kPadL3 = 1u << 1;      /* CELL_PAD_CTRL_L3 */

float wrap_pi(float a)
{
    constexpr float kPi = 3.14159265358979323846f, kTwoPi = 6.28318530717958647692f;
    while (a < -kPi) a += kTwoPi;
    while (a >  kPi) a -= kTwoPi;
    return a;
}

uint32_t rd32(uint32_t a) { return vm_read32(a); }
uint16_t rd16(uint32_t a) { return vm_read16(a); }
uint8_t  rd8(uint32_t a)  { return vm_read8(a); }
float    rdf(uint32_t a)  { uint32_t u = vm_read32(a); float f; memcpy(&f, &u, 4); return f; }
void     wrf(uint32_t a, float f) { uint32_t u; memcpy(&u, &f, 4); vm_write32(a, u); }

Fn find_fn(uint32_t a)
{
    for (uint64_t i = 0; i < gl_function_table_count; i++)
        if (gl_function_table[i].addr == a) return gl_function_table[i].func;
    for (uint64_t i = 0; i < function_table_count; i++)
        if (function_table[i].addr == a) return function_table[i].func;
    return nullptr;
}

/* Verified EBOOT & GameLogic (BLUS30499) addresses */
constexpr uint32_t kEbootInputMgr       = 0x0075BB60u; /* +0x34 logic_cur, +0x38 logic_prev, +0x3C nb_logic, +0x5C active_mask */
constexpr uint32_t kEbootTokenTable     = 0x007823E0u; /* +0x04 count(<=64), +0x08+i*0x100 name, +0x4008+i*0x100 value (UTF-16BE) */
constexpr uint32_t kGlApiGfxPtr         = 0x30AA5164u; /* -> APIGraphics table (+0xC0 SetTextToken) */
constexpr uint32_t kGlApiInputPtr       = 0x30AA5168u; /* -> gpAPIInput function table */
constexpr uint32_t kGlInputMgrState     = 0x30A9AA38u; /* +0x00 nb_per_player, +0x04 nb_players, +0x08 player_arr */
constexpr uint32_t kGlCamEnabled        = 0x30A2AFA8u; /* u8: global camera input enabled */
constexpr uint32_t kGlCamInvertY        = 0x30AA6E3Cu; /* u8: in-game invert Y option */
constexpr uint32_t kGlCamInvertX        = 0x30AA6E3Du; /* u8: in-game invert X option */

/* Leaf virtual overrides (ppu_register_function intercepts indirect bctrl calls,
 * so subclass overrides that `bl` directly to their base must be hooked too). */
constexpr uint32_t kFnInputOnMsgLeaf    = 0x308431B0u; /* InputManagerSM2010::OnMessage (leaf) */
constexpr uint32_t kFnInputOnMsgMid     = 0x30844414u; /* InputManagerSM2010 base OnMessage */
constexpr uint32_t kFnInputOnMsgBase    = 0x30751CD8u; /* InputManager base OnMessage */
constexpr uint32_t kFnCam3rdUpdate      = 0x30878394u; /* Camera3rd::Update */
constexpr uint32_t kFnCam3rdSub1        = 0x3089A1BCu; /* Camera3rd subclass -> bl 0x30878394 */
constexpr uint32_t kFnCam3rdHero        = 0x3089F674u; /* CameraHero3rd -> bl 0x3089A1BC */
constexpr uint32_t kFnCam3rdSub2        = 0x308FC6C8u; /* Camera3rd subclass -> bl 0x30878394 */
constexpr uint32_t kFnCam3rdSub3        = 0x3065B16Cu; /* Camera3rd subclass -> bl 0x308FC6C8 */
constexpr uint32_t kFnCamCombatUpdate   = 0x308793D8u; /* Camera3rdCombat::Update */
constexpr uint32_t kFnCamCrawlUpdate    = 0x3087E1D0u; /* CameraCrawl::Update */
constexpr uint32_t kFnCam1stUpdate      = 0x3088C6ECu; /* Camera1st::Update */
constexpr uint32_t kFnCam1stSub1        = 0x30373098u; /* Camera1st subclass -> bl 0x3088C6EC */
constexpr uint32_t kFnCam1stSub2        = 0x3065A778u; /* Camera1st subclass -> bl 0x3088C6EC */

Fn g_real_input_msg[3]{};
Fn g_real_cam3rd[5]{};
Fn g_real_cam_combat  = nullptr;
Fn g_real_cam_crawl   = nullptr;
Fn g_real_cam_1st[3]{};
Fn g_real_set_token   = nullptr;
uint32_t g_set_token_toc = 0;

thread_local bool g_in_input_hook = false;
thread_local bool g_in_cam_hook   = false;

port_kbm::HookState g_state;
std::atomic<bool>&    g_native_actions_hooked = g_state.native_actions;
std::atomic<bool>&    g_pad_fallback_forced   = g_state.pad_fallback;
std::atomic<bool>&    g_pad_no_keyboard       = g_state.no_keyboard;
std::atomic<bool>&    g_trace                 = g_state.trace;
std::atomic<uint64_t> g_logic_frame{0};
std::atomic<uint64_t> g_direct_cam_frame{0};
std::atomic<uint64_t> g_cam_1st_frame{0};   /* the last one drawn through a first-person camera */

/* ---- Headless test injector (PORT_KBM_TEST_FILE) ------------------------
 * Lets automated headless tests inject keys and mouse deltas through
 * InputMapper's injectable InputSource without posting any real OS events.
 * File commands (one per line, truncated on read):
 *   key <vk> <frames>    -- hold physical key vk for N logical input frames
 *   mouse <dx> <dy>      -- add raw mouse delta (screen points)
 *   btn <0..4> <frames>  -- hold mouse button for N frames
 *   wheel <+1|-1>        -- emit one scroll wheel tick
 *   dt <scale>           -- override dt passed to Camera3rd::Update for testing */
struct TestInjector {
    std::mutex mu;
    bool     enabled = false;
    int      key_frames[128]{};
    int      btn_frames[8]{};
    float    cam_dt_override = 0.0f;
    char     path[512]{};

    static bool key_down(uint16_t vk, void* ctx)
    {
        auto* t = static_cast<TestInjector*>(ctx);
        return vk < 128 && t->key_frames[vk] > 0;
    }
    static bool mouse_down(uint16_t btn, void* ctx)
    {
        auto* t = static_cast<TestInjector*>(ctx);
        return btn < 8 && t->btn_frames[btn] > 0;
    }
    void poll_file()
    {
        if (!enabled || !path[0]) return;
        FILE* f = fopen(path, "r+");
        if (!f) return;
        char buf[256];
        bool had = false;
        while (fgets(buf, sizeof buf, f)) {
            had = true;
            char cmd[32]{};
            double a = 0, b = 0;
            if (sscanf(buf, "%31s %lf %lf", cmd, &a, &b) >= 2) {
                if (strcmp(cmd, "key") == 0 && a >= 0 && a < 128) {
                    key_frames[(int)a] = std::max(1, (int)b);
                    fprintf(stderr, "[kbm-test] inject key vk=%d frames=%d\n", (int)a, key_frames[(int)a]);
                } else if (strcmp(cmd, "btn") == 0 && a >= 0 && a < 8) {
                    btn_frames[(int)a] = std::max(1, (int)b);
                    fprintf(stderr, "[kbm-test] inject btn=%d frames=%d\n", (int)a, btn_frames[(int)a]);
                } else if (strcmp(cmd, "mouse") == 0) {
                    port_kbm::global_mapper().add_mouse_delta(a, b);
                    fprintf(stderr, "[kbm-test] inject mouse dx=%.2f dy=%.2f\n", a, b);
                } else if (strcmp(cmd, "wheel") == 0) {
                    port_kbm::global_mapper().add_wheel(a >= 0 ? 1 : -1);
                    fprintf(stderr, "[kbm-test] inject wheel %d\n", a >= 0 ? 1 : -1);
                } else if (strcmp(cmd, "dt") == 0) {
                    cam_dt_override = (float)a;
                    fprintf(stderr, "[kbm-test] cam_dt_override=%.5f\n", cam_dt_override);
                }
            } else {
                char arg1[64]{};
                int iv = 0;
                if (sscanf(buf, "%31s %63s %d", cmd, arg1, &iv) >= 3 && strcmp(cmd, "rebind") == 0) {
                    if (const auto* info = port_kbm::find_action_by_key(arg1)) {
                        port_kbm::global_mapper().set_binding(info->id, 0, port_kbm::Binding::key((uint16_t)iv));
                        fprintf(stderr, "[kbm-test] rebind %s -> vk=%d (%s)\n",
                                arg1, iv, port_kbm::binding_display_name(port_kbm::Binding::key((uint16_t)iv)).c_str());
                    }
                } else if (sscanf(buf, "%31s %63s", cmd, arg1) == 2 && strcmp(cmd, "device") == 0) {
                    if (strcmp(arg1, "pad") == 0) port_kbm::global_mapper().note_controller_activity();
                    else if (strcmp(arg1, "kbm") == 0) port_kbm::global_mapper().add_mouse_delta(0.001, 0.0);
                    fprintf(stderr, "[kbm-test] device -> %s\n", arg1);
                }
            }
        }
        if (had) {
            fflush(stderr);
            port_kbm::empty_file(f);
        }
        fclose(f);
    }
    void tick_frames()
    {
        if (!enabled) return;
        for (int& n : key_frames) if (n > 0) n--;
        for (int& n : btn_frames) if (n > 0) n--;
    }
} g_test_inj;

bool app_is_focused() { return g_test_inj.enabled || port_kbm::host_focused(); }

/* ---- Native logical-input injection (InputManagerSM2010::OnMessage) ----- */
void sync_prompt_tokens();
void write_logic_if_allowed(uint32_t logic_cur_ea, uint32_t nb_logic,
                            uint32_t entries_ea, uint32_t active_mask,
                            uint32_t id, float val)
{
    if (id >= nb_logic || val == 0.0f) return;
    if (entries_ea) {
        const uint32_t ent = entries_ea + id * 0x30u;
        const uint32_t mask = rd32(ent + 0x28u);
        if ((mask & active_mask) == 0) return;  /* masked out (cutscene/pause/QTE) */
        const uint16_t flags = rd16(ent + 0x2Cu);
        if (flags & 0x0C00u) return;            /* tutorial forced/locked override */
    }
    const float cur = rdf(logic_cur_ea + id * 4u);
    if (std::fabs(val) > std::fabs(cur))
        wrf(logic_cur_ea + id * 4u, val);
}

template <int N>
void input_on_message_hook(ppu_context* ctx)
{
    Fn real = g_real_input_msg[N];
    const uint32_t msg  = (uint32_t)ctx->gpr[4];
    const uint32_t args = (uint32_t)ctx->gpr[5];

    if (g_in_input_hook || msg != 0xEu || !args) {
        real(ctx);
        return;
    }
    g_in_input_hook = true;
    struct Guard { ~Guard() { g_in_input_hook = false; } } guard;

    const uint64_t frame = g_logic_frame.fetch_add(1, std::memory_order_relaxed) + 1;
    g_test_inj.poll_file();

    /* Detect live physical controller or PAD_FILE activity before running native map. */
    const uint32_t pad_cur_pp = rd32(args + 0x10u);
    if (pad_cur_pp) {
        const uint32_t pad0 = rd32(pad_cur_pp);
        if (pad0) {
            for (uint32_t i = 0; i < 20; i++) {
                if (std::fabs(rdf(pad0 + i * 4u)) > 0.05f) {
                    port_kbm::global_mapper().note_controller_activity();
                    break;
                }
            }
        }
    }

    /* Run InputManagerSM2010's native gamepad/PAD_FILE/override pass first. */
    real(ctx);

    if (g_pad_no_keyboard.load(std::memory_order_relaxed) ||
        g_pad_fallback_forced.load(std::memory_order_relaxed)) {
        g_test_inj.tick_frames();
        return;
    }

    const uint32_t nb_logic     = rd32(args + 0x04u);
    const uint32_t logic_cur_ea = rd32(args + 0x18u);
    if (!logic_cur_ea || nb_logic == 0) {
        g_test_inj.tick_frames();
        return;
    }

    /* Read InputManagerSM2010's per-player entry table to honor masks & locks. */
    uint32_t entries_ea = 0;
    const uint32_t player_arr = rd32(kGlInputMgrState + 8u);
    if (player_arr) {
        const uint32_t p0_flags = rd32(player_arr + 8u);
        if (p0_flags & 2u) { g_test_inj.tick_frames(); return; } /* player 0 disabled */
        entries_ea = rd32(player_arr + 0x0Cu);
    }
    const uint32_t active_mask = rd32(kEbootInputMgr + 0x5Cu);
    const bool focused = app_is_focused();

    auto& mapper = port_kbm::global_mapper();
    const auto st = mapper.poll_actions(focused);

    /* Fallback velocity camera only when no direct-angle camera hook ran recently
     * (e.g. exotic/minigame cameras like WebOfSkillsCamera or CameraGlide). */
    float cam_x = st.cam_x, cam_y = st.cam_y;
    const uint64_t last_cam = g_direct_cam_frame.load(std::memory_order_relaxed);
    if (frame > last_cam + 2) {
        float mnx = 0.0f, mny = 0.0f;
        mapper.poll_mouse_rate(focused, mnx, mny);
        cam_x = std::clamp(cam_x + mnx, -1.0f, 1.0f);
        cam_y = std::clamp(cam_y + mny, -1.0f, 1.0f);
    }

    auto put = [&](uint32_t id, float v) {
        write_logic_if_allowed(logic_cur_ea, nb_logic, entries_ea, active_mask, id, v);
    };
    auto btn = [&](port_kbm::Action a) -> float { return st.down[(int)a] ? 1.0f : 0.0f; };

    /* Menu & shared logical inputs (verified in fn_3075285c) */
    const float f_cross    = btn(port_kbm::Action::Cross);
    const float f_circle   = btn(port_kbm::Action::Circle);
    const float f_square   = btn(port_kbm::Action::Square);
    const float f_triangle = btn(port_kbm::Action::Triangle);
    const float f_l2       = btn(port_kbm::Action::L2);
    const float f_r2       = btn(port_kbm::Action::R2);
    const float f_l1       = btn(port_kbm::Action::L1);
    const float f_r1       = btn(port_kbm::Action::R1);
    const float f_start    = btn(port_kbm::Action::Start);
    const float f_select   = btn(port_kbm::Action::Select);
    const float f_r3       = btn(port_kbm::Action::R3);
    const float f_du       = btn(port_kbm::Action::DpadUp);
    const float f_dd       = btn(port_kbm::Action::DpadDown);
    const float f_dl       = btn(port_kbm::Action::DpadLeft);
    const float f_dr       = btn(port_kbm::Action::DpadRight);

    put(0x02, f_start);
    put(0x03, f_cross); put(0x05, f_cross); put(0x08, f_cross);
    put(0x09, f_circle); put(0x0A, f_circle);
    put(0x0B, f_start); put(0x0C, f_select);
    put(0x0D, f_l1);    put(0x0E, f_r1);
    put(0x0F, f_square); put(0x10, f_triangle);

    const float menu_x = std::clamp(st.move_x + f_dr - f_dl, -1.0f, 1.0f);
    const float menu_y = std::clamp(st.move_y + f_dd - f_du, -1.0f, 1.0f);
    put(0x06, menu_x);
    put(0x07, menu_y);
    if (f_dl > 0.0f || st.move_x < -0.75f || cam_x < -0.75f) put(0x18, 1.0f);
    if (f_dd > 0.0f || st.move_y >  0.75f || cam_y >  0.75f) put(0x19, 1.0f);
    if (f_dr > 0.0f || st.move_x >  0.75f || cam_x >  0.75f) put(0x1A, 1.0f);
    if (f_du > 0.0f || st.move_y < -0.75f || cam_y < -0.75f) put(0x1B, 1.0f);

    /* Gameplay logical inputs (verified in fn_30844a98) */
    put(0x1D, st.move_x);
    put(0x1E, st.move_y);
    put(0x1F, cam_x);
    put(0x20, cam_y);
    put(0x21, f_r3);
    put(0x22, f_triangle);
    put(0x23, f_square);  put(0x27, f_square);
    put(0x24, f_circle);  put(0x25, f_circle); put(0x32, f_circle);
    put(0x29, f_l2);      put(0x33, f_l2);     put(0x44, f_l2);
    put(0x2A, f_r1);      put(0x36, f_r1);
    put(0x2B, f_cross);   put(0x30, f_cross);  put(0x3B, f_cross); put(0x43, f_cross);
    put(0x2C, f_triangle); put(0x4A, f_triangle);
    put(0x2D, f_r2);      put(0x2E, f_r2);     put(0x34, f_r2);
    put(0x2F, std::max(f_l1, f_r1));
    put(0x31, st.move_x);
    put(0x35, f_l1);      put(0x41, f_l1);
    put(0x3C, st.move_x); put(0x3D, -st.move_y);
    /* The right stick of the first-person fights: full strength from the keys, and a flick
     * of the mouse, which everywhere else the first-person camera hook keeps to itself. */
    float fist_x = btn(port_kbm::Action::CamRight) - btn(port_kbm::Action::CamLeft);
    float fist_y = btn(port_kbm::Action::CamDown) - btn(port_kbm::Action::CamUp);
    if (frame <= g_cam_1st_frame.load(std::memory_order_relaxed) + 2) {
        float mnx = 0.0f, mny = 0.0f;
        mapper.poll_mouse_rate(focused, mnx, mny);
        fist_x = std::clamp(fist_x + mnx, -1.0f, 1.0f);
        fist_y = std::clamp(fist_y + mny, -1.0f, 1.0f);
    }
    put(0x3E, fist_x);    put(0x3F, -fist_y);
    put(0x40, f_dd);      /* Spider-Sense */
    put(0x45, f_r3);
    put(0x46, st.move_x); put(0x47, st.move_y);
    put(0x48, f_select);  /* Web of Destiny */
    put(0x49, std::max(f_l2, f_r2));
    put(0x4B, st.move_x); put(0x4C, st.move_y); put(0x4D, cam_y);

    if (g_trace.load(std::memory_order_relaxed) && st.any_active) {
        fprintf(stderr, "[kbm-native] frame=%llu mask=0x%X move=(%.2f,%.2f) jump=%.0f atk=%.0f swing=%.0f\n",
                (unsigned long long)frame, active_mask, st.move_x, st.move_y, f_cross, f_square, f_r2);
    }
    sync_prompt_tokens();
    g_test_inj.tick_frames();
}

/* ---- Native direct-angle mouse camera hooks ----------------------------- */
bool camera_input_allowed()
{
    if (g_pad_no_keyboard.load(std::memory_order_relaxed)) return false;
    if (g_pad_fallback_forced.load(std::memory_order_relaxed)) return false;
    if (!app_is_focused()) return false;
    if ((rd32(kEbootInputMgr + 0x5Cu) & 0x10u) == 0) return false;
    if (rd8(kGlCamEnabled) == 0) return false;
    return true;
}

void apply_cam3rd_mouse(uint32_t self, bool is_combat, float dt)
{
    g_direct_cam_frame.store(g_logic_frame.load(std::memory_order_relaxed), std::memory_order_relaxed);
    if (!camera_input_allowed()) {
        port_kbm::global_mapper().take_camera_angle_delta(false);
        return;
    }
    /* Respect locked scripted / auto-orient transitions (fn_30877364: 0x2bc && 0x2be). */
    if (rd8(self + 0x2BCu) != 0 && rd8(self + 0x2BEu) != 0) {
        port_kbm::global_mapper().take_camera_angle_delta(false);
        return;
    }
    const bool inv_x = rd8(kGlCamInvertX) != 0;
    const bool inv_y = rd8(kGlCamInvertY) != 0;
    const auto d = port_kbm::global_mapper().take_camera_angle_delta(true, inv_x, inv_y);
    static int post_log = 0;
    if (!d.moved) {
        if (g_test_inj.enabled && post_log > 0) {
            post_log--;
            fprintf(stderr, "[kbm-cam] %s post-stop dt=%.5f yaw=%.5f pitch=%.5f vel=(%.4f,%.4f)\n",
                    is_combat ? "Camera3rdCombat" : "Camera3rd", dt,
                    rdf(self + 0x274u), rdf(self + 0x278u), rdf(self + 0x280u), rdf(self + 0x284u));
            fflush(stderr);
        }
        return;
    }
    if (g_test_inj.enabled) post_log = 2;

    const float old_yaw   = rdf(self + 0x274u);
    const float old_pitch = rdf(self + 0x278u);
    const float min_p     = rdf(self + 0x1F8u);
    const float max_p     = rdf(self + 0x1FCu);

    const float new_yaw   = wrap_pi(old_yaw + d.yaw);
    float new_pitch = old_pitch + d.pitch;
    if (min_p <= max_p) new_pitch = std::clamp(new_pitch, min_p, max_p);

    wrf(self + 0x274u, new_yaw);
    wrf(self + 0x278u, new_pitch);
    /* Zero residual stick velocity so the camera stops the instant the mouse stops. */
    wrf(self + 0x280u, 0.0f);
    wrf(self + 0x284u, 0.0f);
    /* Reset auto-follow cooldown (checked by vtable+0x68/+0x6c) and clear gentle auto-align. */
    wrf(self + 0x298u, rdf(self + 0x224u));
    vm_write8(self + 0x2BCu, 0);
    if (is_combat) {
        wrf(self + 0x330u, rdf(self + 0x2D8u));
        wrf(self + 0x334u, rdf(self + 0x2DCu));
    }

    if (g_trace.load(std::memory_order_relaxed) || g_test_inj.enabled) {
        fprintf(stderr, "[kbm-cam] %s dt=%.5f yaw: %.5f -> %.5f (d=%.5f) pitch: %.5f -> %.5f (lim=[%.3f,%.3f])\n",
                is_combat ? "Camera3rdCombat" : "Camera3rd", dt,
                old_yaw, new_yaw, d.yaw, old_pitch, new_pitch, min_p, max_p);
        fflush(stderr);
    }
}

template <int N>
void cam3rd_hook(ppu_context* ctx)
{
    if (g_in_cam_hook) { g_real_cam3rd[N](ctx); return; }
    g_in_cam_hook = true;
    struct Guard { ~Guard() { g_in_cam_hook = false; } } guard;

    if (g_test_inj.enabled && g_test_inj.cam_dt_override > 0.0f)
        ctx->fpr[1] = g_test_inj.cam_dt_override;
    const uint32_t self = (uint32_t)ctx->gpr[3];
    const float dt = (float)ctx->fpr[1];
    apply_cam3rd_mouse(self, false, dt);
    g_real_cam3rd[N](ctx);
}

void cam_combat_hook(ppu_context* ctx)
{
    if (g_in_cam_hook) { g_real_cam_combat(ctx); return; }
    g_in_cam_hook = true;
    struct Guard { ~Guard() { g_in_cam_hook = false; } } guard;

    if (g_test_inj.enabled && g_test_inj.cam_dt_override > 0.0f)
        ctx->fpr[1] = g_test_inj.cam_dt_override;
    const uint32_t self = (uint32_t)ctx->gpr[3];
    const float dt = (float)ctx->fpr[1];
    apply_cam3rd_mouse(self, true, dt);
    g_real_cam_combat(ctx);
}

void cam_crawl_hook(ppu_context* ctx)
{
    if (g_in_cam_hook) { g_real_cam_crawl(ctx); return; }
    g_in_cam_hook = true;
    struct Guard { ~Guard() { g_in_cam_hook = false; } } guard;

    const uint32_t self = (uint32_t)ctx->gpr[3];
    g_direct_cam_frame.store(g_logic_frame.load(std::memory_order_relaxed), std::memory_order_relaxed);
    if (camera_input_allowed()) {
        const auto d = port_kbm::global_mapper().take_camera_angle_delta(
            true, rd8(kGlCamInvertX) != 0, rd8(kGlCamInvertY) != 0);
        if (d.moved) {
            const float yaw   = wrap_pi(rdf(self + 0x194u) + d.yaw);
            /* CameraCrawl adds +cam_y (not -cam_y) to pitch, clamped [-1.3963, 1.1345]. */
            const float pitch = std::clamp(rdf(self + 0x198u) - d.pitch, -1.3963f, 1.1345f);
            wrf(self + 0x194u, yaw);   wrf(self + 0x19Cu, yaw);
            wrf(self + 0x198u, pitch); wrf(self + 0x1A0u, pitch);
            wrf(self + 0x1A8u, 0.0f);
        }
    } else {
        port_kbm::global_mapper().take_camera_angle_delta(false);
    }
    g_real_cam_crawl(ctx);
}

template <int N>
void cam_1st_hook(ppu_context* ctx)
{
    if (g_in_cam_hook) { g_real_cam_1st[N](ctx); return; }
    g_in_cam_hook = true;
    struct Guard { ~Guard() { g_in_cam_hook = false; } } guard;

    const uint32_t self = (uint32_t)ctx->gpr[3];
    g_direct_cam_frame.store(g_logic_frame.load(std::memory_order_relaxed), std::memory_order_relaxed);
    g_cam_1st_frame.store(g_logic_frame.load(std::memory_order_relaxed), std::memory_order_relaxed);
    if (camera_input_allowed()) {
        const auto d = port_kbm::global_mapper().take_camera_angle_delta(
            true, rd8(kGlCamInvertX) != 0, rd8(kGlCamInvertY) != 0);
        if (d.moved) {
            /* Camera1st clamps 0x254 (yaw) and 0x258 (pitch) inside g_real_cam_1st. */
            wrf(self + 0x254u, rdf(self + 0x254u) + d.yaw);
            wrf(self + 0x258u, rdf(self + 0x258u) + d.pitch);
        }
    } else {
        port_kbm::global_mapper().take_camera_angle_delta(false);
    }
    g_real_cam_1st[N](ctx);
}

/* ---- Part 3: Runtime on-screen prompt token substitution ----------------
 * EBOOT's text renderer substitutes \TOKEN\ macros (e.g. "Hold \WEBSWING\ to
 * web-swing") from the 64-entry UTF-16BE table at 0x007823E0 populated by
 * APIGfx::SetToken (0x000DA4D4 -> func_002950E4). We capture the game's
 * original PS3 icon glyphs on registration and update the table in place
 * whenever the active input device or key bindings change. */
std::mutex g_tok_mu;
std::unordered_map<std::string, std::vector<uint16_t>> g_orig_tokens;
std::atomic<bool> g_tokens_dirty{false};

std::string read_utf16be_ascii(uint32_t ea, int max_chars = 63)
{
    std::string s;
    for (int i = 0; i < max_chars; i++) {
        const uint16_t ch = rd16(ea + (uint32_t)i * 2u);
        if (!ch) break;
        s.push_back(ch < 128 ? (char)ch : '?');
    }
    return s;
}

void write_utf16be(uint32_t ea, const uint16_t* data, size_t len)
{
    const size_t n = std::min<size_t>(len, 126);
    for (size_t i = 0; i < n; i++) vm_write16(ea + (uint32_t)i * 2u, data[i]);
    vm_write16(ea + (uint32_t)n * 2u, 0);
}

/* The labels come from binding_display_name and are valid UTF-8. */
void write_utf16be_utf8(uint32_t ea, const std::string& utf8)
{
    std::vector<uint16_t> out;
    for (size_t i = 0; i < utf8.size(); ) {
        const uint8_t lead = (uint8_t)utf8[i++];
        const int more = lead < 0x80 ? 0 : lead < 0xE0 ? 1 : lead < 0xF0 ? 2 : 3;
        uint32_t cp = more == 0 ? lead : lead & (0x3Fu >> more);
        for (int k = 0; k < more; k++) {
            if (i >= utf8.size() || ((uint8_t)utf8[i] & 0xC0) != 0x80) return;
            cp = (cp << 6) | ((uint8_t)utf8[i++] & 0x3Fu);
        }
        if (cp >= 0x10000) {
            out.push_back((uint16_t)(0xD800 + ((cp - 0x10000) >> 10)));
            cp = 0xDC00 + ((cp - 0x10000) & 0x3FF);
        }
        out.push_back((uint16_t)cp);
    }
    write_utf16be(ea, out.data(), out.size());
}

bool format_kbm_token(const std::string& tok, std::string& out)
{
    using A = port_kbm::Action;
    auto& m = port_kbm::global_mapper();
    auto key = [&](A a) { return "[" + m.primary_binding_name(a) + "]"; };
    auto move4 = [&]() {
        return "[" + m.primary_binding_name(A::MoveForward) + "/" +
               m.primary_binding_name(A::MoveLeft) + "/" +
               m.primary_binding_name(A::MoveBack) + "/" +
               m.primary_binding_name(A::MoveRight) + "]";
    };

    if (tok == "WEBSWING" || tok == "WEBZIP" || tok == "WEBOFSKILLSZOOM") { out = key(A::R2); return true; }
    if (tok == "JUMP" || tok == "SPEEDBOOST" || tok == "MENUSELECT")      { out = key(A::Cross); return true; }
    if (tok == "PUNCH" || tok == "MENUOPT1")                              { out = key(A::Square); return true; }
    if (tok == "VERTPUNCH" || tok == "FOCUSEVENT" || tok == "TOGGLETRACK" || tok == "MENUOPT2") { out = key(A::Triangle); return true; }
    if (tok == "GRAB" || tok == "MENUBACK" || tok == "MENUCANCEL")        { out = key(A::Circle); return true; }
    if (tok == "BLOCK")                                                   { out = key(A::L2); return true; }
    if (tok == "ROLLDODGE")                                               { out = "[" + m.primary_binding_name(A::L2) + " + " + m.primary_binding_name(A::Cross) + "]"; return true; }
    if (tok == "WEBNUGGET" || tok == "MENUNEXTPAGE")                      { out = key(A::R1); return true; }
    if (tok == "RAGEMODE" || tok == "MENUPREVPAGE")                       { out = key(A::L1); return true; }
    if (tok == "SPIDERSENSE")                                             { out = key(A::DpadDown); return true; }
    if (tok == "WEBOFSKILLS")                                             { out = key(A::Select); return true; }
    if (tok == "CAMRESET")                                                { out = key(A::R3); return true; }
    if (tok == "PRESSSTART" || tok == "MENUSTART")                        { out = key(A::Start); return true; }
    if (tok == "HEROMOVEX" || tok == "HEROMOVEY" || tok == "MENUX" || tok == "MENUY" ||
        tok == "FIGURINEROTATE" || tok == "FIGURINEZOOM")                 { out = move4(); return true; }
    if (tok == "ESCAPEGRAB")                                              { out = "[" + m.primary_binding_name(A::MoveLeft) + "/" + m.primary_binding_name(A::MoveRight) + "]"; return true; }
    if (tok == "CAMMOVEX" || tok == "CAMMOVEY" || tok == "FIGURINEPAN")   { out = "[Mouse]"; return true; }
    /* First-person fights: each fist is a stick, the dodge is both of them down (icons 0x516-0x51D). */
    if (tok == "FPJABLEFT")       { out = key(A::MoveForward); return true; }
    if (tok == "FPJABRIGHT")      { out = key(A::CamUp); return true; }
    if (tok == "FPHOOKLEFT")      { out = key(A::MoveLeft); return true; }
    if (tok == "FPHOOKRIGHT")     { out = key(A::CamRight); return true; }
    if (tok == "FPOVERHEADLEFT")  { out = key(A::MoveRight); return true; }
    if (tok == "FPOVERHEADRIGHT") { out = key(A::CamLeft); return true; }
    if (tok == "FPDODGE")         { out = "[" + m.primary_binding_name(A::MoveBack) + " + " + m.primary_binding_name(A::CamDown) + "]"; return true; }
    return false;
}

void sync_prompt_tokens()
{
    if (!vm_base || !g_real_set_token) return;
    static port_kbm::InputDevice last_applied_dev = port_kbm::InputDevice::Controller;
    static uint64_t last_applied_ver = 0;

    auto& m = port_kbm::global_mapper();
    const auto dev = m.last_device();
    const uint64_t ver = m.config_version();
    const bool dirty = g_tokens_dirty.exchange(false, std::memory_order_acq_rel);
    if (!dirty && dev == last_applied_dev && ver == last_applied_ver) return;

    const uint32_t count = std::min<uint32_t>(rd32(kEbootTokenTable + 4u), 64u);
    if (count == 0) return;

    std::lock_guard<std::mutex> lk(g_tok_mu);
    int updated = 0;
    for (uint32_t i = 0; i < count; i++) {
        const uint32_t name_ea = kEbootTokenTable + 0x08u + i * 0x100u;
        const uint32_t val_ea  = kEbootTokenTable + 0x4008u + i * 0x100u;
        const std::string tok  = read_utf16be_ascii(name_ea);
        if (tok.empty()) continue;

        if (dev == port_kbm::InputDevice::KeyboardMouse) {
            std::string label;
            if (format_kbm_token(tok, label)) {
                write_utf16be_utf8(val_ea, label);
                updated++;
            }
        } else {
            auto it = g_orig_tokens.find(tok);
            if (it != g_orig_tokens.end()) {
                write_utf16be(val_ea, it->second.data(), it->second.size());
                updated++;
            }
        }
    }
    if (dev != last_applied_dev || ver != last_applied_ver) port_button_art_refresh();
    last_applied_dev = dev;
    last_applied_ver = ver;
    if (g_trace.load(std::memory_order_relaxed) || g_test_inj.enabled) {
        fprintf(stderr, "[kbm-prompt] synced %d/%u tokens for %s (ver=%llu)\n",
                updated, count,
                dev == port_kbm::InputDevice::KeyboardMouse ? "KeyboardMouse" : "Controller",
                (unsigned long long)ver);
        fflush(stderr);
    }
}

void set_text_token_hook(ppu_context* ctx)
{
    const uint32_t tok_ea = (uint32_t)ctx->gpr[3];
    const uint32_t val_ea = (uint32_t)ctx->gpr[4];
    g_real_set_token(ctx);
    if (!tok_ea || !val_ea) return;

    const std::string name = read_utf16be_ascii(tok_ea);
    if (name.empty()) return;
    std::vector<uint16_t> orig;
    for (int i = 0; i < 126; i++) {
        const uint16_t ch = rd16(val_ea + (uint32_t)i * 2u);
        if (!ch) break;
        orig.push_back(ch);
    }
    {
        std::lock_guard<std::mutex> lk(g_tok_mu);
        g_orig_tokens[name] = std::move(orig);
    }
    g_tokens_dirty.store(true, std::memory_order_release);
}

/* ---- cellPad fallback hook ---------------------------------------------- */
void cellpad_kbm_hook(CellPadKbmState* out, int focused)
{
    g_state.last_pad_poll_us.store(port_kbm::host_now_us(nullptr), std::memory_order_relaxed);
    if (!focused) {
        port_kbm::global_mapper().clear_motion();
        port_kbm::host_release_pointer();
        return;
    }
    /* When native logical-input hooks are active, keep cellPad clean so pad_cur[0]
     * reflects only real controllers / PAD_FILE. L3 (not in fn_30844a98) still
     * passes through cleanly if bound and pressed. */
    if (g_native_actions_hooked.load(std::memory_order_acquire) &&
        !g_pad_fallback_forced.load(std::memory_order_relaxed)) {
        const auto st = port_kbm::global_mapper().poll_actions(app_is_focused());
        if (st.down[(int)port_kbm::Action::L3]) out->buttons |= kPadL3;
        return;
    }
    port_kbm::global_mapper().poll_pad(out, app_is_focused());
}

void try_install_game_hooks()
{
    static bool hooked = false;
    if (hooked) return;
    /* Wait until GameLogic has initialized its gpAPIInput table pointer. */
    if (!vm_base || !rd32(kGlApiInputPtr)) return;
    hooked = true;

    auto wrap = [](uint32_t addr, Fn with, Fn& real, const char* name) {
        Fn f = find_fn(addr);
        fprintf(stderr, "[kbm] hook %-20s 0x%08X -> %s\n", name, addr, f ? "ok" : "MISSING");
        if (f) {
            real = f;
            std::atomic_thread_fence(std::memory_order_seq_cst);
            ppu_register_function(addr, with);
        }
    };

    wrap(kFnInputOnMsgLeaf,  input_on_message_hook<0>, g_real_input_msg[0], "InputMgr::OnMsgLeaf");
    wrap(kFnInputOnMsgMid,   input_on_message_hook<1>, g_real_input_msg[1], "InputMgr::OnMsgMid");
    wrap(kFnInputOnMsgBase,  input_on_message_hook<2>, g_real_input_msg[2], "InputMgr::OnMsgBase");

    wrap(kFnCam3rdUpdate,    cam3rd_hook<0>,           g_real_cam3rd[0],    "Camera3rd::Update");
    wrap(kFnCam3rdSub1,      cam3rd_hook<1>,           g_real_cam3rd[1],    "Camera3rd::Sub1");
    wrap(kFnCam3rdHero,      cam3rd_hook<2>,           g_real_cam3rd[2],    "Camera3rd::Hero");
    wrap(kFnCam3rdSub2,      cam3rd_hook<3>,           g_real_cam3rd[3],    "Camera3rd::Sub2");
    wrap(kFnCam3rdSub3,      cam3rd_hook<4>,           g_real_cam3rd[4],    "Camera3rd::Sub3");
    wrap(kFnCamCombatUpdate, cam_combat_hook,          g_real_cam_combat,   "CameraCombat::Update");
    wrap(kFnCamCrawlUpdate,  cam_crawl_hook,           g_real_cam_crawl,    "CameraCrawl::Update");
    wrap(kFnCam1stUpdate,    cam_1st_hook<0>,          g_real_cam_1st[0],   "Camera1st::Update");
    wrap(kFnCam1stSub1,      cam_1st_hook<1>,          g_real_cam_1st[1],   "Camera1st::Sub1");
    wrap(kFnCam1stSub2,      cam_1st_hook<2>,          g_real_cam_1st[2],   "Camera1st::Sub2");

    if (const uint32_t gfx = rd32(kGlApiGfxPtr)) {
        const uint32_t opd = rd32(gfx + 0xC0u);
        const uint32_t fn  = opd ? rd32(opd) : 0;
        g_set_token_toc    = opd ? rd32(opd + 4u) : 0;
        if (fn) wrap(fn, set_text_token_hook, g_real_set_token, "APIGfx::SetToken");
    }

    if (g_real_input_msg[0])
        g_native_actions_hooked.store(true, std::memory_order_release);
}

}  // namespace

port_kbm::HookState& port_kbm::hook_state() { return g_state; }

void port_kbm::hooks_poll() { try_install_game_hooks(); }

void port_kbm::hooks_start()
{
    const char* nokb = getenv("PAD_NO_KEYBOARD");
    g_pad_no_keyboard.store(nokb && *nokb && strcmp(nokb, "0") != 0, std::memory_order_release);
    g_pad_fallback_forced.store(getenv("PORT_KBM_PAD_FALLBACK") != nullptr, std::memory_order_release);
    g_trace.store(getenv("PORT_KBM_TRACE") != nullptr, std::memory_order_release);

    auto& m = global_mapper();
    m.load(controls_file_path());

    if (const char* tf = getenv("PORT_KBM_TEST_FILE"); tf && *tf) {
        g_test_inj.enabled = true;
        g_state.injected.store(true, std::memory_order_release);
        strncpy(g_test_inj.path, tf, sizeof g_test_inj.path - 1);
        InputSource src{};
        src.key_down   = TestInjector::key_down;
        src.mouse_down = TestInjector::mouse_down;
        src.now_us     = host_now_us;
        src.ctx        = &g_test_inj;
        m.set_source(src);
        fprintf(stderr, "[kbm] test injector active: %s\n", g_test_inj.path);
    }
    g_pad_kbm_poll = cellpad_kbm_hook;
}
