//! The 32 camera and input functions that call the engine: Rust against the
//! recompiled originals (step 2B of `docs/wave2_camera_input.md`).
//!
//! The engine and the methods are played here. Both versions have to make the
//! same calls in the same order, with the same arguments, the same stack pointer
//! and the same state of memory at each, leave the same memory, store to the same
//! addresses and return the same. The engine answers with odd numbers, changes
//! the camera or the input's tables in the middle of calls, puts other functions
//! into its tables, and calls the functions again from inside others.
//!
//! The arithmetic is the game's own on both sides: its vectors from GameLogic, and
//! below them `sinf` and the like from the EBOOT, with their tables. So the tests
//! need both images. Nothing of them is here.
//!
//! The port's mouse writes into a camera just before its update. `the_mouse_*`
//! does what `port/input_map.mm` does, at five frame rates.
#![cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), allow(dead_code, unused_imports))]

use Answer::*;
use differential::harness::{Function, Machine, Setting, call_with_engine};
use differential::{PpuContext, Random, Returns, difference_after_call};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

const CAMERAS: [Function; 27] = [
    Function::ReadStick, Function::YawTo, Function::PitchTo, Function::OrientTo, Function::TakeInput, Function::SetOrientation,
    Function::Track, Function::FollowYaw, Function::FollowPitch, Function::Roll, Function::LoadThird, Function::ThirdOnMessage,
    Function::UpdateThird, Function::CombatOnMessage, Function::UpdateCombat, Function::RubberBandOnMessage, Function::UpdateRubberBand,
    Function::SwingLimits, Function::UpdateWebSwing, Function::SmoothNormal, Function::AlignCrawl, Function::StartCrawl,
    Function::PlaceCrawl, Function::AimCrawl, Function::UpdateCrawl, Function::UpdateFocus, Function::StartCrawlCopy,
];
const INPUTS: [Function; 6] = [
    Function::InputTick, Function::InputBaseOnMessage, Function::InputMenuOnMessage, Function::InputGameOnMessage, Function::MenuBindingValue,
    Function::GameBindingValue,
];
fn returns(function: Function) -> Returns {
    use Function::*;
    match function {
        ReadStick | TakeInput | ThirdOnMessage | CombatOnMessage | RubberBandOnMessage | InputBaseOnMessage | InputMenuOnMessage
        | InputGameOnMessage => Returns::R3,
        YawTo | PitchTo | MenuBindingValue | GameBindingValue => Returns::F1,
        _ => Returns::Nothing,
    }
}
fn is_crawl(function: Function) -> bool {
    use Function::*;
    matches!(function, AlignCrawl | StartCrawl | StartCrawlCopy | PlaceCrawl | AimCrawl | UpdateCrawl)
}

// ==== memory ==================================================================

const TOC: u32 = 0x30A8_C7B0;
const EBOOT_TOC: u32 = 0x006A_2EB8;
const MEMORY_END: u32 = 0x30AB_A000;
const NONE: u32 = u32::MAX;

// Made up, above the EBOOT.
const LOW: u32 = 0x0100_0000;
const DESCRIPTORS: u32 = LOW + 0x1800;
const LIBRARY: u32 = LOW + 0x1A00;
/// Two tables of methods for a camera, then two for an input manager.
const METHODS: u32 = LOW + 0x1B00;
const METHOD_DESCRIPTORS: u32 = LOW + 0x1D00;
/// The camera, or the input manager.
const OBJECT: u32 = LOW + 0x2200;
const PREFABS: [u32; 2] = [LOW + 0x2600, LOW + 0x2700];
const CONFIGS: [u32; 2] = [LOW + 0x2800, LOW + 0x2900];
/// Point at those.
const CONFIG_CELLS: [u32; 2] = [LOW + 0x2A00, LOW + 0x2A04];
const VECTOR: u32 = LOW + 0x2A10;
const PAYLOAD: u32 = LOW + 0x2A80;
const TICK: u32 = LOW + 0x2AC0;
const PADS: u32 = LOW + 0x2B00;
const PAD_VALUES: [u32; 2] = [LOW + 0x2B20, LOW + 0x2B70];
/// Two tables of two players each, and four entries for each of the four.
const PLAYERS: [u32; 2] = [LOW + 0x2C00, LOW + 0x2C20];
const ENTRIES: u32 = LOW + 0x2C80;
const VALUES: [u32; 2] = [LOW + 0x3000, LOW + 0x3040];
const BINDINGS: u32 = LOW + 0x3080;
const FLICK_ROWS: u32 = LOW + 0x3240;
const FLICK_STATES: u32 = LOW + 0x3280;
/// The thread's own memory: `errno` is in there.
const THREAD: u32 = LOW + 0x3400 + 0x6FD0;
const STACK: Range<u32> = 0x0101_0000..0x0102_0000;
const FRAME: u32 = STACK.end - 0x200; // r1

const VISIBILITY: u32 = 0x30A2_AF4C;
const HERO: u32 = 0x30A2_AF54;
const STICK_ENABLED: u32 = 0x30A2_AFA8;
const FLICKS: u32 = 0x30A9_AA10;
const PAD_KEPT: u32 = 0x30A9_AA34;
const STATE: u32 = 0x30A9_AA38;
const NO_BINDING: u32 = STATE + 0x18;
const ACTIVE_PLAYERS: u32 = STATE + 0x57B8;
const FIRST_LOST: u32 = STATE + 0x57BC;
const UNSET_BASIS: u32 = 0x30AA_51A4;
const ZERO_VECTOR: u32 = 0x30AA_521C;
const INVERT_Y: u32 = 0x30AA_6E3C;
const INVERT_X: u32 = 0x30AA_6E3D;

/// What is compared. Stores go nowhere else, or the lists of them would differ.
const REGIONS: [Range<u32>; 7] = [
    LOW..LOW + 0x3800, 0x30A2_AF40..0x30A2_AFB0, 0x30A9_AA08..0x30A9_AA58, 0x30AA_01F0..0x30AA_0200, 0x30AA_5120..0x30AA_5250,
    0x30AA_6E38..0x30AA_6E40, 0x30AA_F9A0..0x30AA_F9A8,
];
/// The part of it that is compared at every call, too.
const WATCHED: [Range<u32>; 5] = [
    OBJECT..OBJECT + 0x400, PAYLOAD..FLICK_STATES + 0x40, 0x30A2_AF40..0x30A2_AFB0, 0x30A9_AA08..0x30A9_AA58, 0x30AA_01F0..0x30AA_0200,
];

/// What a function that is played answers with.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Word,
    Handle,
    Flag,
    Config,
    /// In f1: seconds, or an input's value.
    Seconds,
    Value,
}
/// A function that is played: its name, how many arguments it takes in registers
/// and in floating-point registers, where arguments point at so many words that it
/// reads, or writes, and its answer.
struct Known {
    name: &'static str,
    words: usize,
    singles: usize,
    reads: &'static [(usize, u32)],
    writes: &'static [(usize, u32)],
    answer: Answer,
}
const fn known(
    name: &'static str, words: usize, singles: usize, reads: &'static [(usize, u32)], writes: &'static [(usize, u32)], answer: Answer,
) -> Known {
    Known { name, words, singles, reads, writes, answer }
}

/// The engine's: the pointer to the table, and the place in it. Their addresses
/// are `ENGINE + index`, and 16 more for a second one of each.
const ENGINE: u32 = 0x4000_0000;
const ENGINE_FUNCTIONS: [(u32, u32, Known); 12] = [
    (0x30AA_5120, 0x00, known("Send", 4, 0, &[], &[], Word)),
    (0x30AA_5120, 0x28, known("SendSized", 6, 0, &[], &[], Word)),
    (0x30AA_5120, 0x54, known("Config", 2, 0, &[], &[], Config)),
    (0x30AA_5124, 0xE8, known("TargetPositions", 4, 0, &[], &[(2, 3), (3, 2)], Word)),
    (0x30AA_5140, 0x1C, known("FrameTime", 1, 0, &[], &[], Seconds)),
    (0x30AA_515C, 0x04, known("Resolve", 2, 0, &[], &[], Handle)),
    (0x30AA_515C, 0x3C, known("GetTransform", 6, 0, &[(2, 3), (3, 3), (4, 3), (5, 3)], &[(2, 3), (3, 3), (4, 3), (5, 3)], Word)),
    (0x30AA_515C, 0x44, known("SetTransform", 5, 0, &[(2, 3), (3, 3), (4, 3)], &[], Word)),
    (0x30AA_5168, 0x00, known("InputValue", 2, 0, &[], &[], Value)),
    (0x30AA_5168, 0x04, known("InputPressed", 2, 0, &[], &[], Flag)),
    (0x30AA_5168, 0x28, known("ActiveMask", 0, 0, &[], &[], Flag)),
    (0x30AA_5174, 0xC8, known("Velocity", 3, 0, &[(2, 3)], &[(2, 3)], Word)),
];
/// The module's own that stay as they are, by address.
const MODULE_FUNCTIONS: [(u32, Known); 20] = [
    (0x3087_1F2C, known("BaseUpdate", 1, 1, &[], &[], Word)),
    (0x3087_3DE8, known("BaseOnMessage", 3, 0, &[], &[], Word)),
    (0x3087_88C8, known("FindEnemy", 1, 1, &[], &[], Word)),
    (0x3077_B24C, known("IsHidden", 3, 0, &[(2, 3)], &[], Flag)),
    (0x3089_E9C0, known("AfterSwing1", 1, 1, &[], &[], Word)),
    (0x3089_ED3C, known("AfterSwing2", 1, 1, &[], &[], Word)),
    (0x309F_A884, known("Step27C", 1, 1, &[], &[], Word)),
    (0x3088_BF08, known("FocusParameters", 4, 1, &[(1, 3), (2, 3), (3, 7)], &[(1, 3), (2, 3), (3, 13)], Word)),
    (0x3088_B16C, known("LimitLook", 4, 0, &[(2, 9), (3, 3)], &[(1, 1)], Word)),
    (0x3089_9440, known("TurnToLook", 3, 0, &[(1, 3), (2, 3)], &[], Word)),
    (0x3089_9498, known("TurnToEye", 2, 0, &[(1, 3)], &[], Word)),
    (0x3089_9410, known("TurnSpeed", 1, 1, &[], &[], Word)),
    (0x3089_9B60, known("TurnApply", 3, 1, &[], &[], Word)),
    (0x3089_93D8, known("TurnStep", 3, 1, &[], &[], Word)),
    (0x3089_946C, known("TurnSet", 2, 0, &[(1, 9)], &[], Word)),
    (0x3072_9A24, known("SetFieldOfView", 4, 4, &[], &[], Word)),
    (0x3072_D71C, known("Destroy", 1, 0, &[], &[], Word)),
    (0x3072_D7D0, known("Create", 1, 0, &[], &[], Handle)),
    (0x3083_4E7C, known("PauseChanged", 1, 0, &[], &[], Word)),
    (0x3078_72C4, known("InputBase", 3, 0, &[], &[], Word)),
];
/// A camera's methods, by their place in the table, and an input manager's. The
/// addresses are `METHOD + 0x100 * table + place`.
const METHOD: u32 = 0x4100_0000;
const CAMERA_METHODS: [(u32, Known); 8] = [
    (0x40, known("PlaceTarget", 3, 0, &[], &[(1, 3), (2, 9)], Word)),
    (0x54, known("AvoidWalls", 5, 2, &[(3, 3), (4, 3)], &[(4, 3)], Word)),
    (0x5C, known("UpdateOrbit", 1, 0, &[], &[], Word)),
    (0x64, known("Place", 1, 0, &[], &[], Word)),
    (0x68, known("FollowYaw", 1, 1, &[], &[], Word)),
    (0x6C, known("FollowPitch", 1, 1, &[], &[], Word)),
    (0x70, known("AfterPlace", 1, 1, &[], &[], Word)),
    (0x74, known("Roll", 1, 1, &[], &[], Word)),
];
const INPUT_METHODS: [(u32, Known); 8] = [
    (0x18, known("PreparePlayer", 3, 0, &[], &[], Word)),
    (0x1C, known("BindingValue", 5, 0, &[], &[], Value)),
    (0x20, known("Prepare", 2, 0, &[], &[], Word)),
    (0x24, known("ButtonToken", 2, 0, &[], &[], Word)),
    (0x34, known("AfterMapping", 1, 0, &[], &[], Word)),
    (0x38, known("ReleasePads", 1, 0, &[], &[], Word)),
    (0x3C, known("MapGameplay", 3, 0, &[], &[], Word)),
    (0x40, known("SetMasks", 1, 0, &[], &[], Word)),
];

struct World {
    memory: Vec<u64>,
    compares: u64,
}
type Regions = Vec<Vec<u64>>;

