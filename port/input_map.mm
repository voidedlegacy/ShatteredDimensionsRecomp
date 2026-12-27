/* input_map.mm -- native keyboard + mouse support, direct-angle mouse camera,
 * runtime on-screen prompt substitution, pad fallback, pointer capture safety,
 * JSON persistence, and Controls window.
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
 * On-screen button prompts (\WEBSWING\, \JUMP\, etc.) are updated live at run
 * time via EBOOT's text-token table (APIGfx::SetToken 0x000DA4D4 -> 0x007823E0),
 * showing the bound key/mouse name when KB/M was last used and restoring the
 * original PS3 icon glyphs when a controller is used. */
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#include "input_map.h"
#ifndef PORT_KBM_STANDALONE
extern "C" void port_button_art_refresh(void);      /* button_art.mm */
#include "recompiled_gamelogic2/ppu_recomp.h"
#include "port_extension.h"
#endif

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <unordered_map>
#include <unistd.h>

/* Matches cellPad.h without adding libs/input to target-wide include dirs. */
extern "C" {
struct CellPadKbmState {
    uint16_t buttons;
    uint8_t  analog_lx;
    uint8_t  analog_ly;
    uint8_t  analog_rx;
    uint8_t  analog_ry;
    uint8_t  trigger_l2;
    uint8_t  trigger_r2;
};
typedef void (*CellPadKbmPollFn)(CellPadKbmState* out, int focused);
#ifndef PORT_KBM_STANDALONE
extern CellPadKbmPollFn g_pad_kbm_poll;
extern uint8_t* vm_base;
void ppu_register_function(uint64_t addr, void (*fn)(ppu_context*));
extern const func_entry function_table[];
extern const uint64_t function_table_count;
#endif
}

/* The player let go of the pointer (Left Control or the menu). */
static std::atomic<bool> g_user_released{false};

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

constexpr uint16_t kVkLeftControl = 59;
constexpr uint16_t kVkEscape      = 53;
#ifndef PORT_KBM_STANDALONE
constexpr float    kPi            = 3.14159265358979323846f;
constexpr float    kTwoPi         = 6.28318530717958647692f;
#endif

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

uint64_t host_now_us(void*)
{
    return (uint64_t)std::chrono::duration_cast<std::chrono::microseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
}

/* Mouse button click used to re-capture the cursor is swallowed until release
 * so clicking back into the game window does not throw a punch. */
std::atomic<bool> g_swallow_left_btn{false};

bool host_key_down(uint16_t vk, void*)
{
    return vk < 128 && CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, vk);
}

bool host_mouse_down(uint16_t btn, void*)
{
    if (btn > 4 || g_user_released.load(std::memory_order_relaxed)) return false;   /* a free pointer clicks, it does not punch */
    const bool down = CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, (CGMouseButton)btn);
    if (btn == 0 && g_swallow_left_btn.load(std::memory_order_relaxed)) {
        if (!down) g_swallow_left_btn.store(false, std::memory_order_relaxed);
        return false;
    }
    return down;
}

InputSource default_host_source()
{
    InputSource s{};
    s.key_down   = host_key_down;
    s.mouse_down = host_mouse_down;
    s.now_us     = host_now_us;
    return s;
}

std::string key_name_special(uint16_t vk)
{
    switch (vk) {
    case 36:  return "Return";
    case 48:  return "Tab";
    case 49:  return "Space";
    case 51:  return "Delete";
    case 53:  return "Esc";
    case 54:  return "Right Cmd";
    case 55:  return "Left Cmd";
    case 56:  return "Left Shift";
    case 57:  return "Caps Lock";
    case 58:  return "Left Option";
    case 59:  return "Left Ctrl";
    case 60:  return "Right Shift";
    case 61:  return "Right Option";
    case 62:  return "Right Ctrl";
    case 63:  return "Fn";
    case 64:  return "F17";
    case 65:  return "Num .";
    case 67:  return "Num *";
    case 69:  return "Num +";
    case 71:  return "Clear";
    case 75:  return "Num /";
    case 76:  return "Num Enter";
    case 78:  return "Num -";
    case 79:  return "F18";
    case 80:  return "F19";
    case 81:  return "Num =";
    case 82:  return "Num 0";
    case 83:  return "Num 1";
    case 84:  return "Num 2";
    case 85:  return "Num 3";
    case 86:  return "Num 4";
    case 87:  return "Num 5";
    case 88:  return "Num 6";
    case 89:  return "Num 7";
    case 90:  return "F20";
    case 91:  return "Num 8";
    case 92:  return "Num 9";
    case 96:  return "F5";
    case 97:  return "F6";
    case 98:  return "F7";
    case 99:  return "F3";
    case 100: return "F8";
    case 101: return "F9";
    case 103: return "F11";
    case 105: return "F13";
    case 106: return "F16";
    case 107: return "F14";
    case 109: return "F10";
    case 111: return "F12";
    case 113: return "F15";
    case 114: return "Help";
    case 115: return "Home";
    case 116: return "Page Up";
    case 117: return "Fwd Del";
    case 118: return "F4";
    case 119: return "End";
    case 120: return "F2";
    case 121: return "Page Down";
    case 122: return "F1";
    case 123: return "Left Arrow";
    case 124: return "Right Arrow";
    case 125: return "Down Arrow";
    case 126: return "Up Arrow";
    default:  return "";
    }
}

std::string layout_key_name(uint16_t vk)          /* main thread only */
{
    if (std::string sp = key_name_special(vk); !sp.empty()) return sp;

    /* Translate physical keycode using the active keyboard layout (AZERTY,
     * QWERTZ, Dvorak, etc.) without mutating dead-key state. */
    std::string out;
    if (TISInputSourceRef src = TISCopyCurrentKeyboardLayoutInputSource()) {
        if (CFDataRef data = (CFDataRef)TISGetInputSourceProperty(src, kTISPropertyUnicodeKeyLayoutData)) {
            const UCKeyboardLayout* layout = (const UCKeyboardLayout*)CFDataGetBytePtr(data);
            if (layout) {
                UInt32 dead = 0;
                UniChar chars[8]{};
                UniCharCount len = 0;
                OSStatus st = UCKeyTranslate(layout, vk, kUCKeyActionDisplay, 0,
                                             LMGetKbdType(), kUCKeyTranslateNoDeadKeysBit,
                                             &dead, 8, &len, chars);
                if (st == noErr && len > 0) {
                    NSString* s = [[NSString alloc] initWithCharacters:chars length:len];
                    s = [s stringByTrimmingCharactersInSet:NSCharacterSet.controlCharacterSet];
                    if (s.length > 0) {
                        NSString* up = [s uppercaseStringWithLocale:NSLocale.currentLocale];
                        if (const char* utf8 = up.UTF8String) out = utf8;
                    }
                }
            }
        }
        CFRelease(src);
    }
    if (!out.empty()) return out;
    char buf[24];
    snprintf(buf, sizeof buf, "Key %u", (unsigned)vk);
    return buf;
}

/* macOS ends an app that asks for the keyboard layout off its main thread, and
 * the prompts are written on the game's. So the main thread keeps the names. */
