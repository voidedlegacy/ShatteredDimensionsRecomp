/* app_sdl2.cpp -- what app_setup.mm, picture_menu.mm and cheats.mm are on the Mac,
 * for Linux and Windows: folders, the player's disc copy, the window, its menu.
 *
 * Beside the program lie EBOOT.elf and GameLogic.bin, the two images its code was
 * made from. The 12 GB of game data stay where the player keeps them. Saves and
 * the game's cache are in the usual data folder of the system, in "vfs", and
 * vfs/PS3_GAME is a link to the disc copy.
 *
 * The main thread owns the window and its events. The picture thread draws into
 * that window and only reads the atomics below. */
#include "app_sdl2.h"
#include "cheats.h"
#include "shattered_platform.h"

#define SDL_MAIN_HANDLED
#if __has_include(<SDL2/SDL.h>)
#  include <SDL2/SDL.h>
#  include <SDL2/SDL_vulkan.h>
#else
#  include <SDL.h>
#  include <SDL_vulkan.h>
#endif

#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <string>
#include <thread>
#include <vector>
#ifdef _WIN32
#  ifndef WIN32_LEAN_AND_MEAN
#    define WIN32_LEAN_AND_MEAN
#  endif
#  ifndef NOMINMAX
#    define NOMINMAX
#  endif
#  include <windows.h>
#  include <winioctl.h>
#  include <io.h>
#else
#  include <pthread.h>
#  include <unistd.h>
#endif
#include "rsx_vulkan_backend.h"

extern "C" {
const shattered_platform* shattered_sdl2_open(int argc, char** argv, const char* title, uint32_t width, uint32_t height);
void shattered_sdl2_set_handlers(void* ctx, void (*picked)(void* ctx, uint32_t id), void (*open_controls)(void* ctx));
void port_set_fps(int fps);                 /* frame_rate.cpp */
int  port_get_fps(void);
void ps3_host_quit(const char* why);        /* cellSysutil.c */
}

namespace fs = std::filesystem;

