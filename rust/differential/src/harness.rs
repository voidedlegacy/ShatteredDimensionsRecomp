//! The recompiled originals and the Rust replacements behind one call, and guest
//! memory to run them on. The C++ side is `harness.cpp`.

use crate::{PpuContext, Random, try_compare_within};
use std::ops::Range;
#[cfg(have_recompiled)]
use std::sync::Mutex;

/// The order of `kFunctions` in `harness.cpp` (its first six are wave 1's, which
/// `tests/wave1.rs` calls by itself).
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(missing_docs)]
pub enum Function {
    Memcpy = 6,
    Memset,
    Memcmp,
    Strcpy,
    Strncpy,
    Strcmp,
    Strncmp,
    Wcslen,
    MeasureFrameTime,
    ConvertPadData,
    BarSubtract,
    BarSetCurrent,
    BarDrain,
    BarUpdate,
    HealthOnInit,
    HealthHeal,
    HealthUpdate,
    HealthApplyRegenUpgrade,
    HealthEnterState1,
    HealthSetTotal,
    HealthDamage,
    HealthOnMessage,
    /// The same with `cheats.mm`'s God Mode hook around it.
    HealthOnMessageHooked,
    StepOrient,
    WrapYaw,
    ClampPitch,
    CombatDistance,
    RubberBandDistance,
    CrawlNormal,
    CameraLoad,
    CameraReset,
    Camera3rdReset,
    LooseReset,
    TransitionReset,
    FocusOffset,
    CrawlFocusOffset,
    ReplaceFive,
    CrawlDropStart,
    FinisherNo,
    AddBinding,
    AddBindingGroup,
    SetEntryMask,
    ClearBindings,
    ButtonText,
    ReleasePads,
    BaseBindingValue,
    MenuButton,
    GameButton,
    PadHasInput,
    MainMasks,
    GameMasks,
    MapGameplay,
    /// `CameraReset` against another copy of its original, which nobody calls.
    CameraResetCopy,
    SkillsLoadProgress,
    SkillsStoreProgress,
    SkillsSyncRecords,
    SkillsSetTracked,
    SkillsResetLevel,
    SkillsIsTracked,
    SkillsIsTrackedHere,
    SkillsIsCharacterUpgrade,
    SkillsUpgradeTier,
    SkillsSetState,
    SkillsMessage,
    SkillsUpdate,
    SkillsCommit,
    SkillsRevert,
    SkillsExport,
    SkillsLoadSave,
    SkillsResetAll,
    SkillsAwardGallery,
    SkillsAwardVideos,
    SkillsFormatProgress,
    SkillsSendCancelAll,
    SkillsSendAddProgress,
    SkillsSendResetProgress,
    SkillsSendSetState,
    SkillsSendEndTimer,
    SkillsSendSetUpgrade,
    SkillsSendPauseTimer,
    SkillsSendResetTimer,
    SkillsSendCancelTimer,
    SkillsSendStartTimer,
    // Parts of those, against their unused copies.
    SkillsSyncRow,
    SkillsGetProgress,
    SkillsGetTarget,
    SkillsAwardCostume,
    SkillsNextUnlock,
    SkillsTrack,
    SkillsUntrack,
    SkillsAwardUpgrade,
    /// The port's cheats, with the version under test: r4 = which, r5 = Send.
    Cheats,
    /// The costume menu's test. The game's own code on both sides.
    CostumeFilter,
    /// Calls the engine with address 0 and does nothing else: the test plays the
    /// rest of the game from there, with [`Machine::run`].
    Play,
    GetCheckpoint,
    GetCheckpointOrZero,
    HasCheckpoint,
    SetMainControl,
    SetHudFlag,
    SetLevelInfo,
    ClearStats,
    StoreCheckpointStats,
    StoreBothStats,
    RestoreCheckpointStats,
    RestoreLevelStats,
    OnMessage,
    EnterZone,
    StartLoads,
    OnPackageLoaded,
    SetCheckpoint,
    CheckpointForArea,
    UpdateTriggers,
    RemoveTriggers,
    UpdateRangeObjects,
    SetStart,
    RestartLevel,
    ResetCheckpoints,
    ReloadCheckpoint,
    SendCheckpointReached,
    BroadcastCheckpoint,
    // Parts of those, against their unused copies.
    Reset,
    ClearSlotFlags,
    ClearCurrent,
    IsZoneReady,
    PromoteActions,
    PrepareZone,
    SendZoneReady,
    RemoveAllAreas,
    OpenActions,
    PrefetchActions,
    ReleaseUnlisted,
    ReleaseAll,
    FindHudObject,
    ReadStick,
    YawTo,
    PitchTo,
    OrientTo,
    TakeInput,
    SetOrientation,
    Track,
    FollowYaw,
    FollowPitch,
    Roll,
    LoadThird,
    ThirdOnMessage,
    UpdateThird,
    CombatOnMessage,
    UpdateCombat,
    RubberBandOnMessage,
    UpdateRubberBand,
    SwingLimits,
    UpdateWebSwing,
    SmoothNormal,
    AlignCrawl,
    StartCrawl,
    PlaceCrawl,
    AimCrawl,
    UpdateCrawl,
    UpdateFocus,
    InputTick,
    InputBaseOnMessage,
    InputMenuOnMessage,
    InputGameOnMessage,
    MenuBindingValue,
    GameBindingValue,
    /// `StartCrawl` against another copy of its original, which nobody calls.
    StartCrawlCopy,
    DryMatrixDiagonal,
    WetVectorFill,
    SpeakerPan,
    CurveEvaluate,
    BlendPaths,
    NearestPortal,
    PortalDistances,
    FindListenerEnvironment,
    CueAudibleGain,
    StreamGain,
    CategoryVolume,
    CueDoppler,
    CueVelocity,
    CueSetVelocity,
    CuePitchSum,
    CueVolumeProduct,
    EnvelopeEvaluate,
    EnvelopePitchStep,
    EnvelopeVolumeStep,
    CueFade,
    StreamPitch,
    CategoryPitch,
    CueGetVariable,
    CueSetVariable,
    FindCue,
    SetAllVolume,
    SetCategoryVolume,
    SetCueVolume,
    SetCuePitch,
    PushVolumePitch,
    StreamSet98,
    StreamSet9C,
    StreamSetA0,
    StreamSetB4,
    StreamSetB8,
    StreamSetBC,
    SelectRegion,
    PlayPositionDelta,
    NextSyncPoint,
    StreamsInStep,
    VoicePriority,
    RouteClear,
    RouteSet,
    SpuImageLayout,
    ClampFloat,
    AudioInitialize,
    AudioThreadRun,
    AudioDestructor,
    AudioDeletingDestructor,
    AudioDestroy,
    ApplyStreamGains,
    ConfigurePort,
    NeededMemory,
    SignalSpu,
    GenerateCallbacks,
    ApplyModifier,
    ScaleDamage,
    BeginRound,
    RoundValue,
    OneShotValue,
    PickAttack,
    BestRank,
    SetComboHandle,
    ClearBlock,
    ResetStats,
    StoreEssence,
    CurrentState,
    RequestedState,
    RequestedStateToo,
    ScorpionOnHit,
    CountDamage,
    ScorpionBaseOnHit,
    SendAround,
    ScorerOnMessage,
    FinishSequence,
    PushMove,
    ClearSequence,
    ScoreSequence,
    ResetWeights,
    MarkLanded,
    EndCombo,
    RefreshCombo,
    MeterOnMessage,
    IsMoveBlocked,
    UpdateRank,
    LandHit,
    CollectEmblem,
    DamageMetro,
    IsAttackerAllowed,
    SandOnHit,
    RefreshSand,
    HeavySandOnHit,
    HeroOnHit,
    WorkerOnHit,
    SurvivorOnHit,
    SetState,
    StateOnMessage,
}