std::mutex g_names_mu;
std::string g_names[128];
void refresh_key_names()
{
    std::string n[128];
    for (uint16_t k = 0; k < 128; k++) n[k] = layout_key_name(k);
    std::lock_guard<std::mutex> lk(g_names_mu);
    std::swap(g_names, n);
}
std::string key_name_for_layout(uint16_t vk)
{
    if (vk >= 128) return "Key";
    {
        std::lock_guard<std::mutex> lk(g_names_mu);
        if (!g_names[vk].empty()) return g_names[vk];
    }
    if ([NSThread isMainThread]) return layout_key_name(vk);
    const std::string sp = key_name_special(vk);
    return sp.empty() ? "Key " + std::to_string(vk) : sp;
}

#ifndef PORT_KBM_STANDALONE
float wrap_pi(float a)
{
    while (a < -kPi) a += kTwoPi;
    while (a >  kPi) a -= kTwoPi;
    return a;
}
#endif

}  // namespace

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

std::string controls_file_path()
{
    if (const char* env = getenv("PORT_CONTROLS_FILE"); env && *env)
        return env;
    @autoreleasepool {
        NSArray<NSString*>* dirs = NSSearchPathForDirectoriesInDomains(NSLibraryDirectory, NSUserDomainMask, YES);
        NSString* lib = dirs.count ? dirs[0] : NSHomeDirectory();
        NSString* p = [lib stringByAppendingPathComponent:@"Application Support/Shattered Dimensions/controls.json"];
        return p.fileSystemRepresentation;
    }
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

/* ---- JSON persistence --------------------------------------------------- */

static id binding_to_json(Binding b)
{
    switch (b.kind) {
    case BindKind::Key:         return @{ @"type": @"key",   @"code": @(b.code) };
    case BindKind::MouseButton: return @{ @"type": @"mouse", @"code": @(b.code) };
    case BindKind::MouseWheel:  return @{ @"type": @"wheel", @"code": @(b.code) };
    case BindKind::None:        return NSNull.null;
    }
    return NSNull.null;
}

static bool binding_from_json(id obj, Binding& out)
{
    out = {};
    if (!obj || obj == NSNull.null) return true;
    if (![obj isKindOfClass:[NSDictionary class]]) return false;
    NSDictionary* d = (NSDictionary*)obj;
    id t = d[@"type"];
    if (![t isKindOfClass:[NSString class]]) return false;
    NSString* ts = (NSString*)t;
    if ([ts isEqualToString:@"none"]) return true;
    id c = d[@"code"];
    if (![c isKindOfClass:[NSNumber class]]) return false;
    const long v = [(NSNumber*)c longValue];
    if ([ts isEqualToString:@"key"]) {
        if (v < 0 || v > 127) return false;
        out = Binding::key((uint16_t)v);
        return true;
    }
    if ([ts isEqualToString:@"mouse"]) {
        if (v < 0 || v > 4) return false;
        out = Binding::mouse((uint16_t)v);
        return true;
    }
    if ([ts isEqualToString:@"wheel"]) {
        if (v < 0 || v > 1) return false;
        out = Binding::wheel((uint16_t)v);
        return true;
    }
    return false;
}

bool InputMapper::save(const std::string& path) const
{
    const Config c = config();
    @autoreleasepool {
        NSMutableDictionary* bdict = [NSMutableDictionary dictionaryWithCapacity:kActionCount];
        for (int i = 0; i < kActionCount; i++) {
            NSString* key = @(kActionTable[i].json_key);
            bdict[key] = @[ binding_to_json(c.bindings[i][0]), binding_to_json(c.bindings[i][1]) ];
        }
        NSDictionary* root = @{
            @"version": @1,
            @"mouse_sensitivity": @(std::round(c.mouse_sensitivity * 1000.0) / 1000.0),
            @"invert_y": @(c.invert_y),
            @"bindings": bdict,
        };
        NSError* err = nil;
        NSData* data = [NSJSONSerialization dataWithJSONObject:root
                                                       options:NSJSONWritingPrettyPrinted | NSJSONWritingSortedKeys
                                                         error:&err];
        if (!data || err) return false;

        NSString* nspath = [NSString stringWithUTF8String:path.c_str()];
        NSString* dir = [nspath stringByDeletingLastPathComponent];
        if (dir.length) {
            [NSFileManager.defaultManager createDirectoryAtPath:dir
                                    withIntermediateDirectories:YES
                                                     attributes:nil
                                                          error:nil];
        }
        NSString* tmp = [nspath stringByAppendingString:@".tmp"];
        if (![data writeToFile:tmp atomically:NO]) return false;
        if (rename(tmp.fileSystemRepresentation, nspath.fileSystemRepresentation) != 0) {
            unlink(tmp.fileSystemRepresentation);
            return false;
        }
        return true;
    }
}

bool InputMapper::load(const std::string& path)
{
    @autoreleasepool {
        NSString* nspath = [NSString stringWithUTF8String:path.c_str()];
        NSData* data = [NSData dataWithContentsOfFile:nspath];
        if (!data) { reset_defaults(); return false; }
        NSError* err = nil;
        id obj = [NSJSONSerialization JSONObjectWithData:data options:0 error:&err];
        if (err || ![obj isKindOfClass:[NSDictionary class]]) {
            fprintf(stderr, "[kbm] corrupt controls file %s; using defaults\n", path.c_str());
            reset_defaults();
            return false;
        }
        NSDictionary* root = (NSDictionary*)obj;
        Config c = default_config();
        if (id s = root[@"mouse_sensitivity"]; [s isKindOfClass:[NSNumber class]]) {
            double v = [(NSNumber*)s doubleValue];
            if (std::isfinite(v)) c.mouse_sensitivity = (float)std::clamp(v, 0.1, 3.0);
        }
        if (id inv = root[@"invert_y"]; [inv isKindOfClass:[NSNumber class]]) {
            c.invert_y = [(NSNumber*)inv boolValue];
        }
        if (id bd = root[@"bindings"]; [bd isKindOfClass:[NSDictionary class]]) {
            NSDictionary* bdict = (NSDictionary*)bd;
            for (int i = 0; i < kActionCount; i++) {
                id arr = bdict[@(kActionTable[i].json_key)];
                if (![arr isKindOfClass:[NSArray class]]) continue;
                NSArray* a = (NSArray*)arr;
                Binding b0{}, b1{};
                const bool ok0 = (a.count >= 1) ? binding_from_json(a[0], b0) : true;
                const bool ok1 = (a.count >= 2) ? binding_from_json(a[1], b1) : true;
                if (ok0 && ok1) {
                    c.bindings[i][0] = b0;
                    c.bindings[i][1] = b1;
                }
            }
        }
        set_config(c);
        return true;
    }
}

InputMapper& global_mapper()
{
    static InputMapper m;
    return m;
}

}  // namespace port_kbm

/* =========================================================================
 * Pointer capture safety & native AppKit Controls window
 * ========================================================================= */