namespace {

constexpr char kTitle[] = "Spider-Man: Shattered Dimensions";
constexpr int kWidth = 1280, kHeight = 720;

const shattered_platform* g_platform = nullptr;
bool g_tool = false;                              /* an ELF was named: no dialogs */
SDL_Window* g_window = nullptr;                   /* only one that Vulkan can draw into */
std::atomic<int>  g_width{kWidth}, g_height{kHeight};
std::atomic<bool> g_closed{false}, g_no_graphics{false}, g_guest_done{false};
std::atomic<int>  g_cue{0};                       /* 0: none, 1: off, 2: on */

fs::path to_path(const std::string& utf8) { return fs::path(std::u8string(utf8.begin(), utf8.end())); }
std::string to_utf8(const fs::path& path)
{
    const std::u8string text = path.u8string();
    return std::string(text.begin(), text.end());
}

std::string standard_path(uint32_t which)
{
    std::string text(shattered_standard_path(which, nullptr, 0), '\0');
    if (!text.empty()) shattered_standard_path(which, text.data(), text.size() + 1);
    return text;
}

std::string ask(size_t (*question)(void*, char*, size_t))
{
    std::vector<char> text(32768);                /* asked once: the second one shows a dialog */
    const size_t n = question(g_platform->paths->user, text.data(), text.size());
    return n < text.size() ? std::string(text.data(), n) : std::string();
}

/* The runtime reads these with getenv. On Windows app.manifest makes UTF-8 the
 * code page of the process, so folders with any name survive that. */
void set_env(const char* name, const std::string& value, bool replace)
{
    if (!replace && std::getenv(name)) return;
#ifdef _WIN32
    _putenv_s(name, value.c_str());
#else
    setenv(name, value.c_str(), 1);
#endif
}

void tell(const char* title, const std::string& text)
{
    std::fprintf(stderr, "[port] %s: %s\n", title, text.c_str());
    if (g_window && !g_tool) SDL_ShowSimpleMessageBox(SDL_MESSAGEBOX_ERROR, title, text.c_str(), g_window);
}

/* ---- the start --------------------------------------------------------------- */

/* The last session's log is kept: after a freeze it is the evidence. */
void open_log()
{
#ifdef _WIN32
    /* A double click gives a console program a console of its own. A shell or a
     * script that started it shares its own with us, and wants the text there. */
    DWORD others[2];
    if (GetConsoleProcessList(others, 2) == 1) FreeConsole();
    else if (_isatty(2) || GetFileType(reinterpret_cast<HANDLE>(_get_osfhandle(2))) != FILE_TYPE_UNKNOWN) return;
#else
    if (isatty(2)) return;
#endif
    if (std::getenv("PORT_LOG_STDERR")) return;
    const fs::path log = to_path(standard_path(SHATTERED_PATH_LOG_FILE));
    if (log.empty()) return;
    std::error_code e;
    fs::create_directories(log.parent_path(), e);
    fs::rename(log, to_path(standard_path(SHATTERED_PATH_PREVIOUS_LOG_FILE)), e);
#ifdef _WIN32
    if (!_wfreopen(log.c_str(), L"w", stderr)) return;
    std::setvbuf(stderr, nullptr, _IONBF, 0);
    if (_fileno(stdout) < 0 && !_wfreopen(L"NUL", L"w", stdout)) return;
    _dup2(_fileno(stderr), _fileno(stdout));
#else
    if (!std::freopen(log.c_str(), "w", stderr)) return;
    dup2(2, 1);
#endif
}

#ifdef _WIN32
/* A symbolic link to a folder needs a right most players do not have. A junction
 * does not, but it cannot point to a network drive. */
bool make_junction(const fs::path& link, const fs::path& target)
{
    std::error_code e;
    if (!fs::create_directory(link, e)) return false;
    std::wstring shown = fs::path(target).make_preferred().wstring();
    if (shown.rfind(L"\\\\?\\", 0) == 0) shown.erase(0, 4);
    const std::wstring name = L"\\??\\" + shown;
    /* REPARSE_DATA_BUFFER for a mount point, which only the driver kit declares. */
    struct Header { DWORD tag; WORD length, reserved, name_at, name_bytes, shown_at, shown_bytes; };
    static_assert(sizeof(Header) == 16);
    const size_t name_bytes = name.size() * sizeof(wchar_t), shown_bytes = shown.size() * sizeof(wchar_t);
    const size_t texts = name_bytes + shown_bytes + 2 * sizeof(wchar_t);
    std::vector<char> data(sizeof(Header) + texts);
    bool done = false;
    if (data.size() <= MAXIMUM_REPARSE_DATA_BUFFER_SIZE) {
        const Header h{IO_REPARSE_TAG_MOUNT_POINT, static_cast<WORD>(8 + texts), 0, 0, static_cast<WORD>(name_bytes),
                       static_cast<WORD>(name_bytes + sizeof(wchar_t)), static_cast<WORD>(shown_bytes)};
        std::memcpy(data.data(), &h, sizeof h);
        std::memcpy(data.data() + sizeof h, name.data(), name_bytes);
        std::memcpy(data.data() + sizeof h + name_bytes + sizeof(wchar_t), shown.data(), shown_bytes);
        const HANDLE f = CreateFileW(link.c_str(), GENERIC_WRITE, 0, nullptr, OPEN_EXISTING,
                                     FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
        if (f != INVALID_HANDLE_VALUE) {
            DWORD got = 0;
            done = DeviceIoControl(f, FSCTL_SET_REPARSE_POINT, data.data(), static_cast<DWORD>(data.size()), nullptr, 0, &got, nullptr) != 0;
            CloseHandle(f);
        }
    }
    if (!done) RemoveDirectoryW(link.c_str());
    return done;
}
bool is_link(const fs::path& path)
{
    const DWORD a = GetFileAttributesW(path.c_str());
    return a != INVALID_FILE_ATTRIBUTES && (a & FILE_ATTRIBUTE_REPARSE_POINT);
}
void remove_link(const fs::path& path) { RemoveDirectoryW(path.c_str()); }       /* the link, not its target */
#else
bool is_link(const fs::path& path) { std::error_code e; return fs::is_symlink(path, e); }
void remove_link(const fs::path& path) { ::unlink(path.c_str()); }
#endif

bool link_game(const fs::path& link, const fs::path& game)
{
    std::error_code e;
    if (fs::equivalent(link, game, e)) return true;
    if (is_link(link)) remove_link(link);
    /* A real folder is the player's own copy of the game. It is not ours to move. */
    if (fs::exists(fs::symlink_status(link, e))) return false;
    fs::create_directory_symlink(game, link, e);
#ifdef _WIN32
    if (e) return make_junction(link, game);
#endif
    if (e) std::fprintf(stderr, "[port] link to the game: %s\n", e.message().c_str());
    return !e;
}

bool set_up_game(std::string& elf)
{
    std::error_code e;
    const fs::path beside = to_path(standard_path(SHATTERED_PATH_RESOURCES));
    const fs::path eboot = beside / "EBOOT.elf", logic = beside / "GameLogic.bin";
    if (!fs::exists(eboot, e) || !fs::exists(logic, e)) {
        tell("Files are missing", "EBOOT.elf and GameLogic.bin have to be beside the program: " + to_utf8(beside));
        return false;
    }
    const std::string data = standard_path(SHATTERED_PATH_DATA);
    const fs::path home = to_path(data), vfs = home / "vfs", link = vfs / "PS3_GAME", miss = home / "unrecompiled jobs";
    if (!data.empty()) fs::create_directories(vfs / "cache", e);
    if (data.empty() || e) {
        tell("No folder for saves", "This folder cannot be made: " + (data.empty() ? std::string("(no home folder)") : to_utf8(vfs)));
        return false;
    }

    std::string game = ask(g_platform->paths->game_dir);
    if (game.empty() && !fs::exists(link / "PARAM.SFO", e)) game = ask(g_platform->paths->pick_game_dir);
    if (!game.empty()) {
        const fs::path full = fs::canonical(to_path(game), e);
        if (e || !link_game(link, full)) {
            tell("The game folder cannot be linked", to_utf8(link) + " -> " + game);
            return false;
        }
    } else if (!fs::exists(link / "PARAM.SFO", e)) {
        tell("No game folder", "Start again and choose the PS3_GAME folder of your disc (BLUS30499), or start with --game-dir <folder>.");
        return false;
    }

    fs::create_directories(miss, e);                    /* kept so they can be recompiled */
    set_env("SPU_DUMP_MISS", to_utf8(miss), false);
    set_env("PORT_GAMELOGIC", to_utf8(logic), true);
    set_env("PS3_VFS_ROOT", to_utf8(vfs), true);
    fs::current_path(home, e);
    elf = to_utf8(eboot);
    return true;
}

/* ---- Vulkan's side of the window. The picture thread --------------------------- */

int vk_extensions(void*, const char** names, int cap)
{
    unsigned n = static_cast<unsigned>(cap);
    return SDL_Vulkan_GetInstanceExtensions(g_window, &n, names) ? static_cast<int>(n) : 0;
}
int vk_surface(void*, void* instance, uint64_t* out)
{
    VkSurfaceKHR surface{};
    if (!SDL_Vulkan_CreateSurface(g_window, static_cast<VkInstance>(instance), &surface)) {
        std::fprintf(stderr, "[port] no surface for Vulkan: %s\n", SDL_GetError());
        return -1;
    }
    static_assert(sizeof surface == sizeof *out);
    std::memcpy(out, &surface, sizeof surface);
    return 0;
}
void vk_size(void*, int* w, int* h)
{
    *w = g_width.load(std::memory_order_relaxed);
    *h = g_height.load(std::memory_order_relaxed);
}
int vk_closed(void*) { return g_closed.load(std::memory_order_relaxed); }

/* ---- the menu -------------------------------------------------------------------- */
/* Settings::RATE_ITEM of platform.rs: platform_sdl2.cpp keeps the choice. */
constexpr uint32_t kRateItem = 1000, kCheatItem = 3000;
constexpr struct { int fps; const char* label; } kRates[] = {{30, "30 (Original)"}, {60, "60"}, {120, "120"}, {0, "Uncapped"}};

void update_menu()
{
    static int shown_fps = -1;
    static unsigned shown_cheats = 0;
    const int fps = port_get_fps();
    unsigned cheats = 0;
#ifdef PORT_CHEATS_MENU
    for (int i = 0; i < port_cheats::COUNT; i++) cheats |= port_cheats::is_on(i) ? 1u << i : 0;
#endif
    if (fps == shown_fps && cheats == shown_cheats) return;
    shown_fps = fps;
    shown_cheats = cheats;
    std::vector<shattered_menu_item> items;
    for (const auto& r : kRates)
        items.push_back({kRateItem + static_cast<uint32_t>(r.fps), SHATTERED_ITEM_CHOICE, "Frame Rate", r.label, r.fps == fps, 1, 0});
#ifdef PORT_CHEATS_MENU
    for (int i = 0; i < port_cheats::COUNT; i++) {
        const auto& c = port_cheats::kItems[i];
        items.push_back({kCheatItem + static_cast<uint32_t>(i), SHATTERED_ITEM_CHECK, "Cheats", c.title,
                         static_cast<uint8_t>(cheats >> i & 1), 1, c.key == 0xFFFF ? uint16_t{0} : shattered_key_mac_to_usb(c.key)});
    }
#endif
    g_platform->overlay->set_items(g_platform->overlay->user, items.data(), items.size());
}

void picked(void*, uint32_t id)
{
    if (id >= kRateItem && id < kRateItem + 1000) port_set_fps(static_cast<int>(id - kRateItem));
#ifdef PORT_CHEATS_MENU
    else if (id >= kCheatItem && id < kCheatItem + port_cheats::COUNT) port_cheats::use(static_cast<int>(id - kCheatItem));
#endif
}

/* The number keys alone, as on the Mac. With Control the menu has taken them. */
void cheat_key(const shattered_event& e)
{
#ifdef PORT_CHEATS_MENU
    const auto* in = g_platform->input;
    if (e.kind != SHATTERED_EVENT_KEY || !e.on || e.repeat) return;
    for (uint16_t mod : {0xE0, 0xE2, 0xE3, 0xE4, 0xE6, 0xE7}) if (in->key_down(in->user, mod)) return;
    for (int i = 0; i < port_cheats::COUNT; i++)
        if (port_cheats::kItems[i].key != 0xFFFF && shattered_key_mac_to_usb(port_cheats::kItems[i].key) == e.code) port_cheats::use(i);
#else
    (void)e;
#endif
}

void on_event(void*, const shattered_event* e)
{
    if (e->kind == SHATTERED_EVENT_RESIZED) {
        g_width.store(static_cast<int>(e->code), std::memory_order_relaxed);
        g_height.store(static_cast<int>(e->height), std::memory_order_relaxed);
    }
    cheat_key(*e);
    port_input_event(*e);
}

/* ---- the guest's thread ------------------------------------------------------------ */

struct Guest { int (*run)(void*); void* arg; int result; };

/* The same stack every guest thread gets (sys_ppu_thread.c): recompiled code
 * nests deeply. A main thread has 8 MB on Linux and 1 MB on Windows. */
constexpr size_t kGuestStack = 256u * 1024 * 1024;
#ifdef _WIN32
DWORD WINAPI guest_thread(LPVOID p)
#else
void* guest_thread(void* p)
#endif
{
    Guest* g = static_cast<Guest*>(p);
#ifdef __linux__
    pthread_setname_np(pthread_self(), "ppu main");
#endif
    g->result = g->run(g->arg);
    g_guest_done.store(true, std::memory_order_release);
    return 0;
}

}  // namespace

/* Any thread. The sound is played by the main one. */
void port_cheats::host_cue(bool on) { g_cue.store(on ? 2 : 1, std::memory_order_relaxed); }

bool port_sdl2_setup(int argc, char** argv, std::string& elf)
{
    elf.clear();
    for (int i = 1; i < argc && elf.empty(); i++) {
        if (!std::strcmp(argv[i], "--game-dir")) i++;
        else if (argv[i][0] != '-') elf = argv[i];
    }
    g_tool = !elf.empty();
    if (!g_tool) open_log();
    g_platform = shattered_sdl2_open(argc, argv, kTitle, kWidth, kHeight);
    if (const char* wrong = shattered_platform_check(g_platform)) { std::fprintf(stderr, "[port] %s\n", wrong); return false; }

    shattered_native_window native{};
    g_platform->window->native_handle(g_platform->window->user, &native);
    if (native.kind == SHATTERED_WINDOW_SDL2) {
        g_window = static_cast<SDL_Window*>(native.a);
        uint32_t w = 0, h = 0;
        g_platform->window->drawable_size(g_platform->window->user, &w, &h);
        g_width = static_cast<int>(w);
        g_height = static_cast<int>(h);
        const rsx_vulkan_host_window host = {nullptr, vk_extensions, vk_surface, vk_size, vk_closed};
        rsx_vulkan_backend_set_host_window(&host);
    } else {
        set_env("PS3RECOMP_VK_WINDOW", "0", true);           /* no display: nor for the backend */
    }
    port_input_open(g_platform);
    shattered_sdl2_set_handlers(nullptr, picked, nullptr);
    set_env("PS3_TITLE", kTitle, false);
    if (g_tool || set_up_game(elf)) return true;
    return false;
}

int port_sdl2_run(int (*run)(void*), void* arg)
{
    static Guest guest;
    guest = {run, arg, 0};
#ifdef _WIN32
    const HANDLE thread = CreateThread(nullptr, kGuestStack, guest_thread, &guest, STACK_SIZE_PARAM_IS_A_RESERVATION, nullptr);
    const bool started = thread != nullptr;
#else
    pthread_t thread;
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    pthread_attr_setstacksize(&attr, kGuestStack);
    const bool started = pthread_create(&thread, &attr, guest_thread, &guest) == 0;
    pthread_attr_destroy(&attr);
#endif
    if (!started) { std::fprintf(stderr, "[boot] could not start the guest thread\n"); return -1; }

    using Clock = std::chrono::steady_clock;
    Clock::time_point closed_at{};
    bool told = false;
    while (!g_guest_done.load(std::memory_order_acquire)) {
        update_menu();
        if (!g_platform->window->pump(g_platform->window->user, on_event, nullptr) && !g_closed.exchange(true)) closed_at = Clock::now();
        port_input_tick();
        if (const int cue = g_cue.exchange(0, std::memory_order_relaxed)) g_platform->overlay->play_cue(g_platform->overlay->user, cue == 2);
        /* The picture thread sees g_closed and quits. If it hangs, this does. */
        if (g_closed && Clock::now() - closed_at > std::chrono::seconds(3)) ps3_host_quit("window closed, no picture thread");
        if (g_no_graphics.load(std::memory_order_acquire) && !told) {
            told = true;
            if (!g_tool) {
                tell("Vulkan did not start", "The game needs a graphics card and driver with Vulkan. Details are in the log: " +
                     standard_path(SHATTERED_PATH_LOG_FILE));
                ps3_host_quit("no graphics");
            }
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(2));
    }
#ifdef _WIN32
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
#else
    pthread_join(thread, nullptr);
#endif
    return guest.result;
}

void port_sdl2_no_graphics() { g_no_graphics.store(true, std::memory_order_release); }
