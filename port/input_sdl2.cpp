/* input_sdl2.cpp -- keyboard and mouse on Linux and Windows: what input_host.h
 * asks a system for, through the tables of shattered_platform.h.
 *
 * Inside the port a key is a macOS key code, and shattered_key_mac_to_usb gives
 * the USB usage that SDL knows. A key that no Mac has is kFromUsage + usage.
 *
 * controls.json holds usages (version 2). A file from a Mac is converted, with the
 * old one kept beside it. There is no Controls window: the file is written at the
 * first start with a name for every key, a name can be edited, and a saved change
 * counts at once. */
#include "app_sdl2.h"
#include "input_host.h"
#include "json_edit.h"
#include "shattered_platform.h"

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iterator>

namespace fs = std::filesystem;
using namespace port_kbm;

namespace {

constexpr uint16_t kFromUsage = 0x100;
constexpr uint16_t kUsages = 0xE8;
constexpr uint32_t kLeftControl = 0xE0;       /* usage */
constexpr uint16_t kVkLeftControl = 59;

const shattered_platform* g_platform = nullptr;      /* set before any other thread starts */
std::atomic<bool> g_focused{false};
std::atomic<bool> g_released{false};          /* the player let go of the pointer */
std::atomic<bool> g_captured{false};
std::atomic<bool> g_swallow_left{false};      /* the click that took it back is no punch */
bool g_control_tap = false;
fs::file_time_type g_file_time{};
std::chrono::steady_clock::time_point g_next_check{};

uint16_t usage_of(uint16_t vk) { return vk >= kFromUsage ? (uint16_t)(vk - kFromUsage) : shattered_key_mac_to_usb(vk); }
uint16_t key_of(uint16_t usage)
{
    const uint16_t vk = shattered_key_usb_to_mac(usage);
    return vk == 0xFFFF ? (uint16_t)(kFromUsage + usage) : vk;
}

bool key_down(uint16_t vk, void*)
{
    const uint16_t usage = usage_of(vk);
    return g_platform && usage && g_platform->input->key_down(g_platform->input->user, usage);
}
bool mouse_down(uint16_t button, void*)
{
    if (!g_platform || button > 4 || g_released.load(std::memory_order_relaxed)) return false;
    const bool down = g_platform->input->button_down(g_platform->input->user, (uint8_t)button) != 0;
    if (button == 0 && g_swallow_left.load(std::memory_order_relaxed)) {
        if (!down) g_swallow_left.store(false, std::memory_order_relaxed);
        return false;
    }
    return down;
}

std::string name_of_usage(uint16_t usage)
{
    char text[64] = "";
    if (g_platform) g_platform->input->key_name(g_platform->input->user, usage, text, sizeof text);
    return text;
}

fs::path to_path(const std::string& utf8) { return fs::path(std::u8string(utf8.begin(), utf8.end())); }

bool read_file(const fs::path& path, std::string& out)
{
    std::ifstream in(path, std::ios::binary);
    if (!in) return false;
    out.assign(std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>());
    return !in.bad();
}

/* ---- controls.json ---------------------------------------------------------- */

std::string lower(std::string s)
{
    for (char& c : s) if (c >= 'A' && c <= 'Z') c = (char)(c + 32);
    return s;
}

/* A name as binding_display_name writes it, in any case. False: nobody's name. */
bool binding_from_name(const std::string& name, Binding& out)
{
    const std::string want = lower(name);
    for (uint16_t b = 0; b < 5; b++) if (lower(binding_display_name(Binding::mouse(b))) == want) { out = Binding::mouse(b); return true; }
    for (uint16_t w = 0; w < 2; w++) if (lower(binding_display_name(Binding::wheel(w))) == want) { out = Binding::wheel(w); return true; }
    for (uint16_t u = 4; u < kUsages; u++) if (lower(name_of_usage(u)) == want) { out = Binding::key(key_of(u)); return true; }
    return false;
}

std::string binding_text(Binding b)
{
    if (b.empty()) return "null";
    const char* type = b.kind == BindKind::Key ? "key" : b.kind == BindKind::MouseButton ? "mouse" : "wheel";
    const unsigned code = b.kind == BindKind::Key ? usage_of(b.code) : b.code;
    return "{ \"type\": \"" + std::string(type) + "\", \"code\": " + std::to_string(code) +
           ", \"name\": " + json_edit::quote(binding_display_name(b)) + " }";
}

/* null, an object, or just a name: "Left Shift". False: not understood. */
bool parse_binding(const std::string& raw, Binding& out)
{
    out = {};
    if (raw == "null") return true;
    if (!raw.empty() && raw[0] == '"') return binding_from_name(json_edit::unquote(raw), out);
    std::string value;
    if (json_edit::get(raw, "name", value) && binding_from_name(json_edit::unquote(value), out)) return true;
    std::string type;
    if (!json_edit::get(raw, "type", type)) return false;
    type = json_edit::unquote(type);
    if (type == "none") return true;
    if (!json_edit::get(raw, "code", value)) return false;
    char* end = nullptr;
    const long code = std::strtol(value.c_str(), &end, 10);
    if (end == value.c_str() || code < 0) return false;
    if (type == "key" && code >= 4 && code < kUsages) { out = Binding::key(key_of((uint16_t)code)); return true; }
    if (type == "mouse" && code < 5) { out = Binding::mouse((uint16_t)code); return true; }
    if (type == "wheel" && code < 2) { out = Binding::wheel((uint16_t)code); return true; }
    return false;
}

void remember_time(const fs::path& path)
{
    std::error_code e;
    const auto time = fs::last_write_time(path, e);
    g_file_time = e ? fs::file_time_type{} : time;
}

/* What the file names are only known on the main thread's word: SDL's names are
 * read when the window opens, before the first load. */
void watch_file()
{
    const auto now = std::chrono::steady_clock::now();
    if (now < g_next_check) return;
    g_next_check = now + std::chrono::seconds(1);
    std::error_code e;
    const std::string file = controls_file_path();
    const auto time = fs::last_write_time(to_path(file), e);
    if (e || time == g_file_time) return;
    if (global_mapper().load(file)) std::fprintf(stderr, "[kbm] controls.json read again\n");
}

void apply_pointer()
{
    const bool want = g_focused.load(std::memory_order_relaxed) && !g_released.load(std::memory_order_relaxed) &&
                      !hook_state().injected.load(std::memory_order_relaxed) &&
                      !hook_state().no_keyboard.load(std::memory_order_relaxed) &&
                      global_mapper().last_device() != InputDevice::Controller;
    if (g_captured.exchange(want, std::memory_order_acq_rel) == want) return;
    g_platform->input->set_pointer_captured(g_platform->input->user, want);
}

}  // namespace

