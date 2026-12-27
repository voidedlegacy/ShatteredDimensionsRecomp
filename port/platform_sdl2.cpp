/* platform_sdl2.cpp -- Linux and Windows behind shattered_platform.h: window,
 * input, sound, folders and menus through SDL2.
 *
 * On Apple systems this file is empty, unless SHATTERED_USE_SDL2 is defined.
 *
 *   int main(int argc, char** argv) {
 *       const shattered_platform* p = shattered_sdl2_open(argc, argv, "Title", 1280, 720);
 *       shattered_sdl2_set_handlers(ctx, picked, open_controls);
 *       ... run the guest on a thread of its own ...
 *       while (p->window->pump(p->window->user, on_event, ctx)) { ... }
 *       shattered_sdl2_close();
 *   }
 *
 * open, close, set_handlers and the tables `window` and `overlay` belong to the
 * main thread, because Windows delivers events to the thread that made the
 * window. Nothing here fails for want of a display, a sound device or a mouse.
 *
 * Folders come from shattered_standard_path: one set of rules for C and Rust. */
#if !defined(__APPLE__) || defined(SHATTERED_USE_SDL2)

#include "shattered_platform.h"

#define SDL_MAIN_HANDLED            /* main() stays ours on Windows */
#if defined(__has_include)
#  if __has_include(<SDL2/SDL.h>)
#    include <SDL2/SDL.h>
#    include <SDL2/SDL_vulkan.h>
#  else
#    include <SDL.h>
#    include <SDL_vulkan.h>
#  endif
#else
#  include <SDL.h>
#  include <SDL_vulkan.h>
#endif

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <mutex>
#include <string>
#include <system_error>
#include <vector>

#ifdef _WIN32
#  ifndef WIN32_LEAN_AND_MEAN
#    define WIN32_LEAN_AND_MEAN
#  endif
#  ifndef NOMINMAX
#    define NOMINMAX
#  endif
#  include <windows.h>
#  include <shlobj.h>
#endif

extern "C" {
/* Opens everything there is and returns the tables, which stay valid until the
 * program ends. Never NULL. Reads --game-dir from the arguments. */
const shattered_platform* shattered_sdl2_open(int argc, char** argv, const char* title,
                                              uint32_t width, uint32_t height);
void shattered_sdl2_close(void);
/* picked: the player chose this menu item. open_controls: show the controls; if
 * NULL, controls.json opens in the player's editor. Both are called on the main
 * thread, `picked` only from inside pump. */
void shattered_sdl2_set_handlers(void* ctx, void (*picked)(void* ctx, uint32_t id),
                                 void (*open_controls)(void* ctx));
}

