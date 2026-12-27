#pragma once
/* cheats.h -- the testing cheats: cheats.cpp hooks the game on every system,
 * cheats.mm (macOS) and app_sdl2.cpp (Linux and Windows) choose them. */
#include <cstdint>

namespace port_cheats {
enum { GOD, ONEHIT, SLOW, FAST, COMBO, EMBLEMS, ESSENCE, COSTUMES, UPGRADES, ALL, COUNT };
/* key: a macOS key code the pad layout leaves free, 0xFFFF: none. cap: its label. */
struct Item { const char *name, *title; uint16_t key; const char* cap; };
extern const Item kItems[COUNT];

/* Any thread. */
bool is_on(int item);
void use(int item);

/* The system's: a sound for a cheat that went on or off. Any thread. */
void host_cue(bool on);
}  // namespace port_cheats