/* ---- input_host.h ------------------------------------------------------------ */

namespace port_kbm {

InputSource default_host_source()
{
    InputSource s{};
    s.key_down = key_down;
    s.mouse_down = mouse_down;
    s.now_us = host_now_us;
    return s;
}

std::string key_name_for_layout(uint16_t vk)
{
    const std::string name = name_of_usage(usage_of(vk));
    return name.empty() ? "Key " + std::to_string(usage_of(vk)) : name;
}

bool host_focused() { return g_focused.load(std::memory_order_relaxed); }

/* The main thread takes it again if the reason is gone. */
void host_release_pointer()
{
    if (g_platform && g_captured.exchange(false, std::memory_order_acq_rel))
        g_platform->input->set_pointer_captured(g_platform->input->user, 0);
}

/* PORT_CONTROLS_FILE is looked at there. */
std::string controls_file_path()
{
    std::string text(shattered_standard_path(SHATTERED_PATH_CONTROLS_FILE, nullptr, 0), '\0');
    if (!text.empty()) shattered_standard_path(SHATTERED_PATH_CONTROLS_FILE, text.data(), text.size() + 1);
    return text;
}

bool InputMapper::save(const std::string& path) const
{
    const Config c = config();
    char number[32];
    std::snprintf(number, sizeof number, "%d.%03d", (int)c.mouse_sensitivity,
                  (int)std::lround((c.mouse_sensitivity - (float)(int)c.mouse_sensitivity) * 1000.0f) % 1000);
    std::string text = "{\n  \"version\": 2,\n"
        "  \"help\": \"Two keys for each action. Change a name, like W, Left Shift, Right Click or Wheel Up, and save. null is none. Delete this file to start over.\",\n"
        "  \"mouse_sensitivity\": " + std::string(number) + ",\n  \"invert_y\": " + (c.invert_y ? "true" : "false") + ",\n  \"bindings\": {\n";
    for (int i = 0; i < kActionCount; i++)
        text += "    \"" + std::string(action_info((Action)i).json_key) + "\": [ " + binding_text(c.bindings[i][0]) + ", " +
                binding_text(c.bindings[i][1]) + (i + 1 < kActionCount ? " ],\n" : " ]\n");
    text += "  }\n}\n";

    const fs::path file = to_path(path);
    std::error_code e;
    if (file.has_parent_path()) fs::create_directories(file.parent_path(), e);
    fs::path part = file;
    part += ".tmp";
    {
        std::ofstream out(part, std::ios::binary | std::ios::trunc);
        if (!out.write(text.data(), (std::streamsize)text.size()) || !out.flush()) return false;
    }
    fs::rename(part, file, e);
    if (e) { std::error_code ignored; fs::remove(part, ignored); }
    return !e;
}

bool InputMapper::load(const std::string& path)
{
    const fs::path file = to_path(path);
    std::error_code e;
    if (path.empty()) { reset_defaults(); return false; }
    if (!fs::exists(file, e)) {
        reset_defaults();
        if (!save(path)) std::fprintf(stderr, "[kbm] could not write %s\n", path.c_str());
        remember_time(file);
        return false;
    }
    const int converted = shattered_controls_migrate_file(path.c_str());
    if (converted == 1) std::fprintf(stderr, "[kbm] controls.json came from a Mac and was converted\n");
    remember_time(file);
    std::string text, raw;
    if (converted < 0 || !read_file(file, text) || !json_edit::get(text, "version", raw)) {
        std::fprintf(stderr, "[kbm] controls.json was not understood (%d); using defaults\n", converted);
        reset_defaults();
        return false;
    }
    Config c = default_config();
    if (json_edit::get(text, "mouse_sensitivity", raw)) {
        char* end = nullptr;
        const double v = std::strtod(raw.c_str(), &end);
        if (end != raw.c_str() && std::isfinite(v)) c.mouse_sensitivity = (float)std::clamp(v, 0.1, 3.0);
    }
    if (json_edit::get(text, "invert_y", raw)) c.invert_y = raw == "true";
    std::string all;
    if (json_edit::get(text, "bindings", all)) {
        for (int i = 0; i < kActionCount; i++) {
            const char* name = action_info((Action)i).json_key;
            if (!json_edit::get(all, name, raw) || raw.empty() || raw[0] != '[') continue;
            Binding both[kSlotsPerAction]{};
            bool ok = true;
            size_t at = json_edit::skip_space(raw, 1);
            for (int s = 0; s < kSlotsPerAction && at < raw.size() && raw[at] != ']'; s++) {
                const size_t end = json_edit::skip_value(raw, at);
                if (end == at) { ok = false; break; }
                ok = parse_binding(raw.substr(at, end - at), both[s]) && ok;
                at = json_edit::skip_space(raw, end);
                if (at < raw.size() && raw[at] == ',') at = json_edit::skip_space(raw, at + 1);
            }
            if (ok) std::copy(both, both + kSlotsPerAction, c.bindings[i]);
            else std::fprintf(stderr, "[kbm] controls.json: \"%s\" was not understood and keeps its usual keys\n", name);
        }
    }
    set_config(c);
    return true;
}

}  // namespace port_kbm