namespace {

namespace fs = std::filesystem;
using Clock = std::chrono::steady_clock;

/* Page 7 of the USB HID usages ends here, and up to here SDL's scancodes are the
 * same numbers. Above it SDL counts its own way. */
constexpr unsigned kUsages = 0xE8;
constexpr unsigned kButtons = 5;

void say(const char* what, const char* why)
{
    std::fprintf(stderr, "[sdl2] %s%s%s\n", what, why && *why ? ": " : "", why ? why : "");
}

/* The rule for texts of shattered_platform.h. */
size_t put(const std::string& text, char* buf, size_t cap)
{
    if (buf && text.size() < cap) std::memcpy(buf, text.c_str(), text.size() + 1);
    return text.size();
}

fs::path to_path(const std::string& utf8)
{
#ifdef __cpp_char8_t
    return fs::path(std::u8string(utf8.begin(), utf8.end()));
#else
    return fs::u8path(utf8);
#endif
}
std::string to_utf8(const fs::path& path)
{
    const auto text = path.u8string();
    return std::string(text.begin(), text.end());
}

std::string standard_path(uint32_t which)
{
    std::string text(shattered_standard_path(which, nullptr, 0), '\0');
    if (!text.empty()) shattered_standard_path(which, &text[0], text.size() + 1);
    return text;
}

bool read_file(const fs::path& path, std::string& out)
{
    std::ifstream in(path, std::ios::binary);
    if (!in) return false;
    out.assign(std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>());
    return !in.bad();
}

/* ---- settings.json -------------------------------------------------------- */
/* Rust owns the format (Settings in platform.rs). This reads and replaces single
 * values of the outermost object and leaves every other byte alone. */
namespace settings {

size_t skip_space(const std::string& t, size_t i)
{
    for (;;) {
        while (i < t.size() && std::strchr(" \t\r\n", t[i]) && t[i]) i++;
        if (t.compare(i, 2, "//") == 0) i = std::min(t.find('\n', i), t.size());
        else if (t.compare(i, 2, "/*") == 0) {
            const size_t end = t.find("*/", i + 2);
            i = end == std::string::npos ? t.size() : end + 2;
        } else return i;
    }
}
size_t skip_string(const std::string& t, size_t i)      /* at the first quote */
{
    for (i++; i < t.size() && t[i] != '"'; i++) if (t[i] == '\\') i++;
    return std::min(i + 1, t.size());
}
size_t skip_value(const std::string& t, size_t i)
{
    int depth = 0;
    while (i < t.size()) {
        const char c = t[i];
        if (c == '"') { i = skip_string(t, i); if (!depth) return i; continue; }
        if (depth && c == '/') { const size_t n = skip_space(t, i); i = n > i ? n : i + 1; continue; }
        if (c == '{' || c == '[') depth++;
        else if (c == '}' || c == ']') { if (!depth) return i; if (!--depth) return i + 1; }
        else if (!depth && std::strchr(", \t\r\n/", c)) return i;
        i++;
    }
    return i;
}

struct Span { size_t begin = 0, end = 0; };
enum class Found { Yes, No, Broken };

/* `inside` is where the object's first entry is or would be. */
Found find(const std::string& t, const char* key, Span& value, size_t& inside, bool& empty)
{
    size_t i = skip_space(t, t.compare(0, 3, "\xEF\xBB\xBF") == 0 ? 3 : 0);
    if (i >= t.size() || t[i] != '{') return Found::Broken;
    inside = ++i;
    empty = true;
    Found result = Found::No;
    for (;;) {
        i = skip_space(t, i);
        if (i >= t.size()) return Found::Broken;
        if (t[i] == '}') return result;
        if (t[i] != '"') return Found::Broken;
        empty = false;
        const size_t name = i + 1;
        i = skip_string(t, i);
        const bool match = t.compare(name, i - 1 - name, key) == 0;
        i = skip_space(t, i);
        if (i >= t.size() || t[i] != ':') return Found::Broken;
        i = skip_space(t, i + 1);
        const size_t end = skip_value(t, i);
        if (end == i) return Found::Broken;
        if (match) { value = {i, end}; result = Found::Yes; }
        i = skip_space(t, end);
        if (i < t.size() && t[i] == ',') i++;
        else if (i >= t.size() || t[i] != '}') return Found::Broken;
    }
}

bool get(const std::string& t, const char* key, std::string& raw)
{
    Span v; size_t inside; bool empty;
    if (find(t, key, v, inside, empty) != Found::Yes) return false;
    raw = t.substr(v.begin, v.end - v.begin);
    return true;
}

bool set(std::string& t, const char* key, const std::string& raw)
{
    Span v; size_t inside = 0; bool empty = true;
    switch (find(t, key, v, inside, empty)) {
    case Found::Broken: return false;
    case Found::Yes:    t.replace(v.begin, v.end - v.begin, raw); return true;
    case Found::No:     break;
    }
    t.insert(inside, std::string("\n  \"") + key + "\": " + raw + (empty ? "\n" : ","));
    return true;
}

std::string quote(const std::string& text)
{
    std::string out = "\"";
    for (const char c : text) {
        if (c == '"' || c == '\\') { out += '\\'; out += c; }
        else if (static_cast<unsigned char>(c) < 0x20) {
            char code[8];
            std::snprintf(code, sizeof code, "\\u%04x", static_cast<unsigned>(c));
            out += code;
        } else out += c;
    }
    return out + '"';
}

void put_utf8(std::string& out, uint32_t c)
{
    if (c < 0x80) { out += static_cast<char>(c); return; }
    const int more = c < 0x800 ? 1 : c < 0x10000 ? 2 : 3;
    static const unsigned char lead[] = {0, 0xC0, 0xE0, 0xF0};
    out += static_cast<char>(lead[more] | (c >> (6 * more)));
    for (int k = more - 1; k >= 0; k--) out += static_cast<char>(0x80 | ((c >> (6 * k)) & 0x3F));
}

/* "" for anything that is not a text. */
std::string unquote(const std::string& raw)
{
    if (raw.size() < 2 || raw.front() != '"' || raw.back() != '"') return {};
    const size_t end = raw.size() - 1;
    const auto hex = [&](size_t at) -> uint32_t {
        return at + 4 <= end ? static_cast<uint32_t>(std::strtoul(raw.substr(at, 4).c_str(), nullptr, 16)) : 0xFFFD;
    };
    std::string out;
    for (size_t i = 1; i < end; i++) {
        if (raw[i] != '\\' || i + 1 >= end) { out += raw[i]; continue; }
        switch (raw[++i]) {
        case 'n': out += '\n'; break;
        case 't': out += '\t'; break;
        case 'r': out += '\r'; break;
        case 'b': out += '\b'; break;
        case 'f': out += '\f'; break;
        case 'u': {
            uint32_t c = hex(i + 1);
            i += 4;
            if (c >= 0xD800 && c < 0xDC00 && raw.compare(i + 1, 2, "\\u") == 0) {
                const uint32_t low = hex(i + 3);
                if (low >= 0xDC00 && low < 0xE000) { c = 0x10000 + ((c - 0xD800) << 10) + (low - 0xDC00); i += 6; }
            }
            put_utf8(out, c >= 0xD800 && c < 0xE000 ? 0xFFFD : c);
            break;
        }
        default: out += raw[i];
        }
    }
    return out;
}

fs::path file() { return to_path(standard_path(SHATTERED_PATH_SETTINGS_FILE)); }

/* A file that cannot be understood is the player's, with a typo: it stays. */
bool store(const char* key, const std::string& raw)
{
    const fs::path path = file();
    if (path.empty()) return false;
    std::error_code e;
    std::string text = "{}";
    if (fs::exists(path, e) && !read_file(path, text)) return false;
    if (!set(text, key, raw)) { say("settings.json is not valid JSON, nothing was saved", to_utf8(path).c_str()); return false; }
    fs::create_directories(path.parent_path(), e);
    fs::path part = path;
    part += ".new";
    {
        std::ofstream out(part, std::ios::binary | std::ios::trunc);
        if (!out.write(text.data(), static_cast<std::streamsize>(text.size())) || !out.flush()) return false;
    }
    fs::rename(part, path, e);       /* replaces, on Windows too */
    if (e) say("settings.json", e.message().c_str());
    return !e;
}

}  // namespace settings

/* ---- state ---------------------------------------------------------------- */

struct Item {
    uint32_t    id, kind;
    std::string menu, label;
    bool        checked, enabled;
    uint16_t    key;            /* with Control; 0: none left */
};

struct State {
    /* main thread */
    bool          opened = false;
    bool          has_video = false, has_events = false;
    SDL_Window*   window = nullptr;
    bool          vulkan = false;
    uint32_t      width = 1280, height = 720;
    bool          pointer_applied = false;
    std::vector<Item> items;
    std::string   menu_text;            /* what the log showed last */
    bool          restore = false;      /* the saved choices are still to be applied */
    fs::file_time_type settings_time{};
    Clock::time_point  settings_check{};
    void*         handler_ctx = nullptr;
    void        (*picked)(void*, uint32_t) = nullptr;
    void        (*open_controls)(void*) = nullptr;
    SDL_AudioDeviceID cue_device = 0;