impl World {
    /// The two modules, and an engine that can be called.
    fn new() -> Self {
        let mut world = Self { memory: vec![0; MEMORY_END as usize / 8], compares: 0 };
        let (Some(module), Some(eboot)) = (option_env!("GAMELOGIC_IMAGE"), option_env!("EBOOT_IMAGE")) else {
            panic!("the tests are ignored without the images")
        };
        world.put(0x3000_0000, &std::fs::read(module).unwrap());
        // Its two segments that are loaded.
        let eboot = std::fs::read(eboot).unwrap();
        world.put(0x0001_0000, &eboot[..0x66_9B68]);
        world.put(0x0068_0000, &eboot[0x67_0000..0x67_0000 + 0x3_EA20]);
        // sqrtf, acosf, cosf and sinf, as the loader binds them.
        let imports = [(0x30A0_B860, 0x004A_D8C8), (0x30A0_B868, 0x0049_D4F0), (0x30A0_B84C, 0x004A_3510), (0x30A0_B848, 0x004A_D6A4)];
        for (i, (cell, function)) in (0..).zip(imports) {
            world.put32(cell, LIBRARY + 8 * i);
            world.put_words(LIBRARY + 8 * i, &[function, EBOOT_TOC]);
        }
        for (i, (cell, place, _)) in (0..).zip(&ENGINE_FUNCTIONS) {
            let table = LOW + 0x40 * (cell - 0x30AA_5120);
            world.put32(*cell, table);
            world.put32(table + place, DESCRIPTORS + 8 * i);
            for other in [0, 16] {
                world.put_words(DESCRIPTORS + 8 * (i + other), &[ENGINE + i + other, 0x0070_0000 + i + other]);
            }
        }
        for (table, i) in (0..4).flat_map(|table| (0..0x20).map(move |i| (table, i))) {
            let descriptor = METHOD_DESCRIPTORS + 0x100 * table + 8 * i;
            world.put32(METHODS + 0x80 * table + 4 * i, descriptor);
            world.put_words(descriptor, &[METHOD + 0x100 * table + 4 * i, 0x0071_0000 + table]);
        }
        // What the module makes at its start.
        world.put_words(0x30AA_5234, &[1f32.to_bits(), 0, 0, 0, 1f32.to_bits(), 0]);
        world.put_words(UNSET_BASIS, &[0; 9]);
        world.put_words(ZERO_VECTOR, &[0; 3]);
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
    fn put_single(&mut self, address: u32, number: f32) {
        self.put32(address, number.to_bits());
    }
    fn get(&self, address: u32) -> u8 {
        self.memory[address as usize / 8].to_ne_bytes()[address as usize % 8]
    }
    fn get32(&self, address: u32) -> u32 {
        u32::from_be_bytes(std::array::from_fn(|i| self.get(address + i as u32)))
    }
    fn single(&self, address: u32) -> f32 {
        f32::from_bits(self.get32(address))
    }
    fn save(&self) -> Regions {
        REGIONS.map(|r| self.memory[r.start as usize / 8..r.end as usize / 8].to_vec()).into()
    }
    fn restore(&mut self, saved: &Regions) {
        for (range, words) in REGIONS.into_iter().zip(saved) {
            self.memory[range.start as usize / 8..range.end as usize / 8].copy_from_slice(words);
        }
        self.memory[(FRAME - 0x2000) as usize / 8..STACK.end as usize / 8].fill(CANARY);
    }
}
const CANARY: u64 = 0x5AA5_5AA5_5AA5_5AA5;

// ==== numbers =================================================================

const PI: u32 = 0x4049_0FDB;
const NEVER: u32 = 0x7F7F_FFFF;
const SPECIAL: [u32; 44] = [
    0, 0x8000_0000, 0x3F80_0000, 0xBF80_0000, 0x3F7F_FFFF, 0x3F80_0001, // zeros, and around 1
    0x7F80_0000, 0xFF80_0000, 0x7FC0_0000, 0xFFC0_0000, 0x7FC1_2345, 0xFFC5_4321, 0x7F80_0001, 0xFFA0_0010, // infinities, NaNs
    1, 0x8000_0001, 0x807F_FFFF, 0x0080_0000, NEVER, 0xFF7F_FFFF, // subnormals, the smallest and largest
    0x3D08_8889, 0x3C88_8889, 0x3C08_8889, // 1/30, 1/60, 1/120
    PI, PI + 1, 0xC049_0FDB, 0xC049_0FDC, 0x3FC9_0FDB, 0xBFC9_0FDB, // around pi, pi / 2
    0x3A83_126E, 0x3A83_126F, 0x3A83_1270, 0xBA83_126F, 0xBA83_1270, // around 0.001
    0x3C23_D709, 0x3C23_D70A, 0x3C23_D70B, 0xBC23_D70A, // around 0.01
    0x3586_37BD, 0x3E80_0000, 0x3DCC_CCCD, 0x3F19_999A, 0x3F91_361E, 0xBFB2_B8C3, // 1e-6, 0.25, 0.1, 0.6, the crawl's limits
];

fn one_in(random: &mut Random, n: u32) -> bool {
    random.below(n) == 0
}
fn pick<T: Copy>(random: &mut Random, values: &[T]) -> T {
    values[random.below(values.len() as u32) as usize]
}
fn word(random: &mut Random) -> u32 {
    random.next_u64() as u32
}
fn between(random: &mut Random, low: f32, high: f32) -> f32 {
    low + (high - low) * (random.below(1 << 24) as f32 / (1 << 24) as f32)
}
/// A single: one in eight special, the rest up to `most` either way.
fn single(random: &mut Random, most: f32) -> u32 {
    if one_in(random, 8) { pick(random, &SPECIAL) } else { between(random, -most, most).to_bits() }
}
/// One that is small, or a NaN. A `CameraCrawl` takes a turn off its yaw until it
/// is small, and never ends with an infinity.
fn small(random: &mut Random, most: f32) -> u32 {
    let bits = single(random, most);
    if f32::from_bits(bits).abs() > most { pick(random, &[0, 0x7FC1_2345, 0x3F80_0000]) } else { bits }
}
/// For a floating-point register: rarely bits that are not a single's.
fn number(random: &mut Random, most: f32) -> f64 {
    match random.below(24) {
        0 => f64::from_bits(random.next_u64()),
        1 => f64::from_bits(pick(random, &[0x7FF0_0000_0000_0001, 0xFFF8_0000_1000_0000, 0x7FFF_FFFF_FFFF_FFFF])),
        _ => f64::from(f32::from_bits(single(random, most))),
    }
}
fn seconds(random: &mut Random) -> f64 {
    match random.below(8) {
        0 => number(random, 0.1),
        1 => 0.0,
        _ => f64::from(f32::from_bits(pick(random, &[0x3D08_8889, 0x3C88_8889, 0x3C08_8889, 0x3A83_126F]))),
    }
}
/// Garbage in the half of a register that an address or a 32-bit number leaves.
fn high(random: &mut Random, low: u32) -> u64 {
    if one_in(random, 4) { low.into() } else { random.next_u64() << 32 | u64::from(low) }
}

/// Fields that decide what happens, and values that do. A field has one of them in
/// half of the cases, and any number otherwise.
const FIELDS: [(u32, &[u32]); 60] = [
    (0x40, &[NONE, 0x4001]), (0xB4, &[0, 0x0000_0100, NONE]),
    (0x164, &[0, 0x3F80_0000]), (0x168, &[0, 0x3F80_0000]), (0x16C, &[0]), // for a CameraCrawl its new normal, and
    (0x170, &[0, 0x3F80_0000]), (0x174, &[0, 0x3F7F_FFFF, 0x3F80_0000]), (0x178, &[0]), // the old one
    (0x188, &[0, 0x3F80_0000]), (0x18C, &[0]), (0x190, &[0, 0x3F80_0000]),
    // The distance.
    (0x1D0, &[0x4040_0000, 0x3F80_0000]), (0x1D4, &[0x4040_0000, 0x3F80_0000]), (0x1D8, &[0, 0x3C23_D70A, 0x3BA3_D70A, 0x4000_0000, 0xBF80_0000]),
    (0x1DC, &[0, NEVER, 0x3D08_8889, 0x3C00_0000, 0x3F80_0000]), (0x1E0, &[0x4040_0000, 0x3F80_0000, 0]), (0x1E4, &[0, 0x3E80_0000]),
    (0x1F0, &[0, 0x3E80_0000]), (0x1F4, &[0]), (0x1F8, &[0xBF80_0000]), (0x1FC, &[0x3F80_0000]),
    (0x200, &[0x4000_0000, 0]), (0x204, &[0x3F80_0000]), (0x208, &[0, 0x4080_0000]), (0x20C, &[0, 0x4080_0000]),
    (0x214, &[0, 0x4000_0000]), (0x218, &[0, 0x4000_0000, 0xC000_0000]), (0x224, &[0, 0x3F00_0000]), (0x22C, &[0, 0x4080_0000]),
    (0x230, &[0, 0x0100_0000, 0x0080_0000, 0x0200_0000, 0x2000_0000]),
    (0x268, &[0x3F80_0000]), (0x26C, &[0x3F80_0000]), (0x274, &[0x3F80_0000, 0]), (0x278, &[0x3F80_0000, 0]),
    (0x280, &[0, 0x8000_0000, 0x3F80_0000]), (0x284, &[0, 0x8000_0000, 0x3F80_0000]),
    (0x294, &[0, 0x3E80_0000]), (0x298, &[0, 0xBF80_0000, 0x3C00_0000, 0xBF80_0000, 0xBF80_0000]),
    (0x29C, &[0xFF7F_FFFF, 0x3E80_0000, 0x3E75_C28F, 0]),
    (0x2A4, &[0, 0xBF80_0000, 0x3FC9_0FDB]), (0x2A8, &[0, 0xBF80_0000]), (0x2AC, &[0, 0x4000_0000, 0xBF80_0000]),
    (0x2B0, &[NEVER, 0, 0x3D08_8889, 0x3F80_0000, 0x3F80_0000]), (0x2B4, &[NONE, 0x7001, 0x7001]), (0x2B8, &[0, 0x0100_0000]),
    (0x2BC, &[0, 0x0100_0000, 0x0100_0100, 0x0001_0100, 0x0000_0100, 0x0201_8000]), (0x2C0, &[0, 0x0100_0000]),
    // Combat, and the first four of a rubber band.
    (0x2CC, &[0x3E80_0000]), (0x2D0, &[0x3F00_0000]), (0x2D8, &[0x3F00_0000, 0]), (0x2E0, &[0, 0x3E00_0000]),
    (0x2EC, &[0x0001_0100, 0x0001_0101, 0]), (0x2F0, &[0, 0x3E80_0000, 0xBF80_0000]), (0x2F8, &[0, 0x0100_0000]),
    (0x30C, &[NONE, 0x8001, 0x8001]), (0x310, &[0x4040_0000]), (0x314, &[0x4040_0000]), (0x31C, &[0, NEVER, 0x3D08_8889]),
    (0x330, &[0, 0xBF80_0000, 0x3D00_0000, 0xBF80_0000]), (0x334, &[0, 0xBF80_0000, 0x3D00_0000]),
];
const CRAWL_ANGLES: [u32; 4] = [0x194, 0x198, 0x19C, 0x1A0];

/// A value for the camera's word at `offset`.
fn field(random: &mut Random, function: Function, offset: u32) -> u32 {
    match offset {
        0 => METHODS + pick(random, &[0, 0, 0, 0x80]),
        4 => pick(random, &PREFABS),
        0x2E4 if matches!(function, Function::SwingLimits | Function::UpdateWebSwing) => pick(random, &CONFIG_CELLS),
        _ if is_crawl(function) && CRAWL_ANGLES.contains(&offset) => small(random, 40.0),
        _ => match FIELDS.iter().find(|f| f.0 == offset) {
            Some((_, values)) if one_in(random, 2) => pick(random, values),
            _ => single(random, 4.0),
        },
    }
}

fn random_camera(world: &mut World, random: &mut Random, function: Function) {
    for offset in (0..0x400).step_by(4) {
        world.put32(OBJECT + offset, field(random, function, offset));
    }
    match random.below(8) {
        0 => world.put_words(OBJECT + 0x238, &[0; 9]), // no orbit
        1 => world.put_words(OBJECT + 0x238, &[0, 0x8000_0000, 0, 0, 0, 0, 0, 0, pick(random, &[0, 1])]),
        2 => world.put_words(OBJECT + 0x238, &[1f32.to_bits(), 0, 0, 0, 1f32.to_bits(), 0, 0, 0, 1f32.to_bits()]),
        _ => {}
    }
    if one_in(random, 4) {
        for i in 0..3 {
            // The normal is nearly the new one, or is.
            let part = world.get32(OBJECT + 0x164 + 4 * i);
            world.put32(OBJECT + 0x170 + 4 * i, part ^ pick(random, &[0, 0, 1, 0x100, 0x2000]));
        }
    }
    for address in PREFABS.into_iter().chain(CONFIGS) {
        for offset in (0..0x100).step_by(4) {
            // Angles in degrees, and words that are flags.
            let most = pick(random, &[180.0, 2.0]);
            let value = if one_in(random, 3) { 0 } else { single(random, most) };
            world.put32(address + offset, value);
        }
    }
    for cell in CONFIG_CELLS {
        world.put32(cell, pick(random, &CONFIGS));
    }
    for i in 0..0x1C {
        world.put32(VECTOR + 4 * i, single(random, 2.0));
    }
    for i in 0..0x10 {
        world.put32(PAYLOAD + 4 * i, single(random, 2.0));
    }
    if one_in(random, 6) {
        world.put_words(VECTOR, &[0, 0x8000_0000, 0]);
    }
    for address in [VISIBILITY, VISIBILITY + 4, 0x30AA_F9A4] {
        world.put32(address, word(random));
    }
    world.put32(HERO, pick(random, &[NONE, 0x4001, 0x4001, 0x4001]));
    world.put(STICK_ENABLED, &[pick(random, &[0, 1, 1, 1, 0x80])]);
    world.put(INVERT_Y, &[pick(random, &[0, 0, 1]), pick(random, &[0, 0, 0xFF])]);
}

const ENTRY_FLAGS: [u16; 10] = [0, 0, 0x1000, 0x8000, 0x9000, 0x2000, 0x3000, 0x800, 0x400, 0x4400];
fn entry_word(random: &mut Random, offset: u32) -> u32 {
    match offset {
        0 | 8 | 0x10 | 0x18 => if one_in(random, 8) { NO_BINDING } else { BINDINGS + 0x1C * random.below(12) },
        4 | 0xC | 0x14 | 0x1C => pick(random, &[0u32, 1, 1, 2, 3, 4]) << 24 | word(random) >> 8,
        0x28 => pick(random, &[0x10, 0x10, 0x10, 0x10, 2, 0, NONE]),
        0x2C => {
            let flags = if one_in(random, 4) { word(random) as u16 } else { pick(random, &ENTRY_FLAGS) };
            u32::from(flags) << 16 | random.below(4) << 8 | pick(random, &[0u32, 1, 1, 2, 3, 4])
        }
        _ => single(random, 1.0),
    }
}
fn binding_word(random: &mut Random, offset: u32) -> u32 {
    match offset {
        0 => pick(random, &[1, 1, 1, 1, 2, 2, 0, 3]),
        4 => random.below(20),
        0x18 => {
            let flags = (0..16).filter(|_| one_in(random, 7)).fold(0u32, |flags, bit| flags | 1 << bit);
            (if one_in(random, 3) { 0 } else { flags }) << 16 | word(random) >> 16
        }
        _ => single(random, 1.0),
    }
}

fn random_input(world: &mut World, random: &mut Random) {
    for offset in (0..0x100).step_by(4) {
        world.put32(OBJECT + offset, word(random));
    }
    world.put32(OBJECT, METHODS + 0x100 + pick(random, &[0, 0, 0, 0x80]));
    world.put(OBJECT + 0x25, &[pick(random, &[0, 1, 0x80])]);
    world.put32(OBJECT + 0x98, pick(random, &[0, 0x6001]));
    for i in 0..4 {
        let flags = word(random) & !3 | pick(random, &[0, 0, 1, 1, 2]);
        world.put_words(PLAYERS[0] + 0x10 * i, &[word(random), pick(random, &[0, 1, 0, 1, 0xFF]), flags, ENTRIES + 0xC0 * i]);
        world.put32(FLICKS + 4 + 4 * i, if i < 2 { FLICK_STATES + 0x20 * i } else { word(random) });
    }
    for (i, offset) in (0..16).flat_map(|i| (0..0x30).step_by(4).map(move |offset| (i, offset))) {
        world.put32(ENTRIES + 0x30 * i + offset, entry_word(random, offset));
    }
    for (i, offset) in (0..16).flat_map(|i| (0..0x1C).step_by(4).map(move |offset| (i, offset))) {
        world.put32(BINDINGS + 0x1C * i + offset, binding_word(random, offset));
    }
    for i in 0..0x20 {
        world.put32(VALUES[0] + 4 * i, single(random, 1.0));
    }
    for i in 0..0x28 {
        world.put32(PAD_VALUES[0] + 4 * i, if one_in(random, 2) { single(random, 1.0) } else { between(random, 0.0, 1.0).to_bits() });
    }
    world.put_words(PADS, &PAD_VALUES);
    for i in 0..4 {
        let limits = [0; 2].map(|_| if one_in(random, 3) { 0 } else { single(random, 0.5) & 0x7FFF_FFFF });
        world.put_words(FLICK_ROWS + 0x10 * i, &[single(random, 0.6), limits[0], limits[1], word(random) & !3 | random.below(4)]);
    }
    for i in 0..0x10 {
        world.put32(FLICK_STATES + 4 * i, single(random, 0.5));
    }
    let count = random.below(5);
    world.put_words(FLICKS, &[FLICK_ROWS]);
    world.put_words(STATE, &[count, 2, if one_in(random, 16) { 0 } else { PLAYERS[0] }]);
    world.put32(NO_BINDING, if one_in(random, 2) { 0 } else { 1 });
    world.put(PAD_KEPT, &[pick(random, &[0, 1, 0x80])]);
    world.put32(ACTIVE_PLAYERS, pick(random, &[1, 1, 2, 2, 0]));
    world.put32(FIRST_LOST, word(random));
    for i in 0..0x10 {
        world.put32(PAYLOAD + 4 * i, word(random));
    }
    world.put_words(TICK, &[word(random), word(random), 0, 0, PADS, 0, VALUES[0], 0]);
}

/// Somebody changes something in the middle of a call.
fn change(m: &Machine, random: &mut Random, function: Function) {
    if INPUTS.contains(&function) {
        // Without players there is nothing to change for them, and nothing to read.
        match random.below(12) {
            0 => m.write32(OBJECT, METHODS + 0x100 + pick(random, &[0, 0x80])),
            1 => m.write32(STATE, random.below(5)),
            2 => m.write32(STATE + 8, pick(random, &PLAYERS)),
            3 => m.write32(TICK + 0x18, pick(random, &VALUES)),
            4 => m.write32(PLAYERS[0] + 0x10 * random.below(4) + 8, pick(random, &[0, 1, 1, 2])),
            5 => m.write(OBJECT + 0x25, [pick(random, &[0u8, 1])]),
            6 => m.write32(OBJECT + 0x98, pick(random, &[0, 0x6002])),
            7 => m.write32(ACTIVE_PLAYERS, random.below(3)),
            8 | 9 => {
                let offset = 4 * random.below(12);
                m.write32(ENTRIES + 0x30 * random.below(16) + offset, entry_word(random, offset));
            }
            10 => m.write32(FLICK_STATES + 4 * random.below(16), single(random, 0.5)),
            _ => {
                let offset = 4 * random.below(7);
                m.write32(BINDINGS + 0x1C * random.below(16) + offset, binding_word(random, offset));
            }
        }
        return;
    }
    match random.below(10) {
        0 => m.write32(HERO, pick(random, &[NONE, 0x4001, 0x4002])),
        1 => m.write(pick(random, &[STICK_ENABLED, INVERT_Y, INVERT_X]), [pick(random, &[0u8, 1])]),
        2 => m.write32(pick(random, &PREFABS) + 4 * random.below(0x40), single(random, 2.0)),
        3 => m.write32(pick(random, &CONFIGS) + 4 * random.below(0x40), single(random, 90.0)),
        4 => m.write32(pick(random, &CONFIG_CELLS), pick(random, &CONFIGS)),
        5 => {
            let offset = pick(random, &[0u32, 4]);
            m.write32(OBJECT + offset, field(random, function, offset));
        }
        6 | 7 => {
            let offset = pick(random, &FIELDS).0;
            m.write32(OBJECT + offset, field(random, function, offset));
        }
        _ => {
            let offset = 4 * random.below(0xD0);
            m.write32(OBJECT + offset, field(random, function, offset));
        }
    }
}

// ==== the engine ==============================================================

/// Everything about one call that a callee could see, and that has a meaning: not
/// the scratch registers, and not LR.
#[derive(Clone, Debug, PartialEq)]
struct Call {
    name: &'static str,
    target: u32,
    stack: u64,
    toc: u64,
    words: Vec<u32>,
    singles: Vec<u64>,
    /// What it reads through its arguments.
    read: Vec<u32>,
    /// All memory that is watched, at this moment.
    memory: u64,
}

/// What an engine without surprises answers.
#[derive(Clone, Default)]
struct Told {
    inputs: BTreeMap<u32, f32>,
    pressed: bool,
    velocity: [f32; 3],
    /// One after the other, for the bindings.
    values: Vec<f32>,
    delta: f32,
    /// The limits of a `CameraFocus`: how fast, yaw, pitch, field of view.
    focus: [f32; 4],
    /// Whether the methods that are under test do what they do in the game.
    real: bool,
    /// The call that does not keep r31, or f31, counted from 1.
    rude: usize,
    rude_float: bool,
}

struct Play {
    function: Function,
    calls: Vec<Call>,
    random: Option<Random>,
    told: Told,
    entered: u32,
    depth: u32,
}

fn find(target: u32) -> &'static Known {
    static ENGINES: [(u32, u32, Known); 12] = ENGINE_FUNCTIONS;
    static MODULES: [(u32, Known); 20] = MODULE_FUNCTIONS;
    static METHODS: [[(u32, Known); 8]; 2] = [CAMERA_METHODS, INPUT_METHODS];
    let place = |list: &'static [(u32, Known)], at: u32| list.iter().find(|f| f.0 == at).map(|f| &f.1);
    match target {
        ENGINE..0x4000_0020 => ENGINES.get(target as usize & 15).map(|f| &f.2),
        METHOD..0x4100_0400 => place(&METHODS[(target >> 9 & 1) as usize], target & 0xFF),
        _ => place(&MODULES, target),
    }
    .unwrap_or_else(|| panic!("a call of {target:#x}"))
}

