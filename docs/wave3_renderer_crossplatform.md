# Wave 3 · Renderer retirement and Phase 3 · macOS, Linux, Windows

**Start with Step 1: make the eight small portability fixes on the Mac.** After them, every C and C++ file of the runtime and the port that was checked compiles for Linux, and upstream's Vulkan backend draws behind the engine we already use. No renderer has to be written first.

| Part | Decision |
|---|---|
| Fastest way to Linux and Windows | The existing C interface `rsx_draw_backend` with upstream's `rsx_vulkan_backend.c` |
| Second graphics backend | Direct Vulkan. Not D3D12, not `wgpu`. See [Vulkan or wgpu](#vulkan-or-wgpu) |
| Rust `RenderBackend` trait | Sits between the engine and a backend, first as a pass-through. It is the entry for native Rust drawing later. The Linux build does not wait for it |
| Platform code | One small platform layer. Apple keeps its files, Linux and Windows share one SDL2 file |
| RSX retirement | Last. It follows the SPU jobs, because they write a large part of the command stream |

Eight rules that are easy to break:

1. A backend callback that is **NULL** and one that **returns 0** mean different things. NULL selects a fallback. For `color_snapshot`, 0 rejects the draw.
2. Draw order is the order in the command FIFO. A native draw must enter at its FIFO position, never beside it.
3. An empty mesh still publishes its command hole and still releases its ring label.
4. Keep the queue drain at return site 0x004475DC until the job chain itself is native.
5. Vulkan needs its switches set. Without them it runs without a window, without the guest's shaders, and with one GPU wait per draw.
6. The saved pipeline list holds Metal shader text. Vulkan cannot read it.
7. Saved controls hold macOS key codes. Convert them once, do not reinterpret them.
8. Public CI must never see the EBOOT, recompiled code, SPU images or `shaders.bin`.

## Conventions

- Labels: **Measured** was compiled or counted for this document. **Read** comes from the source. **Inferred** is a conclusion. Unlabelled statements in tables are read.
- File references are to ps3recomp at e85647a plus `patches/ps3recomp.patch`. `third_party/ps3recomp` is **behind** that patch: more than ten files differ and `rsx_frame_gen.h` is missing. Do not plan from it.
- Function names come from [symbols_eboot.toml](symbols_eboot.toml). (v) is verified there, (i) inferred.
- "Engine" is `rsx_draw_engine.c`. "Backend" is what stands behind `rsx_draw_backend`.

## The rendering boundary

One frame passes through these layers. Each layer is a possible cut.

| Layer | Where | What crosses it |
|---|---|---|
| A. Game renderer | GraphicsMgr_PrepareFrame 0x0017119C (i), GraphicsMgr_Render 0x00171130 (i), Renderer_RenderAndPresent 0x001ECBA8 (i) | Scene lists, materials, passes |
| B. Command writers, PPU | 81 statically linked libgcm functions, 0x004F50A8 to 0x004F9B60 | Command words into five command buffers |
| C. Command writers, SPU | Five jobs, see below | Command words into parked holes, vertices and indices into rings |
| D. FIFO walker | `cellGcmSys.c`: get and put, JUMP and CALL, labels, flip markers | Methods in order |
| E. Register file | `rsx_dispatch.h`, then the engine | Clears, draws, inline data, flip |
| F. Backend | `rsx_draw_backend`, 41 callbacks | Textures, targets, pipelines, draws, present |

**F is the platform cut. A is the final cut.** B to E disappear when A calls F directly. Cutting at B, C or D only moves the emulation. It saves nothing on its own.

### Frame and flip

| Function | Role |
|---|---|
| EngineMgr_RunLoop 0x00475E98 (v) | Main loop. Calls the frame stages |
| EngineMgr_RenderFrame 0x004757B0 (i), RunRenderStage 0x003AB098 (i) | Start the render part of a frame |
| Renderer_Present 0x001EB258 (i) | The only per-frame caller of EndFrameWait |
| EndFrameWait 0x0024A7A4 | Waits for the previous flip. Launches job 659A236B |
| DeviceMgr_SwapCommandBuffers 0x0024A184 (i) | End of EndFrameWait. Swaps between two sets of buffers |
| VblankIncrement 0x0024C718 | Counts vblanks at 0x007071E4. Already in Rust |
| EngineMgr_MeasureFrameTime 0x00474FF0 | Frame clock |

A flip travels as a marker word in the FIFO or as a driver call. `cellGcmSys.c` records it, tells the engine with `rsx_draw_engine_note_flip`, and the engine presents the display buffer by ID. The port adds `g_gcm_flip_hook` and `g_gcm_flip_period_ns` for the frame rate setting. A flip that never completes is written off after 50 ms.

### Setup and command memory

| Function | Role |
|---|---|
| DeviceMgr_Init 0x00249F10 (v), InitGcm 0x00249DD8 (v) | Start libgcm and map memory |
| InitVideoOut 0x00248E38 (v), InitDisplay 0x00249180 (v) | Video mode and display buffers |
| CreateCommandBuffers 0x002494EC (v) | Default, ZNormal PrePass, Opaque, Light Pre-Pass, Utils |
| ContextCallback 0x0024C6F8 (v), MaterialContextCallback 0x00201904 (v) | Called when a buffer is full |
| GRCommandBufferMgr_AllocateCommandBlock 0x00240F60 (v) | Hands out command blocks |
| GRCommandSPUJobList_Allocate 0x0024653C (v) | Job lists for the drawing jobs |
| CommandBufferAllocThread_Run 0x0023B018 (v) | Serves blocks that SPU jobs ask for |
| TileMgr_BindTile 0x00250520 (v), ReadZpassReport 0x0024B420 (v), SetGamma 0x0024B0E8 (v) | Tiling, occlusion reports, gamma |

The EBOOT imports 24 cellGcmSys functions and four cellVideoOut functions. No flip handler and no cellResc import was found, so a native renderer needs neither.

### Commands written by SPU jobs

Details are in [wave3_spurs_jobs.md](wave3_spurs_jobs.md).

| Job | Launched from | Writes |
|---|---|---|
| 84AB28AB | 0x001DB558, 0x0020C5C8, 0x00238308 | Skinned and culled geometry, one hole |
| F65B77DD | 0x001DB558, 0x0020C5C8, 0x0022C178 | Geometry, two holes |
| 9811847F | 0x001CA2C8 | Draw words for its producer 4928F3BB |
| 52340253 | 0x0020C5C8 | RSX state and draw lists. Asks the PPU for command blocks |
| FD5B897D | 0x001DAAB0 | The same family as 52340253 |

The contract that a replacement must keep:

1. The PPU parks a hole: the first word is a JUMP to itself, so the GPU waits there.
2. The job writes everything after the first 8 bytes, then the first 8 bytes last, as one aligned 64-bit release store. `spu_put_copy` in `spu_dma.h` does that today.
3. Geometry rings hold 0x800000 bytes per SPU number. The GPU releases space through a label, with methods 0x1D6C and 0x1D74.
4. FFFF restart entries stay in the index stream.
5. At 0x004475DC the port waits until the old job list is finished, then clears the count at +0x34. A late worker would otherwise count into the next frame.

## The backend interface as it is

`rsx_draw_backend` in `rsx_draw_engine.h` has 41 callbacks, a user pointer and one flag. Handles are 32-bit, 0 is none. Quads and fans are already triangles when they arrive. Shaders arrive as two HLSL texts.

| Optional callback | Metal | Vulkan | Without it |
|---|---|---|---|
| `texture_create_3d`, `texture_upload_3d` | Yes | **No** | Only the first slice is used |
| `depth_as_color` | Yes | **No** | Depth goes through guest memory with a GPU wait |
| `depth_pair_as_color` | Yes | **No** | The same, for two shadow cascades in one map |
| `clear_color_rect`, `clear_depth_stencil_rect` | Yes | **No** | The clear covers the whole target |
| `depth_snapshot_into` | Yes | **No** | A new texture for every snapshot |
| `set_depth_bounds` | No, emulated with snapshots | Yes | Test off |
| `set_blend_color`, `color_target_write` | No | Yes | Constant factors not mapped, 2D writes not shown |

The engine keeps 64 colour targets, 64 depth targets, 1,024 textures and 8,192 pipelines. Both existing backends attach themselves with `rsx_draw_engine_set_backend`.

**The D3D12 backend does not use this interface.** It has its own draw code (`rsx_live_draw.c`). Our texture replacement, shader cache, fast vertex path and shadow pair fix do not reach it. On Windows, use Vulkan too.

### What this game needs

**Measured** from the pipeline lists on this machine:

| Item | Value |
|---|---|
| Pipelines, shipped list | 4,949, with 4,837 programs |
| Pipelines, shipped plus played | 6,758, with 366 vertex and 6,173 fragment programs |
| Target formats | 6,496 RGBA16F, 260 RGBA8, 2 R32F |
| Colour targets per pipeline | Always 1 |
| Blended pipelines | 3,007. Factors 0, 1, source alpha, one minus source alpha. Equation ADD only |
| Vertex layout | Up to 16 attributes, stride up to 256 |
| Draws per frame, 422 log samples | Median 232, 95th percentile 1,382, highest 1,389 |

All of this is inside what the Vulkan backend supports. Nothing in the counts asks for more than one colour target or for blend constants. The pipeline limit of 8,192 is 82% used.

## The Rust RenderBackend trait

It carries the same meaning as the C interface with fewer entries: 41 callbacks become 21 methods, of which 5 have a default. The code below compiles, works as a trait object, and `Option<Texture>` stays 4 bytes.

```rust
use core::num::NonZeroU32;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct Texture(pub NonZeroU32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct ColorTarget(pub NonZeroU32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct DepthTarget(pub NonZeroU32);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct Pipeline(pub NonZeroU32);

/// What the backend can do. The engine picks its fallbacks from this.
#[derive(Clone, Copy, Default, Debug)]
pub struct Caps {
    pub volume_textures: bool,
    pub color_write: bool,
    pub color_snapshot: bool,
    pub depth_snapshot_into: bool,
    pub depth_as_color: bool,
    pub depth_pair_as_color: bool,
    pub depth_readback: bool,
    pub rect_clear: bool,
    pub depth_bounds: bool,
    pub blend_constant: bool,
    pub depth_bias: bool,
    /// An upload runs after every draw already handed over.
    pub ordered_uploads: bool,
    pub immediate_present: bool,
}

/// A texture made from a target, in command order.
pub enum Derive {
    /// The target itself through a TEXTURE_CONTROL1 crossbar. No copy.
    ColorView { src: ColorTarget, remap: u32, rsx_format: u32 },
    ColorSnapshot { src: ColorTarget },
    DepthSnapshot { src: DepthTarget, w: u32, h: u32, into: Option<Texture> },
    DepthAsColor { src: DepthTarget, w: u32, h: u32, rsx_format: u32 },
    DepthPairAsColor { src: DepthTarget, below: DepthTarget, split: u32, w: u32, h: u32, rsx_format: u32 },
}

pub struct DrawPacket<'a> {
    pub colors: &'a [ColorTarget],
    pub depth: Option<DepthTarget>,
    pub pipeline: Pipeline,
    pub vs_constants: &'a [u8],
    pub ps_constants: &'a [u8],
    pub textures: &'a [(u8, Texture, Sampler)],
    pub vertex_textures: &'a [(u8, Texture, Sampler)],
    pub dynamic: DynamicState,
    pub topology: Topology,
    pub vertices: &'a [u8],
    pub vertex_count: u32,
    pub stride: u32,
    pub indices: Option<&'a [u32]>,
}

pub enum Clear {
    Color { target: ColorTarget, rgba: [f32; 4], rect: Option<Rect> },
    DepthStencil { target: DepthTarget, depth: Option<f32>, stencil: Option<u8>, rect: Option<Rect> },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DisplaySync { Vsync, Immediate }

pub struct PresentInfo { pub target: ColorTarget, pub sync: DisplaySync, pub frame: u64 }

pub trait RenderBackend: Send {
    fn caps(&self) -> Caps;

    fn create_texture(&mut self, desc: &TextureDesc) -> Option<Texture>;
    fn upload_texture(&mut self, texture: Texture, part: &Upload<'_>);
    fn release_texture(&mut self, texture: Texture);

    fn create_color_target(&mut self, desc: &TargetDesc, seed: Option<Rows<'_>>) -> Option<ColorTarget>;
    fn write_color_target(&mut self, _target: ColorTarget, _rect: Rect, _rows: Rows<'_>) {}
    fn release_color_target(&mut self, target: ColorTarget);
    fn create_depth_target(&mut self, w: u32, h: u32) -> Option<DepthTarget>;
    fn release_depth_target(&mut self, target: DepthTarget);
    fn derive_texture(&mut self, from: &Derive) -> Option<Texture>;

    fn create_pipeline(&mut self, desc: &PipelineDesc<'_>) -> Option<Pipeline>;
    fn release_pipeline(&mut self, pipeline: Pipeline);
    /// False while an asynchronous build is still running.
    fn pipeline_ready(&self, _pipeline: Pipeline) -> bool { true }

    fn draw(&mut self, packet: &DrawPacket<'_>);
    fn clear(&mut self, clear: &Clear);

    /// Returns after the GPU has finished everything handed over so far.
    fn submit_and_wait(&mut self, reason: FlushReason);
    fn read_color(&mut self, target: ColorTarget, rect: Rect, out: &mut [u8], pitch: u32) -> bool;
    fn read_depth(&mut self, _target: DepthTarget, _rect: Rect, _out: &mut [f32]) -> bool { false }
    fn present(&mut self, info: &PresentInfo);

    fn stats(&self) -> FrameStats { FrameStats::default() }
    fn frame_gen(&mut self) -> Option<&mut dyn FrameGen> { None }
}

pub trait FrameGen {
    fn enabled(&self) -> bool;
    fn set_enabled(&mut self, on: bool);
}
```

Not shown, because they are plain copies of the C structures: `Sampler`, `TextureDesc`, `TargetDesc`, `PipelineDesc`, `DynamicState`, `Upload`, `Rows`, `Rect`, `Topology`, `FlushReason`, `FrameStats`. `PipelineDesc` holds both HLSL texts, the full render state, vertex layout, stride, target format and target count. `DynamicState` holds viewport, scissor, stencil reference, depth bounds, blend constant and depth bias.

| C callbacks | Trait method |
|---|---|
| `texture_create`, `_3d` | `create_texture`, with a depth in the description |
| `texture_upload`, `_3d` | `upload_texture` |
| `surface_view`, `color_snapshot`, `depth_snapshot`, `depth_snapshot_into`, `depth_as_color`, `depth_pair_as_color` | `derive_texture` |
| `bind_*` (6), `set_*` (6), `draw` | `draw` with one `DrawPacket` |
| Four clears | `clear` |
| `readback`, `depth_readback` | `read_color`, `read_depth` |
| `init`, `shutdown` | Constructor and `Drop` |

### Two adapters

| Adapter | Direction | Use |
|---|---|---|
| `CBackend` | Implements the trait on top of any existing `rsx_draw_backend` | Rust code can draw through today's Metal and Vulkan backends |
| `export_vtable` | Fills an `rsx_draw_backend` from any `Box<dyn RenderBackend>` | The C engine can drive a backend written in Rust |

**Step R0 puts both in a row:** engine, `export_vtable`, trait, `CBackend`, Metal. The picture must not change by one byte. That proves the trait on the Mac before anything depends on it. The only change outside Rust is one hook in `rsx_draw_engine_set_backend` that lets the port wrap the pointer.

Rules for the adapters:

1. `export_vtable` leaves a callback NULL when the matching `Caps` flag is false. Never install a function that returns 0 instead.
2. Collect the `bind_*` and `set_*` calls and send one `DrawPacket` at `draw`. All its slices end with the call. A backend copies what it needs.
3. A `ColorView` belongs to its target and is never released on its own. The engine owns every other derived texture. `DepthSnapshot` may return the same handle again. Then nothing is released.
4. `texture_upload_ordered` is `Caps::ordered_uploads`. If it is wrong, textures change under draws that are still queued.
5. No panic may cross into C. Catch it, log it once, drop the draw.
6. All calls come from the thread that drains the FIFO. `Send` allows the hand-over, `Sync` is not needed.

### Frame generation, sync and statistics

- `frame_gen` returns `None` everywhere except on macOS. `rsx_frame_gen.h` needs VideoToolbox and the Neural Engine. The menu hides Smooth Motion when it is `None`.
- `DisplaySync::Vsync` for 30 and 60, `Immediate` for 120 and uncapped. That is what `frame_rate.cpp` sets through the Metal variable today.
- `stats` replaces the three `g_rsx_stat_*` variables that exist only in the Metal backend.

## Retiring the RSX path

Steps R0 to R2 can start now. The rest waits for the SPU jobs.

| Step | Becomes native | Needs | Can be removed afterwards |
|---|---|---|---|
| R0 | Pass-through trait on the Mac | Nothing | Nothing |
| R1 | Neutral pipeline list, asynchronous builds behind `pipeline_ready` | R0 | Metal-only list format |
| R2 | Native draw queue, tested with one synthetic draw | R0 | Nothing |
| R3 | Geometry draws of 84AB28AB, then F65B77DD | R2 and Step 3C in [wave3_spurs_jobs.md](wave3_spurs_jobs.md) | Their holes, rings and labels |
| R4 | State and draw lists of 52340253, FD5B897D, 9811847F | R3 | "CB Async Alloc (SPU%i)" threads, command block requests |
| R5 | PPU passes, one command buffer at a time: Utils, ZNormal PrePass, Light Pre-Pass, Opaque, Default | R4 | libgcm writers without callers |
| R6 | Present and frame end | R5 | FIFO walker, labels, flip markers, register file, drain at 0x004475DC once no chain is left |

### R2: how a native draw keeps its place

A native draw cannot call the backend when its job runs. The GPU stream is behind the job, and other draws are still queued before it.

1. The producer stores a `DrawPacket` with owned data in a per-frame queue and gets an index.
2. It fills the hole with one private driver word and that index, then skips to the end of the hole. The 8-byte publish rule stays the same.
3. The FIFO walker meets the word and calls the Rust hook with the index. Flip markers already travel this way, as private words with the prefix 0xFEAD.
4. The engine first applies its current register state and target bindings, then the packet replaces geometry and constants. Surfaces and textures still come from the engine's caches.
5. The packet's memory is free after the backend returns from `draw`. No ring and no label is involved.

Choose a prefix that the walker does not use yet and that the game never writes. Test that with a counter over a full play session before R3.

### Gates for R3 to R6

1. Compare one frame at a time: old path and new path, same input, the final image and the order of draws. Compare draw count, index count and pipeline per draw first. Pixels second.
2. Repeat the graphics checks at 70:6 and 300:1 for black frames and broken geometry.
3. Test 30, 60, 120 and uncapped. Count lost flips. The number must be zero.
4. Delay the last job of a list on purpose. No frame may use a count from the previous one.
5. Remove a path only after its call counter stayed at zero for a complete level.

## Platform code in port/

The port has about 5,800 hand-written lines. The game code, the runtime, the engine and the Rust core are already shared. The work is to pull small Apple leaves out of files that are mostly portable.

| File, lines | Apple part | Portable part | Goes to |
|---|---|---|---|
| `main.cpp`, 602 | Thread priority, CFRunLoop, AppKit start, `port_app_setup` | Guest memory, module load, FIFO thread | Stays. Setup moves behind `Paths` |
| `app_setup.mm`, 122 | Folder dialog, menu, Library paths, bundle resources, sleep prevention, link to PS3_GAME | PARAM.SFO check for BLUS30499, log rotation, environment defaults | Rust, plus `Paths` |
| `input_map.mm`, 2,551 | Key and button state, key names, pointer capture, event monitors, Controls window, JSON through NSJSONSerialization | `InputMapper` (its header is plain C++), camera and action hooks for the guest | `Input`, `Overlay`. The mapper and the hooks become shared files |
| `picture_menu.mm`, 69 | NSMenu, NSUserDefaults key `PortFrameRate` | Four frame rates, Smooth Motion | `Overlay`, settings file |
| `button_art.mm`, 355 | CoreGraphics and CoreText drawing | Texture hash and lookup for seven textures | Shared. Drawing with a small rasterizer and one bundled free font |
| `cheats.mm`, 450 | Menu, number key polling, NSSound, `CFAbsoluteTimeGetCurrent` | All guest hooks | Shared, plus `Overlay` and `Input` |
| `frame_rate.cpp`, 294 | Mach clock, thread statistics, Metal variables | The frame gate | Stays, with `steady_clock` and the backend's `stats` |
| `rust_hooks.cpp`, 783 | One-argument `pthread_setname_np` | Everything else | Stays |
| `guest_arena.h`, 58 | None, but POSIX only | Linux uses it | Windows already has its own branch in `main.cpp` |

`port_modules.cpp` uses `usleep`. `gamelogic_table.cpp`, `port_extension.cpp` and `audio_mixer_register.c` need no change. `make_app.sh` stays macOS only.

### Traits

The code below compiles. `NativeWindow`, `Event` and `MenuItem` are plain data.

```rust
use std::path::PathBuf;

/// Runs on the main thread. The guest runs on its own thread on every system.
pub trait Window {
    fn native_handle(&self) -> NativeWindow;
    fn drawable_size(&self) -> (u32, u32);
    fn refresh_hz(&self) -> Option<f32>;
    fn set_fullscreen(&mut self, on: bool);
    /// Returns false when the user asked to quit.
    fn pump(&mut self, events: &mut dyn FnMut(Event)) -> bool;
}

/// Polled by the pad path. Key codes are USB HID usages on every system.
pub trait Input: Send + Sync {
    fn key_down(&self, usage: u16) -> bool;
    fn button_down(&self, button: u8) -> bool;
    fn take_mouse_delta(&self) -> (f32, f32);
    fn set_pointer_captured(&self, on: bool);
    /// The name on the user's own keyboard layout, for key art and settings.
    fn key_name(&self, usage: u16) -> String;
}

/// One 256-frame block of 8 x f32 at 48 kHz. Never fails toward the game.
pub trait AudioOut: Send {
    fn submit(&mut self, block: &[f32; 256 * 8]);
    fn queued_frames(&self) -> u32;
}

pub trait Paths {
    fn game_dir(&self) -> Option<PathBuf>;
    fn pick_game_dir(&self) -> Option<PathBuf>;
    fn resources(&self) -> PathBuf;
    fn saves(&self) -> PathBuf;
    fn cache(&self) -> PathBuf;
    fn logs(&self) -> PathBuf;
}

pub trait Overlay {
    /// Replaces the whole list. Called when a value changes.
    fn set_items(&mut self, items: &[MenuItem]);
    fn open_controls(&mut self);
    fn play_cue(&mut self, on: bool);
}
```

| Trait | macOS | Linux and Windows |
|---|---|---|
| `Window` | The Metal backend's window | SDL2. The Vulkan backend must accept this window instead of opening its own |
| `Input` | Today's CGEventSource code | SDL2 scancodes, relative mouse mode, `SDL_GetKeyFromScancode` for names |
| `AudioOut` | Upstream's cellAudio device | The same through SDL2 off Windows. Later one Rust backend |
| `Paths` | `~/Library/...`, app bundle | XDG folders, `%APPDATA%` and `%LOCALAPPDATA%`. First start: a path argument, then a folder dialog |
| `Overlay` | NSMenu and the existing window | First version: settings file plus hot keys. Then an overlay drawn over the frame |

Write the settings, the mapper and the menu contents once in shared code. A platform file only answers the calls above. **Target: less than 5% of the port's own code differs per system.** That is a goal, not a measurement.

The traits sit in Rust. The Apple files implement them through a C table of function pointers, so no Objective-C++ appears outside the Apple files, and nothing on Linux or Windows needs an Objective-C compiler.

### Details that cost time if missed

1. **Threads.** On macOS the guest runs on its own thread with a 256 MB stack and the main thread handles events. On Linux `run_guest` calls the game on the main thread. Use the macOS shape everywhere: Windows needs the events on the thread that made the window.
2. **Key codes.** `controls.json` holds macOS virtual key codes. Add a version field, convert once to USB HID usages, keep the old file as a backup. SDL2 scancodes follow the same USB numbering for normal keys.
3. **Escape.** The Vulkan window treats Escape as quit. The game's keyboard mapping needs it. Turn that off.
4. **Mouse.** Hand the relative motion to the camera hook once per frame. The rule from [wave2_camera_input.md](wave2_camera_input.md) stays: one delta must not be applied by two subclasses.
5. **Game folder.** macOS makes a link to PS3_GAME. Links need extra rights on Windows. Store the path in a setting instead.
6. **Case-sensitive files.** The game asks for paths in its own spelling. Linux compares case, a default Mac disk does not. Test a complete level load for missing files.

### Audio

The game uses seven cellAudio imports and no notify queue. [wave3_audio.md](wave3_audio.md) has the contract and the backend tests B1 to B11.

| Import | Stub |
|---|---|
| cellAudioInit, cellAudioQuit | 0x005ACFD8, 0x005AD078 |
| cellAudioPortOpen, cellAudioPortClose | 0x005AD098, 0x005ACFF8 |
| cellAudioPortStart, cellAudioPortStop | 0x005AD058, 0x005AD018 |
| cellAudioGetPortConfig | 0x005AD038 |

Upstream already plays through SDL2 on Linux and has its own Windows path, so **audio does not block the first Linux build.** When the imports move to Rust, `AudioOut` receives one block of 256 frames with 8 channels at 48 kHz. The read index must advance 187.5 times per second even without a sound device. Otherwise the mixer thread never ends.

## Vulkan or wgpu

**Use Vulkan directly.** It exists, it speaks our interface, and its CI already draws on a software GPU.

| Need | Vulkan backend today | `wgpu` 31.0.1 |
|---|---|---|
| Work until the first picture | Small fixes and switches | A complete backend for the engine's 41 callbacks |
| HLSL input | glslang to SPIR-V, present | No HLSL input. SPIR-V through `naga` or `PASSTHROUGH_SHADERS`, which is an unsafe, optional feature |
| Depth bounds test | Yes, where the GPU has it | **No feature and no call for it.** Must be emulated, as on Metal |
| Depth clamp | Yes, optional feature | `DEPTH_CLIP_CONTROL`, optional |
| BC textures | Yes, optional feature | `TEXTURE_COMPRESSION_BC`, optional |
| Pipeline cache on disk | Not used yet, the API has it | `PIPELINE_CACHE`, Vulkan only |
| Asynchronous pipeline builds | To write, same design as on Metal | To write as well, one layer higher |
| Depth read as colour, aliasing | Copies between images and buffers, full control | More restricted copies, more passes |
| Safety and one code base | Manual synchronisation, C | Better: checked API, one Rust code base |

`wgpu` pays off only if the game's renderer is native Rust (after R5) and a single code base for all systems matters more than control. The trait keeps that door open. A `wgpu` backend can then be added without touching the engine.

MoltenVK is no shortcut for testing on the Mac: CMake stops with an error when the Vulkan backend is enabled on Apple.

### Switches to set in `main.cpp` when Vulkan is compiled in

| Variable | Value | Without it |
|---|---|---|
| `PS3RECOMP_VK_WINDOW` | 1 | No window |
| `PS3RECOMP_VK_GUEST_PROGRAMS` | 1 | The engine is not the default path |
| `VK_DRAW_BATCH` | 1 | One submit and one wait per draw |
| `PS3RECOMP_VK_DIRECT_PRESENT` | 1 | Every frame is read back to the CPU |
| `PS3RECOMP_SPIRV_CACHE` | An existing folder in the cache path | Shaders are translated at every start |

`PS3RECOMP_RSX_PRESENT_THREAD=1` helps on Linux only. The present thread is a stub on Windows.

### Work on the Vulkan backend, by effect on play

| Order | Work | Why |
|---|---|---|
| 1 | Pipeline list, asynchronous builds, `VkPipelineCache` | Pipelines are built at the first draw, on the FIFO thread, with no cache. 6,758 pipelines are known, so every new effect stops the picture |
| 2 | One render pass for consecutive draws with the same targets | Today every draw has its own pass and a full barrier. The 95th percentile is 1,382 draws |
| 3 | `depth_as_color`, `depth_pair_as_color`, `depth_snapshot_into` | The fallback waits for the GPU and copies through guest memory |
| 4 | Present mode as a setting | FIFO is fixed. Uncapped, and 120 on a slower display, cannot work |
| 5 | `clear_*_rect`, 3D textures, vertex textures | Correct picture. Check with a counter whether the game uses them |

**Pipeline list format.** The Metal list (`RPC1`) stores Metal shader text, colour format, blend state and vertex layout. Vulkan also needs topology, cull, depth and stencil state, and SPIR-V. Write a new version with neutral records:

1. Program record: stage, hash of the HLSL text, HLSL text.
2. Pipeline record: both hashes, the complete `rsx_be_render_state`, vertex layout, stride, target format and count, topology.
3. Host caches (Metal text, SPIR-V, `VkPipelineCache`) are separate files. They can be deleted at any time and are tied to the driver.
4. The Mac writes the new records next to the old list for a while. One normal play session on the Mac then gives Linux and Windows a warm list.

Both files are made from the game's shaders. They stay local, like `shaders.bin`.

## What stops a Linux or Windows build today

**Measured:** every C and C++ file under `libs/` and `runtime/` went through zig 0.17.1 for `x86_64-linux-gnu` and `x86_64-windows-gnu`. Left out: tests, the ARM64 fiber file and the two shader translators, which need glslang. For Windows also `runtime/host` and `spu_dispatch_mt.c`. Nothing was linked or started.

| Files | Linux | Windows, MinGW headers |
|---|---|---|
| Runtime and libraries, 153 | 151 compile | 149 compile |
| The same files in plain upstream, 152 | All compile | 151 compile |
| `runtime/ppu`, 4 | All compile | All compile |
| Port sources, 7 | 5 compile, `frame_rate.cpp` and `rust_hooks.cpp` fail | 4 compile, `main.cpp` fails too |
| One recompiled PPU unit, one recompiled SPU job | Compile | Compile |
| Rust core, `cargo check` | Passes | Passes, MSVC target |

After fixes 1, 2, 3 and 5 below were made in a scratch copy, every one of these files compiled for Linux.

### The eight fixes for Linux

| # | File | Problem | Fix |
|---|---|---|---|
| 1 | `cellSpurs.c` lines 3485 and 3520, our patch | `pthread/qos.h` and the priority call are Apple only | Guard both with `__APPLE__` |
| 2 | `runtime/spu/port_trace.c`, our patch | Mach clock and Apple thread ID | `clock_gettime` and `gettid`, or leave the file out |
| 3 | `frame_rate.cpp` | Mach headers, clock, thread statistics | `std::chrono::steady_clock`. Statistics only on Apple |
| 4 | `frame_rate.cpp` | Uses five variables that only the Metal files define: `g_rsx_metal_display_sync`, `g_rsx_frame_gen_want`, `g_rsx_stat_gpu_wait_ns`, `g_rsx_stat_gpu_exec_ns`, `g_rsx_stat_commits` | Define them in a neutral file, or guard the uses |
| 5 | `frame_rate.cpp` line 168, `rust_hooks.cpp` line 320 | One-argument `pthread_setname_np` | One helper `port_thread_name` |
| 6 | `port_modules.cpp` line 164 | `g_pad_keys_wasd` exists only in the Apple keyboard code | Guard the line |
| 7 | `main.cpp` | No Vulkan switches | Set the table above |
| 8 | `main.cpp` | `<chrono>` and `<string>` are included only for Apple. It compiled here because another header brings them in | Include them always |

A symbol comparison over all Linux objects found nothing else missing, apart from game code, the Rust library, the shader translator and an optional audio decoder. SDL2, Vulkan, pthread and C++ library names were left out of that comparison.

### Additional fixes for Windows

| File | Problem |
|---|---|
| `cellSpurs.c` line 2874 and the parallel job lists, our patch | pthread mutexes without a Windows branch. The parallel lists are excluded on Windows and need a port, or drawing jobs run one after another |
| `cellGcmSys.c`, our patch | The FIFO watch is excluded on Windows. `timespec_get` failed here, probably only because of the MinGW headers |
| `rsx_present_thread.h`, **upstream** | The Windows stub lacks `rsx_present_thread_now`, which the Vulkan backend calls. Upstream's Vulkan backend therefore does not compile for Windows |
| `main.cpp` | `setenv` |
| `main.cpp`, `frame_rate.cpp`, `port_modules.cpp`, `rust_hooks.cpp` | `unistd.h` and `usleep`. MinGW has them, Microsoft's headers do not |

### A speed risk on Intel and AMD

`SPU_FLOAT_RZ` works only on ARM64. On x86 the setting has no effect, and SPU code always takes the slower exact form. In a heavy scene of another game the fast mode gave 26.4 instead of 23.3 frames per second on the Mac. The same idea exists on x86: set MXCSR to round toward zero with flush-to-zero and denormals-are-zero, on entry to SPU code, and restore it on exit. Reuse `test_spu_float_rz_mode.c` as the check. The Rust versions of the hot jobs avoid the problem for their part.

## Order of work

macOS stays playable after every step. **The Mac gate** after each step: a clean build, one level at 30 and one uncapped, and the graphics checks at 70:6 and 300:1. Every step is its own change and can be undone alone.

| Step | Work | Done when |
|---|---|---|
| 1 | The eight Linux fixes, plus the Windows fixes that are only guards | Mac gate. Both cross-compile checks pass |
| 2 | Linux CI: build runtime, port and Rust with a synthetic program | CI links and starts without game files |
| 3 | First Linux picture, on a private machine with the real game: SDL2 pad, SDL2 audio, path argument | Title screen, then a level with sound |
| 4 | R0 on the Mac, in parallel to 2 and 3 | Byte-equal frames with and without the pass-through |
| 5 | Neutral pipeline list, written on the Mac, read by Vulkan. Asynchronous builds and `VkPipelineCache` | Second start on Linux without visible stops |
| 6 | Vulkan: grouped render passes, shadow copies, present mode | Same scenes as on the Mac, four frame rates |
| 7 | Split the port files: `Paths`, `Input`, `Overlay`, then `Window` | Mac gate after every file. Keyboard and mouse on Linux |
| 8 | Windows CI with clang-cl and Vulkan | CI links and starts without game files |
| 9 | First Windows picture on a private machine, then parallel job lists | Same checks as step 6 |

Steps R1 to R6 continue on the Mac at the pace of the SPU jobs. Each reaches the other systems without extra work, because all three run the same Rust code.

### CI without game files

1. Public CI builds the runtime, the port and the Rust core against a small synthetic program. Upstream has one for its boot test.
2. Linux draws with lavapipe, the software Vulkan driver. Upstream's `linux-vulkan.yml` shows the packages, the validation layer and two draw tests.
3. The recompiled game is linked only on a private machine. Pipeline lists, captures and logs with game data stay there.
4. Rust differential tests need the original code. They stay private as well. Unit tests on made-up data can be public.
5. Add the cross-compile check of this document as a fast first job. It took 34 seconds for both systems on the Mac, and it catches Apple-only code before it lands.

## Tests

| Test | Expected |
|---|---|
| Pass-through on and off, saved frames | Identical bytes |
| Each `Caps` flag switched off once | The engine takes its fallback, no draw is lost |
| `color_snapshot` returns `None` | Exactly that draw is dropped, nothing else |
| `DepthSnapshot` returns the same handle twice | No double release |
| Every texture handle at shutdown | Released once |
| 1,389 draws in one frame | One submit per batch, no wait inside a batch |
| Pipeline not ready | A blended effect may be missing for a moment. A solid object never is |
| Window resized and minimised | No lost flip, game keeps its pace |
| No sound device, no display, no pad | The game still starts |
| `controls.json` from the Mac | Same bindings on Linux and Windows |

## Evidence

### Measured here

- Compile checks and symbol comparison as described above, on copies in a scratch folder.
- Both Rust blocks, compiled with rustc 1.100.0 together with stand-ins for the types that are not shown. A dummy backend runs as `Box<dyn RenderBackend>`.
- Callback differences: a script compared the 41 names with both backend tables.
- Pipeline and draw counts: read from the local pipeline lists and saved frame logs. Only counts are given here.
- The patch applies to e85647a and equals `run/phase2/ps3recomp`.

`wgpu` facts come from its documentation for version 31.0.1 (`Features` and `RenderPass`), read on 2026-12-25. No `wgpu` code was tried.

### Not covered

- **Nothing was linked or run on Linux or Windows.** The game has never been seen on Vulkan. A compiled file says nothing about the picture.
- clang-cl and Microsoft's headers. MinGW was used as a stand-in.
- GCC and libstdc++. The Linux check used clang and libc++.
- Speed of the Vulkan backend with this game, and of the x86 SPU code.
- Whether the game uses 3D textures, vertex textures or clears of a part of a target.
- Linux on ARM, Steam Deck, Wayland details, packaging and signing.

### Inferred

- The order of the Vulkan work. It follows from the code and the counts, not from a profile.
- That the pass-through costs nothing noticeable at about 1,400 draws per frame.
- The private driver word for native draws. The mechanism exists for flips. Its use for draws is a design.
- The game's own renderer functions marked (i), and the order of the command buffers in R5.

### Corrections to other documents

| Document | Says | Correct |
|---|---|---|
| Task brief | 6,600+ pipelines | 6,758 in the lists on this machine. The shipped list has 4,949 |
| Task brief | The trait gives the immediate cross-platform unlock | The C interface already does. The trait gives the later path to native drawing |
| [symbols_eboot.toml](symbols_eboot.toml), findings.audio, loop | The mixer sleeps 1000 µs | Only if SignalSPU returns 0. See [wave3_audio.md](wave3_audio.md). Not changed here |
