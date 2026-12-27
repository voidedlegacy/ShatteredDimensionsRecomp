#pragma once
/* input_host.h -- what the input code needs from a system, and what it gives back.
 *
 *   input_core.cpp    actions, bindings, InputMapper             every system
 *   input_hooks.cpp   the hooks into the game                    every system
 *   input_map.mm      keys, pointer, menu, Controls window       macOS
 *   input_sdl2.cpp    keys, pointer, controls.json               Linux and Windows
 *
 * Key codes are macOS virtual key codes on every system, as in input_map.h. */
#include "input_map.h"
#include <atomic>
#include <cstdio>
#ifdef _WIN32
#include <io.h>
#else
#include <unistd.h>
#endif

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
}

namespace port_kbm {

/* Empties a command file of the tests after it was read. */
inline void empty_file(FILE* f)
{
#ifdef _WIN32
    _chsize(_fileno(f), 0);
#else
    if (ftruncate(fileno(f), 0) != 0) perror("ftruncate");
#endif
}

/* ---- answered by the system's file. Any thread ---------------------------- */
InputSource default_host_source();
std::string key_name_for_layout(uint16_t vk);
/* The game has the keyboard: its window is in front, no menu and no Controls. */
bool host_focused();
void host_release_pointer();

/* ---- input_core.cpp -------------------------------------------------------- */
uint64_t host_now_us(void*);

/* ---- input_hooks.cpp ------------------------------------------------------- */
/* Loads the controls, reads the switches of the tests and hooks the pad. Before
 * the game runs. */
void hooks_start();
/* Once per pass of the host frame clock. Hooks the game as soon as it is ready. */
void hooks_poll();

struct HookState {
    std::atomic<bool>     no_keyboard{false};      /* PAD_NO_KEYBOARD */
    std::atomic<bool>     pad_fallback{false};     /* PORT_KBM_PAD_FALLBACK */
    std::atomic<bool>     trace{false};            /* PORT_KBM_TRACE */
    std::atomic<bool>     native_actions{false};   /* the game takes actions, not a pad */
    std::atomic<bool>     injected{false};         /* PORT_KBM_TEST_FILE: no real input */
    std::atomic<uint64_t> last_pad_poll_us{0};     /* host_now_us, 0: never */
};
HookState& hook_state();

}  // namespace port_kbm