    /* set by open, read by any thread */
    std::string   game_dir_argument;

    /* written by pump, read by any thread */
    std::atomic<bool> keys[kUsages]{};
    std::atomic<bool> buttons[kButtons]{};
    std::atomic<bool> pointer_wanted{false};
    std::mutex    mouse_mutex;
    float         mouse_x = 0, mouse_y = 0;
    std::mutex    name_mutex;
    std::string   names[kUsages];

    /* the thread that submits sound */
    SDL_AudioDeviceID device = 0;
    int           device_channels = 0;
    Uint32        last_queued = 0;
    Clock::time_point last_progress{}, next_try{}, silent_until{};
};
State g;

/* ---- window ---------------------------------------------------------------- */

bool minimized() { return g.window && (SDL_GetWindowFlags(g.window) & SDL_WINDOW_MINIMIZED); }

void native_handle(void*, shattered_native_window* out)
{
    *out = shattered_native_window{};
    /* A window that Vulkan cannot draw into is no use to a backend. NONE tells it
     * to render off the screen. */
    if (g.window && g.vulkan) { out->kind = SHATTERED_WINDOW_SDL2; out->a = g.window; }
}

void drawable_size(void*, uint32_t* w, uint32_t* h)
{
    int x = static_cast<int>(g.width), y = static_cast<int>(g.height);
    if (minimized()) x = y = 0;
    else if (g.window && g.vulkan) SDL_Vulkan_GetDrawableSize(g.window, &x, &y);
    else if (g.window) SDL_GetWindowSize(g.window, &x, &y);
    *w = static_cast<uint32_t>(std::max(x, 0));
    *h = static_cast<uint32_t>(std::max(y, 0));
}

float refresh_hz(void*)
{
    SDL_DisplayMode mode;
    const int display = g.window ? SDL_GetWindowDisplayIndex(g.window) : -1;
    if (display < 0 || SDL_GetCurrentDisplayMode(display, &mode) != 0) return 0;
    return static_cast<float>(std::max(mode.refresh_rate, 0));
}

void set_fullscreen(void*, int on)
{
    if (g.window && SDL_SetWindowFullscreen(g.window, on ? SDL_WINDOW_FULLSCREEN_DESKTOP : 0) != 0)
        say("full screen", SDL_GetError());
}

void drop_motion()
{
    std::lock_guard<std::mutex> lock(g.mouse_mutex);
    g.mouse_x = g.mouse_y = 0;
}

void release_everything()
{
    for (auto& key : g.keys) key.store(false, std::memory_order_relaxed);
    for (auto& button : g.buttons) button.store(false, std::memory_order_relaxed);
    drop_motion();
}

/* SDL allows this on the main thread only, so set_pointer_captured leaves a
 * wish. SDL itself lets go of the pointer while the window has no focus. */
void apply_pointer()
{
    const bool want = g.pointer_wanted.load(std::memory_order_acquire);
    if (want == g.pointer_applied) return;
    g.pointer_applied = want;
    if (g.has_video && SDL_SetRelativeMouseMode(want ? SDL_TRUE : SDL_FALSE) != 0) say("relative mouse mode", SDL_GetError());
    drop_motion();               /* the jump of the switch is no motion */
}

/* SDL_GetKeyName answers in a buffer that all threads share. The names are read
 * here, on the main thread, and again when the layout changes. */
void refresh_names()
{
    std::string names[kUsages];
    for (unsigned u = 4; u < kUsages; u++) {
        const auto code = static_cast<SDL_Scancode>(u);
        const char* name = SDL_GetKeyName(SDL_GetKeyFromScancode(code));
        if (!*name) name = SDL_GetScancodeName(code);
        names[u] = name;
    }
    std::lock_guard<std::mutex> lock(g.name_mutex);
    std::swap(g.names, names);
}

void pick(const Item& item)
{
    const uint32_t id = item.id;         /* the handler may replace the list */
    if (g.picked) g.picked(g.handler_ctx, id);
}

/* The two values of settings.json that have a menu item: Settings::RATE_ITEM and
 * Settings::SMOOTH_ITEM in platform.rs. */
constexpr uint32_t kRateItem = 1000, kSmoothItem = 2000;

const Item* find_item(uint32_t id)
{
    for (const Item& i : g.items) if (i.id == id && i.kind >= SHATTERED_ITEM_ACTION) return &i;
    return nullptr;
}

void remember_settings_time()
{
    std::error_code e;
    const auto time = fs::last_write_time(settings::file(), e);
    g.settings_time = e ? fs::file_time_type{} : time;
}

void save_pick(uint32_t id, bool was_checked)
{
    bool saved = false;
    if (id == kSmoothItem) saved = settings::store("smooth_motion", was_checked ? "false" : "true");
    else if (id >= kRateItem && id < kSmoothItem) saved = settings::store("frame_rate", std::to_string(id - kRateItem));
    if (saved) remember_settings_time();
}

/* Picks what the file says and the menu does not. */
void apply_settings(bool first)
{
    std::string text, raw;
    if (!read_file(settings::file(), text)) return;
    /* As on the Mac: a rate from the environment, for tests, wins at the start. */
    if (!(first && std::getenv("PORT_FPS")) && settings::get(text, "frame_rate", raw)) {
        char* end = nullptr;
        const unsigned long fps = std::strtoul(raw.c_str(), &end, 10);
        const Item* item = end != raw.c_str() && fps < kSmoothItem - kRateItem ? find_item(kRateItem + static_cast<uint32_t>(fps)) : nullptr;
        if (item && item->enabled && !item->checked) pick(*item);
    }
    if (settings::get(text, "smooth_motion", raw) && (raw == "true" || raw == "false")) {
        const Item* item = find_item(kSmoothItem);
        if (item && item->enabled && item->checked != (raw == "true")) pick(*item);
    }
}

/* An edit in a text editor counts at once, without a restart. */
void watch_settings()
{
    if (g.items.empty() || !g.picked) return;
    const auto now = Clock::now();
    if (g.restore) {
        g.restore = false;
        remember_settings_time();
        apply_settings(true);
    } else if (now >= g.settings_check) {
        const auto before = g.settings_time;
        remember_settings_time();
        if (g.settings_time != before) apply_settings(false);
    } else return;
    g.settings_check = now + std::chrono::seconds(1);
}

#ifdef __APPLE__
constexpr int  kMenuKey = KMOD_GUI;
constexpr char kMenuKeyName[] = "  Cmd+";
#else
constexpr int  kMenuKey = KMOD_CTRL;
constexpr char kMenuKeyName[] = "  Ctrl+";
#endif

/* True: the key was for us and the game does not see it. */
bool hot_key(const SDL_KeyboardEvent& e)
{
    const unsigned usage = e.keysym.scancode;
    const bool enter = usage == SDL_SCANCODE_RETURN && (e.keysym.mod & KMOD_ALT);
    if (enter || usage == SDL_SCANCODE_F11) {
        if (!e.repeat && g.window) set_fullscreen(nullptr, !(SDL_GetWindowFlags(g.window) & SDL_WINDOW_FULLSCREEN));
        return true;
    }
    if (!(e.keysym.mod & kMenuKey)) return false;
    for (const Item& i : g.items) {
        if (!i.key || i.key != usage) continue;
        if (!e.repeat && i.enabled) {
            const uint32_t id = i.id;
            const bool was = i.checked;
            pick(i);
            save_pick(id, was);
        }
        return true;
    }
    return false;
}

int pump(void*, shattered_event_fn event, void* ctx)
{
    if (!g.has_events) return 1;
    apply_pointer();
    int go_on = 1;
    const auto send = [&](uint32_t kind, uint32_t code, uint32_t height, bool on, bool repeat, float ticks) {
        const shattered_event e = {kind, code, height, static_cast<uint8_t>(on), static_cast<uint8_t>(repeat), ticks};
        if (event) event(ctx, &e);
    };
    SDL_Event e;
    while (SDL_PollEvent(&e)) {
        switch (e.type) {
        case SDL_QUIT:
            send(SHATTERED_EVENT_QUIT, 0, 0, false, false, 0);
            go_on = 0;
            break;
        case SDL_WINDOWEVENT:
            if (!g.window || e.window.windowID != SDL_GetWindowID(g.window)) break;
            switch (e.window.event) {
            case SDL_WINDOWEVENT_SIZE_CHANGED:
            case SDL_WINDOWEVENT_MINIMIZED:
            case SDL_WINDOWEVENT_RESTORED: {
                uint32_t w, h;
                drawable_size(nullptr, &w, &h);
                send(SHATTERED_EVENT_RESIZED, w, h, false, false, 0);
                break;
            }
            case SDL_WINDOWEVENT_FOCUS_GAINED:
            case SDL_WINDOWEVENT_FOCUS_LOST: {
                const bool on = e.window.event == SDL_WINDOWEVENT_FOCUS_GAINED;
                release_everything();
                send(SHATTERED_EVENT_FOCUS, 0, 0, on, false, 0);
                break;
            }
            default: break;
            }
            break;
        case SDL_KEYDOWN:
        case SDL_KEYUP: {
            /* Escape is a key like any other: the game's Start button. */
            const unsigned usage = e.key.keysym.scancode;
            const bool down = e.type == SDL_KEYDOWN;
            if (usage == 0 || usage >= kUsages) break;
            if (down && hot_key(e.key)) break;
            g.keys[usage].store(down, std::memory_order_relaxed);
            send(SHATTERED_EVENT_KEY, usage, 0, down, e.key.repeat != 0, 0);
            break;
        }
        case SDL_MOUSEBUTTONDOWN:
        case SDL_MOUSEBUTTONUP: {
            static const uint8_t order[] = {0, 2, 1, 3, 4};      /* SDL: left, middle, right */
            const bool down = e.type == SDL_MOUSEBUTTONDOWN;
            if (e.button.button < 1 || e.button.button > kButtons) break;
            const uint8_t button = order[e.button.button - 1];
            g.buttons[button].store(down, std::memory_order_relaxed);
            send(SHATTERED_EVENT_MOUSE, button, 0, down, false, 0);
            break;
        }
        case SDL_MOUSEMOTION:
            if (g.pointer_applied) {
                std::lock_guard<std::mutex> lock(g.mouse_mutex);
                g.mouse_x += static_cast<float>(e.motion.xrel);
                g.mouse_y += static_cast<float>(e.motion.yrel);
            }
            break;
        case SDL_MOUSEWHEEL: {
            float ticks = static_cast<float>(e.wheel.y);
#if SDL_VERSION_ATLEAST(2, 0, 18)
            if (e.wheel.preciseY != 0) ticks = e.wheel.preciseY;
#endif
            if (ticks != 0) send(SHATTERED_EVENT_WHEEL, 0, 0, false, false, ticks);
            break;
        }
        case SDL_KEYMAPCHANGED:
            refresh_names();
            break;
        default: break;
        }
    }
    watch_settings();
    return go_on;
}

/* ---- input ----------------------------------------------------------------- */

int key_down(void*, uint16_t usage)
{
    return usage < kUsages && g.keys[usage].load(std::memory_order_relaxed);
}
int button_down(void*, uint8_t button)
{
    return button < kButtons && g.buttons[button].load(std::memory_order_relaxed);
}
/* Whoever asks first gets the motion and nobody gets it twice. The camera hook
 * asks once a frame. */
void take_mouse_delta(void*, float* dx, float* dy)
{
    std::lock_guard<std::mutex> lock(g.mouse_mutex);
    *dx = g.mouse_x;
    *dy = g.mouse_y;
    g.mouse_x = g.mouse_y = 0;
}
void set_pointer_captured(void*, int on)
{
    g.pointer_wanted.store(on != 0, std::memory_order_release);
}
size_t key_name(void*, uint16_t usage, char* buf, size_t cap)
{
    std::lock_guard<std::mutex> lock(g.name_mutex);
    return put(usage < kUsages ? g.names[usage] : std::string(), buf, cap);
}

/* ---- sound ------------------------------------------------------------------ */

constexpr int kRate = 48000;
constexpr uint32_t kMostQueued = 16 * SHATTERED_AUDIO_FRAMES;      /* 85 ms */

std::chrono::nanoseconds duration(uint64_t frames) { return std::chrono::nanoseconds(frames * 1000000000ull / kRate); }

SDL_AudioDeviceID open_device(int channels, int allowed, SDL_AudioSpec& have)
{
    SDL_AudioSpec want{};
    want.freq = kRate;
    want.format = AUDIO_F32SYS;
    want.channels = static_cast<Uint8>(channels);
    want.samples = SHATTERED_AUDIO_FRAMES;
    return SDL_OpenAudioDevice(nullptr, 0, &want, &have, allowed);
}

/* Eight channels if the device has them: SDL's order is the game's. For any other
 * device they are folded to stereo here, because SDL's own way is quieter than
 * the port's on the Mac. */
void open_sound()
{
    g.next_try = Clock::now() + std::chrono::seconds(2);
    if (!(SDL_WasInit(SDL_INIT_AUDIO) & SDL_INIT_AUDIO)) return;
    SDL_AudioSpec have{};
    g.device = open_device(SHATTERED_AUDIO_CHANNELS, SDL_AUDIO_ALLOW_CHANNELS_CHANGE, have);
    if (g.device && have.channels != SHATTERED_AUDIO_CHANNELS) {
        SDL_CloseAudioDevice(g.device);
        g.device = open_device(2, 0, have);
    }
    if (!g.device) return;
    g.device_channels = have.channels;
    g.last_queued = 0;
    g.last_progress = Clock::now();
    SDL_PauseAudioDevice(g.device, 0);
}

void close_sound()
{
    if (g.device) SDL_CloseAudioDevice(g.device);
    g.device = 0;
}

uint32_t silent_frames(Clock::time_point now)
{
    if (g.silent_until <= now) return 0;
    const auto left = std::chrono::duration_cast<std::chrono::nanoseconds>(g.silent_until - now).count();
    return static_cast<uint32_t>((static_cast<uint64_t>(left) * kRate + 999999999ull) / 1000000000ull);
}

/* The game's mixer thread waits until this falls, and nothing else ends its loop.
 * So a device that stops taking sound counts as gone, and the clock goes on. */
uint32_t queued_frames(void*)
{
    const auto now = Clock::now();
    if (!g.device) return silent_frames(now);
    const Uint32 queued = SDL_GetQueuedAudioSize(g.device) / static_cast<Uint32>(sizeof(float) * static_cast<size_t>(g.device_channels));
    if (queued < g.last_queued || queued == 0) g.last_progress = now;
    g.last_queued = queued;
    if (SDL_GetAudioDeviceStatus(g.device) == SDL_AUDIO_STOPPED || now - g.last_progress > std::chrono::milliseconds(250)) {
        say("the sound device is gone", "");
        close_sound();
        g.next_try = now + std::chrono::seconds(2);
        g.silent_until = now + duration(std::min<uint32_t>(queued, kMostQueued));
        return silent_frames(now);
    }
    return queued;
}

void submit(void*, const float* block)
{
    uint32_t waiting = queued_frames(nullptr);
    const auto now = Clock::now();
    if (!g.device && now >= g.next_try) {            /* it may be back */
        open_sound();
        if (g.device) waiting = 0;
    }
    /* A caller that does not look at the queue loses blocks, not time. */
    if (waiting + SHATTERED_AUDIO_FRAMES > kMostQueued) return;
    if (!g.device) {
        g.silent_until = std::max(g.silent_until, now) + duration(SHATTERED_AUDIO_FRAMES);
        return;
    }
    const float* data = block;
    float stereo[SHATTERED_AUDIO_FRAMES * 2];
    if (g.device_channels == 2) {
        for (int i = 0; i < SHATTERED_AUDIO_FRAMES; i++) {
            const float* s = block + i * SHATTERED_AUDIO_CHANNELS;
            /* The same as in audio_backend.rs and cellAudio.c. */
            const float both = s[2] * 0.707f + s[3] * 0.5f;
            for (int side = 0; side < 2; side++)
                stereo[i * 2 + side] = std::min(1.0f, std::max(-1.0f, s[side] + both + s[4 + side] * 0.5f + s[6 + side] * 0.3f));
        }
        data = stereo;
    }
    const auto bytes = static_cast<Uint32>(sizeof(float)) * SHATTERED_AUDIO_FRAMES * static_cast<Uint32>(g.device_channels);
    if (SDL_QueueAudio(g.device, data, bytes) == 0) g.last_queued += SHATTERED_AUDIO_FRAMES;
}

/* ---- folders ----------------------------------------------------------------- */

/* The same test as find_game in platform.rs: `folder` or its PS3_GAME. */
std::string find_game(const std::string& folder)
{
    if (folder.empty()) return {};
    static const char id[] = "BLUS30499";
    const fs::path base = to_path(folder);
    for (const fs::path& dir : {base, base / "PS3_GAME"}) {
        std::error_code e;
        const auto size = fs::file_size(dir / "PARAM.SFO", e);
        std::string sfo;
        if (e || size > (1u << 20) || !read_file(dir / "PARAM.SFO", sfo)) continue;
        if (sfo.find(id) != std::string::npos && fs::exists(dir / "USRDIR" / "Data", e)) return to_utf8(dir);
    }
    return {};
}

/* The argument, the environment, the setting. A wrong one does not hide the
 * next. No link is made: on Windows that needs extra rights. */
std::string game_folder()
{
    std::string found = find_game(g.game_dir_argument);
    if (found.empty()) {
#ifdef _WIN32
        if (const wchar_t* e = _wgetenv(L"SHATTERED_GAME_DIR")) found = find_game(to_utf8(fs::path(e)));
#else
        if (const char* e = std::getenv("SHATTERED_GAME_DIR")) found = find_game(e);
#endif
    }
    std::string text, raw;
    if (found.empty() && read_file(settings::file(), text) && settings::get(text, "game_dir", raw)) found = find_game(settings::unquote(raw));
    return found;
}

#ifdef _WIN32
std::string ask_for_folder()
{
    std::string out;
    const HRESULT com = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    BROWSEINFOW info{};
    info.lpszTitle = L"Choose the PS3_GAME folder of your Spider-Man: Shattered Dimensions disc (BLUS30499).";
    info.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
    if (PIDLIST_ABSOLUTE list = SHBrowseForFolderW(&info)) {
        wchar_t path[MAX_PATH];
        if (SHGetPathFromIDListW(list, path)) out = to_utf8(fs::path(path));
        CoTaskMemFree(list);
    }
    if (SUCCEEDED(com)) CoUninitialize();
    return out;
}
#else
std::string ask_for_folder()
{
    static const char* const tools[] = {
        "zenity --file-selection --directory --title='Choose the PS3_GAME folder (BLUS30499)' 2>/dev/null",
        "kdialog --title 'Choose the PS3_GAME folder (BLUS30499)' --getexistingdirectory . 2>/dev/null",
    };
    for (const char* tool : tools) {
        FILE* pipe = popen(tool, "r");
        if (!pipe) continue;
        std::string out;
        char part[512];
        while (std::fgets(part, sizeof part, pipe)) out += part;
        const int status = pclose(pipe);
        while (!out.empty() && out.back() == '\n') out.pop_back();
        if (status == 0 && !out.empty()) return out;
        if (status != -1 && status / 256 == 1) return {};        /* cancelled */
    }
    say("no folder dialog (zenity, kdialog): start with --game-dir <folder>", "");
    return {};
}
#endif

size_t game_dir(void*, char* buf, size_t cap) { return put(game_folder(), buf, cap); }
size_t pick_game_dir(void*, char* buf, size_t cap)
{
    if (!g.window || !g.vulkan) return put({}, buf, cap);      /* nobody is looking */
    for (;;) {
        const std::string answer = ask_for_folder();
        if (answer.empty()) return put({}, buf, cap);
        const std::string found = find_game(answer);
        if (!found.empty()) {
            settings::store("game_dir", settings::quote(found));
            return put(found, buf, cap);
        }
        SDL_ShowSimpleMessageBox(SDL_MESSAGEBOX_WARNING, "That folder doesn't hold the game",
                                 "It needs a PARAM.SFO for BLUS30499 and a USRDIR/Data folder.", g.window);
    }
}
size_t resources(void*, char* buf, size_t cap) { return shattered_standard_path(SHATTERED_PATH_RESOURCES, buf, cap); }
size_t saves(void*, char* buf, size_t cap) { return shattered_standard_path(SHATTERED_PATH_SAVES, buf, cap); }
size_t cache(void*, char* buf, size_t cap) { return shattered_standard_path(SHATTERED_PATH_CACHE, buf, cap); }
size_t logs(void*, char* buf, size_t cap) { return shattered_standard_path(SHATTERED_PATH_LOGS, buf, cap); }

/* ---- menus -------------------------------------------------------------------- */
/* The first version has no menu on the screen: hot keys, the settings file, and
 * the list of both in the log. */

void set_items(void*, const shattered_menu_item* items, size_t count)
{
    const bool first = g.items.empty();
    std::vector<Item> list;
    uint16_t next = SDL_SCANCODE_F1;
    std::string text;
    for (size_t n = 0; n < count; n++) {
        const shattered_menu_item& i = items[n];
        Item item{i.id, i.kind, i.menu ? i.menu : "", i.label ? i.label : "", i.checked != 0, i.enabled != 0, i.shortcut};
        if (item.kind >= SHATTERED_ITEM_ACTION) {
            /* An item without a key of its own gets the menu key and F1, F2 ... F10.
             * F11 is full screen. */
            if (!item.key && next <= SDL_SCANCODE_F10) item.key = next++;
            const char* key = item.key ? SDL_GetScancodeName(static_cast<SDL_Scancode>(item.key)) : "-";
            text += std::string(kMenuKeyName) + key + "  " + item.menu + ": " + item.label + "\n";
        }
        list.push_back(std::move(item));
    }
    g.items.swap(list);
    if (first && !g.items.empty()) g.restore = true;
    if (text != g.menu_text) {
        g.menu_text = text;
        if (!text.empty()) std::fprintf(stderr, "[sdl2] keys:\n%s", text.c_str());
    }
}

std::string file_url(const std::string& path)
{
    std::string url = "file://";
    if (!path.empty() && path[0] != '/') url += '/';         /* C:\... */
    for (const char c : path) {
        const auto u = static_cast<unsigned char>(c);
        const bool plain = (u >= '0' && u <= '9') || (u >= 'A' && u <= 'Z') || (u >= 'a' && u <= 'z');
        if (c == '\\') url += '/';
        else if (plain || std::strchr("/-_.~:", c)) url += c;
        else {
            char code[4];
            std::snprintf(code, sizeof code, "%%%02X", static_cast<unsigned>(u));
            url += code;
        }
    }
    return url;
}

void open_controls(void*)
{
    if (g.open_controls) { g.open_controls(g.handler_ctx); return; }
    const std::string path = standard_path(SHATTERED_PATH_CONTROLS_FILE);
    say("the controls are in", path.c_str());
#if SDL_VERSION_ATLEAST(2, 0, 14)
    std::error_code e;
    if (g.window && g.vulkan && fs::exists(to_path(path), e) && SDL_OpenURL(file_url(path).c_str()) != 0) say("open", SDL_GetError());
#endif
}

/* A rising tone for on, a falling one for off, on a device of its own: the
 * game's sound may be somebody else's. */
void play_cue(void*, int on)
{
    if (!(SDL_WasInit(SDL_INIT_AUDIO) & SDL_INIT_AUDIO)) return;
    if (!g.cue_device) {
        SDL_AudioSpec have{};
        g.cue_device = open_device(1, 0, have);
        if (!g.cue_device) return;
        SDL_PauseAudioDevice(g.cue_device, 0);
    }
    constexpr int kFrames = kRate / 8;
    std::vector<float> tone(kFrames);
    double phase = 0;
    for (int i = 0; i < kFrames; i++) {
        const double t = static_cast<double>(i) / kFrames;
        phase += 6.283185307179586 * (on ? 660 + 440 * t : 660 - 330 * t) / kRate;
        tone[static_cast<size_t>(i)] = static_cast<float>(0.15 * std::sin(phase) * (1 - t) * std::min(1.0, t * 40));
    }
    SDL_ClearQueuedAudio(g.cue_device);
    SDL_QueueAudio(g.cue_device, tone.data(), static_cast<Uint32>(tone.size() * sizeof(float)));
}

/* ---- the tables ----------------------------------------------------------------- */

const shattered_window_vtable  kWindow  = {sizeof kWindow, nullptr, native_handle, drawable_size, refresh_hz, set_fullscreen, pump};
const shattered_input_vtable   kInput   = {sizeof kInput, nullptr, key_down, button_down, take_mouse_delta, set_pointer_captured, key_name};
const shattered_audio_vtable   kAudio   = {sizeof kAudio, nullptr, submit, queued_frames};
const shattered_paths_vtable   kPaths   = {sizeof kPaths, nullptr, game_dir, pick_game_dir, resources, saves, cache, logs};
const shattered_overlay_vtable kOverlay = {sizeof kOverlay, nullptr, set_items, open_controls, play_cue};
const shattered_platform       kTables  = {&kWindow, &kInput, &kAudio, &kPaths, &kOverlay};

void read_arguments(int argc, char** argv)
{
    static const char name[] = "--game-dir";
    const size_t n = sizeof name - 1;
    for (int i = 1; i < argc && argv && argv[i]; i++) {
        if (std::strncmp(argv[i], name, n) != 0) continue;
        if (argv[i][n] == '=') g.game_dir_argument = argv[i] + n + 1;
        else if (!argv[i][n] && i + 1 < argc && argv[i + 1]) g.game_dir_argument = argv[++i];
    }
#ifdef _WIN32
    /* main gets its arguments in the code page of the system. */
    if (!g.game_dir_argument.empty()) g.game_dir_argument = to_utf8(fs::path(g.game_dir_argument));
#endif
    if (g.game_dir_argument.empty()) return;
    const std::string found = find_game(g.game_dir_argument);
    if (found.empty()) { say("--game-dir: no PARAM.SFO for BLUS30499 with a USRDIR/Data in", g.game_dir_argument.c_str()); return; }
    /* For the next start without it. The current folder may be another then. */
    std::error_code e;
    const fs::path full = fs::absolute(to_path(found), e);
    settings::store("game_dir", settings::quote(e ? found : to_utf8(full)));
}

void open_window(const char* title)
{
    const int at = SDL_WINDOWPOS_CENTERED, w = static_cast<int>(g.width), h = static_cast<int>(g.height);
    const Uint32 flags = SDL_WINDOW_RESIZABLE | SDL_WINDOW_ALLOW_HIGHDPI;
    g.window = SDL_CreateWindow(title, at, at, w, h, flags | SDL_WINDOW_VULKAN);
    g.vulkan = g.window != nullptr;
    if (g.window) return;
    /* SDL_VIDEODRIVER=dummy has no Vulkan, and neither has a system without a
     * driver. A plain window still brings the events. */
    say("no Vulkan window, rendering off the screen", SDL_GetError());
    g.window = SDL_CreateWindow(title, at, at, w, h, flags);
}

}  // namespace

