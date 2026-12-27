/* shattered_platform.h -- the C side of rust/shattered_platform: a system's
 * window, input, sound, folders and menus as tables of functions, the adapter
 * around a graphics backend, key codes, controls and the pipeline list.
 *
 * Plain C11 and C++. No system header is needed, so Apple's .mm files and the
 * SDL2 file for Linux and Windows include the same thing. All texts are UTF-8.
 *
 * Unless a comment says otherwise a function returns 0 or more for success and
 * a negative number for a failure. A Rust panic never reaches C. */
#ifndef SHATTERED_PLATFORM_H
#define SHATTERED_PLATFORM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ---- a system's tables --------------------------------------------------- */

/* Fill `size` with sizeof the table, `user` with whatever the callbacks need,
 * and every callback: none may be NULL. The tables and what they point to must
 * stay valid until the program ends. Check them with shattered_platform_check.
 *
 * Callbacks that return a text write it into `buf` with a NUL behind it if both
 * fit into `cap`, and return its length without the NUL in any case. */

enum {
    SHATTERED_WINDOW_NONE = 0,
    SHATTERED_WINDOW_APPKIT,   /* a: NSView* with a Metal layer */
    SHATTERED_WINDOW_WIN32,    /* a: HWND, b: HINSTANCE */
    SHATTERED_WINDOW_X11,      /* a: Display*, id: window */
    SHATTERED_WINDOW_WAYLAND,  /* a: wl_display*, b: wl_surface* */
    SHATTERED_WINDOW_SDL2      /* a: SDL_Window* */
};
typedef struct shattered_native_window {
    uint32_t kind;
    void*    a;
    void*    b;
    uint64_t id;
} shattered_native_window;

enum {
    SHATTERED_EVENT_QUIT = 0,
    SHATTERED_EVENT_RESIZED,   /* code: width, height. 0 x 0 while minimised */
    SHATTERED_EVENT_FOCUS,     /* on */
    SHATTERED_EVENT_KEY,       /* code: USB HID usage, on, repeat */
    SHATTERED_EVENT_MOUSE,     /* code: 0 left 1 right 2 middle 3 back 4 forward, on */
    SHATTERED_EVENT_WHEEL      /* ticks, up is positive */
};
typedef struct shattered_event {
    uint32_t kind;
    uint32_t code;
    uint32_t height;
    uint8_t  on;
    uint8_t  repeat;
    float    ticks;
} shattered_event;
typedef void (*shattered_event_fn)(void* ctx, const shattered_event* event);

/* Main thread only. */
typedef struct shattered_window_vtable {
    uint32_t size;
    void*    user;
    void  (*native_handle)(void* user, shattered_native_window* out);
    void  (*drawable_size)(void* user, uint32_t* w, uint32_t* h);   /* pixels */
    float (*refresh_hz)(void* user);                                /* 0: unknown */
    void  (*set_fullscreen)(void* user, int on);
    /* Hands every waiting event to `event` and returns. 0: the user asked to
     * quit. Escape is a key of the game, not a way to quit. */
    int   (*pump)(void* user, shattered_event_fn event, void* ctx);
} shattered_window_vtable;

/* Any thread, at any time, also two at once. Keys are USB HID usages. */
typedef struct shattered_input_vtable {
    uint32_t size;
    void*    user;
    int    (*key_down)(void* user, uint16_t usage);
    int    (*button_down)(void* user, uint8_t button);
    void   (*take_mouse_delta)(void* user, float* dx, float* dy);   /* since the last call */
    void   (*set_pointer_captured)(void* user, int on);
    size_t (*key_name)(void* user, uint16_t usage, char* buf, size_t cap); /* the user's layout */
} shattered_input_vtable;

/* One thread at a time. Neither call may fail toward the game. */
#define SHATTERED_AUDIO_FRAMES   256
#define SHATTERED_AUDIO_CHANNELS 8
typedef struct shattered_audio_vtable {
    uint32_t size;
    void*    user;
    void     (*submit)(void* user, const float* block);   /* 256 x 8, 48 kHz */
    uint32_t (*queued_frames)(void* user);                /* falls in real time, device or not */
} shattered_audio_vtable;

