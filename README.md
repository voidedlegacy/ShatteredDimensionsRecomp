> [!IMPORTANT]
> **You need your own copy of the game.** This repository contains only the port and build tools — no game files, assets, or compiled binaries. You build the app locally on your own Mac.

<h1 align="center">
  <img src="./docs/images/logo.png" alt="Spider-Man: Shattered Dimensions Recompiled">
  <br>
  <a href="https://github.com/voidedlegacy/ShatteredDimensionsRecomp/releases">
    <img src="https://img.shields.io/github/v/release/voidedlegacy/ShatteredDimensionsRecomp?include_prereleases" alt="Releases">
  </a>
  <a href="https://github.com/voidedlegacy/ShatteredDimensionsRecomp/stargazers">
    <img src="https://img.shields.io/github/stars/voidedlegacy/ShatteredDimensionsRecomp" alt="Stars">
  </a>
  <a href="https://github.com/voidedlegacy/ShatteredDimensionsRecomp/actions/workflows/ci.yml">
    <img src="https://github.com/voidedlegacy/ShatteredDimensionsRecomp/actions/workflows/ci.yml/badge.svg" alt="CI">
  </a>
  <a href="./LICENSE">
    <img src="https://img.shields.io/github/license/voidedlegacy/ShatteredDimensionsRecomp" alt="License">
  </a>
</h1>

# ShatteredDimensionsRecomp

A native Apple Silicon Mac port of *Spider-Man: Shattered Dimensions*, built from the PS3 version with static recompilation.

![Spider-Man 2099 in freefall](docs/images/2099-hobgoblin.jpg)

| Amazing | Noir | Ultimate |
| --- | --- | --- |
| ![Amazing Spider-Man in the Kraven level](docs/images/amazing-kraven.jpg) | ![Spider-Man Noir at the carnival](docs/images/noir-carnival.jpg) | ![Ultimate Spider-Man in the Carnage level](docs/images/ultimate-carnage.jpg) |

## Status

This is early access. I've finished the whole campaign on my Mac, but expect some visual glitches and frame drops.

| | Status |
| --- | --- |
| Campaign | Playable from start to finish |
| Apple Silicon Mac | Works, tested on an M5 |
| Keyboard and mouse | Works, and you can rebind keys |
| Frame rate | 30, 60, 120 or Uncapped |
| Controller | Works (tested with a PS5 DualSense) |
| Windows and Linux | Experimental: there is a build to try, not tested on a real PC yet |

## Known issues

- **Deadpool:** the grab prompt can show a black key instead of **E**.
- **Carnage:** the dock floor can turn black. Near the prison, walls or ceilings can disappear.
- **Performance:** busy fights and the Hobgoblin Skytower section can drop below 60 FPS, even on an M5.
- **Short pauses:** the game can pause for a moment the first time it shows a new effect.

