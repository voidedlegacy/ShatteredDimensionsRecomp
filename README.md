# ShatteredDimensionsRecomp

A native Apple Silicon Mac port of *Spider-Man: Shattered Dimensions* built from the PS3 version using static recompilation.

**Bring your own PS3 disc files.** The supported release is **BLUS30499** (USA, English/French). This repository contains the port and build tools. You generate the game code and build the app locally.

**Early access.** The campaign is playable on Apple Silicon. Expect occasional visual glitches and frame drops in busy scenes. This source release requires a local build.

## Before you build

- **Mac** — Apple Silicon, macOS 14 or later and a macOS 14+ SDK. The clean build was tested on macOS 27.2. Older versions need compatible dependencies and remain unverified.
- **Game** — Already decrypted `EBOOT.elf` and `GameLogic.prx`, plus the original `PS3_GAME` folder containing `PARAM.SFO`, `ICON0.PNG` and `USRDIR/Data`. Keep these outside the checkout.
- **Tools** — [Homebrew](https://brew.sh/), Rust 1.85+ via [rustup](https://rustup.rs/), Python 3.10+ and CMake 3.20+. The first build needs internet access.

One clean build on an M5 took about 7 minutes with four build jobs. The checkout and build outputs used up to 1.7 GiB during testing, excluding the game files. Allow extra space for tools and temporary files.

## Build and play

1. Install the Xcode Command Line Tools if needed. Wait for the installer to finish.

   ```sh
   xcode-select --install
   ```

2. Install the build dependencies.

   ```sh
   brew install cmake ninja python sdl2-compat sdl3 glslang spirv-cross
   ```

3. Clone the repository and enter its directory. If you already downloaded the source, open its root directory instead.

   ```sh
   git clone https://github.com/voidedlegacy/ShatteredDimensionsRecomp.git
   cd ShatteredDimensionsRecomp
   ```

4. Replace all three example paths with your own. Keep the quotes around each path.

   ```sh
   port/build_macos.sh "/path/to/EBOOT.elf" "/path/to/GameLogic.prx" "/path/to/PS3_GAME"
   ```

5. Launch the app. Keep the original game folder accessible at the same path.

   ```sh
   open "dist/Shattered Dimensions.app"
   ```

The script verifies the inputs, fetches a pinned revision of [ps3recomp](https://github.com/sp00nznet/ps3recomp), applies the port's patches and compiles the generated code. Running the same command again reuses completed work. Keep `.build/` and `dist/` private.

## Playing on Mac

The campaign has been completed on Mac. A separate clean-build test reached the Kraven level. Controller support remains unverified. Linux and Windows builds are experimental and cannot run the game yet.

| Setting or file | Where to find it |
| --- | --- |
| Keyboard and mouse bindings | Controls menu |
| 30, 60, 120 FPS or Uncapped | Picture menu |
| Smooth Motion at 30 FPS | Requires a supported Mac, macOS 26+ and a build made with the macOS 26+ SDK |
| FPS and slowest frame | Picture → Show FPS and Slowest Frame. Resets when you quit. |
| Saves and controls | `~/Library/Application Support/Shattered Dimensions/` |
| Game log | `~/Library/Logs/Shattered Dimensions.log` |

## Known issues

This build fixes black stripes on the Carnage dock at 1.5× resolution. The following reports from development builds remain open.

- **Deadpool** — The grab prompt can show a black key instead of **E**.
- **Carnage** — The dock floor can turn black. Near the prison, walls or ceilings can disappear from view.
- **Performance** — Busy fights and the Hobgoblin Skytower sequence can fall below 60 FPS. Compiling shaders for the first time can also cause brief pauses.

If you encounter one, include the checkpoint, Picture settings and any resolution changes in your [bug report](CONTRIBUTING.md#report-a-bug).

## Build troubleshooting

| Symptom | What to check |
| --- | --- |
| SHA-256 mismatch | Verify the disc release and both decrypted inputs. The script checks for specific versions. |
| Missing tool or library | Check the selected SDK with `xcrun --sdk macosx --show-sdk-version` and run `brew list --versions sdl2-compat sdl3`. |
| Memory pressure | Prefix the build command with `BUILD_JOBS=1`. The default is two jobs. |
| Build lock after an interruption | Check that no build is running. Only then use `rmdir .build/build.lock` to remove the empty lock directory. |

## How it works

The recompiler translates the PS3's PowerPC and SPU code into C and C++ on your Mac. The runtime supplies system services and renders through Metal. Handwritten Rust replaces selected game functions and all 17 nonempty SPU jobs. The long-term goal is to replace more generated code while keeping the game playable.

Start with the [subsystem map](docs/subsystems.md), [port sources](port/), [Rust workspace](rust/) or [runtime patch](patches/ps3recomp.patch). See [Contributing](CONTRIBUTING.md) for tests and pull requests.

## License and credits

This unofficial fan project uses [ps3recomp](https://github.com/sp00nznet/ps3recomp) by sp00nznet. It is independent of Activision, Beenox, Marvel and Sony.

The [MIT License](LICENSE) covers the project's original code. [Third-party notices](THIRD_PARTY_NOTICES.md) cover upstream contributions. The game, its code, assets, names and trademarks remain the property of their respective owners.