/* Folders. An empty text means none. */
typedef struct shattered_paths_vtable {
    uint32_t size;
    void*    user;
    size_t (*game_dir)(void* user, char* buf, size_t cap);
    size_t (*pick_game_dir)(void* user, char* buf, size_t cap);   /* asks the player */
    size_t (*resources)(void* user, char* buf, size_t cap);
    size_t (*saves)(void* user, char* buf, size_t cap);
    size_t (*cache)(void* user, char* buf, size_t cap);
    size_t (*logs)(void* user, char* buf, size_t cap);
} shattered_paths_vtable;

enum {
    SHATTERED_ITEM_HEADING = 0,
    SHATTERED_ITEM_SEPARATOR,
    SHATTERED_ITEM_ACTION,
    SHATTERED_ITEM_CHECK,
    SHATTERED_ITEM_CHOICE
};
typedef struct shattered_menu_item {
    uint32_t    id;
    uint32_t    kind;
    const char* menu;       /* valid during the call */
    const char* label;      /* valid during the call */
    uint8_t     checked;
    uint8_t     enabled;
    uint16_t    shortcut;   /* USB HID usage, 0: none */
} shattered_menu_item;

/* Main thread only. */
typedef struct shattered_overlay_vtable {
    uint32_t size;
    void*    user;
    void (*set_items)(void* user, const shattered_menu_item* items, size_t count); /* the whole list */
    void (*open_controls)(void* user);
    void (*play_cue)(void* user, int on);
} shattered_overlay_vtable;

typedef struct shattered_platform {
    const shattered_window_vtable*  window;
    const shattered_input_vtable*   input;
    const shattered_audio_vtable*   audio;
    const shattered_paths_vtable*   paths;
    const shattered_overlay_vtable* overlay;
} shattered_platform;

/* NULL if every table is there and whole, else what is wrong. */
const char* shattered_platform_check(const shattered_platform* platform);

/* ---- graphics ------------------------------------------------------------ */

struct rsx_draw_backend;        /* rsx_draw_engine.h */
struct rsx_be_render_state;
struct rsx_vertex_layout_plan;  /* rsx_vertex_compact.h */

/* What a backend offers beyond rsx_draw_backend. Every callback may be NULL. */
typedef struct shattered_backend_extras {
    void* user;
    void (*set_display_sync)(void* user, int vsync);
    void (*stats)(void* user, uint64_t out[3]);   /* GPU wait ns, GPU run ns, commits */
    int  (*frame_gen_enabled)(void* user);
    void (*frame_gen_set)(void* user, int on);
} shattered_backend_extras;

/* Puts the Rust RenderBackend trait between the draw engine and `inner`: give
 * the result to rsx_draw_engine_set_backend instead of `inner`. A callback that
 * `inner` does not have is NULL in the result too. The table `inner` is copied.
 * `extras` may be NULL. NULL if `inner` is. */
const struct rsx_draw_backend* shattered_render_passthrough(
    const struct rsx_draw_backend* inner, const shattered_backend_extras* extras);
/* After the engine has let go of it. Shuts the backend down if it still runs. */
void     shattered_render_free(const struct rsx_draw_backend* table);
/* On the engine's thread. */
void     shattered_render_set_display_sync(const struct rsx_draw_backend* table, int vsync);
uint64_t shattered_render_dropped_draws(const struct rsx_draw_backend* table);   /* must stay 0 */

/* ---- keys and controls --------------------------------------------------- */

/* kVK_* to USB HID usage (page 7, the same as SDL2 scancodes). 0: no partner. */
uint16_t shattered_key_mac_to_usb(uint16_t vk);
/* The way back. 0xFFFF: no partner. 0 is the A key. */
uint16_t shattered_key_usb_to_mac(uint16_t usage);