namespace {

std::atomic<bool> g_pointer_captured{false};
std::atomic<bool> g_controls_open{false};
std::atomic<bool> g_capturing_bind{false};
std::atomic<bool> g_headless{false};
#ifndef PORT_KBM_STANDALONE
std::atomic<bool> g_menu_tracking{false};
std::atomic<uint64_t> g_last_kbm_poll_ms{0};

uint64_t now_ms_steady()
{
    return (uint64_t)std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
}
#endif

void pointer_release_now()
{
    if (g_headless.load(std::memory_order_relaxed)) return;
    if (g_pointer_captured.exchange(false, std::memory_order_acq_rel)) {
        CGAssociateMouseAndMouseCursorPosition(true);
        if ([NSThread isMainThread]) [NSCursor unhide];
        else dispatch_async(dispatch_get_main_queue(), ^{ [NSCursor unhide]; });
    }
}

#ifndef PORT_KBM_STANDALONE
/* No signal handlers: the runtime recovers from some SIGSEGV/SIGBUS itself and
 * needs the fault address, which a handler that re-raises loses. The window
 * server gives the pointer back when a process dies. */
void install_exit_release()
{
    static std::atomic<bool> done{false};
    if (done.exchange(true)) return;
    std::atexit([] {
        if (g_pointer_captured.exchange(false, std::memory_order_acq_rel))
            CGAssociateMouseAndMouseCursorPosition(true);
    });
}
#endif

}  // namespace

/* ---- Controls window (AppKit) ------------------------------------------- */

@interface PortControlsFlippedView : NSView
@property (nonatomic, strong) NSColor* bgColor;
@end
@implementation PortControlsFlippedView
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirtyRect
{
    if (self.bgColor) {
        [self.bgColor setFill];
        NSRectFill(dirtyRect);
    }
}
@end

@interface PortControlsController : NSObject <NSWindowDelegate>
- (void)showWindow;
- (NSWindow*)ensureWindow;
- (void)refreshUI;
- (void)setSampleConflictForPreview;
@end

@implementation PortControlsController {
    NSWindow*    _win;
    NSSlider*    _sensSlider;
    NSTextField* _sensLabel;
    NSButton*    _invertCheck;
    NSTextField* _bannerLabel;
    NSButton*    _replaceBtn;
    NSButton*    _keepBothBtn;
    NSButton*    _cancelConflictBtn;
    NSView*      _bannerBox;
    NSButton*    _slotBtns[port_kbm::kActionCount][port_kbm::kSlotsPerAction];
    NSButton*    _clearBtns[port_kbm::kActionCount][port_kbm::kSlotsPerAction];

    /* Active binding capture state */
    BOOL                _capturing;
    port_kbm::Action    _capAction;
    int                 _capSlot;
    bool                _capInitialKeys[128];
    NSTimer*            _capTimer;
    id                  _capMouseMonitor;

    /* Pending conflict awaiting Replace / Keep Both / Cancel */
    BOOL                _hasConflict;
    port_kbm::Action    _confAction;
    int                 _confSlot;
    port_kbm::Binding   _confBinding;
}

