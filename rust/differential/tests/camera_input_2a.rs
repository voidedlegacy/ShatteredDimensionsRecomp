//! The 29 camera and input functions that call nothing: Rust against the
//! recompiled originals (step 2A of `docs/wave2_camera_input.md`).
//!
//! Both versions run on the same guest memory. They have to leave the same
//! memory, store to the same addresses, and return the same. Every register the
//! ABI keeps has to come out as it went in; the others are scratch, which no
//! caller reads. The originals use the stack and Rust does not, so the stack is
//! left out, but for the check that Rust stays away from it.
//!
//! The tables are those of the document.
#![cfg_attr(not(have_recompiled), allow(dead_code, unused_imports))]

use differential::harness::{Function, Machine, Setting, call_with_engine};
use differential::{PpuContext, Random, Returns, difference_after_call};
use std::collections::BTreeMap;
use std::ops::Range;

const CAMERA_FUNCTIONS: [Function; 17] = [
    Function::StepOrient, Function::WrapYaw, Function::ClampPitch, Function::CombatDistance, Function::RubberBandDistance,
    Function::CrawlNormal, Function::CameraLoad, Function::CameraReset, Function::CameraResetCopy, Function::Camera3rdReset,
    Function::LooseReset, Function::TransitionReset, Function::FocusOffset, Function::CrawlFocusOffset, Function::ReplaceFive,
    Function::CrawlDropStart, Function::FinisherNo,
];
const INPUT_FUNCTIONS: [Function; 13] = [
    Function::AddBinding, Function::AddBindingGroup, Function::SetEntryMask, Function::ClearBindings, Function::ButtonText,
    Function::ReleasePads, Function::BaseBindingValue, Function::MenuButton, Function::GameButton, Function::PadHasInput,
    Function::MainMasks, Function::GameMasks, Function::MapGameplay,
];

const fn returns(function: Function) -> Returns {
    match function {
        Function::FinisherNo | Function::ButtonText | Function::MenuButton | Function::GameButton | Function::PadHasInput => Returns::R3,
        Function::BaseBindingValue => Returns::F1,
        _ => Returns::Nothing,
    }
}

// ==== memory ==================================================================

const TOC: u32 = 0x30A8_C7B0;
const X_AXIS: u32 = 0x30AA_5234;
const UP_AXIS: u32 = 0x30AA_5240;
const UNSET_BASIS: u32 = 0x30AA_51A4;
const STATE: u32 = 0x30A9_AA38;
const BINDING_COUNT: u32 = STATE + 0x34;
const BINDINGS: u32 = STATE + 0x38;
const LAYOUTS: u32 = 0x30AA_0204;
const TOKENS: u32 = 0x30A0_0570;

/// Made up: a camera, its prefab, vectors and messages, and the input's tables.
const STACK: Range<u32> = 0x1_4000..0x1_8000;
const FRAME: u32 = STACK.end - 0x200; // r1
const CAMERA: u32 = 0x2_0100;
const PREFAB: u32 = 0x2_0800;
const PAYLOAD: u32 = 0x2_0A00;
const PLAYERS: u32 = 0x3_0000;
const ENTRIES: u32 = 0x3_1000;
const ENTRIES_SIZE: u32 = 0x4F * 0x30;
const SOURCE: u32 = 0x3_6000; // bindings to copy, up to 255
const MEMORY_END: u32 = 0x30AA_6000;

const CAMERA_REGIONS: &[Range<u32>] = &[0x2_0000..0x2_1000, 0x30AA_51A0..0x30AA_5250];
const INPUT_REGIONS: &[Range<u32>] = &[0x2_0000..0x2_1000, 0x3_0000..0x3_8000, 0x30A0_0560..0x30A0_0600, 0x30A9_AA30..0x30AA_0220];

/// Where the originals find their constants, and what is there.
const CONSTANTS: [(u32, &[(u32, u32)]); 9] = [
    (0x72E4, &[(0x8000, 0x3F80_0000), (0x7FF0, 0xC049_0FDB), (0x7FE8, 0x40C9_0FDB), (0x7FE0, 0x4049_0FDB), (0x7FF8, 0x4040_0000), (0x7FD8, 0), (0x7FBC, UNSET_BASIS)]),
    (0x72E0, &[(0x7FD8, 0)]),
    (0x728C, &[(0x8000, 0x3F80_0000), (0x7FF8, 0x4040_0000), (0x7FF0, 0)]),
    (0x72CC, &[(0x7FA4, 0), (0x7FB8, X_AXIS), (0x7FB4, UP_AXIS), (0x7FB0, 0x3586_37BD), (0x7FC0, 0x3F80_0000)]),
    (0x72EC, &[(0x7FC4, 0x7F7F_FFFF)]),
    (0x72C4, &[(0x7FE8, 0x3E4C_CCCD)]),
    (0x7528, &[(0x7FFC, STATE), (0x7FC0, 0)]),
    (0x752C, &[(0x7FE4, TOKENS), (0x7FEC, 0)]),
    (0x7370, &[(0x7FF0, 0), (0x7FBC, LAYOUTS)]),
];

/// Guest memory, of which nearly nothing is ever touched, and the parts of it
/// that are compared.
struct World {
    memory: Vec<u64>,
    regions: &'static [Range<u32>],
    compares: u64,
}

type Regions = Vec<Vec<u64>>;