fn play(play: &RefCell<Play>, m: &mut Machine, target: u32) {
    let known = find(target);
    let mut words: Vec<u32> = m.c.gpr[3..3 + known.words].iter().map(|&r| r as u32).collect();
    // A number takes the place of a word among the arguments. The originals leave
    // anything in that register.
    match known.name {
        "AvoidWalls" => words[1..3].fill(0),
        "TurnApply" | "TurnStep" => words[1] = 0,
        "SetFieldOfView" => words[2] = 0,
        _ => {}
    }
    let singles: Vec<u64> = m.c.fpr[1..1 + known.singles].iter().map(|f| f.to_bits()).collect();
    let mut read: Vec<u32> = known.reads.iter().filter(|r| words[r.0] != 0)
        .flat_map(|&(i, count)| (0..count).map(move |w| (i, w))).map(|(i, w)| m.read32(words[i] + 4 * w)).collect();
    if known.name == "FocusParameters" {
        read[6] = 0; // the first word is not cleared
    }
    let memory = WATCHED.into_iter().flat_map(|r| r.step_by(8)).fold(0u64, |hash, a| {
        (hash ^ u64::from_ne_bytes(m.read(a))).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29)
    });
    let call = Call { name: known.name, target, stack: m.c.gpr[1], toc: m.c.gpr[2], words, singles, read, memory };
    let index = {
        let mut p = play.borrow_mut();
        p.calls.push(call.clone());
        assert!(p.calls.len() < 20_000, "it does not end");
        p.calls.len() as u64
    };
    assert_eq!(m.c.gpr[1] % 16, 0, "{}: the stack is not aligned", known.name);

    let random = play.borrow_mut().random.take();
    let (result, single) = match random {
        Some(random) => at_random(play, m, known, &call.words, random),
        None => as_told(play, m, known, &call),
    };
    // Whatever a callee may overwrite, it does.
    let mut garbage = Random(index);
    for register in [0, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
        m.c.gpr[register] = garbage.next_u64();
    }
    m.c.fpr[..14].fill_with(|| f64::from_bits(garbage.next_u64()));
    m.c.cr = m.c.cr & 0x00FF_F000 | garbage.next_u64() as u32 & 0xFF00_0FFF;
    (m.c.ctr, m.c.lr, m.c.xer) = (garbage.next_u64(), garbage.next_u64(), garbage.next_u64() as u32);
    if target >= ENGINE {
        m.c.gpr[2] = garbage.next_u64(); // another module's
    }
    if play.borrow().told.rude as u64 == index {
        if play.borrow().told.rude_float {
            m.c.fpr[31] = 7.0;
        } else {
            m.c.gpr[31] = RUDE;
        }
    }
    m.c.gpr[3] = result;
    if matches!(known.answer, Seconds | Value) {
        m.c.fpr[1] = single;
    }
}