- (NSWindow*)ensureWindow
{
    if (_win) return _win;

    const CGFloat W = 680.0, H = 740.0;
    NSRect frame = NSMakeRect(0, 0, W, H);
    _win = [[NSWindow alloc]
        initWithContentRect:frame
                  styleMask:(NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable)
                    backing:NSBackingStoreBuffered
                      defer:NO];
    _win.title = @"Controls — Spider-Man: Shattered Dimensions";
    _win.releasedWhenClosed = NO;
    _win.minSize = NSMakeSize(620, 520);
    _win.delegate = self;

    PortControlsFlippedView* root = [[PortControlsFlippedView alloc] initWithFrame:frame];
    root.bgColor = NSColor.windowBackgroundColor;
    root.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    _win.contentView = root;

    CGFloat y = 14.0;
    const CGFloat pad = 18.0;
    const CGFloat innerW = W - pad * 2;

    /* Header */
    NSTextField* title = [NSTextField labelWithString:@"Keyboard & Mouse Controls"];
    title.font = [NSFont boldSystemFontOfSize:16.0];
    title.frame = NSMakeRect(pad, y, innerW, 22);
    [root addSubview:title];
    y += 24.0;

    NSTextField* hint = [NSTextField wrappingLabelWithString:
        @"Click a binding button, then press a key, modifier, mouse button, or scroll wheel (Esc cancels). "
        @"Tap Left Control while playing to release or lock the mouse cursor."];
    hint.font = [NSFont systemFontOfSize:11.5];
    hint.textColor = NSColor.secondaryLabelColor;
    hint.frame = NSMakeRect(pad, y, innerW, 30);
    hint.autoresizingMask = NSViewWidthSizable;
    [root addSubview:hint];
    y += 36.0;

    /* Mouse settings strip */
    NSBox* mouseBox = [[NSBox alloc] initWithFrame:NSMakeRect(pad, y, innerW, 56)];
    mouseBox.boxType = NSBoxCustom;
    mouseBox.cornerRadius = 6.0;
    mouseBox.borderWidth = 1.0;
    mouseBox.borderColor = [NSColor separatorColor];
    mouseBox.fillColor = [NSColor controlBackgroundColor];
    mouseBox.autoresizingMask = NSViewWidthSizable;

    NSView* mc = [[PortControlsFlippedView alloc] initWithFrame:NSMakeRect(0, 0, innerW, 56)];
    mc.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    mouseBox.contentView = mc;

    NSTextField* sLbl = [NSTextField labelWithString:@"Mouse Sensitivity:"];
    sLbl.font = [NSFont systemFontOfSize:12.5 weight:NSFontWeightMedium];
    sLbl.frame = NSMakeRect(12, 18, 122, 20);
    [mc addSubview:sLbl];

    _sensSlider = [NSSlider sliderWithValue:1.0 minValue:0.1 maxValue:3.0 target:self action:@selector(sensitivityChanged:)];
    _sensSlider.continuous = YES;
    _sensSlider.frame = NSMakeRect(136, 17, 220, 22);
    [mc addSubview:_sensSlider];

    _sensLabel = [NSTextField labelWithString:@"1.00×"];
    _sensLabel.font = [NSFont monospacedDigitSystemFontOfSize:12.5 weight:NSFontWeightMedium];
    _sensLabel.frame = NSMakeRect(366, 18, 56, 20);
    [mc addSubview:_sensLabel];

    _invertCheck = [NSButton checkboxWithTitle:@"Invert Mouse Y-Axis" target:self action:@selector(invertChanged:)];
    _invertCheck.font = [NSFont systemFontOfSize:12.5];
    _invertCheck.frame = NSMakeRect(innerW - 180, 17, 168, 22);
    _invertCheck.autoresizingMask = NSViewMinXMargin;
    [mc addSubview:_invertCheck];

    [root addSubview:mouseBox];
    y += 66.0;

    /* Status / Conflict / Warning banner */
    _bannerBox = [[PortControlsFlippedView alloc] initWithFrame:NSMakeRect(pad, y, innerW, 34)];
    _bannerBox.wantsLayer = YES;
    _bannerBox.layer.cornerRadius = 5.0;
    _bannerBox.layer.backgroundColor = [[NSColor quaternaryLabelColor] colorWithAlphaComponent:0.14].CGColor;
    _bannerBox.autoresizingMask = NSViewWidthSizable;

    _bannerLabel = [NSTextField labelWithString:@"Changes apply immediately and save to controls.json."];
    _bannerLabel.font = [NSFont systemFontOfSize:11.5];
    _bannerLabel.textColor = NSColor.secondaryLabelColor;
    _bannerLabel.lineBreakMode = NSLineBreakByTruncatingTail;
    _bannerLabel.frame = NSMakeRect(10, 9, innerW - 20, 18);
    _bannerLabel.autoresizingMask = NSViewWidthSizable;
    [_bannerBox addSubview:_bannerLabel];

    _replaceBtn = [NSButton buttonWithTitle:@"Replace" target:self action:@selector(conflictReplace:)];
    _replaceBtn.bezelStyle = NSBezelStyleRounded;
    _replaceBtn.controlSize = NSControlSizeSmall;
    _replaceBtn.frame = NSMakeRect(innerW - 226, 6, 70, 22);
    _replaceBtn.autoresizingMask = NSViewMinXMargin;
    _replaceBtn.hidden = YES;
    [_bannerBox addSubview:_replaceBtn];

    _keepBothBtn = [NSButton buttonWithTitle:@"Keep Both" target:self action:@selector(conflictKeepBoth:)];
    _keepBothBtn.bezelStyle = NSBezelStyleRounded;
    _keepBothBtn.controlSize = NSControlSizeSmall;
    _keepBothBtn.frame = NSMakeRect(innerW - 152, 6, 78, 22);
    _keepBothBtn.autoresizingMask = NSViewMinXMargin;
    _keepBothBtn.hidden = YES;
    [_bannerBox addSubview:_keepBothBtn];

    _cancelConflictBtn = [NSButton buttonWithTitle:@"Cancel" target:self action:@selector(conflictCancel:)];
    _cancelConflictBtn.bezelStyle = NSBezelStyleRounded;
    _cancelConflictBtn.controlSize = NSControlSizeSmall;
    _cancelConflictBtn.frame = NSMakeRect(innerW - 70, 6, 62, 22);
    _cancelConflictBtn.autoresizingMask = NSViewMinXMargin;
    _cancelConflictBtn.hidden = YES;
    [_bannerBox addSubview:_cancelConflictBtn];

    [root addSubview:_bannerBox];
    y += 42.0;

    /* Column header row */
    const CGFloat colPrimX = innerW - 314;
    const CGFloat colSecX  = innerW - 158;
    NSTextField* hAct = [NSTextField labelWithString:@"ACTION"];
    hAct.font = [NSFont systemFontOfSize:10.5 weight:NSFontWeightSemibold];
    hAct.textColor = NSColor.secondaryLabelColor;
    hAct.frame = NSMakeRect(pad + 10, y, 220, 16);
    [root addSubview:hAct];

    NSTextField* hP = [NSTextField labelWithString:@"PRIMARY"];
    hP.font = [NSFont systemFontOfSize:10.5 weight:NSFontWeightSemibold];
    hP.textColor = NSColor.secondaryLabelColor;
    hP.frame = NSMakeRect(pad + colPrimX, y, 120, 16);
    hP.autoresizingMask = NSViewMinXMargin;
    [root addSubview:hP];

    NSTextField* hS = [NSTextField labelWithString:@"SECONDARY"];
    hS.font = [NSFont systemFontOfSize:10.5 weight:NSFontWeightSemibold];
    hS.textColor = NSColor.secondaryLabelColor;
    hS.frame = NSMakeRect(pad + colSecX, y, 120, 16);
    hS.autoresizingMask = NSViewMinXMargin;
    [root addSubview:hS];
    y += 20.0;

    /* Scrollable binding rows */
    const CGFloat footerH = 48.0;
    const CGFloat scrollH = H - y - footerH;
    NSScrollView* scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(pad, y, innerW, scrollH)];
    scroll.hasVerticalScroller = YES;
    scroll.borderType = NSBezelBorder;
    scroll.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;

    const CGFloat docW = innerW - 18;
    const CGFloat rowH = 38.0;
    const CGFloat secH = 26.0;
    CGFloat docY = 4.0;
    const char* lastSec = nullptr;
    for (int i = 0; i < port_kbm::kActionCount; i++) {
        const auto& info = port_kbm::action_info(static_cast<port_kbm::Action>(i));
        if (!lastSec || strcmp(lastSec, info.section) != 0) { docY += secH; lastSec = info.section; }
        docY += rowH;
    }
    docY += 6.0;

    PortControlsFlippedView* doc = [[PortControlsFlippedView alloc] initWithFrame:NSMakeRect(0, 0, docW, docY)];
    doc.autoresizingMask = NSViewWidthSizable;

    CGFloat ry = 4.0;
    lastSec = nullptr;
    for (int i = 0; i < port_kbm::kActionCount; i++) {
        const auto& info = port_kbm::action_info(static_cast<port_kbm::Action>(i));
        if (!lastSec || strcmp(lastSec, info.section) != 0) {
            lastSec = info.section;
            NSTextField* sh = [NSTextField labelWithString:@(info.section)];
            sh.font = [NSFont systemFontOfSize:11.5 weight:NSFontWeightBold];
            sh.textColor = NSColor.controlAccentColor;
            sh.frame = NSMakeRect(10, ry + 6, docW - 20, 16);
            [doc addSubview:sh];
            ry += secH;
        }

        NSView* row = [[PortControlsFlippedView alloc] initWithFrame:NSMakeRect(0, ry, docW, rowH)];
        row.autoresizingMask = NSViewWidthSizable;
        if (i % 2 == 1) {
            row.wantsLayer = YES;
            row.layer.backgroundColor = [[NSColor labelColor] colorWithAlphaComponent:0.035].CGColor;
        }

        NSTextField* nameLbl = [NSTextField labelWithString:@(info.name)];
        nameLbl.font = [NSFont systemFontOfSize:13.0 weight:NSFontWeightMedium];
        nameLbl.frame = NSMakeRect(10, 4, 290, 17);
        [row addSubview:nameLbl];

        NSTextField* ps3Lbl = [NSTextField labelWithString:@(info.ps3_label)];
        ps3Lbl.font = [NSFont systemFontOfSize:10.5];
        ps3Lbl.textColor = NSColor.secondaryLabelColor;
        ps3Lbl.frame = NSMakeRect(10, 21, 290, 14);
        [row addSubview:ps3Lbl];

        const CGFloat bx[2] = { docW - 306, docW - 150 };
        for (int s = 0; s < port_kbm::kSlotsPerAction; s++) {
            NSButton* b = [NSButton buttonWithTitle:@"—" target:self action:@selector(beginCapture:)];
            b.bezelStyle = NSBezelStyleRounded;
            b.font = [NSFont systemFontOfSize:12.0];
            b.frame = NSMakeRect(bx[s], 7, 118, 24);
            b.autoresizingMask = NSViewMinXMargin;
            b.tag = i * 4 + s;
            [row addSubview:b];
            _slotBtns[i][s] = b;

            NSButton* cl = [NSButton buttonWithTitle:@"×" target:self action:@selector(clearSlot:)];
            cl.bezelStyle = NSBezelStyleRounded;
            cl.font = [NSFont systemFontOfSize:12.0];
            cl.toolTip = @"Clear binding";
            cl.frame = NSMakeRect(bx[s] + 120, 7, 24, 24);
            cl.autoresizingMask = NSViewMinXMargin;
            cl.tag = i * 4 + s;
            [row addSubview:cl];
            _clearBtns[i][s] = cl;
        }

        [doc addSubview:row];
        ry += rowH;
    }

    scroll.documentView = doc;
    [doc scrollPoint:NSMakePoint(0, 0)];
    [root addSubview:scroll];

    /* Footer */
    const CGFloat fy = H - 38.0;
    NSButton* resetBtn = [NSButton buttonWithTitle:@"Reset to Defaults" target:self action:@selector(resetDefaults:)];
    resetBtn.bezelStyle = NSBezelStyleRounded;
    resetBtn.frame = NSMakeRect(pad, fy, 142, 26);
    resetBtn.autoresizingMask = NSViewMinYMargin;
    [root addSubview:resetBtn];

    NSButton* doneBtn = [NSButton buttonWithTitle:@"Done" target:self action:@selector(closeControls:)];
    doneBtn.bezelStyle = NSBezelStyleRounded;
    doneBtn.keyEquivalent = @"\r";
    doneBtn.frame = NSMakeRect(W - pad - 86, fy, 86, 26);
    doneBtn.autoresizingMask = NSViewMinXMargin | NSViewMinYMargin;
    [root addSubview:doneBtn];

    [_win center];
    [self refreshUI];
    return _win;
}

