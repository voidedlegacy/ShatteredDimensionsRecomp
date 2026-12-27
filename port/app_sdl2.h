#pragma once
/* app_sdl2.h -- the program around the game on Linux and Windows: app_sdl2.cpp
 * (start, window, menus) and input_sdl2.cpp (keyboard and mouse). */
#include <string>

struct shattered_platform;
struct shattered_event;

/* Main thread, before the guest's memory exists. Opens the window. With an ELF
 * among the arguments, that one is run and nothing else is set up, as a tool.
 * Without: the game installed beside the program, with the player's folders and
 * disc copy. False: end, the player has been told why. */
bool port_sdl2_setup(int argc, char** argv, std::string& elf);
/* Runs the guest on a thread of its own and the window on this one, the main
 * thread. Returns what the guest returned. */
int  port_sdl2_run(int (*guest)(void*), void* arg);
/* The picture thread: the backend could not start. Tells the player and quits,
 * unless it runs as a tool, which goes on without a picture. */
void port_sdl2_no_graphics();

/* input_sdl2.cpp, main thread */
void port_input_open(const shattered_platform* platform);
void port_input_event(const shattered_event& event);
void port_input_tick();