/* The prompts that are pictures keep the console's buttons. button_art.mm draws
 * keys in their place on the Mac. */
extern "C" void port_button_art_refresh(void) {}

/* ---- app_sdl2.h ---------------------------------------------------------------- */

void port_input_open(const shattered_platform* platform) { g_platform = platform; }


void port_input_event(const shattered_event& e)
{
    switch (e.kind) {
    case SHATTERED_EVENT_FOCUS:
        g_focused.store(e.on != 0, std::memory_order_relaxed);
        g_control_tap = false;
        if (!e.on) { global_mapper().clear_motion(); host_release_pointer(); }
        break;
    case SHATTERED_EVENT_KEY:
        /* A tap on Left Control gives the pointer back, unless it is bound. */
        if (e.code != kLeftControl) { g_control_tap = false; break; }
        if (e.on) { g_control_tap = g_control_tap || !e.repeat; break; }
        if (g_control_tap && !global_mapper().is_key_bound(kVkLeftControl))
            g_released.store(!g_released.load(std::memory_order_relaxed), std::memory_order_relaxed);
        g_control_tap = false;
        break;
    case SHATTERED_EVENT_MOUSE:
        if (e.code == 0 && e.on && g_released.load(std::memory_order_relaxed)) {
            g_swallow_left.store(true, std::memory_order_relaxed);
            g_released.store(false, std::memory_order_relaxed);
        }
        break;
    case SHATTERED_EVENT_WHEEL:
        if (std::fabs(e.ticks) > 0.1f) global_mapper().add_wheel(e.ticks > 0 ? 1 : -1);
        break;
    default: break;
    }
}

void port_input_tick()
{
    float dx = 0, dy = 0;
    g_platform->input->take_mouse_delta(g_platform->input->user, &dx, &dy);
    if (g_captured.load(std::memory_order_relaxed)) global_mapper().add_mouse_delta(dx, dy);
    apply_pointer();
    watch_file();
}