- (void)showWindow
{
    NSWindow* w = [self ensureWindow];
    g_controls_open.store(true, std::memory_order_release);
    port_kbm::global_mapper().set_suppressed(true);
    pointer_release_now();
    [self refreshUI];
    [w makeKeyAndOrderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];
}

- (void)windowWillClose:(NSNotification*)note
{
    (void)note;
    [self stopCapture];
    _hasConflict = NO;
    g_controls_open.store(false, std::memory_order_release);
    port_kbm::global_mapper().set_suppressed(false);
}

- (void)closeControls:(id)sender
{
    (void)sender;
    [_win close];
}

- (void)setBanner:(NSString*)text accent:(BOOL)accent warning:(BOOL)warning conflictButtons:(BOOL)showButtons
{
    _bannerLabel.stringValue = text ?: @"";
    _replaceBtn.hidden = !showButtons;
    _keepBothBtn.hidden = !showButtons;
    _cancelConflictBtn.hidden = !showButtons;

    const CGFloat innerW = _bannerBox.bounds.size.width;
    const CGFloat lblW = showButtons ? std::max((CGFloat)120.0, innerW - 244.0) : (innerW - 20.0);
    _bannerLabel.frame = NSMakeRect(10, 9, lblW, 18);

    if (warning) {
        _bannerLabel.textColor = [NSColor systemOrangeColor];
        _bannerBox.layer.backgroundColor = [[NSColor systemOrangeColor] colorWithAlphaComponent:0.15].CGColor;
    } else if (accent) {
        _bannerLabel.textColor = [NSColor controlAccentColor];
        _bannerBox.layer.backgroundColor = [[NSColor controlAccentColor] colorWithAlphaComponent:0.14].CGColor;
    } else {
        _bannerLabel.textColor = NSColor.secondaryLabelColor;
        _bannerBox.layer.backgroundColor = [[NSColor quaternaryLabelColor] colorWithAlphaComponent:0.14].CGColor;
    }
}

- (void)refreshUI
{
    auto& m = port_kbm::global_mapper();
    const auto cfg = m.config();
    _sensSlider.doubleValue = cfg.mouse_sensitivity;
    _sensLabel.stringValue = [NSString stringWithFormat:@"%.2f×", cfg.mouse_sensitivity];
    _invertCheck.state = cfg.invert_y ? NSControlStateValueOn : NSControlStateValueOff;

    for (int i = 0; i < port_kbm::kActionCount; i++) {
        const auto act = static_cast<port_kbm::Action>(i);
        for (int s = 0; s < port_kbm::kSlotsPerAction; s++) {
            NSButton* b = _slotBtns[i][s];
            const auto bind = cfg.bindings[i][s];
            if (_capturing && _capAction == act && _capSlot == s) {
                b.title = @"Press key…";
                b.contentTintColor = [NSColor controlAccentColor];
            } else {
                const std::string label = port_kbm::binding_display_name(bind);
                const bool dup = !bind.empty() && !m.find_conflicts(act, bind).empty();
                const bool cheat = port_kbm::cheat_key_warning(bind) != nullptr;
                b.title = (dup || cheat)
                    ? [NSString stringWithFormat:@"! %s", label.c_str()]
                    : @(label.c_str());
                b.contentTintColor = (dup || cheat) ? [NSColor systemOrangeColor] : nil;
                if (dup)        b.toolTip = @"Conflicts with another action";
                else if (cheat) b.toolTip = [NSString stringWithFormat:@"Also used by Cheats menu: %s", port_kbm::cheat_key_warning(bind)];
                else            b.toolTip = nil;
            }
            _clearBtns[i][s].enabled = !_capturing && !bind.empty();
        }
    }
}

- (void)sensitivityChanged:(id)sender
{
    (void)sender;
    auto& m = port_kbm::global_mapper();
    m.set_sensitivity((float)_sensSlider.doubleValue);
    _sensLabel.stringValue = [NSString stringWithFormat:@"%.2f×", m.sensitivity()];
    m.save(port_kbm::controls_file_path());
}

- (void)invertChanged:(id)sender
{
    (void)sender;
    auto& m = port_kbm::global_mapper();
    m.set_invert_y(_invertCheck.state == NSControlStateValueOn);
    m.save(port_kbm::controls_file_path());
}

- (void)clearSlot:(id)sender
{
    [self stopCapture];
    _hasConflict = NO;
    const NSInteger tag = [(NSButton*)sender tag];
    const auto act = static_cast<port_kbm::Action>(tag / 4);
    const int slot = (int)(tag % 4);
    auto& m = port_kbm::global_mapper();
    m.clear_binding(act, slot);
    m.save(port_kbm::controls_file_path());
    [self setBanner:@"Binding cleared." accent:NO warning:NO conflictButtons:NO];
    [self refreshUI];
}

- (void)resetDefaults:(id)sender
{
    (void)sender;
    [self stopCapture];
    _hasConflict = NO;
    auto& m = port_kbm::global_mapper();
    m.reset_defaults();
    m.save(port_kbm::controls_file_path());
    [self setBanner:@"Controls reset to defaults." accent:NO warning:NO conflictButtons:NO];
    [self refreshUI];
}

- (void)stopCapture
{
    _capturing = NO;
    g_capturing_bind.store(false, std::memory_order_release);
    if (_capTimer) { [_capTimer invalidate]; _capTimer = nil; }
    if (_capMouseMonitor) { [NSEvent removeMonitor:_capMouseMonitor]; _capMouseMonitor = nil; }
}

- (void)proposeBinding:(port_kbm::Binding)b
{
    [self stopCapture];
    auto& m = port_kbm::global_mapper();
    const auto conflicts = m.find_conflicts(_capAction, b);
    if (!conflicts.empty()) {
        _hasConflict = YES;
        _confAction  = _capAction;
        _confSlot    = _capSlot;
        _confBinding = b;
        const auto& other = port_kbm::action_info(conflicts[0].action);
        const std::string bname = port_kbm::binding_display_name(b);
        NSString* msg = [NSString stringWithFormat:@"'%s' is already bound to %s.", bname.c_str(), other.name];
        [self setBanner:msg accent:NO warning:YES conflictButtons:YES];
        [self refreshUI];
        return;
    }

    _hasConflict = NO;
    m.set_binding(_capAction, _capSlot, b);
    m.save(port_kbm::controls_file_path());
    [self reportPostBindWarning:b];
    [self refreshUI];
}