const shattered_platform* shattered_sdl2_open(int argc, char** argv, const char* title, uint32_t width, uint32_t height)
{
    if (g.opened) return &kTables;
    g.opened = true;
    if (width && height) { g.width = width; g.height = height; }
    read_arguments(argc, argv);

    SDL_SetMainReady();
#ifdef SDL_HINT_WINDOWS_DPI_AWARENESS
    SDL_SetHint(SDL_HINT_WINDOWS_DPI_AWARENESS, "permonitorv2");      /* real pixels */
#endif
    g.has_video = SDL_InitSubSystem(SDL_INIT_VIDEO) == 0;             /* and the events */
    if (!g.has_video) say("no display", SDL_GetError());
    g.has_events = g.has_video || SDL_InitSubSystem(SDL_INIT_EVENTS) == 0;
    if (g.has_video) open_window(title ? title : "Shattered Dimensions");
    refresh_names();

    if (SDL_InitSubSystem(SDL_INIT_AUDIO) != 0) say("no sound", SDL_GetError());
    open_sound();
    if (!g.device) say("no sound device, the game goes on without", SDL_GetError());
    return &kTables;
}

/* After the threads that use the tables have ended. */
void shattered_sdl2_close(void)
{
    if (!g.opened) return;
    close_sound();
    if (g.cue_device) SDL_CloseAudioDevice(g.cue_device);
    g.cue_device = 0;
    if (SDL_WasInit(SDL_INIT_AUDIO) & SDL_INIT_AUDIO) SDL_QuitSubSystem(SDL_INIT_AUDIO);
    g.pointer_wanted = false;
    apply_pointer();
    release_everything();
    if (g.window) SDL_DestroyWindow(g.window);
    g.window = nullptr;
    g.vulkan = false;
    if (g.has_video) SDL_QuitSubSystem(SDL_INIT_VIDEO);
    else if (g.has_events) SDL_QuitSubSystem(SDL_INIT_EVENTS);
    g.has_video = g.has_events = false;
    g.items.clear();
    g.menu_text.clear();
    g.game_dir_argument.clear();
    g.picked = nullptr;
    g.open_controls = nullptr;
    g.opened = false;
}

void shattered_sdl2_set_handlers(void* ctx, void (*picked)(void*, uint32_t), void (*controls)(void*))
{
    g.handler_ctx = ctx;
    g.picked = picked;
    g.open_controls = controls;
}

#endif /* !__APPLE__ || SHATTERED_USE_SDL2 */
