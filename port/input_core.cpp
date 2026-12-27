/* input_core.cpp -- the actions, their bindings and InputMapper, for every system.
 *
 * What a system has to answer itself is in input_host.h. Key codes are macOS
 * virtual key codes everywhere; input_sdl2.cpp translates at its edge. */
#include "input_host.h"

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstring>

namespace port_kbm {
namespace {

/* CELL_PAD_CTRL_* bits (identical to libs/input/cellPad.h). */
constexpr uint16_t kPadSelect   = 1u << 0;
constexpr uint16_t kPadL3       = 1u << 1;
constexpr uint16_t kPadR3       = 1u << 2;
constexpr uint16_t kPadStart    = 1u << 3;
constexpr uint16_t kPadUp       = 1u << 4;
constexpr uint16_t kPadRight    = 1u << 5;
constexpr uint16_t kPadDown     = 1u << 6;
constexpr uint16_t kPadLeft     = 1u << 7;
constexpr uint16_t kPadL2       = 1u << 8;
constexpr uint16_t kPadR2       = 1u << 9;
constexpr uint16_t kPadL1       = 1u << 10;
constexpr uint16_t kPadR1       = 1u << 11;
constexpr uint16_t kPadTriangle = 1u << 12;
constexpr uint16_t kPadCircle   = 1u << 13;
constexpr uint16_t kPadCross    = 1u << 14;
constexpr uint16_t kPadSquare   = 1u << 15;

const ActionInfo kActionTable[kActionCount] = {
    { Action::MoveForward, "move_forward", "Move Forward",             "Left Stick Up",    "Movement",           0 },
    { Action::MoveBack,    "move_back",    "Move Backward",            "Left Stick Down",  "Movement",           0 },
    { Action::MoveLeft,    "move_left",    "Move Left",                "Left Stick Left",  "Movement",           0 },
    { Action::MoveRight,   "move_right",   "Move Right",               "Left Stick Right", "Movement",           0 },
    { Action::CamUp,       "cam_up",       "Camera Up",                "Right Stick Up",   "Camera",             0 },
    { Action::CamDown,     "cam_down",     "Camera Down",              "Right Stick Down", "Camera",             0 },
    { Action::CamLeft,     "cam_left",     "Camera Left",              "Right Stick Left", "Camera",             0 },
    { Action::CamRight,    "cam_right",    "Camera Right",             "Right Stick Right","Camera",             0 },
    { Action::R3,          "r3",           "Center Camera",            "R3",               "Camera",             kPadR3 },
    { Action::Cross,       "cross",        "Jump",                     "Cross (×)",        "Combat & Abilities", kPadCross },
    { Action::Square,      "square",       "Fast Attack",              "Square (□)",       "Combat & Abilities", kPadSquare },
    { Action::Triangle,    "triangle",     "Strong Attack",            "Triangle (△)",     "Combat & Abilities", kPadTriangle },
    { Action::Circle,      "circle",       "Grab / Web Grab",          "Circle (○)",       "Combat & Abilities", kPadCircle },
    { Action::R2,          "r2",           "Web Swing / Web Zip",      "R2",               "Combat & Abilities", kPadR2 },
    { Action::L2,          "l2",           "Defensive Stance / Dodge", "L2",               "Combat & Abilities", kPadL2 },
    { Action::R1,          "r1",           "Web Shot",                 "R1",               "Combat & Abilities", kPadR1 },
    { Action::L1,          "l1",           "Rage / Accelerated Vision","L1",               "Combat & Abilities", kPadL1 },
    { Action::DpadDown,    "dpad_down",    "Spider-Sense",             "D-Pad Down",       "Combat & Abilities", kPadDown },
    { Action::L3,          "l3",           "Left Stick Click",         "L3",               "Combat & Abilities", kPadL3 },
    { Action::Start,       "start",        "Pause",                    "Start",            "Menus & D-Pad",      kPadStart },
    { Action::Select,      "select",       "Web of Destiny",           "Select",           "Menus & D-Pad",      kPadSelect },
    { Action::DpadUp,      "dpad_up",      "D-Pad Up",                 "D-Pad Up",         "Menus & D-Pad",      kPadUp },
    { Action::DpadLeft,    "dpad_left",    "D-Pad Left",               "D-Pad Left",       "Menus & D-Pad",      kPadLeft },
    { Action::DpadRight,   "dpad_right",   "D-Pad Right",              "D-Pad Right",      "Menus & D-Pad",      kPadRight },
};

/* Keys 5-9 belong to cheats.mm. */
struct CheatKey { uint16_t vk; const char* label; };
constexpr CheatKey kCheatKeys[] = {
    { 23, "God Mode (5)" },
    { 22, "One-Hit Kills (6)" },
    { 26, "Slow Motion (7)" },
    { 28, "Fast Forward (8)" },
    { 25, "Add 5,000 Spider Essence (9)" },
};

}  // namespace

uint64_t host_now_us(void*)
{
    return (uint64_t)std::chrono::duration_cast<std::chrono::microseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
}

const ActionInfo& action_info(Action a)
{
    const int i = std::clamp(static_cast<int>(a), 0, kActionCount - 1);
    return kActionTable[i];
}

const ActionInfo* find_action_by_key(const char* json_key)
{
    if (!json_key) return nullptr;
    for (int i = 0; i < kActionCount; i++)
        if (strcmp(kActionTable[i].json_key, json_key) == 0) return &kActionTable[i];
    return nullptr;
}

const char* cheat_key_warning(Binding b)
{
    if (b.kind != BindKind::Key) return nullptr;
    for (const auto& ck : kCheatKeys)
        if (ck.vk == b.code) return ck.label;
    return nullptr;
}

std::string binding_display_name(Binding b)
{
    switch (b.kind) {
    case BindKind::None:
        return "—";
    case BindKind::Key:
        return key_name_for_layout(b.code);
    case BindKind::MouseButton:
        switch (b.code) {
        case 0: return "Left Click";
        case 1: return "Right Click";
        case 2: return "Middle Click";
        case 3: return "Mouse 4";
        case 4: return "Mouse 5";
        default: {
            char buf[24];
            snprintf(buf, sizeof buf, "Mouse %u", (unsigned)(b.code + 1));
            return buf;
        }
        }
    case BindKind::MouseWheel:
        return b.code == 0 ? "Wheel Up" : "Wheel Down";
    }
    return "—";
}

Config default_config()
{
    Config c{};
    auto set = [&](Action a, Binding b0, Binding b1 = {}) {
        const int i = static_cast<int>(a);
        c.bindings[i][0] = b0;
        c.bindings[i][1] = b1;
    };
    /* Movement (WASD) */
    set(Action::MoveForward, Binding::key(13));                     /* W */
    set(Action::MoveBack,    Binding::key(1));                      /* S */
    set(Action::MoveLeft,    Binding::key(0));                      /* A */
    set(Action::MoveRight,   Binding::key(2));                      /* D */
    /* Camera (Mouse always turns camera; arrows kept as keyboard fallback) */
    set(Action::CamUp,       Binding::key(126));                    /* Up Arrow */
    set(Action::CamDown,     Binding::key(125));                    /* Down Arrow */
    set(Action::CamLeft,     Binding::key(123));                    /* Left Arrow */
    set(Action::CamRight,    Binding::key(124));                    /* Right Arrow */
    set(Action::R3,          Binding::mouse(2), Binding::key(9));   /* Middle Click, V */
    /* Combat & abilities (confirmed from Common.pkz Menu_ControlPS3-LayoutA_D) */
    set(Action::Cross,       Binding::key(49));                     /* Space */
    set(Action::Square,      Binding::mouse(0), Binding::key(38));  /* Left Click, J */
    set(Action::Triangle,    Binding::mouse(1), Binding::key(40));  /* Right Click, K */
    set(Action::Circle,      Binding::key(14),  Binding::key(37));  /* E, L */
    set(Action::R2,          Binding::key(56));                     /* Left Shift */
    set(Action::L2,          Binding::key(12),  Binding::mouse(3)); /* Q, Mouse 4 */
    set(Action::R1,          Binding::key(3),   Binding::mouse(4)); /* F, Mouse 5 */
    set(Action::L1,          Binding::key(15));                     /* R */
    set(Action::DpadDown,    Binding::key(7),   Binding::key(19));  /* X, 2 (Spider-Sense) */
    set(Action::L3,          Binding::key(8));                      /* C */
    /* Menus & D-Pad (keys 5-9 left free for cheats.mm; Left Ctrl free for pointer release) */
    set(Action::Start,       Binding::key(53),  Binding::key(36));  /* Esc, Return */
    set(Action::Select,      Binding::key(48));                     /* Tab */
    set(Action::DpadUp,      Binding::key(18));                     /* 1 */
    set(Action::DpadLeft,    Binding::key(20));                     /* 3 */
    set(Action::DpadRight,   Binding::key(21));                     /* 4 */
    c.mouse_sensitivity = 1.0f;
    c.invert_y = false;
    return c;
}

/* ---- InputMapper core --------------------------------------------------- */

InputMapper::InputMapper(InputSource src)
    : src_(src.key_down || src.mouse_down || src.now_us ? src : default_host_source()),
      cfg_(default_config()) {}

void InputMapper::set_source(InputSource src)
{
    std::lock_guard<std::mutex> lk(mu_);
    src_ = src;
}

void InputMapper::set_config(const Config& cfg)
{
    std::lock_guard<std::mutex> lk(mu_);
    cfg_ = cfg;
    cfg_.mouse_sensitivity = std::clamp(cfg_.mouse_sensitivity, 0.1f, 3.0f);
    cfg_ver_++;
}

Config InputMapper::config() const
{
    std::lock_guard<std::mutex> lk(mu_);
    return cfg_;
}

void InputMapper::reset_defaults()
{
    std::lock_guard<std::mutex> lk(mu_);
    cfg_ = default_config();
    cfg_ver_++;
}

Binding InputMapper::get_binding(Action a, int slot) const
{
    std::lock_guard<std::mutex> lk(mu_);
    const int ai = static_cast<int>(a);
    if (ai < 0 || ai >= kActionCount || slot < 0 || slot >= kSlotsPerAction) return {};
    return cfg_.bindings[ai][slot];
}

void InputMapper::set_binding(Action a, int slot, Binding b)
{
    std::lock_guard<std::mutex> lk(mu_);
    const int ai = static_cast<int>(a);
    if (ai < 0 || ai >= kActionCount || slot < 0 || slot >= kSlotsPerAction) return;
    cfg_.bindings[ai][slot] = b;
    cfg_ver_++;
}

void InputMapper::clear_binding(Action a, int slot)
{
    set_binding(a, slot, {});
}

void InputMapper::set_sensitivity(float s)
{
    std::lock_guard<std::mutex> lk(mu_);
    cfg_.mouse_sensitivity = std::clamp(s, 0.1f, 3.0f);
}

float InputMapper::sensitivity() const
{
    std::lock_guard<std::mutex> lk(mu_);
    return cfg_.mouse_sensitivity;
}

void InputMapper::set_invert_y(bool inv)
{
    std::lock_guard<std::mutex> lk(mu_);
    cfg_.invert_y = inv;
}

bool InputMapper::invert_y() const
{
    std::lock_guard<std::mutex> lk(mu_);
    return cfg_.invert_y;
}

std::vector<Conflict> InputMapper::find_conflicts(Action target, Binding b) const
{
    std::vector<Conflict> out;
    if (b.empty()) return out;
    std::lock_guard<std::mutex> lk(mu_);
    for (int i = 0; i < kActionCount; i++) {
        if (i == static_cast<int>(target)) continue;
        for (int s = 0; s < kSlotsPerAction; s++)
            if (cfg_.bindings[i][s] == b)
                out.push_back({static_cast<Action>(i), s});
    }
    return out;
}

void InputMapper::assign_replacing_conflicts(Action target, int slot, Binding b)
{
    std::lock_guard<std::mutex> lk(mu_);
    const int ti = static_cast<int>(target);
    if (ti < 0 || ti >= kActionCount || slot < 0 || slot >= kSlotsPerAction) return;
    if (!b.empty()) {
        for (int i = 0; i < kActionCount; i++) {
            for (int s = 0; s < kSlotsPerAction; s++) {
                if (i == ti && s == slot) continue;
                if (cfg_.bindings[i][s] == b) cfg_.bindings[i][s] = {};
            }
        }
    }
    cfg_.bindings[ti][slot] = b;
    cfg_ver_++;
}

void InputMapper::set_suppressed(bool s)
{
    std::lock_guard<std::mutex> lk(mu_);
    suppressed_ = s;
    if (s) {
        angle_dx_ = angle_dy_ = 0.0;
        accum_dx_ = accum_dy_ = 0.0;
        vel_x_ = vel_y_ = 0.0;
        wheel_up_until_us_ = wheel_down_until_us_ = 0;
    }
}

bool InputMapper::suppressed() const
{
    std::lock_guard<std::mutex> lk(mu_);
    return suppressed_;
}

void InputMapper::note_controller_activity()
{
    std::lock_guard<std::mutex> lk(mu_);
    last_device_ = InputDevice::Controller;
}

InputDevice InputMapper::last_device() const
{
    std::lock_guard<std::mutex> lk(mu_);
    return last_device_;
}

uint64_t InputMapper::config_version() const
{
    std::lock_guard<std::mutex> lk(mu_);
    return cfg_ver_;
}

std::string InputMapper::primary_binding_name(Action a) const
{
    Binding b{};
    {
        std::lock_guard<std::mutex> lk(mu_);
        const int ai = static_cast<int>(a);
        if (ai >= 0 && ai < kActionCount) {
            b = !cfg_.bindings[ai][0].empty() ? cfg_.bindings[ai][0] : cfg_.bindings[ai][1];
        }
    }
    return b.empty() ? "Unbound" : binding_display_name(b);
}

void InputMapper::add_mouse_delta(double dx, double dy)
{
    std::lock_guard<std::mutex> lk(mu_);
    if (suppressed_) return;
    if (dx == 0.0 && dy == 0.0) return;
    const uint64_t now = src_.now_us ? src_.now_us(src_.ctx) : host_now_us(nullptr);
    angle_dx_ += dx;
    angle_dy_ += dy;
    accum_dx_ += dx;
    accum_dy_ += dy;
    last_motion_us_ = now;
    last_device_ = InputDevice::KeyboardMouse;
}

void InputMapper::add_wheel(int dir)
{
    if (dir == 0) return;
    std::lock_guard<std::mutex> lk(mu_);
    if (suppressed_) return;
    const uint64_t now = src_.now_us ? src_.now_us(src_.ctx) : host_now_us(nullptr);
    constexpr uint64_t kWheelPulseUs = 60000;  /* ~3.6 frames at 60 Hz */
    if (dir > 0) wheel_up_until_us_   = now + kWheelPulseUs;
    else         wheel_down_until_us_ = now + kWheelPulseUs;
    last_device_ = InputDevice::KeyboardMouse;
}

void InputMapper::clear_motion()
{
    std::lock_guard<std::mutex> lk(mu_);
    angle_dx_ = angle_dy_ = 0.0;
    accum_dx_ = accum_dy_ = 0.0;
    vel_x_ = vel_y_ = 0.0;
    wheel_up_until_us_ = wheel_down_until_us_ = 0;
}

bool InputMapper::is_key_bound(uint16_t vk) const
{
    std::lock_guard<std::mutex> lk(mu_);
    for (int i = 0; i < kActionCount; i++)
        for (int s = 0; s < kSlotsPerAction; s++)
            if (cfg_.bindings[i][s].kind == BindKind::Key && cfg_.bindings[i][s].code == vk)
                return true;
    return false;
}

bool InputMapper::binding_down_locked(Binding b, uint64_t now_us) const
{
    switch (b.kind) {
    case BindKind::None:
        return false;
    case BindKind::Key:
        return src_.key_down && src_.key_down(b.code, src_.ctx);
    case BindKind::MouseButton:
        return src_.mouse_down && src_.mouse_down(b.code, src_.ctx);
    case BindKind::MouseWheel:
        return b.code == 0 ? (now_us < wheel_up_until_us_) : (now_us < wheel_down_until_us_);
    }
    return false;
}

ActionState InputMapper::poll_actions(bool focused)
{
    std::lock_guard<std::mutex> lk(mu_);
    ActionState st{};
    if (!focused || suppressed_) {
        wheel_up_until_us_ = wheel_down_until_us_ = 0;
        return st;
    }
    const uint64_t now = src_.now_us ? src_.now_us(src_.ctx) : host_now_us(nullptr);
    for (int i = 0; i < kActionCount; i++) {
        const bool d = binding_down_locked(cfg_.bindings[i][0], now) ||
                       binding_down_locked(cfg_.bindings[i][1], now);
        st.down[i] = d;
        if (d) st.any_active = true;
    }
    const float mx = (float)st.down[(int)Action::MoveRight] - (float)st.down[(int)Action::MoveLeft];
    const float my = (float)st.down[(int)Action::MoveBack]  - (float)st.down[(int)Action::MoveForward];
    const float mscale = (mx != 0.0f && my != 0.0f) ? 0.70710678f : 1.0f;
    st.move_x = mx * mscale;
    st.move_y = my * mscale;

    const float cx = (float)st.down[(int)Action::CamRight] - (float)st.down[(int)Action::CamLeft];
    const float cy = (float)st.down[(int)Action::CamDown]  - (float)st.down[(int)Action::CamUp];
    st.cam_x = cx * 0.85f;
    st.cam_y = cy * 0.85f;

    if (st.any_active) last_device_ = InputDevice::KeyboardMouse;
    return st;
}

CameraAngleDelta InputMapper::take_camera_angle_delta(bool focused, bool game_inv_x, bool game_inv_y)
{
    std::lock_guard<std::mutex> lk(mu_);
    CameraAngleDelta out{};
    if (!focused || suppressed_) {
        angle_dx_ = angle_dy_ = 0.0;
        return out;
    }
    const double dx = angle_dx_, dy = angle_dy_;
    angle_dx_ = angle_dy_ = 0.0;
    if (dx == 0.0 && dy == 0.0) return out;

    const float scale = kMouseRadPerPx * cfg_.mouse_sensitivity;
    const float sx = game_inv_x ? -1.0f : 1.0f;
    const float sy = (cfg_.invert_y != game_inv_y) ? -1.0f : 1.0f;
    /* Camera3rd adds (-cam_x * speed * dt) to yaw and (-cam_y * speed * dt) to pitch.
     * Mouse right (+dx) therefore decreases yaw; mouse up (-dy) increases pitch. */
    out.yaw   = (float)(-dx * scale * sx);
    out.pitch = (float)(-dy * scale * sy);
    out.moved = true;
    last_device_ = InputDevice::KeyboardMouse;
    return out;
}

void InputMapper::step_mouse_vel_locked(bool focused, uint64_t now_us)
{
    if (!focused || suppressed_) {
        accum_dx_ = accum_dy_ = 0.0;
        vel_x_ = vel_y_ = 0.0;
        last_step_us_ = now_us;
        return;
    }
    const uint64_t dt_us = (last_step_us_ == 0) ? 16667ull
                         : (now_us > last_step_us_ ? now_us - last_step_us_ : 0ull);
    /* Multiple polls within 1 ms (e.g. from different guest threads) reuse the
     * current velocity rather than dividing by a near-zero dt or dropping dx. */
    if (dt_us < 1000ull) return;

    const double dt_s = std::min((double)dt_us * 1e-6, 0.05);
    const double dx = accum_dx_, dy = accum_dy_;
    accum_dx_ = accum_dy_ = 0.0;
    last_step_us_ = now_us;

    /* Exact exponential low-pass: preserves integral (sum(vel * dt) == dx)
     * across arbitrary poll rates and decays promptly to zero when still. */
    constexpr double kTauS = 0.015;
    const double decay = std::exp(-dt_s / kTauS);
    vel_x_ = vel_x_ * decay + (dx / dt_s) * (1.0 - decay);
    vel_y_ = vel_y_ * decay + (dy / dt_s) * (1.0 - decay);

    if ((now_us >= last_motion_us_ && now_us - last_motion_us_ > 65000ull) ||
        (std::fabs(vel_x_) < 12.0 && std::fabs(vel_y_) < 12.0 && dx == 0.0 && dy == 0.0)) {
        vel_x_ = vel_y_ = 0.0;
    }
}

void InputMapper::poll_mouse_rate(bool focused, float& out_nx, float& out_ny)
{
    std::lock_guard<std::mutex> lk(mu_);
    const uint64_t now = src_.now_us ? src_.now_us(src_.ctx) : host_now_us(nullptr);
    step_mouse_vel_locked(focused, now);
    if (!focused || suppressed_) { out_nx = out_ny = 0.0f; return; }
    constexpr double kFullSpeedPxPerS = 1400.0;
    const double sens = cfg_.mouse_sensitivity;
    out_nx = (float)std::clamp((vel_x_ * sens) / kFullSpeedPxPerS, -1.0, 1.0);
    out_ny = (float)std::clamp((vel_y_ * sens * (cfg_.invert_y ? -1.0 : 1.0)) / kFullSpeedPxPerS, -1.0, 1.0);
}

/* EBOOT 0x2ACB20 applies a 0.30 per-axis deadzone and rescales [0.30..0.90] -> [0..1].
 * Map any nonzero normalized rate u in (0, 1] onto [0.308..0.95] so slow mouse
 * movement still registers smoothly while 0 returns exact center (128). */
uint8_t InputMapper::rate_to_stick_axis(double norm)
{
    if (std::fabs(norm) < 1e-4) return 128;
    const double sgn = norm > 0.0 ? 1.0 : -1.0;
    const double mag = std::min(1.0, std::fabs(norm));
    constexpr double kDead = 0.308;
    constexpr double kSpan = 0.642;
    const double v = 127.5 + sgn * (kDead + kSpan * mag) * 127.5;
    return (uint8_t)std::clamp((int)std::lround(v), 0, 255);
}

void InputMapper::poll_pad(CellPadKbmState* out, bool focused)
{
    if (!out) return;
    out->buttons = 0;
    out->analog_lx = out->analog_ly = 128;
    out->analog_rx = out->analog_ry = 128;
    out->trigger_l2 = out->trigger_r2 = 0;

    std::lock_guard<std::mutex> lk(mu_);
    const uint64_t now = src_.now_us ? src_.now_us(src_.ctx) : host_now_us(nullptr);
    if (!focused || suppressed_) {
        angle_dx_ = angle_dy_ = 0.0;
        accum_dx_ = accum_dy_ = 0.0;
        vel_x_ = vel_y_ = 0.0;
        wheel_up_until_us_ = wheel_down_until_us_ = 0;
        last_step_us_ = now;
        return;
    }

    bool down[kActionCount]{};
    uint16_t btns = 0;
    bool any = false;
    for (int i = 0; i < kActionCount; i++) {
        down[i] = binding_down_locked(cfg_.bindings[i][0], now) ||
                  binding_down_locked(cfg_.bindings[i][1], now);
        if (down[i]) {
            any = true;
            btns |= kActionTable[i].pad_bit;
        }
    }

    const int mx = (int)down[(int)Action::MoveRight] - (int)down[(int)Action::MoveLeft];
    const int my = (int)down[(int)Action::MoveBack]  - (int)down[(int)Action::MoveForward];
    const int mfull = (mx && my) ? 90 : 127;

    step_mouse_vel_locked(true, now);
    constexpr double kFullSpeedPxPerS = 1400.0;
    const double sens = cfg_.mouse_sensitivity;
    const double mnx = std::clamp((vel_x_ * sens) / kFullSpeedPxPerS, -1.0, 1.0);
    const double mny = std::clamp((vel_y_ * sens * (cfg_.invert_y ? -1.0 : 1.0)) / kFullSpeedPxPerS, -1.0, 1.0);

    const double kcx = ((double)down[(int)Action::CamRight] - (double)down[(int)Action::CamLeft]) * 0.85;
    const double kcy = ((double)down[(int)Action::CamDown]  - (double)down[(int)Action::CamUp])   * 0.85;
    const double rx = std::clamp(kcx + mnx, -1.0, 1.0);
    const double ry = std::clamp(kcy + mny, -1.0, 1.0);

    out->buttons    = btns;
    out->analog_lx  = (uint8_t)(128 + mx * mfull);
    out->analog_ly  = (uint8_t)(128 + my * mfull);
    out->analog_rx  = rate_to_stick_axis(rx);
    out->analog_ry  = rate_to_stick_axis(ry);
    out->trigger_l2 = (btns & kPadL2) ? 255 : 0;
    out->trigger_r2 = (btns & kPadR2) ? 255 : 0;
    if (any || std::fabs(mnx) > 1e-4 || std::fabs(mny) > 1e-4)
        last_device_ = InputDevice::KeyboardMouse;
}

InputMapper& global_mapper()
{
    static InputMapper m;
    return m;
}

}  // namespace port_kbm