/// How the runtime treats memory during a comparison.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Access {
    /// Inline, as in the game: only special addresses go to the runtime.
    Inline,
    /// Every access goes to the runtime, so the trace has all of them in order.
    Traced,
    /// Inline, with every third 128-byte line reserved by an SPU, and with the
    /// words the graphics thread is watched through in the middle of the memory.
    Guarded,
    /// A store watch sends every write to the runtime.
    Watched,
    /// So does a null page sweep.
    Swept,
}
impl Access {
    /// All of them.
    pub const ALL: [Self; 5] = [Self::Inline, Self::Traced, Self::Guarded, Self::Watched, Self::Swept];
}

/// What the system answers during a call: the timebase values, in turn, and the
/// result of a system call.
#[derive(Clone, Copy, Default)]
pub struct Answers<'a> {
    /// What each look at the timebase gives.
    pub times: &'a [u64],
    /// What a system call leaves in r3.
    pub result: u64,
}

/// What a call asked of the runtime: a trace of it, and how many things that were.
pub type Calls = (u64, u64);

/// The start of memory that is not special.
pub const DIRECT: u32 = 0x1_0000;

/// Changes a result before it is compared: registers, memory, whether it is
/// Rust's (or the original's), and what was asked of the runtime.
pub type Harm<'a> = &'a mut dyn FnMut(&mut PpuContext, &mut [u64], bool, &mut Calls);