fn as_told(play: &RefCell<Play>, m: &mut Machine, known: &Known, call: &Call) -> (u64, f64) {
    let (told, function, singles) = {
        let mut p = play.borrow_mut();
        let next = if known.name == "BindingValue" { p.told.values.remove(0) } else { 0.0 };
        (p.told.clone(), p.function, next)
    };
    let put = |at: u32, numbers: &[f32]| (at..).step_by(4).zip(numbers).for_each(|(at, x)| m.write32(at, x.to_bits()));
    let mut single = 0.0;
    let result = match known.name {
        "InputValue" => {
            single = told.inputs.get(&call.words[0]).copied().unwrap_or(0.0);
            0
        }
        "InputPressed" => u32::from(told.pressed && call.words[0] == 0x21),
        "FrameTime" => {
            single = told.delta;
            0
        }
        "BindingValue" => {
            single = singles;
            0
        }
        "ActiveMask" => 0x10,
        "Resolve" => call.words[0],
        "Config" => CONFIGS[0],
        "Velocity" => {
            put(call.words[2], &told.velocity);
            0
        }
        "FocusParameters" => {
            put(call.words[3] + 0x24, &told.focus);
            0
        }
        // The pad stays, and an object is made.
        "Send" if INPUTS.contains(&function) => 1,
        "Create" => 0x6001,
        "BaseOnMessage" | "InputBase" => 77,
        "FollowYaw" | "FollowPitch" | "Roll" if told.real => {
            let function = match known.name {
                "FollowYaw" => Function::FollowYaw,
                "FollowPitch" => Function::FollowPitch,
                _ => Function::Roll,
            };
            let mut c = m.c.clone();
            c.gpr[2] = TOC.into();
            m.run(function, &mut c);
            0
        }
        _ => 0,
    };
    (result.into(), single.into())
}

/// Any answer, and anybody may change anything while a function waits.
fn at_random(play: &RefCell<Play>, m: &mut Machine, known: &Known, words: &[u32], mut random: Random) -> (u64, f64) {
    let r = &mut random;
    let (function, depth) = (play.borrow().function, play.borrow().depth);
    for &(i, count) in known.writes {
        let axis = r.below(6);
        for w in 0..count {
            let value = match axis {
                0 => 0,
                1 => if w % 4 == 1 { 0x3F80_0000 } else { 0 },
                _ => single(r, 2.0),
            };
            // Whoever asks for the parameters has not cleared all of them.
            if words[i] != 0 && (known.name == "FocusParameters" || !one_in(r, 16)) {
                m.write32(words[i] + 4 * w, value);
            }
        }
    }
    if one_in(r, 5) {
        for _ in 0..r.below(3) + 1 {
            change(m, r, function);
        }
        // Another function, as somebody could put into the engine's table.
        if one_in(r, 10) {
            let i = r.below(ENGINE_FUNCTIONS.len() as u32);
            let (cell, place, _) = &ENGINE_FUNCTIONS[i as usize];
            m.write32(m.read32(*cell) + place, DESCRIPTORS + 8 * (i + 16 * r.below(2)));
        }
    }
    if depth < 2 && one_in(r, 25) {
        // One of the functions again, before this one is done.
        let list: Vec<Function> = if INPUTS.contains(&function) { INPUTS.into() } else if is_crawl(function) {
            CAMERAS.into_iter().filter(|&f| is_crawl(f)).collect()
        } else {
            CAMERAS.into_iter().filter(|&f| !is_crawl(f) && !matches!(f, Function::SwingLimits | Function::UpdateWebSwing)).collect()
        };
        let again = pick(r, &list);
        if !(INPUTS.contains(&again) && m.read32(STATE + 8) == 0) {
            let mut c = context(r, again);
            for i in 14..32 {
                (c.gpr[i], c.fpr[i]) = (m.c.gpr[i], m.c.fpr[i]);
            }
            c.gpr[1] = m.c.gpr[1] - 0x800;
            c.gpr[13] = THREAD.into();
            c.cr = m.c.cr;
            {
                let mut p = play.borrow_mut();
                (p.random, p.depth, p.entered) = (Some(Random(r.next_u64())), depth + 1, p.entered + 1);
            }
            if c.gpr[4] as u32 == 0x3E9 {
                m.write32(PAYLOAD, r.below(4));
                m.write32(PAYLOAD + 4, r.below(2));
            }
            m.run(again, &mut c);
            // What it left behind counts, too.
            let result = match returns(again) {
                Returns::Nothing => 0,
                Returns::R3 => u64::from(c.gpr[3] as u32),
                Returns::F1 => c.fpr[1].to_bits(),
            };
            let mut p = play.borrow_mut();
            let returned = Call { name: "returned", target: 0, stack: c.gpr[1], toc: c.gpr[2], words: vec![], singles: vec![result], read: vec![], memory: 0 };
            p.calls.push(returned);
            p.depth = depth;
        }
    }
    let low = match known.answer {
        Handle => match words[0] {
            handle if one_in(r, 4) => handle ^ 0x100,
            7 if known.name == "Create" => pick(r, &[0, 0x6001]),
            handle => handle,
        },
        Flag if known.name == "ActiveMask" => pick(r, &[0x10, 0x10, 0x12, 0]),
        Flag => pick(r, &[0, 0, 0, 1, 0x100]),
        Config => pick(r, &CONFIGS),
        _ => pick(r, &[0, 1, 0x7001, NONE]),
    };
    let single = match known.answer {
        Seconds => seconds(r),
        Value if is_crawl(function) => if one_in(r, 3) { 0.0 } else { f64::from(f32::from_bits(small(r, 1.0))) },
        Value => if one_in(r, 3) { 0.0 } else { number(r, 1.0) },
        _ => 0.0,
    };
    let result = high(r, low);
    play.borrow_mut().random = Some(random);
    (result, single)
}

// ==== running both ============================================================

/// What a rude callee leaves in r31.
const RUDE: u64 = OBJECT as u64 + 0x1000;
const MESSAGES: [u32; 10] =
    [0x615E_14A1, 0x9ADF_E152, 0xE655_DCCD, 0x09A6_7DC8, 0x0AEE_429C, 0x7DE9_D3A9, 0xCCFD_0A79, 0x03F3_EF33, 0x4C53_BC74, 0x6FA5_A884];
const INPUT_MESSAGES: [u32; 7] = [0xE, 0x3E8, 0x3E9, 0x3EA, 0xBE0C_89D4, 0x32E9_F74C, 0x5C];

/// Registers full of garbage, NaNs included, and arguments for the function.
fn context(random: &mut Random, function: Function) -> PpuContext {
    use Function::*;
    let r = random;
    let mut c = r.context();
    c.fpr.fill_with(|| f64::from_bits(r.next_u64()));
    (c.gpr[1], c.gpr[2], c.gpr[13]) = (FRAME.into(), TOC.into(), THREAD.into());
    let vector = if one_in(r, 4) { OBJECT + 0x188 } else { VECTOR };
    let arguments = match function {
        ReadStick => [VECTOR, VECTOR + 4 * r.below(2), 0, 0, 0],
        YawTo | PitchTo | SetOrientation => [OBJECT, vector, 0, 0, 0],
        OrientTo => [OBJECT, vector, if one_in(r, 8) { word(r) } else { r.below(32) }, 0, 0],
        ThirdOnMessage | CombatOnMessage | RubberBandOnMessage => {
            let id = if one_in(r, 12) { word(r) } else { pick(r, &MESSAGES) };
            [OBJECT, id, if id == MESSAGES[0] && one_in(r, 3) { 0 } else { PAYLOAD }, 0, 0]
        }
        InputTick => [OBJECT, TICK, 0, 0, 0],
        InputBaseOnMessage | InputMenuOnMessage | InputGameOnMessage => {
            let id = if one_in(r, 12) { word(r) } else { pick(r, &INPUT_MESSAGES) };
            [OBJECT, id, if id == 0xE { TICK } else { PAYLOAD }, 0, 0]
        }
        MenuBindingValue | GameBindingValue => [OBJECT, r.below(2), TICK, BINDINGS + 0x1C * r.below(16), r.below(4)],
        _ => [OBJECT, 0, 0, 0, 0],
    };
    for (register, argument) in c.gpr[3..8].iter_mut().zip(arguments) {
        *register = high(r, argument);
    }
    c.fpr[1] = if is_crawl(function) { f64::from(f32::from_bits(small(r, 1.0))) } else { seconds(r) };
    if matches!(function, OrientTo | SetOrientation) {
        for f in &mut c.fpr[1..4] {
            *f = match r.below(6) {
                0 => 0.0,
                1 => -1.0,
                2 => f64::from(f32::from_bits(0x3FC9_0FDB)),
                _ => number(r, 3.0),
            };
        }
    } else if one_in(r, 2) && !is_crawl(function) {
        // What a time in the camera is compared with.
        c.fpr[1] = f64::from(f32::from_bits(0x3D08_8889));
    }
    c
}

/// Changes what Rust left before it is compared: registers, memory, where it
/// stored, and what it called.
type Harm<'a> = &'a dyn Fn(&mut PpuContext, &mut World, &mut Vec<u32>, &mut Vec<Call>);

/// What both versions did, if it was the same. Memory is left as they left it.
struct Outcome {
    c: PpuContext,
    /// Every address stored to outside the stack, if all stores were traced.
    stores: Vec<u32>,
    calls: Vec<Call>,
    entered: u32,
}

/// An engine to run both versions with: random from a seed, or as it is told.
#[derive(Clone)]
enum With {
    Seed(u64),
    These(Told),
}

fn try_compare(world: &mut World, function: Function, c: &PpuContext, traced: bool, with: &With, harm: Option<Harm>) -> Result<Outcome, String> {
    let before = world.save();
    world.compares += 1;
    let mut run = |rust: bool| {
        world.restore(&before);
        let mut c = c.clone();
        let (random, told) = match with {
            With::Seed(seed) => (Some(Random(*seed)), Told::default()),
            With::These(told) => (None, told.clone()),
        };
        let playing = RefCell::new(Play { function, calls: vec![], random, told, entered: 0, depth: 0 });
        let engine = |m: &mut Machine, target: u32| play(&playing, m, target);
        let setting = Setting { engine: &engine, traced, god: false };
        let mut stores = call_with_engine(function, &mut c, &mut world.memory, rust, setting);
        let mut playing = playing.into_inner();
        if let Some(harm) = harm && rust {
            harm(&mut c, world, &mut stores, &mut playing.calls);
        }
        if returns(function) == Returns::R3 {
            c.gpr[3] &= 0xFFFF_FFFF;
        }
        stores.retain(|address| !STACK.contains(address));
        let above = world.memory[(FRAME + 0x30) as usize / 8..STACK.end as usize / 8].iter().all(|&word| word == CANARY);
        (c, stores, world.save(), playing, above)
    };
    let (original, rust) = (run(false), run(true));
    let memory = REGIONS.into_iter().zip(rust.2.iter().zip(&original.2)).find_map(|(range, (rust, original))| {
        let i = (0..rust.len()).find(|&i| rust[i] != original[i])?;
        let at = range.start as usize + i * 8;
        Some(format!("memory differs at {at:#x}: {:02x?}, original {:02x?}", rust[i].to_ne_bytes(), original[i].to_ne_bytes()))
    });
    for (i, (rust, original)) in rust.3.calls.iter().zip(&original.3.calls).enumerate() {
        if rust != original {
            return Err(format!("call {i} differs:\n{rust:x?}\noriginal\n{original:x?}\nafter all, {memory:?}"));
        }
    }
    if rust.3.calls.len() != original.3.calls.len() {
        return Err(format!("{} calls, original {}", rust.3.calls.len(), original.3.calls.len()));
    }
    if let Some(memory) = memory {
        return Err(memory);
    }
    if rust.1 != original.1 {
        let only = |a: &[u32], b: &[u32]| a.iter().filter(|x| !b.contains(x)).map(|x| format!("{x:#x}")).collect::<Vec<_>>();
        return Err(format!("stores differ: only Rust {:?}, only the original {:?}", only(&rust.1, &original.1), only(&original.1, &rust.1)));
    }
    if !(rust.4 && original.4) {
        return Err("a write to the caller's frame".into());
    }
    if let Some(register) = difference_after_call(&rust.0, &original.0, returns(function)) {
        return Err(format!("registers differ: {register}"));
    }
    // The library sets flags in FPSCR, for both.
    let kept = PpuContext { fpscr: original.0.fpscr, ..c.clone() };
    if let Some(register) = difference_after_call(&rust.0, &kept, Returns::Nothing) {
        return Err(format!("a register is not kept: {register}"));
    }
    Ok(Outcome { c: rust.0, stores: rust.1, calls: rust.3.calls, entered: rust.3.entered })
}

// ==== at random ===============================================================