- (void)reportPostBindWarning:(port_kbm::Binding)b
{
    if (const char* cw = port_kbm::cheat_key_warning(b)) {
        NSString* msg = [NSString stringWithFormat:@"Warning: also used by Cheats menu — %s.", cw];
        [self setBanner:msg accent:NO warning:YES conflictButtons:NO];
    } else if (b.kind == port_kbm::BindKind::Key && b.code == port_kbm::kVkLeftControl) {
        [self setBanner:@"Note: Left Ctrl bound; use Cmd+Tab or Controls menu to release cursor."
                 accent:NO warning:YES conflictButtons:NO];
    } else {
        const std::string bname = port_kbm::binding_display_name(b);
        const auto& info = port_kbm::action_info(_capAction);
        NSString* msg = [NSString stringWithFormat:@"Bound %s to '%s'.", info.name, bname.c_str()];
        [self setBanner:msg accent:NO warning:NO conflictButtons:NO];
    }
}

- (void)conflictReplace:(id)sender
{
    (void)sender;
    if (!_hasConflict) return;
    auto& m = port_kbm::global_mapper();
    m.assign_replacing_conflicts(_confAction, _confSlot, _confBinding);
    m.save(port_kbm::controls_file_path());
    _hasConflict = NO;
    _capAction = _confAction;
    [self reportPostBindWarning:_confBinding];
    [self refreshUI];
}

- (void)conflictKeepBoth:(id)sender
{
    (void)sender;
    if (!_hasConflict) return;
    auto& m = port_kbm::global_mapper();
    m.set_binding(_confAction, _confSlot, _confBinding);
    m.save(port_kbm::controls_file_path());
    _hasConflict = NO;
    _capAction = _confAction;
    [self reportPostBindWarning:_confBinding];
    [self refreshUI];
}

- (void)conflictCancel:(id)sender
{
    (void)sender;
    _hasConflict = NO;
    [self setBanner:@"Rebind cancelled." accent:NO warning:NO conflictButtons:NO];
    [self refreshUI];
}

- (void)beginCapture:(id)sender
{
    [self stopCapture];
    _hasConflict = NO;
    const NSInteger tag = [(NSButton*)sender tag];
    _capAction = static_cast<port_kbm::Action>(tag / 4);
    _capSlot   = (int)(tag % 4);
    _capturing = YES;
    g_capturing_bind.store(true, std::memory_order_release);

    /* Snapshot currently held keys so releasing an already-down key is ignored. */
    for (uint16_t k = 0; k < 128; k++)
        _capInitialKeys[k] = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, k);

    const auto& info = port_kbm::action_info(_capAction);
    NSString* msg = [NSString stringWithFormat:@"Listening for %s (%s) — press a key, mouse button, or scroll wheel (Esc to cancel).",
                     info.name, _capSlot == 0 ? "Primary" : "Secondary"];
    [self setBanner:msg accent:YES warning:NO conflictButtons:NO];
    [self refreshUI];

    /* Poll CGEventSourceKeyState because rsx_metal_backend's pump_messages_impl
     * discards NSEventTypeKeyDown/KeyUp before [NSApp sendEvent:]. This also
     * catches standalone modifier keys (Left/Right Shift, Option, Ctrl, Cmd). */
    __weak PortControlsController* weakSelf = self;
    _capTimer = [NSTimer timerWithTimeInterval:0.016 repeats:YES block:^(NSTimer* t) {
        (void)t;
        PortControlsController* s = weakSelf;
        if (!s || !s->_capturing) return;
        for (uint16_t k = 0; k < 128; k++) {
            const bool down = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, k);
            if (down && !s->_capInitialKeys[k]) {
                if (k == port_kbm::kVkEscape) {
                    [s stopCapture];
                    [s setBanner:@"Rebind cancelled." accent:NO warning:NO conflictButtons:NO];
                    [s refreshUI];
                } else {
                    [s proposeBinding:port_kbm::Binding::key(k)];
                }
                return;
            }
            if (!down) s->_capInitialKeys[k] = false;
        }
    }];
    [[NSRunLoop mainRunLoop] addTimer:_capTimer forMode:NSRunLoopCommonModes];

    /* Mouse buttons and scroll wheel ARE forwarded by pump_messages_impl. */
    const NSEventMask mask = NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown |
                             NSEventMaskOtherMouseDown | NSEventMaskScrollWheel;
    _capMouseMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent*(NSEvent* ev) {
        PortControlsController* s = weakSelf;
        if (!s || !s->_capturing) return ev;
        if (ev.window != s->_win) {
            [s stopCapture];
            [s setBanner:@"Rebind cancelled." accent:NO warning:NO conflictButtons:NO];
            [s refreshUI];
            return ev;
        }
        if (ev.type == NSEventTypeScrollWheel) {
            if (std::fabs(ev.scrollingDeltaY) > 0.1) {
                [s proposeBinding:port_kbm::Binding::wheel(ev.scrollingDeltaY > 0 ? 0 : 1)];
                return nil;
            }
            return ev;
        }
        const NSInteger bn = ev.buttonNumber;
        if (bn >= 0 && bn <= 4) {
            [s proposeBinding:port_kbm::Binding::mouse((uint16_t)bn)];
            return nil;
        }
        return ev;
    }];
}

- (void)setSampleConflictForPreview
{
    _hasConflict = YES;
    _confAction  = port_kbm::Action::R2;
    _confSlot    = 1;
    _confBinding = port_kbm::Binding::key(49);
    [self setBanner:@"'Space' is already bound to Jump." accent:NO warning:YES conflictButtons:YES];
    [self refreshUI];
}

@end

static PortControlsController* g_controls_ctrl = nil;

bool port_kbm::render_controls_window_png(const char* png_path, bool show_sample_conflict)
{
    if (!png_path || !*png_path) return false;
    @autoreleasepool {
        [NSApplication sharedApplication];
        PortControlsController* ctrl = [PortControlsController new];
        NSWindow* w = [ctrl ensureWindow];
        if (show_sample_conflict) [ctrl setSampleConflictForPreview];
        NSView* v = w.contentView;
        __block NSBitmapImageRep* rep = nil;
        [w.effectiveAppearance performAsCurrentDrawingAppearance:^{
            [v layoutSubtreeIfNeeded];
            rep = [v bitmapImageRepForCachingDisplayInRect:v.bounds];
            if (rep) [v cacheDisplayInRect:v.bounds toBitmapImageRep:rep];
        }];
        if (!rep) return false;
        NSData* png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        if (!png) return false;
        return [png writeToFile:@(png_path) atomically:YES];
    }
}

/* =========================================================================
 * Runtime integration (full game build only; omitted in standalone tests)
 * ========================================================================= */
#ifndef PORT_KBM_STANDALONE

/* For cheats.mm: keys belong to the Controls window now. */
extern "C" bool port_kbm_busy(void) { return g_controls_open.load(std::memory_order_relaxed); }