impl World {
    fn new(random: &mut Random, regions: &'static [Range<u32>]) -> Self {
        let mut world = Self { memory: vec![0; MEMORY_END as usize / 8], regions, compares: 0 };
        for region in regions {
            world.memory[region.start as usize / 8..region.end as usize / 8].fill_with(|| random.next_u64());
        }
        for (i, (slot, constants)) in CONSTANTS.into_iter().enumerate() {
            let pool = 0x30A5_8000 + 0x100 * i as u32 + 0x8000;
            world.put32(TOC - slot, pool);
            for &(offset, value) in constants {
                world.put32(pool - offset, value);
            }
        }
        world.put_words(X_AXIS, &[1f32.to_bits(), 0, 0, 0, 1f32.to_bits(), 0]);
        world.put_words(UNSET_BASIS, &[0; 9]);
        world.put32(CAMERA + 4, PREFAB);
        world
    }
    fn put(&mut self, address: u32, bytes: &[u8]) {
        for (at, &byte) in (address as usize..).zip(bytes) {
            let mut word = self.memory[at / 8].to_ne_bytes();
            word[at % 8] = byte;
            self.memory[at / 8] = u64::from_ne_bytes(word);
        }
    }
    fn put32(&mut self, address: u32, value: u32) {
        self.put(address, &value.to_be_bytes());
    }
    fn put_words(&mut self, address: u32, words: &[u32]) {
        for (at, &word) in (address..).step_by(4).zip(words) {
            self.put32(at, word);
        }
    }
    fn put_singles(&mut self, address: u32, numbers: &[f32]) {
        self.put_words(address, &numbers.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
    }
    fn get(&self, address: u32) -> u8 {
        self.memory[address as usize / 8].to_ne_bytes()[address as usize % 8]
    }
    fn get32(&self, address: u32) -> u32 {
        u32::from_be_bytes(std::array::from_fn(|i| self.get(address + i as u32)))
    }
    fn save(&self) -> Regions {
        self.regions.iter().map(|r| self.memory[r.start as usize / 8..r.end as usize / 8].to_vec()).collect()
    }
    fn restore(&mut self, saved: &Regions) {
        for (range, words) in self.regions.iter().zip(saved) {
            self.memory[range.start as usize / 8..range.end as usize / 8].copy_from_slice(words);
        }
        self.memory[STACK.start as usize / 8..STACK.end as usize / 8].fill(CANARY);
    }
}
const CANARY: u64 = 0x5AA5_5AA5_5AA5_5AA5;

/// Changes what Rust left before it is compared: registers, memory, and where it
/// stored.
type Harm<'a> = &'a dyn Fn(&mut PpuContext, &mut World, &mut Vec<u32>);

/// What both versions did, if it was the same. Memory is left as they left it.
struct Outcome {
    c: PpuContext,
    /// Every address stored to outside the stack, if all stores were traced.
    stores: Vec<u32>,
}

fn try_compare(world: &mut World, function: Function, c: &PpuContext, traced: bool, harm: Option<Harm>) -> Result<Outcome, String> {
    let before = world.save();
    world.compares += 1;
    let mut run = |rust: bool| {
        world.restore(&before);
        let mut c = c.clone();
        let nobody = |_: &mut Machine, target: u32| panic!("a call of {target:#x}");
        let setting = Setting { engine: &nobody, traced, god: false };
        let mut stores = call_with_engine(function, &mut c, &mut world.memory, rust, setting);
        if let Some(harm) = harm && rust {
            harm(&mut c, world, &mut stores);
        }
        let stack = world.memory[STACK.start as usize / 8..STACK.end as usize / 8].to_vec();
        (c, stores, world.save(), stack)
    };
    let (mut original, rust) = (run(false), run(true));
    for (range, (rust, original)) in world.regions.iter().zip(rust.2.iter().zip(&original.2)) {
        if let Some(i) = (0..rust.len()).find(|&i| rust[i] != original[i]) {
            let at = range.start as usize + i * 8;
            return Err(format!("memory differs at {at:#x}: {:02x?}, original {:02x?}", rust[i].to_ne_bytes(), original[i].to_ne_bytes()));
        }
    }
    // The original has its frame below r1, and the first words above it.
    let kept = (FRAME as usize + 0x70 - STACK.start as usize) / 8;
    if original.3[kept..].iter().any(|&word| word != CANARY) {
        return Err("the original writes to its caller's frame".into());
    }
    if rust.3.iter().any(|&word| word != CANARY) {
        return Err("Rust writes to the stack".into());
    }
    original.1.retain(|address| !STACK.contains(address));
    if rust.1 != original.1 {
        let only = |a: &[u32], b: &[u32]| a.iter().filter(|x| !b.contains(x)).map(|x| format!("{x:#x}")).collect::<Vec<_>>();
        return Err(format!("stores differ: only Rust {:?}, only the original {:?}", only(&rust.1, &original.1), only(&original.1, &rust.1)));
    }
    if let Some(register) = difference_after_call(&rust.0, &original.0, returns(function)) {
        return Err(format!("registers differ: {register}"));
    }
    if let Some(register) = difference_after_call(&rust.0, c, Returns::Nothing) {
        return Err(format!("a register is not kept: {register}"));
    }
    Ok(Outcome { c: rust.0, stores: rust.1 })
}

// ==== values ==================================================================

const PI: u32 = 0x4049_0FDB;
const NAN: u32 = 0x7FC1_2345;
const SPECIAL: [u32; 34] = [
    0, 0x8000_0000, 0x3F80_0000, 0xBF80_0000, 0x3F7F_FFFF, 0x3F80_0001, // zeros, and around 1
    0x7F80_0000, 0xFF80_0000, 0x7FC0_0000, 0xFFC0_0000, NAN, 0xFFC5_4321, 0x7F80_0001, 0xFFA0_0010, // infinities, NaNs
    1, 0x8000_0001, 0x807F_FFFF, 0x0080_0000, 0x7F7F_FFFF, 0xFF7F_FFFF, // subnormals, the smallest and largest
    0x3D08_8889, 0x3C88_8889, 0x3C08_8889, // 1/30, 1/60, 1/120
    PI - 1, PI, PI + 1, 0xC049_0FDA, 0xC049_0FDB, 0xC049_0FDC, 0x40C9_0FDB, 0xC0C9_0FDB, // around pi, 2 pi
    0x3586_37BD, 0x3FC9_0FDB, 0x4120_0000, // 1e-6, pi / 2, 10
];

fn one_in(random: &mut Random, n: u32) -> bool {
    random.below(n) == 0
}
fn pick<T: Copy>(random: &mut Random, values: &[T]) -> T {
    values[random.below(values.len() as u32) as usize]
}
fn between(random: &mut Random, low: f32, high: f32) -> f32 {
    low + (high - low) * (random.below(1 << 24) as f32 / (1 << 24) as f32)
}
/// A single: one in eight special, the rest between `low` and `high`.
fn single(random: &mut Random, low: f32, high: f32) -> u32 {
    if one_in(random, 8) { pick(random, &SPECIAL) } else { between(random, low, high).to_bits() }
}
/// Seconds for f1. Rarely, bits that are not a single's.
fn seconds(random: &mut Random) -> f64 {
    match random.below(16) {
        0 => f64::from_bits(random.next_u64()),
        1 => f64::from_bits(pick(random, &[0x7FF0_0000_0000_0001, 0xFFF8_0000_1000_0000, 0x7FFF_FFFF_FFFF_FFFF])),
        2..4 => f64::from(f32::from_bits(single(random, -0.1, 0.1))),
        4..6 => 0.0,
        _ => f64::from(f32::from_bits(pick(random, &[0x3D08_8889, 0x3C88_8889, 0x3C08_8889]))),
    }
}
/// Garbage in the half of a register that an address or a 32-bit number leaves.
fn high(random: &mut Random, low: u32) -> u64 {
    if one_in(random, 4) { low.into() } else { random.next_u64() << 32 | u64::from(low) }
}

/// Registers full of garbage, NaNs included, and arguments from r3 on.
fn context(random: &mut Random, arguments: &[u32]) -> PpuContext {
    let mut c = random.context();
    c.fpr.fill_with(|| f64::from_bits(random.next_u64()));
    (c.gpr[1], c.gpr[2]) = (FRAME.into(), TOC.into());
    for (register, &argument) in c.gpr[3..].iter_mut().zip(arguments) {
        *register = high(random, argument);
    }
    c
}

// ==== the document's tables ===================================================

/// Runs one row, traced and not. All memory but the words given has to stay as
/// it is.
#[track_caller]
fn known(world: &mut World, function: Function, c: &PpuContext, what: &str, after: &[(u32, u32)]) -> Outcome {
    let before = world.save();
    let mut outcome = None;
    for traced in [true, false] {
        world.restore(&before);
        let result = try_compare(world, function, c, traced, None).unwrap_or_else(|error| panic!("{function:?}, {what}: {error}"));
        let left = world.save();
        world.restore(&before);
        for &(address, value) in after {
            world.put32(address, value);
        }
        for (range, (left, expected)) in world.regions.iter().zip(left.iter().zip(&world.save())) {
            if let Some(i) = (0..left.len()).find(|&i| left[i] != expected[i]) {
                let at = range.start as usize + i * 8;
                panic!("{function:?}, {what}: {at:#x} is {:02x?}, not {:02x?}", left[i].to_ne_bytes(), expected[i].to_ne_bytes());
            }
        }
        if traced {
            for &(address, _) in after {
                assert!((0..4).any(|i| result.stores.contains(&(address + i))), "{function:?}, {what}: nothing stored to {address:#x}");
            }
            outcome = Some(result);
        }
    }
    outcome.unwrap()
}
/// The same for a row where nothing is stored.
#[track_caller]
fn unchanged(world: &mut World, function: Function, c: &PpuContext, what: &str) -> Outcome {
    let outcome = known(world, function, c, what, &[]);
    assert_eq!(outcome.stores, [], "{function:?}, {what}: stores");
    outcome
}

const YAW: u32 = CAMERA + 0x274;
const PITCH: u32 = CAMERA + 0x278;
const PITCH_VELOCITY: u32 = CAMERA + 0x284;
const EASE_TIME: u32 = CAMERA + 0x288;
const ACTIVE: u32 = CAMERA + 0x2BC;
const DAMPER: u32 = CAMERA + 0x1D0;

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn angle_tables() {
    let mut random = Random(0x3087_4EB0);
    let mut world = World::new(&mut random, CAMERA_REGIONS);
    for (before, after) in [
        (0xC049_0FDB, None), (PI, None), (0xC049_0FDC, Some(0x4049_0FDA)), (0x4049_0FDC, Some(0xC049_0FDA)),
        (0x40A0_0000, Some(0xBFA4_3F6C)), (0x4120_0000, Some(0x406D_E04A)), (0xC120_0000, Some(0xC06D_E04A)),
        (0x7F80_0000, Some(0x7F80_0000)), (0x7FC1_2345, None), (0x8000_0000, None),
    ] {
        world.put32(YAW, before);
        let c = context(&mut random, &[CAMERA]);
        let what = format!("yaw {before:#x}");
        match after {
            Some(after) => known(&mut world, Function::WrapYaw, &c, &what, &[(YAW, after)]),
            None => unchanged(&mut world, Function::WrapYaw, &c, &what),
        };
        // A camera that does not turn does the same.
        world.put32(YAW, before);
        world.put32(ACTIVE, 0x0011_0100);
        known(&mut world, Function::StepOrient, &c, &what, &after.map(|after| (YAW, after)).into_iter().collect::<Vec<_>>());
    }

    let (one, two) = (0x3F80_0000, 2f32.to_bits());
    for (min, max, before, after) in [
        (-1.0, 1.0, one, None), (-1.0, 1.0, 0xBF80_0000, None), (-1.0, 1.0, 0x3F80_0001, Some(one)),
        (-1.0, 1.0, 0xBF80_0001, Some(0xBF80_0000)), (-1.0, 1.0, NAN, Some(NAN)), (-1.0, 1.0, 0xFF80_0000, Some(0xBF80_0000)),
        (1.0, -1.0, 0, Some(0xBF80_0000)), (-1.0, f32::NAN, two, None),
    ] {
        world.put_singles(CAMERA + 0x1F8, &[min, max]);
        world.put32(PITCH, before);
        world.put32(PITCH_VELOCITY, two);
        let c = context(&mut random, &[CAMERA]);
        let what = format!("pitch {before:#x} in {min}..{max}");
        match after {
            Some(after) => known(&mut world, Function::ClampPitch, &c, &what, &[(PITCH, after), (PITCH_VELOCITY, 0)]),
            None => unchanged(&mut world, Function::ClampPitch, &c, &what),
        };
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn orientation_table() {
    let mut random = Random(0x3087_4D60);
    let mut world = World::new(&mut random, CAMERA_REGIONS);
    let (thirtieth, sixtieth) = (1f32 / 30.0, 1f32 / 60.0);
    let (arrived, half) = (2f32.to_bits(), 0xBF00_0000);
    // ease_time and its rate, dt, the control points, the yaw's target; yaw, pitch and ease_time after, and whether the flags are gone.
    type Row = (f32, f32, f32, [f32; 2], f32, [u32; 3], bool);
    let plain = [0.25, 0.75];
    let rows: [Row; 9] = [
        (0.0, 2.0, thirtieth, plain, 2.0, [0x3F86_CEC6, 0xBCD9_D8B6, 0x3D88_8889], false),
        (0.0, 2.0, sixtieth, plain, 2.0, [0x3F83_4DE6, 0xBC53_7996, 0x3D08_8889], false),
        (0.0, 2.0, 1.0 / 120.0, plain, 2.0, [0x3F81_A05A, 0xBBD0_2CE8, 0x3C88_8889], false),
        (0.5, 2.0, thirtieth, plain, 2.0, [0x3FC9_94BF, 0xBE93_297E, 0x3F11_1111], false),
        (1.0, 0.0, thirtieth, plain, 2.0, [arrived, half, 0x3F80_0000], false),
        (1.0, 2.0, thirtieth, plain, 2.0, [arrived, half, 0x3F88_8889], true),
        (f32::NAN, 2.0, thirtieth, plain, 2.0, [arrived, half, 0x7FC0_0000], false),
        (0.5, 2.0, thirtieth, [2.0, 2.0], 2.0, [arrived, half, 0x3F11_1111], false),
        (1.0, 2.0, thirtieth, plain, 4.0, [0xC012_1FB6, half, 0x3F88_8889], true),
    ];
    for (time, rate, dt, [a, b], target, [yaw, pitch, time_after], gone) in rows {
        world.put_singles(CAMERA + 0x94, &[a, b]);
        world.put_singles(CAMERA + 0x25C, &[1.0, 0.0, 0.5, target, -0.5, 0.5, 1.0, 0.0, 0.5]);
        world.put_singles(EASE_TIME, &[time, rate]);
        world.put32(ACTIVE, 0x0122_0133);
        let mut c = context(&mut random, &[CAMERA]);
        c.fpr[1] = dt.into();
        let mut after = vec![(YAW, yaw), (PITCH, pitch), (EASE_TIME, time_after)];
        if gone {
            after.push((ACTIVE, 0x0022_0033));
        }
        known(&mut world, Function::StepOrient, &c, &format!("ease_time {time} + {dt} * {rate} to {target}"), &after);
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn distance_tables() {
    let mut random = Random(0x3087_8E88);
    let mut world = World::new(&mut random, CAMERA_REGIONS);
    let nan = f32::NAN;
    // The hero, near, far, rate, delay, and the new target. The enemy is at 0.
    type Row = ([f32; 3], f32, f32, f32, f32, Option<u32>);
    let rows: [Row; 9] = [
        ([3.0, 4.0, 99.0], 2.0, 8.0, 2.0, 0.25, Some(0x40E0_0000)), ([1.0, 0.0, 0.0], 2.0, 8.0, 2.0, 0.25, Some(0x4080_0000)),
        ([2.0, 0.0, 0.0], 2.0, 8.0, 2.0, 0.25, Some(0x4080_0000)), ([0.0, -9.0, 0.0], 2.0, 8.0, 2.0, 0.25, Some(0x4120_0000)),
        ([nan, 0.0, 0.0], 2.0, 8.0, 2.0, 0.25, None), ([3.0, 4.0, 99.0], 2.0, 8.0, 2.0, 0.0, None),
        ([3.0, 4.0, 99.0], 2.0, 8.0, 2.0, nan, None), ([3.0, 0.0, 0.0], 3.0, 3.0, 2.0, 0.25, Some(0x4080_0000)),
        ([9.0, 0.0, 0.0], 2.0, 8.0, 0.0, 0.25, Some(0x4120_0000)),
    ];
    for (hero, near, far, rate, delay, target) in rows {
        world.put_singles(DAMPER, &[3.0, 3.0, rate, delay, 0.0, 0.5]);
        world.put_singles(CAMERA + 0x2E4, &[near, far]);
        world.put_singles(CAMERA + 0x2F4, &hero);
        world.put_singles(CAMERA + 0x300, &[0.0; 3]);
        world.put32(CAMERA + 0x314, 4f32.to_bits());
        world.put32(CAMERA + 0x2D0, 10f32.to_bits());
        let c = context(&mut random, &[CAMERA]);
        let what = format!("the hero at {hero:?}, {near}..{far}, rate {rate}, delay {delay}");
        let Some(target) = target else {
            unchanged(&mut world, Function::CombatDistance, &c, &what);
            continue;
        };
        let mut after = vec![(DAMPER, target), (DAMPER + 0x10, target)];
        if rate == 0.0 {
            after.push((DAMPER + 4, target));
        }
        known(&mut world, Function::CombatDistance, &c, &what, &after);
    }
    // The document's row for near = far: a distance equal to neither.
    world.put_singles(DAMPER, &[3.0, 3.0, 2.0, 0.25, 0.0, 0.5]);
    world.put_singles(CAMERA + 0x2E4, &[2.0, 2.0]);
    world.put_singles(CAMERA + 0x2F4, &[3.0, 0.0, 0.0]);
    let c = context(&mut random, &[CAMERA]);
    known(&mut world, Function::CombatDistance, &c, "near = far", &[(DAMPER, 0x4120_0000), (DAMPER + 0x10, 0x4120_0000)]);

    const TIME: u32 = CAMERA + 0x2E0;
    let thirtieth = 1f32 / 30.0;
    for (out, back, time, dt, time_after, target) in [
        (0.25, 0.5, 0f32, thirtieth, 0x3D08_8889, Some(0x405E_A00C)), (0.25, 0.5, 0.2, thirtieth, 0x3E6E_EEEF, Some(0x4097_6B54)),
        (0.25, 0.5, 0.25, 0.0, 0x3E80_0000, Some(0x40A0_0000)), (0.25, 0.5, 0.5, thirtieth, 0x3F08_8889, Some(0x407C_B487)),
        (0.25, 0.5, 1.0, thirtieth, 0x3F40_0000, Some(0x4040_0000)), (0.0, 0.0, 0.0, thirtieth, 0, None),
    ] {
        world.put_singles(DAMPER, &[9.0, 9.0, 2.0, 0.25, 0.0, 0.5]);
        world.put_singles(CAMERA + 0x2C4, &[0.25, 0.75, out, back, 5.0, 3.0, 3.0, time]);
        let mut c = context(&mut random, &[CAMERA]);
        c.fpr[1] = dt.into();
        let mut after = vec![(TIME, time_after)];
        after.extend(target.into_iter().flat_map(|target| [(DAMPER, target), (DAMPER + 0x10, target)]));
        known(&mut world, Function::RubberBandDistance, &c, &format!("{time} + {dt} of {out} + {back}"), &after);
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn crawl_normal_table() {
    let mut random = Random(0x3087_D548);
    let mut world = World::new(&mut random, CAMERA_REGIONS);
    let (one, minus, zero) = (0x3F80_0000, 0x8000_0000, 0);
    let words = |address: u32, words: [u32; 3]| [0, 1, 2].map(|i| (address + 4 * i as u32, words[i]));
    for (normal, right, forward) in [
        ([1.0f32, 0.0, 0.0], [zero, zero, one], [zero, one, zero]),
        ([0.0, 1.0, 0.0], [zero, zero, one | minus], [one, minus, zero]),
        ([0.0, 0.0, 1.0], [one | minus, zero, zero], [zero, one, minus]),
        ([0.6, 0.8, 0.0], [zero, zero, one | minus], [0x3F4C_CCCD, 0xBF19_999A, zero]),
        ([0.0, 0.0, 0.0], [zero, zero, one], [zero, zero, zero]),
    ] {
        world.put_singles(PAYLOAD, &normal);
        world.put_words(CAMERA + 0x170, &[0; 3]);
        let c = context(&mut random, &[CAMERA, PAYLOAD]);
        let n = normal.map(f32::to_bits);
        let after = [words(CAMERA + 0x164, n), words(CAMERA + 0x170, n), words(CAMERA + 0x17C, right), words(CAMERA + 0x188, forward)];
        known(&mut world, Function::CrawlNormal, &c, &format!("normal {normal:?}"), after.as_flattened());
    }
    for current in [1f32, f32::NAN] {
        world.put_singles(PAYLOAD, &[0.6, 0.8, 0.0]);
        world.put_singles(CAMERA + 0x170, &[0.0, 0.0, current]);
        let c = context(&mut random, &[CAMERA, PAYLOAD]);
        let after = words(CAMERA + 0x164, [0.6f32, 0.8, 0.0].map(f32::to_bits));
        known(&mut world, Function::CrawlNormal, &c, &format!("on a wall already, {current}"), &after);
    }
}

fn entry_at(player: u32, id: u32) -> u32 {
    ENTRIES + ENTRIES_SIZE * player + 0x30 * id
}

/// Players with pads and entries without any bindings.
fn players(world: &mut World, count: u32, bindings: u32) {
    world.put_words(STATE, &[0x4F, count, PLAYERS]);
    world.put32(BINDING_COUNT, bindings);
    world.put32(STATE + 0x57C0, 0x21);
    for player in 0..3 {
        world.put32(PLAYERS + 0x10 * player + 0xC, entry_at(player, 0));
        for id in 0..0x4F {
            world.put(entry_at(player, id) + 0x2F, &[0]);
        }
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn binding_tables() {
    let mut random = Random(0x3075_3DB8);
    let mut world = World::new(&mut random, INPUT_REGIONS);
    // A word of memory with some of its bytes changed.
    let bytes = |world: &World, address: u32, changes: &[(u32, u8)]| {
        let word = changes.iter().fold(world.get32(address), |word, &(at, byte)| {
            let shift = 24 - 8 * at;
            word & !(0xFF << shift) | u32::from(byte) << shift
        });
        (address, word)
    };
    let (dead_zone, scale) = (0.25f32, 2.0f32);
    let single = |random: &mut Random, player, index| {
        let mut c = context(random, &[player, 0x1D, 1, index, 0xABCD_0002]);
        (c.fpr[1], c.fpr[2]) = (dead_zone.into(), scale.into());
        c
    };
    let entry = entry_at(0, 0x1D);
    let slot = |n: u32| BINDINGS + 0x1C * n;
    assert_eq!((slot(0), slot(1), slot(0x31E)), (0x30A9_AA70, 0x30A9_AA8C, 0x30AA_01B8));
    for (before, group) in [(0, 0), (1, 1), (0x31E, 0)] {
        players(&mut world, 1, before);
        world.put(entry + 0x2F, &[group]);
        let c = single(&mut random, 0, 8 + u32::from(group));
        let (at, place) = (slot(before), entry + 8 * u32::from(group));
        let after = [
            (place, at), bytes(&world, place + 4, &[(0, 1)]), bytes(&world, entry + 0x2C, &[(3, group + 1)]),
            (at, 1), (at + 4, 8 + u32::from(group)), (at + 8, 0x3E80_0000), (at + 0x14, 0x4000_0000),
            bytes(&world, at + 0x18, &[(0, 0), (1, 2)]), (BINDING_COUNT, before + 1),
        ];
        known(&mut world, Function::AddBinding, &c, &format!("binding {before:#x}, group {group}"), &after);
    }
    for (player, before) in [(1, 0), (0, 0x31F), (0, 0xFFFF_FFFE)] {
        players(&mut world, 1, before);
        let c = single(&mut random, player, 8);
        unchanged(&mut world, Function::AddBinding, &c, &format!("player {player}, binding {before:#x}"));
    }

    let entry = entry_at(0, 0x2A);
    for (count, before) in [(2, 0), (0x101, 0), (2, 0x31D), (0, 5)] {
        players(&mut world, 1, before);
        let c = context(&mut random, &[0, 0x2A, SOURCE, count, 0x7777_1000]);
        let copied = count & 0xFF;
        let mut after = vec![
            (entry, slot(before)), bytes(&world, entry + 4, &[(0, copied as u8)]), (entry + 0x2C, bytes(&world, entry + 0x2C, &[(0, 0x10), (1, 0), (3, 1)]).1),
            (BINDING_COUNT, before + copied),
        ];
        for i in 0..copied {
            let (from, to) = (SOURCE + 0x1C * i, slot(before + i));
            after.extend([0x0, 0x4].map(|field| (to + field, world.get32(from + field))));
            // Random bits, but none that a signalling NaN is made of.
            for (field, value) in [(0x8, 0.5f32), (0xC, 1.5), (0x10, -2.5), (0x14, 3.5)] {
                world.put32(from + field, value.to_bits());
                after.push((to + field, value.to_bits()));
            }
            after.push(bytes(&world, to + 0x18, &[(0, world.get(from + 0x18)), (1, world.get(from + 0x19))]));
        }
        known(&mut world, Function::AddBindingGroup, &c, &format!("{count:#x} bindings from {before:#x}"), &after);
    }
    for (player, before) in [(0, 0x31E), (1, 0)] {
        players(&mut world, 1, before);
        let c = context(&mut random, &[player, 0x2A, SOURCE, 2, 0x1000]);
        unchanged(&mut world, Function::AddBindingGroup, &c, &format!("two bindings from {before:#x} for player {player}"));
    }

    players(&mut world, 2, 0x100);
    let mut after = vec![(BINDING_COUNT, 0x21)];
    for id in 0x1D..=0x4E {
        let entry = entry_at(0, id);
        let groups = id % 5;
        world.put(entry + 0x2F, &[groups as u8]);
        after.extend((0..groups).flat_map(|group| [(entry + 8 * group, 0), bytes(&world, entry + 8 * group + 4, &[(0, 0)])]));
        after.extend([(entry + 0x20, 0), (entry + 0x28, 0), bytes(&world, entry + 0x2C, &[(0, 0), (1, 0), (3, 0)])]);
    }
    let c = context(&mut random, &[0]);
    known(&mut world, Function::ClearBindings, &c, "player 0", &after);
    let c = context(&mut random, &[2]);
    unchanged(&mut world, Function::ClearBindings, &c, "a player who is not there");
}

/// The masks and the controls, as the document lists them.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn mapping_tables() {
    let mut random = Random(0x3084_4A98);
    let mut world = World::new(&mut random, INPUT_REGIONS);
    let all = 0xFFFF_FFFF;
    let mut main = vec![(0x12, all), (0, all), (1, all), (3, 3), (5, 3), (0xB, 3), (0xC, 3), (2, 3), (0x10, 0x8006)];
    main.extend((0x6..=0x9).map(|id| (id, 0x8006)));
    main.extend([0xA, 0xD, 0xE, 0xF].map(|id| (id, 0x8002)));
    main.extend((0x18..=0x1B).map(|id| (id, 2)));
    let mut game = main.clone();
    game.extend((0x1D..=0x45).filter(|&id| id != 0x42).chain([0x4E]).map(|id| (id, 0x10)));
    game.extend([0x46, 0x47, 0x49, 0x4A, 0x4B, 0x4C, 0x4D].map(|id| (id, 2)));
    game.push((0x48, 7));
    assert_eq!((main.len(), game.len()), (21, 21 + 41 + 8));
    for count in [0, 1, 3] {
        for (function, masks) in [(Function::MainMasks, &main), (Function::GameMasks, &game)] {
            players(&mut world, count, 0);
            let c = context(&mut random, &[CAMERA]);
            let after: Vec<_> = (0..count).flat_map(|player| masks.iter().map(move |&(id, mask)| (entry_at(player, id) + 0x28, mask))).collect();
            known(&mut world, function, &c, &format!("{count} players"), &after);
        }
    }

    let common = [
        (0x1D, 8), (0x1E, 9), (0x1F, 10), (0x20, 11), (0x21, 15), (0x22, 3), (0x2B, 0), (0x30, 0), (0x23, 2), (0x25, 1), (0x29, 4), (0x24, 1),
        (0x2E, 5), (0x31, 8), (0x2C, 3), (0x2D, 5), (0x32, 1), (0x33, 4), (0x34, 5), (0x35, 6), (0x36, 7), (0x3B, 0), (0x3C, 8), (0x3D, 9),
        (0x3E, 10), (0x3F, 11), (0x40, 19), (0x27, 2), (0x43, 0), (0x44, 4), (0x45, 15), (0x46, 8), (0x47, 9), (0x48, 13), (0x49, 5), (0x49, 4),
        (0x4A, 3), (0x4B, 8), (0x4C, 9), (0x4D, 11),
    ];
    let layouts: [&[(u32, &[u32])]; 3] = [&[(0x2A, &[4, 0]), (0x2F, &[7]), (0x41, &[6])], &[(0x2A, &[7]), (0x2F, &[6]), (0x41, &[14, 15])], &[]];
    for player in 0..2 {
        for (layout, own) in layouts.into_iter().enumerate() {
            let mut left: BTreeMap<u32, Vec<Vec<u32>>> = BTreeMap::new();
            let groups = common.iter().map(|&(id, index)| (id, vec![index])).chain(own.iter().map(|&(id, indices)| (id, indices.to_vec())));
            for (id, indices) in groups {
                left.entry(id).or_default().push(indices);
            }
            players(&mut world, 2, 0x55);
            world.put32(LAYOUTS + 4 * player, 77);
            let c = context(&mut random, &[CAMERA, player, layout as u32]);
            try_compare(&mut world, Function::MapGameplay, &c, true, None).unwrap_or_else(|error| panic!("layout {layout}: {error}"));
            assert_eq!(world.get32(LAYOUTS + 4 * player), [0, 1, 77][layout]);
            assert_eq!(world.get32(BINDING_COUNT), 0x21 + 40 + [4, 4, 0][layout]);
            for id in 0x1D..=0x4E {
                let entry = entry_at(player, id);
                let found: Vec<Vec<u32>> = (0..world.get(entry + 0x2F).into()).map(|group| {
                    let first = world.get32(entry + 8 * group);
                    (0..world.get(entry + 8 * group + 4).into()).map(|i| {
                        let binding = first + 0x1C * i;
                        let flags = if matches!(id, 0x3D | 0x3F) { 2 } else { 0 };
                        assert_eq!([0, 8, 0x14].map(|field| world.get32(binding + field)), [1, 0, 0], "ID {id:#x}");
                        assert_eq!([world.get(binding + 0x18), world.get(binding + 0x19)], [0, flags], "ID {id:#x}");
                        world.get32(binding + 4)
                    }).collect()
                }).collect();
                assert_eq!(found, left.remove(&id).unwrap_or_default(), "ID {id:#x} in layout {layout}");
            }
            assert!(left.is_empty());
        }
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn text_and_pad_tables() {
    let mut random = Random(0x3075_4C40);
    let mut world = World::new(&mut random, INPUT_REGIONS);
    for (icon, second, spaces, text) in [
        (0u64, 0x42, 0, &[][..]), (0x41, 0, 0, &[0x41, 0]), (0x41, 0x42, 0, &[0x41, 0x43, 0x42, 0]),
        (0x41, 0x42, 1, &[0x41, 0x20, 0x43, 0x20, 0x42, 0]), (0x41, 0x42, 0x100, &[0x41, 0x43, 0x42, 0]),
        (0x1_0000_0000, 0x42, 0, &[0, 0x43, 0x42, 0]), (0x1_0041, 0x1_0000, 1, &[0x41, 0]),
    ] {
        let mut c = context(&mut random, &[CAMERA, PAYLOAD, 0, second, spaces, 0x5555_0043]);
        c.gpr[5] = icon;
        let before: Vec<u32> = (0..3).map(|i| world.get32(PAYLOAD + 4 * i)).collect();
        let half = |i: usize| text.get(i).copied().unwrap_or(before[i / 2] >> (16 * (1 - i % 2)) & 0xFFFF);
        let after: Vec<_> = (0..text.len().div_ceil(2)).map(|i| (PAYLOAD + 4 * i as u32, half(2 * i) << 16 | half(2 * i + 1))).collect();
        let outcome = known(&mut world, Function::ButtonText, &c, &format!("{icon:#x}, {second:#x}, {spaces:#x}"), &after);
        assert_eq!(outcome.c.gpr[3], PAYLOAD.into());
        assert_eq!(outcome.stores.len(), text.len() * 2);
    }

    world.put32(PAYLOAD + 0x10, PAYLOAD + 0x40);
    world.put32(PAYLOAD + 0x44, PAYLOAD + 0x80);
    world.put_words(PAYLOAD + 0x80, &[0; 19]);
    world.put32(PAYLOAD + 0x80 + 20 * 4, 0x3F80_0000); // one past the end
    for (last, any) in [(0, 0), (0x8000_0000, 0), (1, 1), (0x7FC0_0000, 1)] {
        world.put32(PAYLOAD + 0x80 + 19 * 4, last);
        let c = context(&mut random, &[CAMERA, PAYLOAD, 1]);
        assert_eq!(unchanged(&mut world, Function::PadHasInput, &c, &format!("{last:#x}")).c.gpr[3], any);
    }

    world.put(TOKENS + 2 * 7, &[0xE1, 0x07]);
    for (kind, token) in [(1, 0xE107), (0, 0), (2, 0), (0xFFFF_FFFF, 0)] {
        world.put_words(PAYLOAD + 4, &[kind, 7]);
        let c = context(&mut random, &[CAMERA, PAYLOAD]);
        for function in [Function::MenuButton, Function::GameButton] {
            assert_eq!(unchanged(&mut world, function, &c, &format!("kind {kind:#x}")).c.gpr[3], token);
        }
    }
    let c = context(&mut random, &[CAMERA]);
    assert_eq!(unchanged(&mut world, Function::BaseBindingValue, &c, "any binding").c.fpr[1].to_bits(), 0);
    assert_eq!(unchanged(&mut world, Function::FinisherNo, &c, "").c.gpr[3], 0);
}

/// The small state methods, spelt out.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn state_methods() {
    let mut random = Random(0x3087_3388);
    let mut world = World::new(&mut random, CAMERA_REGIONS);
    let bits = |i: u32| (i as f32 + 0.5).to_bits();
    for i in 0..13 {
        world.put32(PREFAB + 4 * i, bits(i));
    }
    for i in 0..13 {
        world.put32(PAYLOAD + 4 * i, bits(100 + i));
    }
    let range = |to: u32, from: u32, count: u32| (0..count).map(move |i| (to + 4 * i, bits(from + i))).collect::<Vec<_>>();
    let mut reset = [range(CAMERA + 0xC4, 7, 3), range(CAMERA + 0xD0, 10, 3)].concat();
    reset.extend([0xB8, 0xBC, 0xC0].map(|offset| (CAMERA + offset, bits(6))));
    reset.extend([(CAMERA + 0xDC, 0), (CAMERA + 0xE0, 0x7F7F_FFFF)]);
    let mut third = reset.clone();
    third.extend((0..9).map(|i| (CAMERA + 0x238 + 4 * i, 0)));
    third.push((ACTIVE, world.get32(ACTIVE) & 0xFF00_FFFF));
    let with = |list: &[(u32, u32)], more: &[(u32, u32)]| [list, more].concat();
    let load = with(&reset, &range(CAMERA + 0x90, 1, 3));
    let loose = with(&third, &[0x2D8, 0x2D0, 0x2D4].map(|offset| (CAMERA + offset, 0)));
    let transition = with(&third, &[(CAMERA + 0x2C8, 0xFFFF_FFFF)]);
    let drop = [vec![(CAMERA + 0x9C, 0), (CAMERA + 0x90, 0x3E4C_CCCD)], range(CAMERA + 0x2E8, 101, 3), range(CAMERA + 0x2C4, 104, 9)].concat();
    world.put_words(CAMERA + 0x44, &range(0, 200, 3).iter().map(|x| x.1).collect::<Vec<_>>());
    world.put_words(CAMERA + 0x50, &range(0, 300, 3).iter().map(|x| x.1).collect::<Vec<_>>());
    let out = PAYLOAD + 0x100;
    let crawl = [501f32, 503.0, 505.0].map(f32::to_bits);
    let before = world.save();
    for (function, argument, after) in [
        (Function::CameraReset, 0, reset.clone()), (Function::CameraResetCopy, 0, reset), (Function::Camera3rdReset, 0, third),
        (Function::CameraLoad, 0, load), (Function::LooseReset, 0, loose), (Function::TransitionReset, 0, transition),
        (Function::CrawlDropStart, PAYLOAD, drop), (Function::FocusOffset, out, range(out, 300, 3)),
        (Function::CrawlFocusOffset, out, [0, 1, 2].map(|i| (out + 4 * i as u32, crawl[i])).to_vec()),
    ] {
        world.restore(&before);
        let c = context(&mut random, &[CAMERA, argument]);
        known(&mut world, function, &c, "", &after);
    }
    world.restore(&before);
    let c = context(&mut random, &[CAMERA, out]);
    world.put32(out, 5);
    let word = world.get32(CAMERA + 0x88);
    known(&mut world, Function::ReplaceFive, &c, "a 5", &[(out, word)]);
    for other in [4, 6, 0x8000_0005] {
        world.put32(out, other);
        unchanged(&mut world, Function::ReplaceFive, &c, "not a 5");
    }
}

// ==== any values ==============================================================

/// A camera in which every field is some number that suits it, with equal pairs
/// on purpose, and the registers for one call.
fn camera_case(random: &mut Random, world: &mut World, function: Function) -> PpuContext {
    for offset in (0x8..0x340).step_by(4) {
        let value = single(random, -8.0, 8.0);
        world.put32(CAMERA + offset, value);
    }
    for i in 0..13 {
        let value = [single(random, -8.0, 8.0), single(random, -8.0, 8.0)];
        world.put32(PREFAB + 4 * i, value[0]);
        world.put32(PAYLOAD + 4 * i, value[1]);
    }
    let flags: [u8; 4] = std::array::from_fn(|_| pick(random, &[0, 1, 1, 1, 0xFF]));
    world.put(ACTIVE, &flags);
    let mut c = context(random, &[CAMERA, PAYLOAD]);
    c.fpr[1] = seconds(random);
    let mut damper = [
        single(random, 0.0, 10.0), single(random, 0.0, 10.0), pick(random, &[0, 2f32.to_bits(), 0xBF80_0000, 0x8000_0000]),
        pick(random, &[0x3E80_0000, 0x3E80_0000, 0x3E80_0000, 0x7F7F_FFFF, 0]), pick(random, &[0, 0, 0x8000_0000, 0x4040_0000]), single(random, 0.0, 1.0),
    ];
    if one_in(random, 4) {
        damper[random.below(6) as usize] = pick(random, &SPECIAL);
    }
    world.put_words(DAMPER, &damper);
    let unit = |random: &mut Random| single(random, 0.0, 1.0);
    match function {
        Function::StepOrient => {
            let (a, b) = (unit(random), unit(random));
            world.put_words(CAMERA + 0x94, &[a, b]);
            let time = if one_in(random, 6) { 0x3F80_0000 } else { single(random, 0.0, 1.05) };
            let rate = if one_in(random, 6) { 0 } else { single(random, 0.0, 4.0) };
            world.put_words(EASE_TIME, &[time, rate]);
            for angle in [0, 4, 8] {
                if one_in(random, 5) {
                    let target = world.get32(CAMERA + 0x268 + angle);
                    let sign = if target << 1 == 0 { u32::from(one_in(random, 2)) << 31 } else { 0 }; // 0 = -0
                    world.put32(YAW + angle, target ^ sign);
                }
            }
        }
        Function::WrapYaw if one_in(random, 2) => {
            let yaw = pick(random, &[PI, 0xC049_0FDB, 0x40C9_0FDB, 0x4116_CBE4]).wrapping_add_signed(random.below(5) as i32 - 2);
            world.put32(YAW, yaw);
        }
        Function::ClampPitch => {
            let (a, b) = (single(random, -2.0, 0.0), single(random, 0.0, 2.0));
            let limits = if one_in(random, 8) { [b, a] } else { [a, b] };
            world.put_words(CAMERA + 0x1F8, &limits);
            if one_in(random, 3) {
                let limit = pick(random, &limits).wrapping_add_signed(random.below(3) as i32 - 1);
                world.put32(PITCH, limit);
            }
        }
        Function::CombatDistance => {
            let (near, far) = (single(random, 0.0, 4.0), single(random, 4.0, 9.0));
            world.put_words(CAMERA + 0x2E4, &[near, if one_in(random, 10) { near } else { far }]);
            if one_in(random, 3) {
                // Exactly at one of the limits.
                let distance = world.get32(CAMERA + 0x2E4 + 4 * random.below(2));
                world.put_words(CAMERA + 0x2F4, &[distance, 0, NAN, 0, 0, NAN]);
            }
        }
        Function::RubberBandDistance => {
            let (out, back) = (between(random, 0.0, 1.0), between(random, 0.0, 1.0));
            let times = match random.below(8) {
                0 => [out, back, out], 1 => [out, back, out + back], 2 => [0.0, 0.0, 0.0], 3 => [out, 0.0, out],
                _ => [out, back, between(random, 0.0, 1.5)],
            };
            world.put_singles(CAMERA + 0x2CC, &times[..2]);
            world.put_singles(CAMERA + 0x2E0, &times[2..]);
            let (a, b) = (unit(random), unit(random));
            world.put_words(CAMERA + 0x2C4, &[a, b]);
            if one_in(random, 6) {
                let value = pick(random, &SPECIAL);
                world.put32(CAMERA + 0x2C4 + 4 * random.below(8), value);
            }
        }
        Function::CrawlNormal => {
            // Two of these never change in the game. With NaNs in them, the order
            // of factors shows.
            let garbage = one_in(random, 8);
            for (i, axis) in [1f32, 0.0, 0.0, 0.0, 1.0, 0.0].into_iter().enumerate() {
                let value = if garbage { single(random, -1.0, 1.0) } else { axis.to_bits() };
                world.put32(X_AXIS + 4 * i as u32, value);
            }
            if !one_in(random, 5) {
                let nothing: [u32; 3] = std::array::from_fn(|_| pick(random, &[0, 0x8000_0000, 1, 0x1000_0000]));
                world.put_words(CAMERA + 0x170, &nothing);
            }
            match random.below(8) {
                0 => {
                    let same = single(random, -1.0, 1.0);
                    world.put_words(PAYLOAD, &[same, same]);
                }
                1 => (0..3).for_each(|i| world.put32(PAYLOAD + 4 * i, SPECIAL[random.below(6) as usize])),
                2 => (0..3).for_each(|i| world.put_singles(PAYLOAD + 4 * i, &[between(random, -2e-6, 2e-6)])),
                3 => (0..3).for_each(|i| world.put32(PAYLOAD + 4 * i, pick(random, &SPECIAL))),
                4 => c.gpr[4] = u64::from(CAMERA) + pick(random, &[0x164, 0x170, 0x17C, 0x188]),
                _ => {}
            }
        }
        Function::Camera3rdReset | Function::LooseReset | Function::TransitionReset if one_in(random, 4) => {
            // Always zeros in the game.
            (0..9).for_each(|i| world.put32(UNSET_BASIS + 4 * i, single(random, -1.0, 1.0)));
        }
        Function::FocusOffset | Function::CrawlFocusOffset => {
            let out = pick(random, &[PAYLOAD, PAYLOAD + 0x40, CAMERA + 0x44, CAMERA + 0x50, CAMERA + 0x54]);
            c.gpr[4] = high(random, out);
        }
        Function::ReplaceFive => {
            let word = pick(random, &[5, 5, 5, 4, 0, 0x0500_0000]);
            world.put32(PAYLOAD, word);
        }
        _ => {}
    }
    c
}

/// Input state that suits any function, and the registers for one call.
fn input_case(random: &mut Random, world: &mut World, function: Function) -> PpuContext {
    let bindings = match random.below(8) {
        0..3 => 0x31C + random.below(6),
        3 => pick(random, &[0xFFFF_FFFF, 0xFFFF_FFFE, 0xFFFF_FFF0, 0x8000_0000, 0xFFFF_FF00]),
        _ => random.below(0x320),
    };
    players(world, random.below(4), bindings);
    world.put32(STATE + 0x57C0, random.below(0x40));
    let player = random.below(4);
    let id = match random.below(8) { 0 => 0xFFFF_FFFF, 1 => 0x4F + random.below(4), _ => random.below(0x4F) };
    let known = player.min(2);
    for _ in 0..8 {
        let count = pick(random, &[0, 1, 2, 3, 4, 5, 7, 40, 255]);
        world.put(entry_at(known, random.below(0x4F)) + 0x2F, &[count]);
    }
    let count = pick(random, &[0, 1, 2, 3, 4, 5, 6, 255]);
    world.put(entry_at(known, 0).wrapping_add(id.wrapping_mul(0x30)) + 0x2F, &[count]);
    match function {
        Function::AddBinding => {
            let mut c = {
                let arguments = [player, id, random.below(3), random.below(24)];
                context(random, &arguments)
            };
            (c.fpr[1], c.fpr[2]) = (seconds(random), seconds(random));
            c
        }
        Function::AddBindingGroup => {
            for word in 0..4 * 7 {
                let value = single(random, -2.0, 2.0);
                world.put32(SOURCE + 4 * word, value);
            }
            let source = match random.below(6) {
                0 => BINDINGS + 0x1C * random.below(0x300), // from the table itself
                1 => BINDINGS.wrapping_add(bindings.min(0x31F).wrapping_mul(0x1C)).wrapping_sub(0x1C),
                _ => SOURCE,
            };
            let count = match random.below(8) { 0 => 0, 1 => 0xFF, 2 => random.next_u64() as u32, _ => random.below(5) };
            let flags = random.next_u64() as u32;
            context(random, &[player, id, source, count, flags])
        }
        Function::SetEntryMask => {
            let mask = random.next_u64() as u32;
            context(random, &[id, mask])
        }
        Function::ClearBindings => context(random, &[player]),
        Function::ButtonText => {
            let mut c = {
                let arguments = [CAMERA, PAYLOAD + random.below(8), 0, 0, 0, random.below(0x80)];
                context(random, &arguments)
            };
            c.gpr[5] = pick(random, &[0, 0x41, 0x1_0000, 1 << 63, 0xE107]);
            for register in [6, 7] {
                c.gpr[register] = pick(random, &[0, 1, 0x42, 0x100, 0x1_0000, 1 << 40, 0xFFFF_FFFF_FFFF_FFFF]);
            }
            c
        }
        Function::MenuButton | Function::GameButton => {
            let index = pick(random, &[0, 5, 23, 40, 0x8000_0003, 0x4000_0000, 0xFFFF_FFFF]);
            world.put_words(PAYLOAD + 4, &[pick(random, &[1, 1, 1, 0, 2, 0x0100_0000]), index]);
            context(random, &[CAMERA, PAYLOAD])
        }
        Function::PadHasInput => {
            let pad = random.below(4);
            world.put32(PAYLOAD + 0x10, PAYLOAD + 0x40);
            world.put32(PAYLOAD + 0x40 + 4 * pad, PAYLOAD + 0x80);
            let zeros: [u32; 20] = std::array::from_fn(|_| pick(random, &[0, 0x8000_0000]));
            world.put_words(PAYLOAD + 0x80, &zeros);
            if !one_in(random, 4) {
                let value = pick(random, &SPECIAL);
                world.put32(PAYLOAD + 0x80 + 4 * random.below(21), value);
            }
            {
                let arguments = [CAMERA, PAYLOAD, pad | pick(random, &[0, 0x4000_0000, 0xC000_0000])];
                context(random, &arguments)
            }
        }
        Function::MapGameplay => {
                let arguments = [CAMERA, player, pick(random, &[0, 0, 1, 1, 2, 0xFFFF_FFFF, 0x8000_0000])];
                context(random, &arguments)
            },
        _ => context(random, &[CAMERA, PAYLOAD]),
    }
}

/// Runs one function on many states. Returns in how many different ways it
/// stored something, as a sign of how much of it was reached.
fn fuzz(function: Function, regions: &'static [Range<u32>], case: fn(&mut Random, &mut World, Function) -> PpuContext) -> usize {
    let mut random = Random(0x2A00_0000 + function as u64);
    let mut world = World::new(&mut random, regions);
    let pristine = world.save();
    let count = if cfg!(debug_assertions) { 10_000 } else { 60_000 };
    let count = if matches!(function, Function::GameMasks | Function::MainMasks | Function::MapGameplay) { count / 4 } else { count };
    let mut ways: BTreeMap<Vec<u32>, u32> = BTreeMap::new();
    for i in 0..count {
        if i % 64 == 0 {
            world.restore(&pristine);
        }
        let c = case(&mut random, &mut world, function);
        let traced = i % 2 == 0;
        let before = world.save();
        match try_compare(&mut world, function, &c, traced, None) {
            Ok(outcome) if traced => *ways.entry(outcome.stores).or_default() += 1,
            Ok(_) => {}
            Err(error) => {
                world.restore(&before);
                let camera: Vec<_> = (0..0xD0).map(|i| format!("+{:x}={:x}", 4 * i, world.get32(CAMERA + 4 * i))).collect();
                panic!("{function:?} {i}, r3.. {:x?}, f1 {:#x}: {error}\ncamera {}", &c.gpr[3..9], c.fpr[1].to_bits(), camera.join(" "));
            }
        }
    }
    println!("{function:?}: {} comparisons, {} different sets of addresses stored to", world.compares, ways.len());
    ways.len()
}

/// One test for each function, so that they run side by side. The last number is
/// the least number of ways in which it has to have stored something.
macro_rules! fuzz_tests {
    ($regions:expr, $case:expr, $($name:ident: $function:ident $least:literal,)*) => {$(
        #[test]
        #[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
        fn $name() {
            let ways = fuzz(Function::$function, $regions, $case);
            assert!(ways >= $least, "only {ways}");
        }
    )*};
}
fuzz_tests! { CAMERA_REGIONS, camera_case,
    step_orient_fuzz: StepOrient 10, wrap_yaw_fuzz: WrapYaw 2, clamp_pitch_fuzz: ClampPitch 2,
    combat_distance_fuzz: CombatDistance 5, rubber_band_distance_fuzz: RubberBandDistance 5, crawl_normal_fuzz: CrawlNormal 2,
    camera_load_fuzz: CameraLoad 1, camera_reset_fuzz: CameraReset 1, camera_reset_copy_fuzz: CameraResetCopy 1,
    camera_3rd_reset_fuzz: Camera3rdReset 1, loose_reset_fuzz: LooseReset 1, transition_reset_fuzz: TransitionReset 1,
    focus_offset_fuzz: FocusOffset 5, crawl_focus_offset_fuzz: CrawlFocusOffset 5, replace_five_fuzz: ReplaceFive 2,
    crawl_drop_start_fuzz: CrawlDropStart 1, finisher_no_fuzz: FinisherNo 1,
}
fuzz_tests! { INPUT_REGIONS, input_case,
    add_binding_fuzz: AddBinding 100, add_binding_group_fuzz: AddBindingGroup 100, set_entry_mask_fuzz: SetEntryMask 100,
    clear_bindings_fuzz: ClearBindings 20, button_text_fuzz: ButtonText 8, release_pads_fuzz: ReleasePads 4,
    base_binding_value_fuzz: BaseBindingValue 1, menu_button_fuzz: MenuButton 1, game_button_fuzz: GameButton 1,
    pad_has_input_fuzz: PadHasInput 1, main_masks_fuzz: MainMasks 4, game_masks_fuzz: GameMasks 4, map_gameplay_fuzz: MapGameplay 20,
}

// ==== the comparison itself ===================================================

/// A result that is wrong in any one way fails. One that is only different in
/// scratch registers does not.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn a_wrong_result_is_caught() {
    type Fault = fn(&mut PpuContext, &mut World, &mut Vec<u32>);
    fn flip(f: &mut f64, bit: u32) {
        *f = f64::from_bits(f.to_bits() ^ 1 << bit);
    }
    fn byte(world: &mut World, address: u32) {
        world.put(address, &[world.get(address) ^ 1]);
    }
    let faults: [(&str, Fault); 25] = [
        ("r1", |c, _, _| c.gpr[1] ^= 16), ("r2", |c, _, _| c.gpr[2] ^= 1), ("r13", |c, _, _| c.gpr[13] ^= 1), ("r14", |c, _, _| c.gpr[14] ^= 1 << 63),
        ("r30", |c, _, _| c.gpr[30] ^= 1), ("r31", |c, _, _| c.gpr[31] ^= 1 << 32),
        ("f14", |c, _, _| flip(&mut c.fpr[14], 0)), ("f31, sign", |c, _, _| flip(&mut c.fpr[31], 63)),
        ("CR2", |c, _, _| c.cr ^= 1 << 23), ("CR3", |c, _, _| c.cr ^= 1 << 17), ("CR4", |c, _, _| c.cr ^= 1 << 12),
        ("LR", |c, _, _| c.lr ^= 4), ("v2", |c, _, _| c.vr[2].0[15] ^= 1), ("VRSAVE", |c, _, _| c.vrsave ^= 1), ("FPSCR", |c, _, _| c.fpscr ^= 1),
        ("thread", |c, _, _| c.thread_id ^= 1), ("reservation", |c, _, _| c.reserve_addr ^= 1),
        ("a byte of the camera", |_, w, _| byte(w, CAMERA + 0x277)), ("a byte after it", |_, w, _| byte(w, CAMERA + 0x340)),
        ("a byte before it", |_, w, _| byte(w, CAMERA - 1)), ("a byte of the argument", |_, w, _| byte(w, PAYLOAD + 0x15)),
        ("the stack below r1", |_, w, _| byte(w, FRAME - 0x10)), ("the stack above r1", |_, w, _| byte(w, FRAME + 0x10)),
        ("a store too many", |_, _, stores| stores.push(0x10_0000)), ("a store of the same value too many", |_, _, stores| stores.insert(0, CAMERA)),
    ];
    let scratch: [Fault; 9] = [
        |c, _, _| c.gpr[0] ^= 1, |c, _, _| c.gpr[4] ^= 1, |c, _, _| c.gpr[12] ^= 1, |c, _, _| flip(&mut c.fpr[0], 0),
        |c, _, _| flip(&mut c.fpr[13], 63), |c, _, _| c.cr ^= 0xFF00_0FFF, |c, _, _| c.ctr ^= 1, |c, _, _| c.xer ^= 1 << 29, |_, _, _| {},
    ];
    let mut random = Random(0xFA17_2A00);
    let (mut caught, mut passed) = (0, 0);
    for (functions, regions, case) in [
        (&CAMERA_FUNCTIONS[..], CAMERA_REGIONS, camera_case as fn(&mut Random, &mut World, Function) -> PpuContext),
        (&INPUT_FUNCTIONS[..], INPUT_REGIONS, input_case),
    ] {
        let mut world = World::new(&mut random, regions);
        for &function in functions {
            let c = case(&mut random, &mut world, function);
            let before = world.save();
            let mut run = |fault: Fault| {
                world.restore(&before);
                try_compare(&mut world, function, &c, true, Some(&fault)).map(|_| ())
            };
            for (name, fault) in faults {
                assert!(run(fault).is_err(), "{function:?} with a wrong {name} passed");
                caught += 1;
            }
            for fault in scratch {
                run(fault).unwrap_or_else(|error| panic!("{function:?} with other scratch registers: {error}"));
                passed += 1;
            }
            // The result, where there is one, and only there.
            for (register, fault) in [
                (Returns::R3, (|c, _, _| c.gpr[3] ^= 1) as Fault), (Returns::R3, |c, _, _| c.gpr[3] ^= 1 << 32), (Returns::F1, |c, _, _| flip(&mut c.fpr[1], 63)),
            ] {
                assert_eq!(run(fault).is_err(), register == returns(function), "{function:?}: {register:?}");
                *if register == returns(function) { &mut caught } else { &mut passed } += 1;
            }
        }
    }
    println!("faults: {caught} caught, {passed} harmless differences let through");
    assert_eq!((caught, passed), (30 * 25 + 5 * 2 + 1, 30 * 9 + 30 * 3 - 11));
}