/// Guest memory from address 0, with ranges that are compared after every call.
/// The rest is compared once, by [`Arena::finish`].
pub struct Arena {
    /// The memory, in host words that hold guest bytes.
    pub memory: Vec<u64>,
    ranges: Vec<Range<usize>>,
    pristine: Vec<u64>,
    graphics: u32,
    /// Comparisons made so far.
    pub compares: u64,
}

impl Arena {
    /// Garbage in the given ranges of addresses (multiples of 8), zeros elsewhere.
    /// Memory ends where the last one does.
    pub fn new(random: &mut Random, ranges: &[Range<u32>]) -> Self {
        let ranges: Vec<_> = ranges.iter().map(|r| r.start as usize / 8..r.end as usize / 8).collect();
        let mut memory = vec![0; ranges.iter().map(|r| r.end).max().unwrap()];
        for range in &ranges {
            memory[range.clone()].fill_with(|| random.next_u64());
        }
        let middle = (ranges[0].start + ranges[0].end) as u32 * 4;
        Self { pristine: memory.clone(), memory, ranges, graphics: middle & !15, compares: 0 }
    }

    /// Writes bytes; what would be past the end is dropped.
    pub fn put(&mut self, address: u32, bytes: &[u8]) {
        for (i, &byte) in bytes.iter().enumerate() {
            let address = address.wrapping_add(i as u32) as usize;
            if let Some(word) = self.memory.get_mut(address / 8) {
                let mut word_bytes = word.to_ne_bytes();
                word_bytes[address % 8] = byte;
                *word = u64::from_ne_bytes(word_bytes);
            }
        }
    }
    /// Writes a big-endian word.
    pub fn put32(&mut self, address: u32, value: u32) {
        self.put(address, &value.to_be_bytes());
    }
    /// One byte.
    pub fn get(&self, address: u32) -> u8 {
        self.memory[address as usize / 8].to_ne_bytes()[address as usize % 8]
    }
    /// Consecutive bytes.
    pub fn bytes(&self, address: u32, count: u32) -> Vec<u8> {
        (0..count).map(|i| self.get(address + i)).collect()
    }
    /// A big-endian word.
    pub fn get32(&self, address: u32) -> u32 {
        u32::from_be_bytes(self.bytes(address, 4).try_into().unwrap())
    }

    /// Runs both versions; they have to agree on every register, on memory, and
    /// on what they ask of the runtime. Returns the registers and that last part.
    pub fn compare(&mut self, what: &dyn Fn() -> String, function: Function, c: &PpuContext, access: Access, answers: Answers) -> (PpuContext, Calls) {
        let mut calls = (0, 0);
        let result = self.try_compare(function, c, access, answers, &mut |_, _, _, seen| calls = *seen);
        match result {
            Ok(after) => (after, calls),
            Err(error) => panic!("{}, {access:?}: {error}", what()),
        }
    }