/// Runs `functions` with random memory, arguments and engines. All that they call
/// has to be among what is called.
fn fuzz(seed: u64, functions: &[Function], count: u64) {
    // For more of the same: other numbers.
    let seed = seed ^ std::env::var("FUZZ_SEED").map_or(0, |other| other.parse().unwrap());
    let mut world = World::new();
    let (mut called, mut calls, mut entered) = (BTreeSet::new(), 0, 0);
    for &function in functions {
        for case in 0..count {
            let seed = Random(seed ^ (function as u64) << 40 ^ case).next_u64();
            let mut random = Random(seed);
            if INPUTS.contains(&function) {
                random_input(&mut world, &mut random);
            } else {
                random_camera(&mut world, &mut random, function);
            }
            let c = context(&mut random, function);
            match c.gpr[4] as u32 {
                0x3E9 => {
                    let (id, player) = (random.below(4), random.below(2));
                    if world.get32(STATE + 8) == 0 {
                        continue; // nobody to do it for
                    }
                    let singles = [single(&mut random, 1.0), single(&mut random, 1.0)];
                    world.put_words(PAYLOAD, &[id, player, word(&mut random), singles[0], singles[1]]);
                    world.put(PAYLOAD + 0x14, &[pick(&mut random, &[0, 1, 0x80]), word(&mut random) as u8]);
                }
                0x5C => world.put(PAYLOAD, &[pick(&mut random, &[0, 0, 1, 0x80])]),
                0xE655_DCCD => world.put(PAYLOAD, &[0; 3].map(|_| pick(&mut random, &[0, 1, 0x80]))),
                0x7DE9_D3A9 => world.put32(PAYLOAD + 0x14, random.below(4)),
                0xE if world.get32(STATE + 8) == 0 => continue,
                _ if function == Function::InputTick && world.get32(STATE + 8) == 0 => continue,
                _ => {}
            }
            let with = With::Seed(random.next_u64());
            let outcome = try_compare(&mut world, function, &c, case % 4 != 0, &with, None)
                .unwrap_or_else(|error| panic!("{function:?}, case {case}, seed {seed:#x}: {error}"));
            called.extend(outcome.calls.iter().map(|call| call.name));
            calls += outcome.calls.len();
            entered += outcome.entered;
        }
    }
    println!("{functions:?}: {} comparisons, {calls} calls of {} functions, {entered} from inside others", world.compares, called.len());
    println!("{called:?}");
}
/// Fewer without optimisation, and for a quick look with `FUZZ_PART=n`.
fn times(count: u64) -> u64 {
    let part = std::env::var("FUZZ_PART").map_or(1, |part| part.parse().unwrap());
    if cfg!(debug_assertions) { count / 10 / part } else { count / part }
}

#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn parts_fuzz() {
    fuzz(0x3087_1438, &CAMERAS[..11], times(12_000));
}
#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn message_fuzz() {
    fuzz(0x3087_7C00, &[CAMERAS[11], CAMERAS[13], CAMERAS[15]], times(15_000));
}
#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn update_fuzz() {
    fuzz(0x3087_8394, &[CAMERAS[12], CAMERAS[14], CAMERAS[16], CAMERAS[17], CAMERAS[18], CAMERAS[25]], times(12_000));
}
#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn crawl_fuzz() {
    fuzz(0x3087_D2C0, &[CAMERAS[19], CAMERAS[20], CAMERAS[21], CAMERAS[22], CAMERAS[23], CAMERAS[24], CAMERAS[26]], times(10_000));
}
#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn input_fuzz() {
    fuzz(0x3075_4320, &INPUTS, times(20_000));
}

// ==== the document's tables ===================================================

const YAW: u32 = OBJECT + 0x274;
const PITCH: u32 = OBJECT + 0x278;
const VELOCITIES: u32 = OBJECT + 0x280;
const FOLLOW_WAIT: u32 = OBJECT + 0x298;
const RECENTER: u32 = OBJECT + 0x29C;
const LOCKS: u32 = OBJECT + 0x2BC;
const TARGETS: u32 = OBJECT + 0x268;
const STARTS: u32 = OBJECT + 0x25C;
const EASE: u32 = OBJECT + 0x288;
const DELTA: f64 = (1f32 / 30.0) as f64;

/// The fixture of the tables, but for what a test adds.
fn fixture(world: &mut World) {
    world.put(OBJECT, &[0; 0x400]);
    world.put(PREFABS[0], &[0; 0x400]);
    world.put(TICK, &[0; 0x800]);
    world.put_words(OBJECT, &[METHODS, PREFABS[0]]);
    world.put_words(CONFIG_CELLS[0], &CONFIGS);
    world.put_words(OBJECT + 0x1F8, &[0xBF80_0000, 0x3F80_0000]);
    world.put32(RECENTER, 0xFF7F_FFFF);
    world.put32(OBJECT + 0x238, 1f32.to_bits());
    world.put32(OBJECT + 0x2B0, NEVER);
    world.put32(OBJECT + 0x2B4, NONE);
    world.put32(HERO, 0x4001);
    world.put(STICK_ENABLED, &[1]);
    world.put(INVERT_Y, &[0, 0]);
}
/// Registers for a function's arguments from r3 on, and from f1 on.
fn registers(words: &[u32], singles: &[f64]) -> PpuContext {
    let mut c = Random(1).context();
    (c.gpr[1], c.gpr[2], c.gpr[13]) = (FRAME.into(), TOC.into(), THREAD.into());
    for (register, &word) in c.gpr[3..].iter_mut().zip(words) {
        *register = word.into();
    }
    c.fpr[1..=singles.len()].copy_from_slice(singles);
    c
}
/// Runs one row, traced and not. The words have to be as given: `None` for one
/// that nothing is stored to.
#[track_caller]
fn row(world: &mut World, function: Function, c: &PpuContext, told: &Told, what: &str, after: &[(u32, Option<u32>)]) -> Outcome {
    let before = world.save();
    let with = With::These(told.clone());
    try_compare(world, function, c, false, &with, None).unwrap_or_else(|error| panic!("{function:?}, {what}: {error}"));
    world.restore(&before);
    let outcome = try_compare(world, function, c, true, &with, None).unwrap_or_else(|error| panic!("{function:?}, {what}: {error}"));
    for &(address, value) in after {
        let stored = outcome.stores.contains(&address);
        assert_eq!(stored, value.is_some(), "{function:?}, {what}: whether {address:#x} is stored to");
        if let Some(value) = value {
            assert_eq!(world.get32(address), value, "{function:?}, {what}: {address:#x} is {:#x}, not {value:#x}", world.get32(address));
        }
    }
    outcome
}

#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn stick_table() {
    let mut world = World::new();
    let (zero, less) = (Some(0x8000_0000), Some(0xBD08_8889)); // -0, and -1/30
    type Row<'a> = (&'a str, &'a [(u32, u32)], &'a [(u32, f32)], bool, [Option<u32>; 5], &'a [(u32, u32)], u32);
    let half = Some(0x3F00_0000);
    let both = [(OBJECT + 0x208, 0x4080_0000), (OBJECT + 0x20C, 0x4080_0000)];
    let rows: [Row; 12] = [
        ("idle", &[], &[], false, [None, None, zero, zero, less], &[], 0),
        ("x = -1", &[], &[(0x1F, -1.0)], false, [Some(0x3D88_8889), Some(0), Some(0x4000_0000), zero, half], &[], 1),
        ("both, slowly", &both, &[(0x1F, 1.0), (0x20, 1.0)], false,
            [Some(0xBB91_A2B5), Some(0xBB91_A2B5), Some(0xBE08_8889), Some(0xBE08_8889), half], &[], 1),
        ("slowing down", &[(VELOCITIES, 0x3F80_0000), (OBJECT + 0x208, 0x4080_0000)], &[], false,
            [Some(0x3CEC_A865), Some(0), Some(0x3F5D_DDDE), zero, half], &[], 1),
        ("into the limit", &[(PITCH, 0.99f32.to_bits())], &[(0x20, -1.0)], false, [Some(0), Some(0x3F80_0000), zero, Some(0), half], &[], 1),
        ("locked", &[(LOCKS, 0x0100_0100)], &[(0x1F, 1.0)], false, [None; 5], &[(LOCKS, 0x0100_0100)], 0),
        ("turning, idle", &[(LOCKS, 0x0100_0000)], &[], false, [None, None, zero, zero, less], &[(LOCKS, 0x0100_0000)], 1),
        ("turning, x = 1", &[(LOCKS, 0x0100_0000)], &[(0x1F, 1.0)], false, [Some(0xBD88_8889), Some(0), Some(0xC000_0000), zero, half], &[(LOCKS, 0)], 1),
        ("the button", &[], &[], true, [None, None, zero, zero, less], &[(RECENTER, 0)], 0),
        ("the button, and moving", &[], &[(0x41, 1.0)], true, [None, None, zero, zero, less], &[(RECENTER, 0xFF7F_FFFF)], 0),
        ("the button for long", &[(RECENTER, 0.24f32.to_bits()), (OBJECT + 0x188, 0x3F80_0000)], &[], false, [None; 5],
            &[(TARGETS, 0xBFC9_0FDB), (TARGETS + 4, 0x8000_0000), (EASE + 4, 0x4000_0000), (LOCKS, 0x0100_0100), (RECENTER, 0xFF7F_FFFF)], 0),
        ("after the mouse", &[(FOLLOW_WAIT, 0x3F00_0000)], &[], false, [None, None, zero, zero, Some(0x3EEE_EEEF)], &[], 0),
    ];
    for (what, before, inputs, pressed, after, others, result) in rows {
        fixture(&mut world);
        world.put_words(OBJECT + 0x200, &[2f32.to_bits(), 1f32.to_bits()]);
        world.put32(OBJECT + 0x224, 0x3F00_0000);
        world.put_words(OBJECT + 0x244, &[0, 1f32.to_bits(), 0, 0, 0, 1f32.to_bits()]);
        before.iter().for_each(|&(address, value)| world.put32(address, value));
        let told = Told { inputs: inputs.iter().copied().collect(), pressed, ..Told::default() };
        let places = [YAW, PITCH, VELOCITIES, VELOCITIES + 4, FOLLOW_WAIT];
        let after: Vec<_> = places.into_iter().zip(after).collect();
        let outcome = row(&mut world, Function::TakeInput, &registers(&[OBJECT], &[DELTA]), &told, what, &after);
        assert_eq!(outcome.c.gpr[3], result.into(), "{what}: r3");
        for &(address, value) in others {
            assert_eq!(world.get32(address), value, "{what}: {address:#x}");
        }
    }
    // A stick that is turned off, or around.
    for (byte, x, y, result) in [(STICK_ENABLED, 0, 0, 0), (INVERT_X, 0xBF00_0000, 0xBE80_0000, 1), (INVERT_Y, 0x3F00_0000, 0x3E80_0000, 1)] {
        fixture(&mut world);
        world.put(byte, &[if byte == STICK_ENABLED { 0 } else { 0x80 }]);
        let told = Told { inputs: [(0x1F, 0.5), (0x20, -0.25)].into(), ..Told::default() };
        let after = [(VECTOR, Some(x)), (VECTOR + 4, Some(y))];
        let outcome = row(&mut world, Function::ReadStick, &registers(&[VECTOR, VECTOR + 4], &[]), &told, &format!("{byte:#x}"), &after);
        assert_eq!(outcome.c.gpr[3], result);
        assert_eq!(outcome.calls.len(), if result == 0 { 0 } else { 2 });
    }
}

/// The state of the two tables below.
fn orientation(world: &mut World) {
    fixture(world);
    world.put_words(OBJECT + 0x244, &[0, 1f32.to_bits(), 0, 0, 0, 1f32.to_bits()]);
    world.put_words(VECTOR, &[1f32.to_bits(), 0, 0]);
    world.put_single(OBJECT + 0x1F0, 0.25);
    world.put_words(YAW, &[(-3f32).to_bits(), 0.1f32.to_bits()]);
}

#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn orientation_tables() {
    let mut world = World::new();
    const DOWN: u32 = 0xBFC9_0FDB; // -pi / 2
    type Row = (u32, f32, bool, [u32; 2], bool, Option<([u32; 2], u32, u32)>);
    let rows: [Row; 6] = [
        (0, -3.0, true, [DOWN, 0x8000_0000], true, None),
        (4, -3.0, true, [DOWN, 0x8000_0000], false, Some(([0xC040_0000, 0x3DCC_CCCD], 0x3FB3_1EE8, 0x0100_0000))),
        (0x1C, -3.0, true, [DOWN, 0xBE80_0000], false, Some(([0xC040_0000, 0x3DCC_CCCD], 0x3FB3_1EE8, 0x0100_0100))),
        (7, -3.0, true, [0xC040_0000, 0x3DCC_CCCD], false, None),
        (4, 1.0, true, [DOWN, 0x8000_0000], false, Some(([0x3F80_0000, 0x3DCC_CCCD], 0x3F47_28FA, 0x0100_0000))),
        (4, -3.0, false, [0, 0x3F80_0000], false, Some(([0xC040_0000, 0x3DCC_CCCD], 0x3F2A_AAAB, 0x0100_0000))),
    ];
    for (flags, yaw, direction, targets, snaps, ease) in rows {
        orientation(&mut world);
        world.put_single(YAW, yaw);
        if !direction {
            world.put_words(VECTOR, &[0; 3]);
        }
        let after = [
            (TARGETS, Some(targets[0])), (TARGETS + 4, Some(targets[1])), (YAW, snaps.then_some(targets[0])), (PITCH, snaps.then_some(targets[1])),
            (STARTS, ease.map(|e| e.0[0])), (STARTS + 4, ease.map(|e| e.0[1])), (EASE + 4, ease.map(|e| e.1)), (LOCKS, ease.map(|e| e.2)),
        ];
        // The fifth row goes nowhere if both are kept.
        let after = if flags == 7 { &after[..6] } else { &after[..] };
        row(&mut world, Function::OrientTo, &registers(&[OBJECT, VECTOR, flags], &[2.0]), &Told::default(), &format!("flags {flags:#x}, yaw {yaw}"), after);
    }
    for (how, targets, ease, snaps) in [
        ([1.0, 0.5, 2.0], [0xBF89_0FDB, 0xBF12_1FB6], Some(0x3F84_B27E), false),
        ([-1.0, -1.0, 2.0], [0xC040_0000, 0x3DCC_CCCD], None, false),
        ([1.0, 0.5, 0.0], [0xBF89_0FDB, 0xBF12_1FB6], None, true),
    ] {
        orientation(&mut world);
        let after = [
            (TARGETS, Some(targets[0])), (TARGETS + 4, Some(targets[1])), (EASE + 4, ease), (LOCKS, ease.map(|_| 0x0100_0000)),
            (YAW, snaps.then_some(targets[0])), (PITCH, snaps.then_some(targets[1])),
        ];
        row(&mut world, Function::SetOrientation, &registers(&[OBJECT, VECTOR], &how), &Told::default(), &format!("{how:?}"), &after);
    }
    // Nowhere to look, or no orbit yet: nothing.
    for (address, what) in [(VECTOR, "no direction"), (OBJECT + 0x238, "no orbit")] {
        orientation(&mut world);
        world.put(address, &[0; 0x24]);
        let outcome = row(&mut world, Function::SetOrientation, &registers(&[OBJECT, VECTOR], &[1.0, 0.5, 2.0]), &Told::default(), what, &[]);
        assert_eq!(outcome.stores.iter().filter(|a| (OBJECT..OBJECT + 0x400).contains(a)).count(), 0, "{what}");
    }
}