@interface PortControlsMenuTarget : NSObject <NSMenuItemValidation>
@end
@implementation PortControlsMenuTarget
- (void)openControls:(id)sender
{
    (void)sender;
    if (!g_controls_ctrl) g_controls_ctrl = [PortControlsController new];
    [g_controls_ctrl showWindow];
}
- (void)togglePointerRelease:(id)sender
{
    (void)sender;
    const bool rel = !g_user_released.load(std::memory_order_relaxed);
    g_user_released.store(rel, std::memory_order_relaxed);
    if (rel) pointer_release_now();
}
- (BOOL)validateMenuItem:(NSMenuItem*)item
{
    if (item.action == @selector(togglePointerRelease:)) {
        item.state = g_user_released.load(std::memory_order_relaxed)
            ? NSControlStateValueOn : NSControlStateValueOff;
    }
    return YES;
}
@end

namespace {

/* ---- Guest memory & function lookup (same pattern as cheats.mm) --------- */
typedef void (*Fn)(ppu_context*);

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

std::atomic<bool>     g_native_actions_hooked{false};
std::atomic<bool>     g_pad_fallback_forced{false};
std::atomic<bool>     g_pad_no_keyboard{false};
std::atomic<bool>     g_trace{false};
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
            ftruncate(fileno(f), 0);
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

bool app_is_focused()
{
    if (g_test_inj.enabled) return true;
    return NSApp && NSApp.active && !g_controls_open.load(std::memory_order_relaxed) &&
           !g_menu_tracking.load(std::memory_order_relaxed);
}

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

    const float new_yaw   = port_kbm::wrap_pi(old_yaw + d.yaw);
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
            const float yaw   = port_kbm::wrap_pi(rdf(self + 0x194u) + d.yaw);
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

void write_utf16be_utf8(uint32_t ea, const std::string& utf8)
{
    @autoreleasepool {
        NSString* ns = [NSString stringWithUTF8String:utf8.c_str()];
        if (!ns) return;
        const NSUInteger n = std::min<NSUInteger>(ns.length, 126);
        for (NSUInteger i = 0; i < n; i++)
            vm_write16(ea + (uint32_t)i * 2u, [ns characterAtIndex:i]);
        vm_write16(ea + (uint32_t)n * 2u, 0);
    }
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
    g_last_kbm_poll_ms.store(now_ms_steady(), std::memory_order_relaxed);
    if (!focused) {
        port_kbm::global_mapper().clear_motion();
        pointer_release_now();
        return;
    }
    /* When native logical-input hooks are active, keep cellPad clean so pad_cur[0]
     * reflects only real controllers / PAD_FILE. L3 (not in fn_30844a98) still
     * passes through cleanly if bound and pressed. */
    if (g_native_actions_hooked.load(std::memory_order_acquire) &&
        !g_pad_fallback_forced.load(std::memory_order_relaxed)) {
        const auto st = port_kbm::global_mapper().poll_actions(app_is_focused());
        if (st.down[(int)port_kbm::Action::L3]) out->buttons |= port_kbm::kPadL3;
        return;
    }
    port_kbm::global_mapper().poll_pad(out, app_is_focused());
}

/* ---- Main-thread AppKit menu, mouse event monitor & pointer capture ----- */
bool should_capture_pointer_on_main()
{
    if (g_headless.load(std::memory_order_relaxed)) return false;
    if (g_test_inj.enabled) return false;      /* a test copy never takes the real pointer */
    if (g_pad_no_keyboard.load(std::memory_order_relaxed)) return false;
    if (g_controls_open.load(std::memory_order_relaxed)) return false;
    if (g_menu_tracking.load(std::memory_order_relaxed)) return false;
    if (g_capturing_bind.load(std::memory_order_relaxed)) return false;
    if (g_user_released.load(std::memory_order_relaxed)) return false;
    if (!NSApp || !NSApp.active || NSApp.modalWindow != nil) return false;

    NSWindow* kw = NSApp.keyWindow;
    if (!kw || !kw.visible || kw.miniaturized) return false;
    if (g_controls_ctrl && kw == [g_controls_ctrl ensureWindow]) return false;
    if ([kw isKindOfClass:[NSPanel class]]) return false;

    /* Release immediately when Command is held (Cmd+Tab, Cmd+Q, Cmd+Ctrl+F). */
    const CGEventFlags flags = CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState);
    if (flags & kCGEventFlagMaskCommand) return false;

    /* Do not capture while a physical controller is the active device. */
    if (port_kbm::global_mapper().last_device() == port_kbm::InputDevice::Controller)
        return false;
    const uint64_t last_kbm = g_last_kbm_poll_ms.load(std::memory_order_relaxed);
    if (!g_native_actions_hooked.load(std::memory_order_relaxed) &&
        last_kbm > 0 && now_ms_steady() - last_kbm > 500)
        return false;

    return true;
}

void update_pointer_capture_on_main()
{
    if (g_headless.load(std::memory_order_relaxed)) return;
    const bool want = should_capture_pointer_on_main();
    const bool have = g_pointer_captured.load(std::memory_order_relaxed);
    if (want == have) return;

    if (want) {
        NSWindow* kw = NSApp.keyWindow;
        if (kw && NSScreen.screens.count > 0) {
            const NSRect r = kw.frame;
            const CGFloat mainH = NSScreen.screens[0].frame.size.height;
            const CGPoint center = CGPointMake(NSMidX(r), mainH - NSMidY(r));
            CGWarpMouseCursorPosition(center);
        }
        /* off by default, and without it only drags report movement */
        kw.acceptsMouseMovedEvents = YES;
        CGAssociateMouseAndMouseCursorPosition(false);
        [NSCursor hide];
        g_pointer_captured.store(true, std::memory_order_release);
    } else {
        pointer_release_now();
    }
}