/* controls.json from version 1 (macOS key codes) to version 2 (USB HID usages).
 * Everything else in the file stays as it is, and so does a file in version 2.
 * 1: converted, 0: was version 2 already, -2: not JSON, -3: a version this build
 * does not know, -4: the file could not be read or written.
 *
 * *out_len is the length without the NUL. Larger than cap - 1: nothing was
 * written, ask again with more room. */
int shattered_controls_migrate(const uint8_t* json, size_t len,
                               uint8_t* out, size_t cap, size_t* out_len);
/* In place. The old file stays beside it as <path>.v1. Only for a program that
 * reads usages: the app of today takes any file for version 1. */
int shattered_controls_migrate_file(const char* path);

/* ---- folders ------------------------------------------------------------- */

enum {
    SHATTERED_PATH_CONFIG = 0,
    SHATTERED_PATH_DATA,
    SHATTERED_PATH_CACHE,
    SHATTERED_PATH_LOGS,
    SHATTERED_PATH_RESOURCES,
    SHATTERED_PATH_SAVES,
    SHATTERED_PATH_CONTROLS_FILE,
    SHATTERED_PATH_SETTINGS_FILE,
    SHATTERED_PATH_LOG_FILE,
    SHATTERED_PATH_PREVIOUS_LOG_FILE
};
/* The usual place on this system. Nothing is created. Returns the length, 0 if
 * there is none; the text is written only if it fits with its NUL. */
size_t shattered_standard_path(uint32_t which, char* out, size_t cap);

/* ---- the pipeline list, RPC2 --------------------------------------------- */

/* The pipelines a game needed, for any graphics API. The file is a journal: read
 * it, cut it to *good_len, then append what shattered_rpc2_take_new gives. It
 * holds the game's shaders and stays on this machine, like shaders.bin.
 *
 * One thread at a time. Errors: -2 not RPC2, -3 another version, -4 cut short,
 * -5 checksum, -6 unknown record, -7 bad program, -8 bad pipeline, -9 a program
 * is missing, -10 two programs share a hash. */
typedef struct shattered_rpc2 shattered_rpc2;

shattered_rpc2* shattered_rpc2_new(void);
void            shattered_rpc2_free(shattered_rpc2* list);
/* strict != 0: any damage refuses the file. 0: reads up to the first damaged
 * record, as after a crash. NULL with *error set if there is nothing to read.
 * good_len and error may be NULL. */
shattered_rpc2* shattered_rpc2_read(const uint8_t* data, size_t len, int strict,
                                    size_t* good_len, int* error);
/* stage: RSX_SHADER_STAGE_*. Returns the hash, the same one RPC1 uses; 0: refused.
 * `len` is strlen. */
uint64_t shattered_rpc2_add_program(shattered_rpc2* list, uint32_t stage,
                                    const char* hlsl, size_t len);
/* 1: added, 0: known. After both programs. `topology` is an rsx_topology and is
 * known only at the first draw, so add the pipeline there. */
int shattered_rpc2_add_pipeline(shattered_rpc2* list, uint64_t vertex, uint64_t fragment,
                                const struct rsx_be_render_state* state,
                                const struct rsx_vertex_layout_plan* layout,
                                uint32_t stride, uint32_t target_format,
                                uint32_t target_count, uint32_t topology);
/* The bytes the file does not have yet, valid until the next call for `list`. */
const uint8_t* shattered_rpc2_take_new(shattered_rpc2* list, size_t* len);
size_t         shattered_rpc2_pipeline_count(const shattered_rpc2* list);
/* numbers: stride, target format, target count, topology. */
int shattered_rpc2_pipeline(const shattered_rpc2* list, size_t index, uint64_t hashes[2],
                            struct rsx_be_render_state* state,
                            struct rsx_vertex_layout_plan* layout, uint32_t numbers[4]);
/* Not NUL-terminated. NULL: not in the list. */
const char* shattered_rpc2_program(const shattered_rpc2* list, uint32_t stage,
                                   uint64_t hash, size_t* len);

#ifdef __cplusplus
}
#endif
#endif /* SHATTERED_PLATFORM_H */
