# BLUS30499 · Phase 2

**Waves 1 and 2 are done. In Wave 3 the graphics path is left.** 243 functions and all 17 real SPU jobs run in Rust in the game. Start with the status table, then open the spec of your target. For Linux and Windows, the next open step is Step 3 in [wave3_renderer_crossplatform.md](wave3_renderer_crossplatform.md#order-of-work): the first picture on a private machine.

| Wave | Spec | State on 2026-12-26 |
|---|---|---|
| 1 · Call boundary | This file | Done, 6 of 6 |
| 2 · Health | [wave2_health_manager.md](wave2_health_manager.md) | Done |
| 2 · Camera and input | [wave2_camera_input.md](wave2_camera_input.md) | Done |
| 2 · Progression | [wave2_progression.md](wave2_progression.md) | Done |
| 2 · Streaming | [wave2_streaming.md](wave2_streaming.md) | Done |
| 2 · Combat and messaging | [wave2_combat_messaging.md](wave2_combat_messaging.md) | Done |
| 3 · Audio | [wave3_audio.md](wave3_audio.md) | Steps 3A and 3B done |
| 3 · SPU jobs, first seven | [wave3_spurs_jobs.md](wave3_spurs_jobs.md) | Done and wired into the game: 84AB28AB, F65B77DD, 2FED1CAA, 491C48D0, 8BA47F48, 1744C81F, 659A236B |
| 3 · SPU jobs, the rest | [wave3_spurs_remaining.md](wave3_spurs_remaining.md) | Done and wired into the game: 106D6DD6, 52340253, 16900ED7, 989F9A66, 9811847F |
| 3 · SPU jobs, last five | [wave3_spurs_final5.md](wave3_spurs_final5.md) | Done and wired into the game: FD5B897D, 4928F3BB, BE9F0B01, 9FDE3AD8, 1ED5B24D |
| 3 · Graphics | [wave3_renderer_crossplatform.md](wave3_renderer_crossplatform.md) | The `RenderBackend` trait and its pass-through exist. No native drawing yet |
| Phase 3 · Linux and Windows | [wave3_renderer_crossplatform.md](wave3_renderer_crossplatform.md) | Steps 1 and 2 done: `shattered_platform`, the portability fixes, `synthetic_boot` and the CI workflow. **The game has not run on either system** |

"Done" means that the Rust code is in place and matched the recompiled code in the offline tests. It does not mean that every path was played. Commits e411701 and 322cab9 hold Wave 2 up to camera and input, and 84AB28AB. Everything after that is in the working tree and not committed.

| Document | Use it for |
|---|---|
| [symbols.toml](symbols.toml) | Entries the port and the Rust rewrite rely on, with evidence. |
| [symbols_gamelogic.toml](symbols_gamelogic.toml) | Full GameLogic.sprx catalog: classes, vtables, messages, layouts. |
| [symbols_eboot.toml](symbols_eboot.toml) | EBOOT catalog: engine managers, API slots, imports, libraries. |
| [wave2_health_manager.md](wave2_health_manager.md) | Spec: health, damage entry, God Mode contract. |
| [wave2_camera_input.md](wave2_camera_input.md) | Spec: camera classes, input managers, contract with the mouse code. |
| [wave2_progression.md](wave2_progression.md) | Spec: Web of Destiny, upgrades, costumes, gallery. |
| [wave2_streaming.md](wave2_streaming.md) | Spec: levels, zones, checkpoints, restart. |
| [wave2_combat_messaging.md](wave2_combat_messaging.md) | Spec: message routing, hits, combos, level statistics, sand enemies, Scorpion. |
| [wave3_audio.md](wave3_audio.md) | Spec: MultiStream, AudioMgr, the seven cellAudio imports. |
| [wave3_spurs_jobs.md](wave3_spurs_jobs.md) | Job catalog with ranking, spec for job_84AB28ABEF1E4A21. |
| [wave3_spurs_remaining.md](wave3_spurs_remaining.md) | Specs for inflate, the RSX command builders, particles and trails. Layouts for the other jobs. |
| [wave3_spurs_final5.md](wave3_spurs_final5.md) | Specs for the last five: more RSX draws, trail movement, pose blending, animation clips, collision. |
| [wave3_renderer_crossplatform.md](wave3_renderer_crossplatform.md) | RSX boundary, `RenderBackend` trait, platform layer, Vulkan, order for Linux and Windows. |

## Ownership and boundaries

| Owner | Keep intact during migration |
|---|---|
| EBOOT | Boot, timebase and frame gate, input buffers, tokens, packages, job submission and audio imports. The app measures elapsed time. Preserve that behavior at all four frame settings. |
| GameLogic.sprx | Entities, messages, cameras, combat, skills and level state. Each load resets the image and relinks descriptors. Resolve pointers again after reload. Use r2 = 0x30A8C7B0 for direct module calls. |
| SPURS | Jobs operate on local storage with DMA, completion signals and queue ownership. A job identifier is independent of PPU addresses. |
| ps3recomp and host port | Guest VM, context, OPD dispatch, system calls, thread scheduling, graphics and device backends. Keep platform menus, input adapters, cheat hooks and existing race fixes outside Rust gameplay logic. |

Use the catalog's sources table to resolve evidence. G010 means unit 010. A verified label describes observed behavior, without claiming the original source name. Site records are internal addresses or data. Never register them as entries.

### Settled questions

- **Deadzone.** 0x002ACB1C is an empty function and 0x002ACB20 to 0x002ACB47 is a float constant pool. The real function is InputMgr_ConvertPadData at 0x002ACB48. Call chain: EngineMgr_RunLoop 0x00475E98 → InputMgr_Update 0x002AD2C8 → 0x002ACB48. Never dispatch 0x002ACB20.
- **Audio.** The mixer is Sony MultiStream, movies use CRI, and there is no FMOD. AudioMgr at 0x0075D260 owns the only cellAudio port, through 0x00090380 (init), 0x00090010 (mixer thread) and 0x00090194 (shutdown).
- **Message IDs.** Large IDs are CRC-32 of the CamelCase name, continued from state 0x320C0996. This renamed StartLevel to StartGame and EnterRoof to ZoneEntered.
- **Health state.** The 22 words the port traces at 0x30A95F70 are HealthManager's own global state, size 0x94.
- **Zone records.** They start at +0x1C of the level manager. 20 records of 0x9C bytes end at the count at +0xC4C.

## Wave 1 · Call boundary, done

All six entries run in Rust by default. `rust/cmake/ReplaceLifted.cmake` renames the recompiled definition, so direct calls, indirect calls and the function table all reach the replacement. Set `PORT_RUST=0` for the original and `PORT_RUST=check` to compare on live calls. `rust/differential/tests/wave1.rs` compares registers and memory offline.

All intervals below are half-open byte offsets from incoming r3 unless absolute. All multibyte values are big-endian.

| Guest entry | Inputs and outputs | Reads and writes | Reached by |
|---|---|---|---|
| 0x3054AE14 capped add | r3 pool, r4 low u32 amount → r3 zero-extended excess, CR7 unsigned comparison | R [4,8), [0xC,0x10), W [0xC,0x10) | Direct, returning to 0x3054B864, 0x3054C8C8 and 0x3054E534 |
| 0x30861958 scalar getter | r3 object → f1 widened f32 | R [0x70,0x74), no W | Vtable slot, HUDTransitionScreen +0x30 |
| 0x3075D284 flag getter | r3 object → r3 = bit 1 of u16 | R [4,6), no W | Direct, twice from CutsceneManagerSM2010_V24 0x3084BE94 |
| 0x3084EFC0 word increment | r3 object unchanged, r9 scratch holds widened sum | R/W [0x350,0x354) | No static caller found besides its own OPD. Non-atomic, never replay on a live object |
| 0x3087A820 scalar transfer | r3 object unchanged, f0 scratch | R [0x1D8,0x1DC), W [0x90,0x94) | Vtable slot, CameraAerialAttack +0x28 |
| EBOOT 0x0024C718 vblank | r3 ends zero, r4 counter EA, r5 incremented low word, CR0 and reservation affected | Atomic R/W absolute [0x7071E4,0x7071E8) | Vblank handler. Never double-increment live |

The addresses 0x3054B844, 0x3054C528 and 0x3054DBE4 in older notes are the entries of the capped add's callers, not call sites. 0x3054B844 is an unused wrapper.

Rules that carry over to Wave 2:

1. Replace at build time through the rename. Do not use ppu_register_function for a replacement. The cheats use it for their own hooks, and it only covers indirect arrivals.
2. Compare full registers and all touched memory, stack included. Fail on any extra write.
3. In a live check, run the original once on the game and Rust on a copy. Never run messages, saves, DMA or audio twice.
4. Count hits per caller. A run with zero hits proves nothing.
5. Keep the recompiled path selectable at run time.

## Wave 2 · Replace stateful systems in dependency order

All six are done.

1. **HealthManager.** Fully specified in [wave2_health_manager.md](wave2_health_manager.md).
   - Step 2A: four new HealthBar methods plus the finished 0x3054AE14. Pure arithmetic and one read-only guard.
   - Step 2B: eight stateful functions that call engine APIs. Rust calls guest functions through `ShatteredCallOps`, which now exists.
   - God Mode and the fatal-fall amount 0xFFFFFFFF must keep working unchanged.
2. **Message routing and identity.** Spec: [wave2_combat_messaging.md](wave2_combat_messaging.md#message-routing). Resolve MessageApi slots +0 and +0x28 through OPDs on every call. Send uses r3 recipient, r4 zero, r5 ID, r6 payload. Slot +0x28 also takes r7 bytes and r8 zero. Receivers use r3 self, r4 ID, r5 payload. Key by receiver and ID, because class-local IDs such as 0x3EF mean different things per class. Preserve nested send order and payload mutations. HeroIdentity covers the handle cell only.
3. **Damage and controllers.** Spec: [wave2_combat_messaging.md](wave2_combat_messaging.md). Start with its Step 2A. Compare civilian attacker attribution, wet and dry enemies, and all three Scorpion rounds including the egg. Scorpion config fields each require two pointer reads before the final offset. Keep cheat policy separate.
4. **Input and cameras.** Spec: [wave2_camera_input.md](wave2_camera_input.md). Replay 0xE through base and derived receivers once per frame. Compare current and previous arrays, locks, active masks and pressed edges. Apply mouse deltas once across subclass calls. The first-person clamps belong to CameraFocus 0x3088C6EC and its subclasses FreefallCameraFocus 0x30373098 and CameraPreStealthTakedown 0x3065A778. Check wrap, invert options, scripted locks, combat cooldowns, crawl limits and those clamps at 30, 60, 120 and uncapped.
5. **Progression.** Spec: [wave2_progression.md](wave2_progression.md). UnlockUpgrade 0x308F56A4 takes r3 = ID and r4 = owned, not a quiet flag. Quiet is bit 2 of ChallengeChange.flags. Replay 180 challenge rows ending at +0x3570. Verify duplicate completion, timed versus counter rows, both save records, reward totals and untouched costume bits. Use disposable save fixtures.
6. **Streaming.** Spec: [wave2_streaming.md](wave2_streaming.md). Preserve front-screen package selection, requested start zone and the second checkpoint lookup. Bound the 20 zone records and the 10 actions in each before reading. Test new save, resume, death and roof entry (ZoneEntered) before fight start. Preserve the cached-package opener guard until size and inflate state are published together.

## Wave 3 · Retire runtime dependencies

1. **Audio.** Done. Spec: [wave3_audio.md](wave3_audio.md). For other systems only the seven cellAudio imports have to move. The port is opened with 8 channels and 8 blocks. The mixer thread signals the SPU, runs callbacks, and stops the port itself. Its normal pace comes from the 800 µs poll of the read index inside SignalSPU. The 1000 µs sleep happens only when SignalSPU returns 0. Shutdown sets the stop flag, joins the thread, closes MultiStream, frees its memory, then closes the port and quits. The SPU image at 0x00650100 is a MultiStream DSP plugin, so the port name fmod_dsp is a misnomer. Compare deterministic mixer output and underruns offline.
2. **SPU jobs.** Catalog: [wave3_spurs_jobs.md](wave3_spurs_jobs.md). Specs: [wave3_spurs_remaining.md](wave3_spurs_remaining.md) and [wave3_spurs_final5.md](wave3_spurs_final5.md). The port has 19 job images. 17 are real, 2 are zero images (08AD9F6F, EF8AAD0D) and need no port.
   - Done: 84AB28AB (81.2% of the sampled job code), F65B77DD (3.4%), 2FED1CAA (8.4%), 491C48D0, 8BA47F48, 1744C81F, 659A236B, 106D6DD6 (loading time), 52340253 (5.1%), 16900ED7 with 989F9A66 (2.0% together), 9811847F, FD5B897D, 4928F3BB, BE9F0B01, 9FDE3AD8 and 1ED5B24D. That is every real job.
   - Live wiring: see [SPU jobs in the game](#spu-jobs-in-the-game).
   - The lifted programs stay in the build. They run when Rust refuses a job. 1ED5B24D refuses unknown shapes, a hull that is not the last shape, an unsound hull, and the places where the original leaves a normal unset or where the game was never seen to go. It decides that before it writes anything or reads the ring.
   - Compare DMA ranges, output bytes, rounding, completion order and fences before replacing one job at a time. Jobs with an output ring or a PPU handshake cannot run twice on live memory. Compare them on a copy.
3. **Graphics.** Spec: [wave3_renderer_crossplatform.md](wave3_renderer_crossplatform.md). The engine's C backend interface is the platform cut, and Vulkan is the second backend. The RSX path itself goes last, after the drawing jobs. Keep the queue drain before resetting +0x34 at the urgent-command return site 0x004475DC. Stress delayed final workers and package reads. Replace command production only after matching resource lifetimes, draw order and flip timing. Repeat the 70:6 and 300:1 graphics checks for black frames and geometry corruption. Remove an emulation path only after its callers disappear.

## The Rust workspace

`Cargo.toml` in the root has four members, with one `Cargo.lock` and no crate from outside:

| Crate | Contents |
|---|---|
| `shattered_core` | The 243 functions, the audio backend. Depends on `shattered_spurs` |
| `shattered_spurs` | The 17 real SPU jobs |
| `shattered_platform` | Window, input, audio and files for Linux and Windows. Not linked into the game yet |
| `differential` | Tests against the recompiled functions. Never linked into the game |

The game links one Rust library, `libshattered_core.a`. It has the entry points of the jobs too. `cargo test --workspace` runs everything. The tests that need recompiled code leave themselves out if there is none.

Release builds abort on a panic. Test builds always unwind, so the tests of `catch_unwind` in `shattered_platform` still mean something, but a release library does not contain a panic.

## SPU jobs in the game

1. `spu_workload_dispatch_job` finds the lifted program of a job by its hash. Before it runs that, it asks the function that the port gave to `ps3_spurs_set_rust_dispatch` (`runtime/spu/spurs_rust_hook.h`). Without one nothing changes, and the runtime links to nothing of the port.
2. `spurs_dispatch` in `port/rust_hooks.cpp` calls `shattered_spurs_try_run`. If that changed nothing outside, the lifted program runs instead and a fallback is counted. If the job ended halfway (result 100 or more), it is logged and not run again.
3. Transfers, GETLLAR, PUTLLC and mailboxes go through `spu_wrch` and `spu_rdch`, like those of a lifted job. So both kinds take the same lock, break each other's reservations, and can run at once. `test_spurs_rust_hook.c` checks that.
4. The guard of 659A236B needs no callback of its own. It is counted down with the two line functions at the job's SPURS address, and `cellSpurs.c` reads the count under the same lock.

| Variable | Effect |
|---|---|
| `PORT_RUST_SPURS=1` | Default. All 17 on ARM64. Elsewhere 10, because the others are not clearly faster than lifted without NEON |
| `PORT_RUST_SPURS=0` | Lifted jobs only |
| `PORT_RUST_SPURS=all` | All 17 on any CPU |
| `PORT_RUST_SPURS=only:8BA47F48,84AB28AB` | Just these |
| `PORT_RUST_SPURS_LOG=1` | Prints the counts every 10 s, not only at the end |

Measured on 2026-12-26 on an M5 with the first 12 jobs, the same binary with 0 and 1, no window, the picture idle in the same view:

| Zone | Rate | Lifted, fps | Rust, fps |
|---|---|---|---|
| 720:1 Tent | Uncapped | 39.6, 41.1 | 61.0, 60.9 |
| 720:1 Tent | 60 | 43.9, 45.0 | 59.2, 58.5 |
| 90:13 | Uncapped | 136, 136 | 153, 153 |
| 600:3 | Uncapped | 23.5, 23.4 | 40.1, 39.9 |
| 500:2 | Uncapped | 61.0 | 95.9 |

A level loads in 2.4 to 2.6 s, before 3.7 to 4.5 s (from the start of the level to its zone being entered). The first 12 jobs ran in the game without an error. The only fallbacks were 91 of 2FED1CAA in zone 30:7, with result 3 (`BAD_MESH`). The scenes were short. A full playthrough with them is still open.

All 17 jobs ran on 2026-12-26 in 90:9, 50:0, 70:9, 500:2, 600:3 and 720:1, about 55 s of play each. No job ended halfway. The only fallbacks were 227 of 2FED1CAA in one run of 90:9, again with result 3. 1ED5B24D never needed its fallback. Offline, `tests/real.rs` compares 450 recorded jobs of each of the last five kinds. The recordings hold game data, so they are not in the repository.

## Phase 3 · Linux and Windows

- `patches/ps3recomp.patch` applies to upstream e85647a33ce5f9391788f0e3f52ab395a7fe6a89. With it, all 163 C and C++ files of the runtime compile for Linux x64 and 162 for Windows x64. The missing one is the ARM64 fiber switch. That is compiling only, nothing was linked for them.
- `port/check_cross_compile.sh` repeats this check, adds the port's own files, and checks the Rust crates.
- `port/synthetic_boot.cpp` starts the shared parts of the port without a game file. `.github/workflows/ci.yml` builds and runs it. The workflow is written but has not run on GitHub yet.
- Threads give way through `ps3_host_yield()` in `include/ps3emu/host_yield.h`. Do not call `sched_yield()` in the runtime: on macOS one call can cost 10 ms.

## Tracking

The repository ignores everything by default. These documentation files are allowed. The CI workflow, the port, the patch and the Rust sources have their own lines in `.gitignore`. Keep analysis, generated sources, game assets and captures local.

```gitignore
!docs/
!docs/symbols.toml
!docs/symbols_eboot.toml
!docs/symbols_gamelogic.toml
!docs/subsystems.md
!docs/wave2_health_manager.md
!docs/wave2_camera_input.md
!docs/wave2_progression.md
!docs/wave2_streaming.md
!docs/wave2_combat_messaging.md
!docs/wave3_audio.md
!docs/wave3_spurs_jobs.md
!docs/wave3_spurs_remaining.md
!docs/wave3_renderer_crossplatform.md
```