    /// The same, telling whether they agree. `harm(registers, memory, rust,
    /// calls)` sees each version's result before it is compared, and can change it.
    pub fn try_compare(
        &mut self, function: Function, c: &PpuContext, access: Access, answers: Answers,
        harm: Harm,
    ) -> Result<PpuContext, String> {
        self.compares += 1;
        let graphics = self.graphics;
        try_compare_within(&format!("{function:?}"), c, &mut self.memory, &self.ranges, |c, memory, rust| {
            let mut calls = call(function, c, memory, rust, access, answers, graphics);
            harm(c, memory, rust, &mut calls);
            calls
        })
    }

    /// Fails if anything outside the compared ranges was ever written, by either
    /// version. Returns the number of comparisons.
    pub fn finish(mut self) -> u64 {
        for range in &self.ranges {
            self.memory[range.clone()].copy_from_slice(&self.pristine[range.clone()]);
        }
        let stray = (0..self.memory.len()).find(|&i| self.memory[i] != self.pristine[i]);
        assert_eq!(stray.map(|i| format!("{:#x}", i * 8)), None, "a write far from where it belongs");
        self.compares
    }
}

/// The harness has one global memory; tests run on several threads.
#[cfg(have_recompiled)]
static LOCK: Mutex<()> = Mutex::new(());

/// The guest as an engine function sees it: its registers, and memory. For
/// functions that call the engine, which the test plays.
pub struct Machine<'a> {
    /// The caller's registers.
    pub c: &'a mut PpuContext,
    /// Whether Rust's version is running.
    pub rust: bool,
    base: *mut u8,
    size: usize,
}

/// What an [`Engine`] is told for a system call: its number is in r11.
pub const SYSTEM_CALL: u32 = u32::MAX;

/// What stands in for the engine and the rest of the game. It is told which
/// address was called. It may be entered again from [`Machine::run`].
pub type Engine<'a> = &'a dyn Fn(&mut Machine, u32);

impl Machine<'_> {
    /// Consecutive bytes.
    pub fn read<const N: usize>(&self, address: u32) -> [u8; N] {
        assert!(address as usize + N <= self.size);
        // SAFETY: inside the memory, which nobody else uses during the call.
        unsafe { self.base.add(address as usize).cast::<[u8; N]>().read_unaligned() }
    }
    /// Writes consecutive bytes.
    pub fn write<const N: usize>(&self, address: u32, bytes: [u8; N]) {
        assert!(address as usize + N <= self.size);
        // SAFETY: as for reading.
        unsafe { self.base.add(address as usize).cast::<[u8; N]>().write_unaligned(bytes) }
    }
    /// A big-endian word.
    pub fn read32(&self, address: u32) -> u32 {
        u32::from_be_bytes(self.read(address))
    }
    /// Writes a big-endian word.
    pub fn write32(&self, address: u32, value: u32) {
        self.write(address, value.to_be_bytes());
    }
    /// Calls a function under test from inside the engine: the version that is
    /// running anyway.
    pub fn run(&self, function: Function, c: &mut PpuContext) {
        enter(function, c, self.rust);
    }
}

/// How to run a function that calls the engine.
#[derive(Clone, Copy)]
pub struct Setting<'a> {
    /// The engine.
    pub engine: Engine<'a>,
    /// Whether every access goes to the runtime, so that all stores are known.
    pub traced: bool,
    /// Whether God Mode is on, for [`Function::HealthOnMessageHooked`].
    pub god: bool,
}