#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn message_table() {
    let mut world = World::new();
    const FIVE: u32 = 0x40A0_0000;
    const THREE: u32 = 0x4040_0000;
    const TWO: u32 = 0x4000_0000;
    const ONE: u32 = 0x3F80_0000;
    const HALF: u32 = 0x3F00_0000;
    let distance = |a: [Option<u32>; 5], at: u32| -> Vec<(u32, Option<u32>)> { (OBJECT + at..).step_by(4).zip(a).collect() };
    type Row<'a> = (Function, u32, &'a [u32], &'a [(u32, u32)], Vec<(u32, Option<u32>)>, u32);
    let rows: Vec<Row> = vec![
        (Function::ThirdOnMessage, 0x9ADF_E152, &[0, 0, FIVE, 0, HALF], &[], distance([Some(FIVE), Some(FIVE), Some(0), Some(HALF), Some(FIVE)], 0x1D0), 1),
        (Function::ThirdOnMessage, 0x9ADF_E152, &[0, 0, FIVE, 0, 0], &[], distance([None, None, Some(0), Some(0), None], 0x1D0), 1),
        (Function::CombatOnMessage, 0x9ADF_E152, &[0, 0, FIVE, 0, 0], &[], distance([Some(FIVE), None, Some(0), Some(0), Some(FIVE)], 0x310), 1),
        (Function::CombatOnMessage, 0x9ADF_E152, &[0, 0, FIVE, ONE, ONE], &[(OBJECT + 0x31C, 0)], distance([None, None, Some(ONE), Some(ONE), None], 0x310), 1),
        (Function::RubberBandOnMessage, 0x6FA5_A884, &[], &[], vec![(OBJECT + 0x2D8, Some(THREE)), (OBJECT + 0x2DC, Some(THREE)), (OBJECT + 0x2E0, Some(0))], 0),
        (Function::ThirdOnMessage, 0x4C53_BC74, &[], &[], vec![(OBJECT + 0x2BD, None), (OBJECT + 0x2BC, None)], 77),
        (Function::ThirdOnMessage, 0xE655_DCCD, &[0x0100_0000], &[(YAW, ONE), (TARGETS, TWO), (LOCKS, 0x0100_0100)],
            vec![(TARGETS, Some(ONE)), (TARGETS + 4, None), (LOCKS, Some(0))], 1),
        (Function::ThirdOnMessage, 0xE655_DCCD, &[0x0100_0000], &[(YAW, ONE), (TARGETS, TWO), (TARGETS + 4, HALF), (LOCKS, 0x0100_0100)],
            vec![(TARGETS, Some(ONE)), (TARGETS + 4, None), (LOCKS, Some(0x0100_0100))], 1),
        (Function::ThirdOnMessage, 0xCCFD_0A79, &[0x7700_0000], &[], vec![(OBJECT + 0x2C0, Some(0x7700_0000))], 1),
        (Function::ThirdOnMessage, 0x1234_5678, &[], &[], vec![], 77),
        (Function::CombatOnMessage, 0x1234_5678, &[], &[], vec![], 77),
        (Function::RubberBandOnMessage, 0x1234_5678, &[], &[], vec![], 77),
    ];
    for (i, (function, id, payload, before, mut after, result)) in rows.into_iter().enumerate() {
        fixture(&mut world);
        for damper in [0x1D0, 0x310] {
            world.put_words(OBJECT + damper, &[THREE, THREE, TWO, 0.25f32.to_bits(), 0, HALF]);
        }
        world.put(PAYLOAD, &[0; 0x20]);
        world.put_words(PAYLOAD, payload);
        before.iter().for_each(|&(address, value)| world.put32(address, value));
        let keeps = id == 0x4C53_BC74;
        if keeps {
            after.remove(0); // a byte, looked at below
        }
        let outcome = row(&mut world, function, &registers(&[OBJECT, id, PAYLOAD], &[]), &Told::default(), &format!("row {i}"), &after);
        assert_eq!(outcome.c.gpr[3], result.into(), "row {i}: r3");
        assert_eq!(world.get(OBJECT + 0x2BD), keeps.into());
        // What it does not know goes to the class above, and nothing else does.
        let forwarded = outcome.calls.iter().filter(|call| call.name == "BaseOnMessage" && call.words == [OBJECT, id, PAYLOAD]).count();
        assert_eq!(forwarded, usize::from(result == 77), "row {i}");
    }
}

#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn follow_and_crawl_tables() {
    let mut world = World::new();
    let own = |world: &mut World, velocity: [f32; 3]| {
        fixture(world);
        world.put(OBJECT + 0x2C0, &[1]);
        world.put_words(OBJECT + 0x1C4, &velocity.map(f32::to_bits));
        world.put_words(OBJECT + 0x214, &[2f32.to_bits(), 2f32.to_bits()]);
        world.put_words(OBJECT + 0x244, &[0, 1f32.to_bits(), 0, 0, 0, 1f32.to_bits()]);
        world.put_single(OBJECT + 0x1F0, 0.25);
    };
    for (velocity, flags, wait, after) in [
        ([1.0, 0.0, 0.0], 0, 0.0, Some(0x3EE6_6666)), ([0.0; 3], 0x0080_0000, 0.0, None), ([1.0, 0.0, 0.0], 0, 0.01, None),
    ] {
        own(&mut world, velocity);
        world.put_single(PITCH, 0.5);
        world.put32(OBJECT + 0x230, flags);
        world.put_single(FOLLOW_WAIT, wait);
        row(&mut world, Function::FollowPitch, &registers(&[OBJECT], &[DELTA]), &Told::default(), &format!("{velocity:?}"), &[(PITCH, after)]);
    }
    for (velocity, flags, after) in [
        ([1.0, 0.0, 0.0], 0, Some(0xBDD6_7751)), ([0.0, 0.0, 1.0], 0, Some(0)), ([0.5, 0.0, -1.0], 0, Some(0xBCFD_36AC)), ([0.0; 3], 0x0100_0000, None),
    ] {
        own(&mut world, velocity);
        world.put32(OBJECT + 0x230, flags);
        row(&mut world, Function::FollowYaw, &registers(&[OBJECT], &[DELTA]), &Told::default(), &format!("{velocity:?}"), &[(YAW, after)]);
    }
    // Of two NaNs the time's stays, not the speed's.
    for (function, speed, angle) in [(Function::FollowPitch, OBJECT + 0x218, PITCH), (Function::FollowYaw, OBJECT + 0x214, YAW)] {
        own(&mut world, [1.0, 0.0, 0.0]);
        world.put32(speed, 0x7FC0_0222);
        let c = registers(&[OBJECT], &[f64::from_bits(0x7FF8_0022_2000_0000)]);
        row(&mut world, function, &c, &Told::default(), "two NaNs", &[(angle, Some(0x7FC0_0111))]);
    }
    for (yaw, pitch, yaw_after, pitch_after) in [
        (0x3F80_0000, 0x3F00_0000, None, 0x3F00_0000), (0x4120_0000, 0x4000_0000, Some(0xC024_3F6C), 0x3F91_361E),
        (0xC120_0000, 0xC000_0000, Some(0x4024_3F6C), 0xBFB2_B8C3), (PI, 0x3F91_361E, None, 0x3F91_361E),
        (PI + 1, 0x7FC1_2345, Some(0xC049_0FDA), 0x7FC1_2345),
    ] {
        fixture(&mut world);
        world.put_words(OBJECT + 0x164, &[0, 1f32.to_bits(), 0, 0, 1f32.to_bits(), 0, 1f32.to_bits(), 0, 0, 0, 0, 1f32.to_bits()]);
        world.put_words(OBJECT + 0x194, &[yaw, pitch]);
        let after = [(OBJECT + 0x194, yaw_after), (OBJECT + 0x198, Some(pitch_after))];
        row(&mut world, Function::UpdateCrawl, &registers(&[OBJECT], &[DELTA]), &Told::default(), &format!("yaw {yaw:#x}"), &after);
    }
}

/// What a row of the tick's table begins with, and has after it.
struct Tick<'a> {
    what: &'a str,
    /// The flags of each binding in each group.
    groups: &'a [&'a [u16]],
    values: &'a [f32],
    flags: u16,
    held: f32,
    mask: u32,
    player: u32,
    out: u32,
}
const PLAIN: Tick = Tick { what: "", groups: &[&[0]], values: &[0.5], flags: 0, held: 0.0, mask: 0x10, player: 0, out: 0 };