Found something else? [Report a bug](CONTRIBUTING.md#report-a-bug) with the level, your Picture settings and any resolution changes you made.

## What you need

- **Mac:** Apple Silicon with macOS 14 or later. I've only tested macOS 27.2.
- **Game:** the US release, **BLUS30499** (English/French). You need `EBOOT.elf` and `GameLogic.prx`, both already decrypted, and the original `PS3_GAME` folder. Keep them outside this repo.
- **Tools:** [Homebrew](https://brew.sh/), Rust 1.85 or later from [rustup](https://rustup.rs/), Python 3.10 or later and CMake 3.20 or later.
- **Space:** about 2 GB, not counting the game or the tools.

The first build needs internet. It took about 7 minutes on an M5 with four build jobs.

## Build and play

1. Install the Xcode Command Line Tools if you don't have them.

   ```sh
   xcode-select --install
   ```

2. Install the other tools.

   ```sh
   brew install cmake ninja python sdl2-compat sdl3 glslang spirv-cross
   ```

3. Download the source.

   ```sh
   git clone https://github.com/voidedlegacy/ShatteredDimensionsRecomp.git
   cd ShatteredDimensionsRecomp
   ```

4. Build it. Replace the three paths with your own and keep the quotes.

   ```sh
   port/build_macos.sh "/path/to/EBOOT.elf" "/path/to/GameLogic.prx" "/path/to/PS3_GAME"
   ```

5. Play.

   ```sh
   open "dist/Shattered Dimensions.app"
   ```

Don't move the `PS3_GAME` folder afterwards, because the app reads from it. Don't share `.build/` or `dist/`, because they contain code made from the game.

## Windows and Linux (experimental)

The build script for x64 PCs makes the same game with SDL2 and Vulkan. Nobody has played it on a real PC yet, so expect problems, and please report them. You need a graphics driver with Vulkan.

**Ubuntu or Debian**

Install [Rust](https://rustup.rs/) first, then:

```sh
sudo apt install git clang cmake ninja-build python3 libsdl2-dev glslang-dev glslang-tools spirv-tools libvulkan-dev
port/build_portable.py "/path/to/EBOOT.elf" "/path/to/GameLogic.prx" "/path/to/PS3_GAME"
dist/ShatteredDimensions/ShatteredDimensions --game-dir "/path/to/PS3_GAME"
```

**Windows**

Install Git, Python, Rust, CMake, Ninja, LLVM 22 or later, the Visual Studio Build Tools and [vcpkg](https://vcpkg.io/). Then, in the "x64 Native Tools" prompt:

```bat
vcpkg install sdl2 glslang vulkan-headers --triplet x64-windows
python port\build_portable.py C:\path\EBOOT.elf C:\path\GameLogic.prx C:\path\PS3_GAME --vcpkg C:\path\to\vcpkg
dist\ShatteredDimensions\ShatteredDimensions.exe --game-dir C:\path\PS3_GAME
```

`--game-dir` is only needed the first time. No disc at hand? `port/build_portable.py --stand-in` checks whether everything builds on your PC.

| What | How |
| --- | --- |
| Full screen | F11 or Alt+Enter |
| Frame rate | Ctrl+F1 to Ctrl+F4: 30, 60, 120, Uncapped |
| Key bindings | Edit `controls.json`. Changes count as soon as you save. |
| Free the mouse | Tap left Ctrl, click to take it back |
| Settings on Linux | `~/.config/shattered-dimensions/`, saves in `~/.local/share/shattered-dimensions/` |

There is no Controls or Picture menu yet, and prompts show PlayStation buttons.

## Settings and files

| What | Where |
| --- | --- |
| Key bindings | Controls menu |
| Frame rate, resolution and graphics | Picture menu |
| FPS counter | Picture → Show FPS and Slowest Frame |
| Saves and controls | `~/Library/Application Support/Shattered Dimensions/` |
| Game log | `~/Library/Logs/Shattered Dimensions.log` |

Smooth Motion adds in-between frames at 30 FPS. It needs a supported Mac, macOS 26 or later, and an app built with the macOS 26 SDK or later.

## Build problems

| Problem | Try this |
| --- | --- |
| SHA-256 mismatch | Check that you have the BLUS30499 release and that both files are decrypted. |
| Missing tool or library | Run the `brew install` command again. Check your SDK with `xcrun --sdk macosx --show-sdk-version`. |
| Running out of memory | Put `BUILD_JOBS=1` in front of the build command. The default is two jobs. |
| Build lock | Make sure no build is running, then run `rmdir .build/build.lock`. |

If a build stops partway, run the same command again. It keeps the finished steps.

## FAQ

**Is this an emulator?**
No. The game's PS3 code is translated to C and C++ on your Mac, then compiled into a Mac app.

**Is there a download?**
No. A finished app contains code from the game, so I can't share one.

**Where do I get the game files?**
From your own disc. Please don't ask for game files, keys or decryption help here.

**Will it run on Windows or Linux?**
There is an [experimental build](#windows-and-linux-experimental) to try. It hasn't been tested on a real PC yet.

## How it works

[ps3recomp](https://github.com/sp00nznet/ps3recomp) translates the PS3's PowerPC and SPU code into C and C++. A runtime replaces the PS3's system libraries and draws the graphics with Metal.

The translated code runs, but it's hard to read. It's being replaced with Rust piece by piece. So far that covers 243 game functions and all 17 active SPU jobs. The goal is to replace more of it while keeping the game playable.

| Folder | What's in it |
| --- | --- |
| [`port/`](port/) | Mac app code and build scripts |
| [`rust/`](rust/) | The Rust code and its tests |
| [`patches/`](patches/) | Changes to ps3recomp |
| [`docs/`](docs/) | Notes on the game's code. Start with the [subsystem map](docs/subsystems.md). |

## Contributing

Bug reports and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first. Testers with other Macs or a controller would help a lot.

Never upload game files, decrypted executables, generated code, memory dumps or keys.

## License and credits

The project's own code is under the [BSD 2-Clause License](LICENSE). It builds on [ps3recomp](https://github.com/sp00nznet/ps3recomp) by sp00nznet, and its license is in the [third-party notices](THIRD_PARTY_NOTICES.md).

This is an unofficial fan project. It isn't affiliated with or endorsed by Activision, Beenox, Marvel or Sony. The BSD 2-Clause License doesn't cover the game, its code, art, names or trademarks, including what's shown in the screenshots. Those belong to their owners.