/// Runs one version with an engine. Returns the addresses it stored to, sorted,
/// each byte once: all of them if traced, otherwise only special ones.
#[cfg(have_recompiled)]
pub fn call_with_engine(function: Function, c: &mut PpuContext, memory: &mut [u64], rust: bool, setting: Setting) -> Vec<u32> {
    use std::cell::Cell;
    unsafe extern "C" {
        fn harness_call_with_engine(
            function: u32, context: *mut PpuContext, rust: i32, engine: extern "C" fn(*mut PpuContext, u32), god: i32, stores: *mut u64,
        ) -> *const u64;
    }
    /// The engine, its memory and which version runs, for the time of the call.
    type Playing = (Engine<'static>, *mut u8, usize, bool);
    thread_local!(static PLAYING: Cell<Option<Playing>> = const { Cell::new(None) });
    extern "C" fn engine(c: *mut PpuContext, target: u32) {
        let (engine, base, size, rust) = PLAYING.get().expect("only called during a call");
        // SAFETY: the caller's registers, which it does not touch meanwhile.
        engine(&mut Machine { c: unsafe { &mut *c }, rust, base, size }, target);
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (base, size) = (memory.as_mut_ptr().cast::<u8>(), size_of_val(memory));
    // SAFETY: only used during the call below, which the engine outlives.
    let playing = unsafe { std::mem::transmute::<Engine<'_>, Engine<'static>>(setting.engine) };
    PLAYING.set(Some((playing, base, size, rust)));
    let mut count = 0;
    // SAFETY: all of it outlives the call, the lock keeps others out, and the
    // list of stores is copied before anything else can run.
    let stores = unsafe {
        harness_set_memory(base, size as u32, (!setting.traced).into());
        harness_set_guards(0, 0, std::ptr::null(), 0);
        let stores = harness_call_with_engine(function as u32, c, rust.into(), engine, setting.god.into(), &mut count);
        if count == 0 { &[] } else { std::slice::from_raw_parts(stores, count as usize) }
    };
    let mut bytes: Vec<u32> = stores.iter().flat_map(|&s| (0..(s >> 32) as u32).map(move |i| (s as u32).wrapping_add(i))).collect();
    PLAYING.set(None);
    bytes.sort_unstable();
    bytes.dedup();
    bytes
}
#[cfg(not(have_recompiled))]
#[allow(missing_docs)]
pub fn call_with_engine(_: Function, _: &mut PpuContext, _: &mut [u64], _: bool, _: Setting) -> Vec<u32> {
    unreachable!("the tests are ignored")
}

/// How often Rust left something to the original of a function during this thread's
/// last [`call_with_engine`].
#[cfg(have_recompiled)]
pub fn originals_used() -> u64 {
    unsafe extern "C" {
        safe fn harness_originals() -> u64;
    }
    harness_originals()
}
#[cfg(not(have_recompiled))]
#[allow(missing_docs)]
pub fn originals_used() -> u64 {
    unreachable!("the tests are ignored")
}

#[cfg(have_recompiled)]
fn enter(function: Function, c: &mut PpuContext, rust: bool) {
    unsafe extern "C" {
        fn harness_enter(function: u32, context: *mut PpuContext, rust: i32);
    }
    // SAFETY: only reached from an engine, so inside a call that set everything up.
    unsafe { harness_enter(function as u32, c, rust.into()) }
}
#[cfg(not(have_recompiled))]
fn enter(_: Function, _: &mut PpuContext, _: bool) {
    unreachable!("the tests are ignored")
}

#[cfg(have_recompiled)]
unsafe extern "C" {
    fn harness_set_memory(base: *mut u8, size: u32, direct: i32);
    fn harness_set_guards(watch: u32, sweep: u32, reserved: *const u8, graphics: u32);
}

#[cfg(have_recompiled)]
fn call(function: Function, c: &mut PpuContext, memory: &mut [u64], rust: bool, access: Access, answers: Answers, graphics: u32) -> Calls {
    use std::sync::LazyLock;
    unsafe extern "C" {
        fn harness_set_system(times: *const u64, count: u32, result: u64);
        fn harness_call(function: u32, context: *mut PpuContext, rust: i32, calls: *mut u64) -> u64;
    }
    /// A bit for each line of the address space.
    static RESERVED: LazyLock<Vec<u8>> = LazyLock::new(|| {
        (0..1u32 << 22).map(|i| (0..8).fold(0, |byte, bit| byte | u8::from((i * 8 + bit) % 3 == 0) << bit)).collect()
    });
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut calls = 0;
    let guarded = access == Access::Guarded;
    // SAFETY: all of it outlives the call, and the lock keeps others out.
    let trace = unsafe {
        harness_set_memory(memory.as_mut_ptr().cast(), size_of_val(memory) as u32, (access != Access::Traced).into());
        harness_set_guards(
            (access == Access::Watched).into(),
            (access == Access::Swept).into(),
            if guarded { RESERVED.as_ptr() } else { std::ptr::null() },
            if guarded { graphics - 0x2000 } else { 0 },
        );
        harness_set_system(answers.times.as_ptr(), answers.times.len() as u32, answers.result);
        harness_call(function as u32, c, rust.into(), &mut calls)
    };
    (trace, calls)
}
#[cfg(not(have_recompiled))]
fn call(_: Function, _: &mut PpuContext, _: &mut [u64], _: bool, _: Access, _: Answers, _: u32) -> Calls {
    unreachable!("the tests are ignored")
}

/// Entry points for parts of the Rust side that the port does not use by themselves.
#[cfg(have_recompiled)]
mod unused {
    use shattered_core::guest::{CallOps, PpuContext, RuntimeMemory};
    use shattered_core::{progression::unused, streaming::unused as streaming};

    macro_rules! entries {
        ($($name:ident => |$c:ident, $memory:ident, $calls:ident| $body:expr;)*) => {$(
            /// # Safety
            /// As for the entry points in `shattered_core::ffi`.
            #[unsafe(no_mangle)]
            unsafe extern "C" fn $name(c: *mut PpuContext, memory: *const RuntimeMemory, calls: *const CallOps) {
                // SAFETY: the harness passes what it passes to all others.
                let ($c, $memory, $calls) = unsafe { (&mut *c, &*memory, &*calls) };
                $body;
            }
        )*};
    }
    entries! {
        harness_308f505c => |c, memory, _calls| unused::sync_row(c, memory);
        harness_308f5290 => |c, memory, _calls| unused::get_progress(c, memory);
        harness_308f6f24 => |c, memory, _calls| unused::get_target(c, memory);
        harness_308f5f40 => |c, memory, _calls| unused::award_costume(c, memory);
        harness_308f6330 => |c, memory, _calls| unused::compute_next_unlock(c, memory);
        harness_308f6088 => |c, memory, calls| unused::track(c, memory, calls);
        harness_308f61e8 => |c, memory, calls| unused::untrack(c, memory, calls);
        harness_308f6538 => |c, memory, calls| unused::award_upgrade(c, memory, calls);
        harness_30732114 => |c, memory, _calls| streaming::reset(c, memory);
        harness_3073250c => |c, memory, _calls| streaming::clear_slot_flags(c, memory);
        harness_307327b8 => |c, memory, _calls| streaming::clear_current(c, memory);
        harness_3073263c => |c, memory, _calls| streaming::is_zone_ready(c, memory);
        harness_30732740 => |c, memory, _calls| streaming::promote_actions(c, memory);
        harness_30732294 => |c, memory, calls| streaming::prepare_zone(c, memory, calls);
        harness_3073254c => |c, memory, calls| streaming::send_zone_ready(c, memory, calls);
        harness_307327c8 => |c, memory, calls| streaming::remove_all_areas(c, memory, calls);
        harness_30732848 => |c, memory, calls| streaming::open_actions(c, memory, calls);
        harness_30732ab4 => |c, memory, calls| streaming::prefetch_actions(c, memory, calls);
        harness_30732c94 => |c, memory, calls| streaming::release_unlisted(c, memory, calls);
        harness_30732d98 => |c, memory, calls| streaming::release_all(c, memory, calls);
        harness_308bbf88 => |c, memory, calls| streaming::find_hud_object(c, memory, calls);
    }
}