#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn tick_table() {
    let mut world = World::new();
    let untouched = 42f32.to_bits();
    let two: &[&[u16]] = &[&[0, 0]];
    let rows = [
        Tick { what: "two bindings", groups: two, values: &[0.3, -0.6], out: 0xBF19_999A, ..PLAIN },
        Tick { what: "a small one erases", groups: two, values: &[0.3, 0.0005], out: 0, ..PLAIN },
        Tick { what: "a small one ends it", groups: two, values: &[0.0005, 0.3], out: 0, ..PLAIN },
        Tick { what: "exactly 0.001", values: &[0.001], out: 0x3A83_126F, ..PLAIN },
        Tick { what: "the second group", groups: &[&[0], &[0]], values: &[0.0, 0.5], out: 0x3F00_0000, ..PLAIN },
        Tick { what: "the first group", groups: &[&[0], &[0]], values: &[0.2, 0.9], out: 0x3E4C_CCCD, ..PLAIN },
        Tick { what: "sum", groups: two, values: &[0.75, 0.5], flags: 0x1000, out: 0x3FA0_0000, ..PLAIN },
        Tick { what: "sum, held", groups: two, values: &[0.75, 0.5], flags: 0x9000, out: 0x3FA0_0000, ..PLAIN },
        Tick { what: "a sum below 0", groups: two, values: &[-0.75, 0.5], flags: 0x1000, out: 0, ..PLAIN },
        Tick { what: "sum of bindings", groups: &[&[0x200, 0x200]], values: &[0.75, 0.5], out: 0x3FA0_0000, ..PLAIN },
        Tick { what: "in the dead zone", groups: &[&[0x20]], values: &[0.29], out: 0, ..PLAIN },
        Tick { what: "at its edge", groups: &[&[0x20]], values: &[0.3], out: 0x3E99_999A, ..PLAIN },
        Tick { what: "out of range", groups: &[&[0x400]], out: 0, ..PLAIN },
        Tick { what: "only negative", groups: &[&[4]], out: 0, ..PLAIN },
        Tick { what: "scaled, clamped, negated", groups: &[&[0x112]], values: &[0.75], out: 0xBF80_0000, ..PLAIN },
        Tick { what: "unless, off", groups: &[&[0x40, 0]], values: &[0.005, 0.5], out: 0x3F00_0000, ..PLAIN },
        Tick { what: "unless, on", groups: &[&[0x40, 0]], values: &[0.5, 0.5], out: 0, ..PLAIN },
        Tick { what: "while, on", groups: &[&[0x80, 0]], values: &[1.0, 0.5], out: 0x3F00_0000, ..PLAIN },
        Tick { what: "while, off", groups: &[&[0x80, 0]], values: &[0.0, 0.5], out: 0, ..PLAIN },
        Tick { what: "inverted", flags: 0x2000, player: 1, out: 0xBF00_0000, ..PLAIN },
        Tick { what: "a NaN", values: &[f32::NAN], out: 0, ..PLAIN },
        Tick { what: "masked", mask: 2, out: untouched, ..PLAIN },
        Tick { what: "masked, held", mask: 2, flags: 0x8000, held: 0.25, out: 0x3E80_0000, ..PLAIN },
        Tick { what: "held", flags: 0x8000, out: 0x3F00_0000, ..PLAIN },
        Tick { what: "forced once", flags: 0x800, held: 0.7, out: 0x3F33_3333, ..PLAIN },
        Tick { what: "forced", flags: 0x400, held: 0.7, mask: 0, out: 0x3F33_3333, ..PLAIN },
        Tick { what: "forced for a time", flags: 0x4400, held: 0.7, out: 0x3F33_3333, ..PLAIN },
        Tick { what: "a player who is left out", player: 2, out: untouched, ..PLAIN },
        Tick { what: "no groups", groups: &[], out: 0, ..PLAIN },
    ];
    for t in rows {
        fixture(&mut world);
        world.put32(OBJECT, METHODS + 0x100);
        world.put_words(STATE, &[1, 1, PLAYERS[0]]);
        world.put32(NO_BINDING, 0);
        world.put32(ACTIVE_PLAYERS, 1);
        world.put_words(PLAYERS[0], &[0, 0, t.player, ENTRIES]);
        world.put_words(TICK, &[0, 0, 0, 0, PADS, 0, VALUES[0]]);
        world.put32(VALUES[0], untouched);
        let mut binding = BINDINGS;
        for (g, group) in (0..).zip(t.groups) {
            world.put_words(ENTRIES + 8 * g, &[binding, (group.len() as u32) << 24]);
            for &flags in *group {
                let numbers = [0.3f32, 0.0, 0.4, 2.0].map(f32::to_bits);
                world.put_words(binding, &[1, 0, numbers[0], numbers[1], numbers[2], numbers[3], u32::from(flags) << 16]);
                binding += 0x1C;
            }
        }
        let last = u32::from(t.flags) << 16 | 1 << 8 | t.groups.len() as u32;
        world.put_words(ENTRIES + 0x20, &[t.held.to_bits(), 0.02f32.to_bits(), t.mask, last]);
        let told = Told { values: t.values.to_vec(), delta: 1.0 / 30.0, ..Told::default() };
        let after = [(VALUES[0], (t.out != untouched).then_some(t.out))];
        let outcome = row(&mut world, Function::InputTick, &registers(&[OBJECT, TICK], &[]), &told, t.what, &after);
        let held = match t.flags {
            0x800 => 0,
            0x8000 | 0x9000 => t.out,
            _ => t.held.to_bits(),
        };
        let timed = t.flags == 0x4400;
        let left = if timed { 0 } else { 0.02f32.to_bits() };
        let last = if t.flags == 0x800 { last & 0xFFFF } else if timed { last & !0xFF00 } else { last };
        let words = [0x20, 0x24, 0x28, 0x2C].map(|offset| world.get32(ENTRIES + offset));
        assert_eq!(words, [held, left, t.mask, last], "{}", t.what);
        assert_eq!(outcome.calls.last().map(|call| call.name), Some(if t.player == 2 { "PreparePlayer" } else { "Send" }), "{}", t.what);
        // The pad is still there.
        assert_eq!(world.get32(PLAYERS[0] + 4), 0);
    }
    // A value that lands on the entry's own flags: they are read after that.
    fixture(&mut world);
    world.put32(OBJECT, METHODS + 0x100);
    world.put_words(STATE, &[1, 1, PLAYERS[0]]);
    world.put32(ACTIVE_PLAYERS, 1);
    world.put_words(PLAYERS[0], &[0, 0, 0, ENTRIES]);
    world.put_words(TICK, &[0, 0, 0, 0, PADS, 0, ENTRIES + 0x2C]);
    world.put_words(ENTRIES + 0x20, &[0x1A34_5678, 0, 1, 0x0800_0000]);
    let after = [(ENTRIES + 0x20, Some(0)), (ENTRIES + 0x2C, Some(0x1234_5678))];
    row(&mut world, Function::InputTick, &registers(&[OBJECT, TICK], &[]), &Told::default(), "its own flags", &after);
}

#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn flick_table() {
    let mut world = World::new();
    for (raw, threshold, limits, flags, state, result, after) in [
        (1.0f32, 0.6f32, true, 0, [0.0f32, 0.0], 0, [0x3ECC_CCCC, 0x3D08_8889]),
        (1.0, 0.6, true, 0, [0.2, 0.0], 0x3F19_9999, [0x3F19_9999, 0x3D08_8889]),
        (1.0, 0.6, true, 0, [0.0, 0.09], 0x3DFC_9630, [0x3ECC_CCCC, 0x3DFC_9630]),
        (0.5, 0.6, true, 0, [0.2, 0.09], 0, [0, 0]),
        (0.0, 0.6, true, 2, [0.0, 0.0], 0, [0x3ECC_CCCC, 0x3D08_8889]),
        (0.0, -0.6, true, 1, [0.0, 0.0], 0, [0x3ECC_CCCC, 0x3D08_8889]),
        (f32::NAN, 0.6, true, 0, [0.2, 0.05], 0, [0, 0]),
        (1.0, 0.6, false, 0, [5.0, 5.0], 0, [0x40AC_CCCD, 0x40A1_1111]),
        // Exactly at the threshold only the time goes on.
        (1.0, 1.0, true, 0, [0.2, 0.0], 0, [0x3E4C_CCCD, 0x3D08_8889]),
        (0.0, -1.0, true, 1, [0.2, 0.0], 0, [0x3E4C_CCCD, 0x3D08_8889]),
    ] {
        for function in [Function::MenuBindingValue, Function::GameBindingValue] {
            fixture(&mut world);
            world.put_words(STATE, &[4, 2, PLAYERS[0]]);
            world.put_words(PLAYERS[0], &[0, 1, 0, ENTRIES]);
            world.put_words(PADS, &PAD_VALUES);
            world.put_words(TICK, &[0, 0, 0, 0, PADS, 0, VALUES[0]]);
            world.put_words(BINDINGS, &[2, 7]);
            world.put_single(PAD_VALUES[1] + 4 * 7, raw);
            world.put_words(FLICKS, &[FLICK_ROWS, FLICK_STATES]);
            let limits = if limits { [0.5, 0.1] } else { [0f32; 2] }.map(f32::to_bits);
            world.put_words(FLICK_ROWS + 0x30, &[threshold.to_bits(), limits[0], limits[1], flags]);
            world.put_words(FLICK_STATES + 0x18, &state.map(f32::to_bits));
            let told = Told { delta: 1.0 / 30.0, ..Told::default() };
            let c = registers(&[OBJECT, 0, TICK, BINDINGS, 3], &[]);
            let what = format!("raw {raw}, flags {flags}, before {state:?}");
            let after = [(FLICK_STATES + 0x18, Some(after[0])), (FLICK_STATES + 0x1C, Some(after[1]))];
            let outcome = row(&mut world, function, &c, &told, &what, &after);
            assert_eq!((outcome.c.fpr[1] as f32).to_bits(), result, "{what}");
        }
    }
}

// ==== the mouse, and frame rates ==============================================

const RATES: [u32; 5] = [30, 60, 120, 240, 1000];
/// The cameras the port puts its mouse around. The first four are `Camera3rd`s.
const MOVED: [Function; 6] = [
    Function::UpdateThird, Function::UpdateCombat, Function::UpdateRubberBand, Function::UpdateWebSwing, Function::UpdateCrawl,
    Function::UpdateFocus,
];

/// What `port/input_map.mm` does just before an update, with a mouse that turned
/// the camera by so much. Returns whether it did anything.
fn mouse(world: &mut World, function: Function, yaw: f32, pitch: f32) -> bool {
    const HALF: f32 = std::f32::consts::PI;
    let wrapped = |mut yaw: f32| {
        while yaw > HALF {
            yaw -= 2.0 * HALF;
        }
        while yaw < -HALF {
            yaw += 2.0 * HALF;
        }
        yaw
    };
    match function {
        Function::UpdateCrawl => {
            let yaw = wrapped(world.single(OBJECT + 0x194) + yaw);
            let pitch = (world.single(OBJECT + 0x198) - pitch).clamp(-1.3963, 1.1345);
            for (offset, value) in [(0x194, yaw), (0x19C, yaw), (0x198, pitch), (0x1A0, pitch), (0x1A8, 0.0)] {
                world.put_single(OBJECT + offset, value);
            }
        }
        Function::UpdateFocus => {
            for (offset, by) in [(0x254, yaw), (0x258, pitch)] {
                world.put_single(OBJECT + offset, world.single(OBJECT + offset) + by);
            }
        }
        _ => {
            if world.get(LOCKS) != 0 && world.get(LOCKS + 2) != 0 {
                return false;
            }
            let (min, max) = (world.single(OBJECT + 0x1F8), world.single(OBJECT + 0x1FC));
            let pitch = world.single(PITCH) + pitch;
            world.put_single(YAW, wrapped(world.single(YAW) + yaw));
            world.put_single(PITCH, if min <= max { pitch.clamp(min, max) } else { pitch });
            world.put_words(VELOCITIES, &[0, 0]);
            world.put32(FOLLOW_WAIT, world.get32(OBJECT + 0x224));
            world.put(LOCKS, &[0]);
            if function == Function::UpdateCombat {
                for (left, whole) in [(0x330, 0x2D8), (0x334, 0x2DC)] {
                    world.put32(OBJECT + left, world.get32(OBJECT + whole));
                }
            }
        }
    }
    true
}

/// A camera as it can be in the game: no odd numbers, and times that are normal.
fn likely_camera(world: &mut World, random: &mut Random) -> Told {
    fixture(world);
    let r = random;
    for offset in (0x164..0x340).step_by(4) {
        world.put_single(OBJECT + offset, between(r, -1.5, 1.5));
    }
    let one = 1f32.to_bits();
    for basis in [0x170, 0x1A0, 0x238] {
        world.put_words(OBJECT + basis, &[one, 0, 0, 0, one, 0, 0, 0, one]);
    }
    for damper in [0x1D0, 0x310] {
        world.put_words(OBJECT + damper, &[3f32, 3.0, 2.0, f32::MAX, 0.0, 0.5].map(f32::to_bits));
    }
    let put = |world: &mut World, offset: u32, number: f32| world.put_single(OBJECT + offset, number);
    for (offset, number) in [
        (0x1F8, -1.0), (0x1FC, 1.0), (0x200, 2.0), (0x204, 1.5), (0x208, 8.0), (0x20C, 8.0), (0x214, 2.0), (0x218, 2.0), (0x224, 0.5),
        (0x298, 0.0), (0x29C, -f32::MAX), (0x2B0, f32::MAX), (0x280, 0.0), (0x284, 0.0), (0x22C, 4.0),
        // A combat camera waits this long. For a rubber band these are times, too.
        (0x2D8, 0.5), (0x2DC, 0.5), (0x330, 0.0), (0x334, 0.0),
    ] {
        put(world, offset, number);
    }
    world.put32(OBJECT + 0x2B4, NONE);
    world.put_words(LOCKS, &[0, 0]);
    world.put32(OBJECT + 0x30C, 0x8001);
    world.put32(OBJECT + 0x2EC, 0x0001_0101);
    world.put32(OBJECT + 0x230, word(r) & 0x3F80_0000);
    // The hero is on a floor.
    world.put_words(OBJECT + 0x278, &[between(r, -0.9, 0.9).to_bits()]);
    for offset in (0..0x100).step_by(4) {
        world.put_single(CONFIGS[0] + offset, between(r, 5.0, 60.0));
    }
    world.put_words(PREFABS[0] + 0x48, &[1]);
    world.put_words(PREFABS[0] + 0x64, &[1]);
    Told {
        velocity: [between(r, -8.0, 8.0), between(r, -8.0, 8.0), between(r, -8.0, 8.0)],
        focus: [2.0, 0.6, 0.4, 60.0],
        real: true,
        ..Told::default()
    }
}
/// For a `CameraWebSwing` two of a `Camera3rdCombat`'s fields are something else.
fn likely_for(world: &mut World, function: Function) {
    if function == Function::UpdateWebSwing {
        world.put32(OBJECT + 0x2E4, CONFIG_CELLS[0]);
        world.put_words(OBJECT + 0x2F0, &[0, 0, 0]);
    }
    if function == Function::UpdateCrawl {
        let one = 1f32.to_bits();
        world.put_words(OBJECT + 0x164, &[0, one, 0, 0, one, 0, one, 0, 0, 0, 0, one, 0, 0, 0, 0]);
    }
}
#[track_caller]
fn frame(world: &mut World, function: Function, rate: u32, told: &Told) -> Outcome {
    let c = registers(&[OBJECT], &[f64::from(1.0 / rate as f32)]);
    let told = Told { delta: 1.0 / rate as f32, ..told.clone() };
    try_compare(world, function, &c, false, &With::These(told), None).unwrap_or_else(|error| panic!("{function:?} at {rate} fps: {error}"))
}