void install_ui_and_monitors_on_main()
{
    static bool installed = false;
    if (installed) return;
    installed = true;

    /* Menu bar item (self-contained: does not touch app_setup.mm or cheats.mm). */
    static PortControlsMenuTarget* target = [PortControlsMenuTarget new];
    NSMenu* menu = [[NSMenu alloc] initWithTitle:@"Controls"];
    NSMenuItem* openItem = [menu addItemWithTitle:@"Controls…" action:@selector(openControls:) keyEquivalent:@""];
    openItem.target = target;
    [menu addItem:NSMenuItem.separatorItem];
    NSMenuItem* relItem = [menu addItemWithTitle:@"Release Mouse Cursor   [Left Ctrl]"
                                          action:@selector(togglePointerRelease:)
                                   keyEquivalent:@""];
    relItem.target = target;
    NSMenuItem* top = [[NSMenuItem alloc] initWithTitle:@"Controls" action:nil keyEquivalent:@""];
    top.submenu = menu;
    [NSApp.mainMenu addItem:top];

    if (g_headless.load(std::memory_order_relaxed)) return;

    NSNotificationCenter* nc = NSNotificationCenter.defaultCenter;
    auto releaseBlock = ^(NSNotification* n) { (void)n; pointer_release_now(); port_kbm::global_mapper().clear_motion(); };
    [nc addObserverForName:NSApplicationWillResignActiveNotification object:nil queue:nil usingBlock:releaseBlock];
    [nc addObserverForName:NSApplicationDidResignActiveNotification  object:nil queue:nil usingBlock:releaseBlock];
    [nc addObserverForName:NSApplicationWillHideNotification         object:nil queue:nil usingBlock:releaseBlock];
    [nc addObserverForName:NSApplicationWillTerminateNotification    object:nil queue:nil usingBlock:releaseBlock];
    [nc addObserverForName:NSWindowDidResignKeyNotification          object:nil queue:nil usingBlock:releaseBlock];
    [nc addObserverForName:NSMenuDidBeginTrackingNotification        object:nil queue:nil usingBlock:^(NSNotification* n) {
        (void)n;
        g_menu_tracking.store(true, std::memory_order_release);
        port_kbm::global_mapper().set_suppressed(true);
        pointer_release_now();
    }];
    [nc addObserverForName:NSMenuDidEndTrackingNotification          object:nil queue:nil usingBlock:^(NSNotification* n) {
        (void)n;
        g_menu_tracking.store(false, std::memory_order_release);
        if (!g_controls_open.load(std::memory_order_relaxed))
            port_kbm::global_mapper().set_suppressed(false);
    }];

    /* Local event monitor: pump_messages_impl forwards all mouse & scroll events
     * through [NSApp sendEvent:], so deltaX/deltaY and wheel ticks arrive here. */
    const NSEventMask mask = NSEventMaskMouseMoved | NSEventMaskLeftMouseDragged |
                             NSEventMaskRightMouseDragged | NSEventMaskOtherMouseDragged |
                             NSEventMaskScrollWheel | NSEventMaskLeftMouseDown |
                             NSEventMaskFlagsChanged;
    [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent*(NSEvent* ev) {
        if (g_controls_open.load(std::memory_order_relaxed) ||
            g_menu_tracking.load(std::memory_order_relaxed) ||
            g_capturing_bind.load(std::memory_order_relaxed)) {
            return ev;
        }
        if (ev.type == NSEventTypeFlagsChanged) {
            if (ev.modifierFlags & NSEventModifierFlagCommand) pointer_release_now();
            return ev;
        }
        if (ev.type == NSEventTypeLeftMouseDown) {
            /* Clicking inside the game window re-captures after a Left Control release,
             * swallowing that click so it does not trigger an attack. */
            NSWindow* w = ev.window;
            if (w && w == NSApp.keyWindow && g_user_released.load(std::memory_order_relaxed) &&
                NSPointInRect(ev.locationInWindow, w.contentView.bounds)) {
                g_user_released.store(false, std::memory_order_relaxed);
                port_kbm::g_swallow_left_btn.store(true, std::memory_order_relaxed);
                update_pointer_capture_on_main();
                return nil;
            }
            return ev;
        }
        if (ev.type == NSEventTypeScrollWheel) {
            if (NSApp.active && std::fabs(ev.scrollingDeltaY) > 0.1)
                port_kbm::global_mapper().add_wheel(ev.scrollingDeltaY > 0 ? 1 : -1);
            return ev;
        }
        /* Mouse move / drag: feed deltas only while pointer is captured (or
         * cursor is inside the active game window). */
        if (g_pointer_captured.load(std::memory_order_relaxed)) {
            const double dx = ev.deltaX, dy = ev.deltaY;
            if (dx != 0.0 || dy != 0.0)
                port_kbm::global_mapper().add_mouse_delta(dx, dy);
        }
        return ev;
    }];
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

void kbm_frame_poll()
{
    try_install_game_hooks();

    static uint32_t n = 0;
    if (n++ % 4) return;
    if (g_headless.load(std::memory_order_relaxed)) return;

    static bool menu_queued = false;
    if (!menu_queued && NSApp && NSApp.windows.count) {
        menu_queued = true;
        dispatch_async(dispatch_get_main_queue(), ^{ install_ui_and_monitors_on_main(); });
    }

    /* Left Control tap toggles pointer release (unless the user bound Left Control). */
    if (NSApp && NSApp.active && !g_controls_open.load(std::memory_order_relaxed) &&
        !g_capturing_bind.load(std::memory_order_relaxed)) {
        const CGEventFlags flags = CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState);
        if (flags & kCGEventFlagMaskCommand) {
            pointer_release_now();
        } else if (!port_kbm::global_mapper().is_key_bound(port_kbm::kVkLeftControl)) {
            static bool was_lctrl = false;
            const bool down = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, port_kbm::kVkLeftControl);
            if (down && !was_lctrl) {
                const bool rel = !g_user_released.load(std::memory_order_relaxed);
                g_user_released.store(rel, std::memory_order_relaxed);
                if (rel) pointer_release_now();
            }
            was_lctrl = down;
        }
    }

    dispatch_async(dispatch_get_main_queue(), ^{ update_pointer_capture_on_main(); });
}

void kbm_start(const char*)
{
    const char* hl = getenv("PS3RECOMP_METAL_HEADLESS");
    g_headless.store(hl && *hl && strcmp(hl, "0") != 0, std::memory_order_release);
    const char* nokb = getenv("PAD_NO_KEYBOARD");
    g_pad_no_keyboard.store(nokb && *nokb && strcmp(nokb, "0") != 0, std::memory_order_release);
    g_pad_fallback_forced.store(getenv("PORT_KBM_PAD_FALLBACK") != nullptr, std::memory_order_release);
    g_trace.store(getenv("PORT_KBM_TRACE") != nullptr, std::memory_order_release);

    if (!g_headless.load(std::memory_order_relaxed))
        install_exit_release();

    auto& m = port_kbm::global_mapper();
    m.load(port_kbm::controls_file_path());

    if (const char* tf = getenv("PORT_KBM_TEST_FILE"); tf && *tf) {
        g_test_inj.enabled = true;
        strncpy(g_test_inj.path, tf, sizeof g_test_inj.path - 1);
        port_kbm::InputSource src{};
        src.key_down   = TestInjector::key_down;
        src.mouse_down = TestInjector::mouse_down;
        src.now_us     = port_kbm::host_now_us;
        src.ctx        = &g_test_inj;
        m.set_source(src);
        fprintf(stderr, "[kbm] test injector active: %s\n", g_test_inj.path);
    }

    /* Names now and whenever the layout changes; a new version redraws the prompts. */
    dispatch_async(dispatch_get_main_queue(), ^{
        void (^names)(NSNotification*) = ^(NSNotification*) {
            port_kbm::refresh_key_names();
            auto& mm = port_kbm::global_mapper(); mm.set_config(mm.config());
        };
        names(nil);
        [NSDistributedNotificationCenter.defaultCenter
            addObserverForName:(__bridge NSString*)kTISNotifySelectedKeyboardInputSourceChanged
                        object:nil queue:NSOperationQueue.mainQueue usingBlock:names];
    });

    g_pad_kbm_poll = cellpad_kbm_hook;
}

void kbm_stop()
{
    pointer_release_now();
}

const bool g_kbm_registered = [] {
    PortExtensionCallbacks c{};
    c.start      = kbm_start;
    c.frame_poll = kbm_frame_poll;
    c.stop       = kbm_stop;
    return port_extension_register(&c) == 0;
}();

}  // namespace
#endif  // !PORT_KBM_STANDALONE