#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn the_mouse_turns_every_camera() {
    let mut world = World::new();
    let mut random = Random(0x3087_8394);
    let mut kept = 0;
    for rate in RATES {
        for function in MOVED {
            for case in 0..50 {
                let told = likely_camera(&mut world, &mut random);
                likely_for(&mut world, function);
                if one_in(&mut random, 3) {
                    // It turns by itself, but a mouse may stop that.
                    world.put_words(LOCKS, &[0x0100_0000]);
                    world.put_words(EASE, &[0, 1f32.to_bits()]);
                }
                let by = [between(&mut random, -0.5, 0.5), between(&mut random, -0.3, 0.3)];
                assert!(mouse(&mut world, function, by[0], by[1]));
                let [yaw, pitch] = match function {
                    Function::UpdateCrawl => [0x194, 0x198],
                    Function::UpdateFocus => [0x254, 0x258],
                    _ => [0x274, 0x278],
                }
                .map(|offset| OBJECT + offset);
                if function == Function::UpdateFocus {
                    world.put_words(yaw, &[1f32.to_bits(), (-1f32).to_bits()]);
                }
                let before = [yaw, pitch].map(|address| world.get32(address));
                frame(&mut world, function, rate, &told);
                let after = [yaw, pitch].map(|address| world.get32(address));
                let expected = match function {
                    Function::UpdateCrawl => {
                        // The port's limits are rounded: these are the game's.
                        let pitch = f32::from_bits(before[1]).clamp(f32::from_bits(0xBFB2_B8C3), f32::from_bits(0x3F91_361E));
                        assert_eq!(world.get32(OBJECT + 0x1A0), before[1]);
                        [before[0], pitch.to_bits()]
                    }
                    Function::UpdateFocus => [0x3F19_999A, 0xBECC_CCCD], // its limits
                    _ => {
                        assert_eq!(world.get(LOCKS), 0, "it turns by itself again");
                        before
                    }
                };
                assert_eq!(after, expected, "{function:?} at {rate} fps, case {case}: the mouse's angles are gone");
                kept += 1;
            }
        }
    }
    println!("{kept} moves of the mouse kept, {} comparisons", world.compares);
}

#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn the_mouse_does_not_move_a_locked_camera() {
    let mut world = World::new();
    let mut random = Random(0x3087_7364);
    let (mut locked, mut unlocked) = (0, 0);
    for rate in RATES {
        for function in &MOVED[..4] {
            for _ in 0..20 {
                let told = likely_camera(&mut world, &mut random);
                likely_for(&mut world, *function);
                // A message locks it, or the button to look ahead. Half a second.
                world.put_words(VECTOR, &[1f32.to_bits(), 0, 0]);
                let c = registers(&[OBJECT, VECTOR, 0x1C], &[8.0]);
                row(&mut world, Function::OrientTo, &c, &told, "a lock", &[(LOCKS, Some(0x0100_0100))]);
                // The same without a mouse.
                let start = world.save();
                let mut angles = vec![];
                for moves in [false, true] {
                    world.restore(&start);
                    let mut way = vec![];
                    while world.get(LOCKS + 2) != 0 {
                        assert_eq!(world.get(LOCKS), 1, "half a lock");
                        if moves {
                            assert!(!mouse(&mut world, *function, 0.1, 0.1), "it moves a locked camera");
                            locked += 1;
                        }
                        frame(&mut world, *function, rate, &told);
                        way.push([YAW, PITCH, LOCKS].map(|address| world.get32(address)));
                        assert!(way.len() < 2 * rate as usize, "it stays locked");
                    }
                    assert_eq!(world.get(LOCKS), 0, "half a lock");
                    angles.push(way);
                }
                assert_eq!(angles[0], angles[1]);
                assert!(mouse(&mut world, *function, 0.1, 0.1), "it does not move an unlocked camera");
                unlocked += 1;
            }
        }
    }
    println!("{locked} moves of the mouse without effect, {unlocked} locks gone, {} comparisons", world.compares);
}

/// A second of play with mouse and stick at each rate, compared on every frame.
#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn the_mouse_and_the_stick_play() {
    let mut world = World::new();
    let mut random = Random(0x3075_4320);
    for rate in RATES {
        for function in MOVED {
            for _ in 0..times(30).max(4) / 4 {
                let mut told = likely_camera(&mut world, &mut random);
                likely_for(&mut world, function);
                for frames in 0..rate {
                    if frames % (rate / 10) == 0 {
                        let stick = [0; 2].map(|_| if one_in(&mut random, 2) { 0.0 } else { between(&mut random, -1.0, 1.0) });
                        told.inputs = [(0x1F, stick[0]), (0x20, stick[1]), (0x41, f32::from(one_in(&mut random, 3)))].into();
                        told.pressed = one_in(&mut random, 4);
                        told.velocity = [0; 3].map(|_| between(&mut random, -9.0, 9.0));
                    }
                    if one_in(&mut random, 3) {
                        let by = [0; 2].map(|_| between(&mut random, -0.2, 0.2));
                        mouse(&mut world, function, by[0], by[1]);
                    }
                    frame(&mut world, function, rate, &told);
                }
            }
        }
    }
    println!("{} frames compared", world.compares);
}

#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn frame_rate_table() {
    let mut world = World::new();
    let near = |a: f32, b: f32| (a - b).abs() < 1.5e-6;
    for (i, rate) in RATES.into_iter().enumerate() {
        let idle = Told { real: true, ..Told::default() };
        // The stick, at once and slowly.
        let turned = Told { inputs: [(0x1F, -1.0)].into(), ..idle.clone() };
        for acceleration in [0.0, 8.0] {
            fixture(&mut world);
            world.put_single(OBJECT + 0x200, 2.0);
            world.put_single(OBJECT + 0x208, acceleration);
            for _ in 0..rate / 2 {
                frame(&mut world, Function::TakeInput, rate, &turned);
            }
            let yaw = world.get32(YAW);
            if acceleration == 0.0 {
                assert_eq!(yaw, [0x3F80_0000, 0x3F80_0003, 0x3F7F_FFFB, 0x3F7F_FFF6, 0x3F7F_FF9F][i], "{rate} fps");
            } else {
                assert!(near(f32::from_bits(yaw), [0.782222, 0.766667, 0.758333, 0.754166, 0.750997][i]), "{rate} fps: {}", f32::from_bits(yaw));
            }
        }
        // Half a second to turn to 1.
        fixture(&mut world);
        world.put_single(OBJECT + 0x98, 1.0);
        world.put_single(TARGETS, 1.0);
        world.put_words(EASE, &[0, 2f32.to_bits()]);
        world.put32(LOCKS, 0x0100_0100);
        let mut frames = 0;
        while world.get(LOCKS + 2) != 0 {
            frame(&mut world, Function::UpdateThird, rate, &idle);
            frames += 1;
            if frames == rate / 5 {
                assert_eq!(world.get32(YAW), [0x3EB4_3959, 0x3EB4_3959, 0x3EB4_395F, 0x3EB4_3955, 0x3EB4_396E][i], "{rate} fps");
            }
        }
        assert_eq!(frames, [16, 30, 61, 121, 501][i], "{rate} fps: the ease");
        // Out in a quarter of a second, back in half of one.
        fixture(&mut world);
        world.put_words(OBJECT + 0x2C4, &[1f32, 0.0, 0.25, 0.5, 5.0, 3.0, 3.0, 0.0].map(f32::to_bits));
        let mut frames = 0;
        while world.single(OBJECT + 0x2E0) != 0.75 {
            frame(&mut world, Function::UpdateRubberBand, rate, &idle);
            frames += 1;
        }
        assert_eq!(frames, [23, 46, 91, 181, 751][i], "{rate} fps: the rubber band");
        // Back to the rest pitch.
        fixture(&mut world);
        world.put(OBJECT + 0x2C0, &[1]);
        world.put_single(OBJECT + 0x1C4, 1.0);
        world.put_single(OBJECT + 0x218, 2.0);
        world.put_single(PITCH, 0.5);
        for _ in 0..rate / 2 {
            frame(&mut world, Function::FollowPitch, rate, &idle);
        }
        assert!(near(world.single(PITCH), [0.177632, 0.180831, 0.182396, 0.183171, 0.183756][i]), "{rate} fps: {}", world.single(PITCH));
        // A lean of 0.2.
        fixture(&mut world);
        world.put_words(OBJECT + 0x1A0, &[1f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0].map(f32::to_bits));
        world.put_single(OBJECT + 0x200, 1.0);
        world.put_single(VELOCITIES, 1.0);
        world.put_words(OBJECT + 0x228, &[0.2f32.to_bits(), 4f32.to_bits()]);
        for _ in 0..rate / 5 {
            frame(&mut world, Function::Roll, rate, &idle);
        }
        let roll = world.single(OBJECT + 0x294);
        assert!(near(roll, [0.115249, 0.112608, 0.111351, 0.110738, 0.110278][i]), "{rate} fps: {roll}");
        // First person, back to the middle.
        fixture(&mut world);
        world.put_words(PREFABS[0] + 0x48, &[1]);
        world.put_words(PREFABS[0] + 0x64, &[1]);
        world.put_words(OBJECT + 0x254, &[0.5f32, -0.3].map(f32::to_bits));
        let wide = Told { focus: [2.0, 1.5, 1.5, 0.0], ..idle.clone() };
        for _ in 0..rate / 2 {
            frame(&mut world, Function::UpdateFocus, rate, &wide);
        }
        let look = [0x254, 0x258].map(|offset| world.single(OBJECT + offset));
        assert!(near(look[0], [0.263157, 0.264970, 0.265862, 0.266304, 0.266639][i]), "{rate} fps: {look:?}");
        assert!(near(look[1], [-0.157894, -0.158982, -0.159517, -0.159782, -0.159983][i]), "{rate} fps: {look:?}");
        // A combat camera waits.
        fixture(&mut world);
        world.put_single(OBJECT + 0x330, 0.5);
        world.put32(OBJECT + 0x30C, NONE);
        let mut frames = 0;
        while world.single(OBJECT + 0x330) > 0.0 {
            frame(&mut world, Function::UpdateCombat, rate, &idle);
            frames += 1;
        }
        assert_eq!(frames, [16, 30, 61, 121, 501][i], "{rate} fps: the wait");
    }
    println!("{} frames compared", world.compares);
}

/// What a caller has in r31 and f31 comes back, whatever was called.
#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn the_callers_registers_come_back() {
    use Function::*;
    let mut world = World::new();
    let mut random = Random(6);
    let told = likely_camera(&mut world, &mut random);
    let start = world.save();
    let c = registers(&[OBJECT, VECTOR], &[DELTA]);
    let mut run = |function, rude, rude_float| {
        world.restore(&start);
        let with = With::These(Told { rude, rude_float, ..told.clone() });
        let outcome = try_compare(&mut world, function, &c, true, &with, None);
        outcome.unwrap_or_else(|error| panic!("{function:?}, call {rude}: {error}")).calls.len()
    };
    // These have no more use for theirs after their last call. The others make no
    // call, still use it, or never touch it and so do not save it.
    let functions = [
        ReadStick, TakeInput, ThirdOnMessage, UpdateThird, CombatOnMessage, UpdateCombat, RubberBandOnMessage, UpdateRubberBand,
        SwingLimits, UpdateWebSwing, PlaceCrawl, AimCrawl, UpdateCrawl, UpdateFocus,
    ];
    for function in functions {
        let last = run(function, 0, false);
        assert!(last > 0, "{function:?} calls nothing");
        run(function, last, false);
        // The original does not save f31, and never touches it.
        if function != AimCrawl {
            run(function, last, true);
        }
    }
}

/// What the tests compare is really compared.
#[test]
#[cfg_attr(not(all(have_gamelogic_image, have_eboot_image)), ignore = "needs your own copy of the game")]
fn a_wrong_result_is_caught() {
    let mut world = World::new();
    let mut random = Random(5);
    let told = likely_camera(&mut world, &mut random);
    let c = registers(&[OBJECT], &[DELTA]);
    let with = With::These(told);
    let start = world.save();
    let harms: [(&str, &str, Harm); 9] = [
        ("nothing", "", &|_, _, _, _| {}),
        ("memory", "memory differs", &|_, world, _, _| world.put(OBJECT + 0x2BF, &[!world.get(OBJECT + 0x2BF)])),
        ("one bit", "memory differs", &|_, world, _, _| world.put32(YAW, world.get32(YAW) ^ 1)),
        ("a store", "stores differ", &|_, _, stores, _| {
            stores.remove(0);
        }),
        ("another store", "stores differ", &|_, _, stores, _| stores.push(0x30AB_0000)),
        ("a call less", "calls, original", &|_, _, _, calls| {
            calls.pop();
        }),
        ("an argument", "call 1 differs", &|_, _, _, calls| calls[1].words[1] ^= 4),
        ("memory at a call", "call 2 differs", &|_, _, _, calls| calls[2].memory ^= 1),
        ("a register", "registers differ", &|c, _, _, _| c.gpr[31] ^= 1),
    ];
    for (what, expected, harm) in harms {
        world.restore(&start);
        let result = try_compare(&mut world, Function::UpdateThird, &c, true, &with, Some(harm)).map(|_| ()).err().unwrap_or_default();
        assert!(result.contains(expected) && result.is_empty() == expected.is_empty(), "{what}: {result:?}");
    }
    // And results in registers.
    for function in [Function::TakeInput, Function::YawTo] {
        world.restore(&start);
        let c = registers(&[OBJECT, VECTOR], &[DELTA]);
        let harm: Harm = &|c, _, _, _| {
            c.gpr[3] ^= 1;
            c.fpr[1] += 1.0;
        };
        assert!(try_compare(&mut world, function, &c, true, &with, Some(harm)).is_err(), "{function:?}");
    }
}
