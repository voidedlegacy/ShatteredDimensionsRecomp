//! What `combat_2a.rs` and `combat_2b.rs` share: the game's memory around a fight,
//! the engine that the test plays, any state of all that, and the comparison.
//!
//! Both versions start from the same registers and memory. They have to make the
//! same calls in the same order: the same function of the table, stack pointer,
//! arguments, payloads and all of the memory at that moment. The engine answers,
//! writes into the payloads, changes state in the middle of calls, exchanges
//! functions in its tables as the port's cheats do, and calls the functions again
//! from inside others. In the end registers, memory, the caller's stack, and what
//! was stored to have to agree.
//!
//! The states are those of the model that `docs/wave2_combat_messaging.md` was
//! checked with. Nothing of the game is here: objects and configurations are made up.
#![allow(dead_code)] // each of the two uses a part

use differential::harness::{Function, Machine, Setting, call_with_engine};
use differential::{PpuContext, Random, Returns, difference_after_call};
use std::cell::{Cell, RefCell};
use std::ops::Range;

// ==== the world ===============================================================

const IMAGE: u32 = 0x3000_0000;
const TOC: u32 = 0x30A8_C7B0;
pub const NONE: u32 = u32::MAX;
pub const ME: u32 = 0x8000_0001;

// Globals.
pub const TIMER: u32 = 0x30A1_5490;
pub const SCORER: u32 = 0x30A1_5498;
pub const REMINDERS: u32 = 0x30A1_5E20;
pub const LEVEL_MANAGER: u32 = 0x30A2_4DF8;
pub const EGG_LISTENER: u32 = 0x30A2_4E50;
pub const WIDGET_COUNT: u32 = 0x30A2_4E5C;
pub const LEVEL: u32 = 0x30A2_595C;
pub const DIFFICULTY: u32 = 0x30A2_5960;
pub const LEVEL_STATE: u32 = 0x30A2_AF30;
pub const METERS: u32 = LEVEL_STATE + 0x14;
pub const HERO: u32 = 0x30A2_AF54;
pub const METER_DATA: u32 = 0x30A9_117C;
pub const MOVES: u32 = 0x30A9_1188;
pub const WEIGHTS: u32 = MOVES + 0xA8;
pub const HEALTH: u32 = 0x30A9_5FE8;
pub const CONTROLS: u32 = 0x30A9_9D18;
pub const WIDGET_TABLE: u32 = 0x30AA_0404;
pub const PHASE: u32 = 0x30AA_6E40;
pub const LIVE: u32 = 0x30AA_F9A0;
pub const PLACES: u32 = LIVE + 0xC;
pub const FOUND: u32 = LIVE + 0x330;
pub const BEST_RANK: u32 = LIVE + 0x350;
pub const COMBOS: u32 = LIVE + 0x354;
pub const HIT_COUNT: u32 = LIVE + 0x35C;
pub const LAST_HIT: u32 = LIVE + 0x360;
pub const HITS: u32 = LIVE + 0x378;
pub const WEIGHT_SUM: u32 = LIVE + 0x384;
pub const COMBO_COUNT: u32 = LIVE + 0x388;
pub const WINDOW: u32 = 0x30AB_0428;
pub const HERO_IN_PLAY: u32 = 0x30AB_0468;
pub const HIT_CLOCK: u32 = 0x30AB_05BC;
pub const LEVEL_CLOCK: u32 = 0x30AB_05C8;

/// Made up, in low memory: the engine's tables, objects and buffers.
const TABLES: u32 = 0x1_0000; // 0x100 bytes for each
const DESCRIPTORS: u32 = 0x1_0800;
/// The object a function is for.
pub const THIS: u32 = 0x1_1000;
const THIS_SIZE: u32 = 0x1400;
/// A hit, or the payload of a message.
pub const PAYLOAD: u32 = 0x1_2400;
pub const TAB: u32 = 0x1_2600;
/// Configurations, and pointers to them.
pub const CONFIG: u32 = 0x1_2C00;
pub const OTHER_CONFIG: u32 = 0x1_4800;
pub const POINTER: u32 = 0x1_5000;
pub const OTHER_POINTER: u32 = 0x1_5040;
pub const WIDGETS: u32 = 0x1_5100;
/// The sixteenth widget: the meter's.
pub const WIDGET: u32 = WIDGETS + 0xAC0;
const STACK: Range<u32> = 0x2_0000..0x3_0000;
/// Where the stack pointer is at first. What is above is the caller's.
const TOP: u32 = STACK.end - 0x400;
const MEMORY_END: u32 = 0x30AB_A000;

/// All memory that is compared, at the end and at every call: everything a version
/// may write but the stack.
const REGIONS: [Range<u32>; 15] = [
    0..0x100, TABLES..0x1_5D00, TIMER..0x30A1_54A0, REMINDERS..0x30A1_5E28, LEVEL_MANAGER..0x30A2_4E60, 0x30A2_5958..0x30A2_5968,
    0x30A2_AF28..0x30A2_AF58, 0x30A9_1178..0x30A9_12F8, HEALTH..0x30A9_5FF0, CONTROLS..0x30A9_9D38, 0x30AA_0400..0x30AA_0408,
    0x30AA_5120..0x30AA_5178, PHASE..0x30AA_6E48, LIVE..0x30AB_0480, 0x30AB_05B8..0x30AB_05E0,
];

const MESSAGES: u32 = 0x30AA_5120;
const MESHES: u32 = 0x30AA_5124;
const WORLD: u32 = 0x30AA_515C;
/// Pointers to the engine's tables, and the object's own.
const CELLS: [u32; 7] = [MESSAGES, MESHES, 0x30AA_5140, 0x30AA_5148, WORLD, 0x30AA_5174, THIS];
/// The engine's functions and the object's methods: a name, the pointer to the
/// table, the place in it, and how many arguments and singles it takes. Their
/// addresses are `ENGINE + index`, and [`OTHERS`] more for a second one of each.
const ENGINE: u32 = 0x4000_0000;
const OTHERS: u32 = 0x40;
const ENGINE_FUNCTIONS: [(&str, u32, u32, usize, usize); 33] = [
    ("Send", MESSAGES, 0x00, 4, 0), ("SendSized", MESSAGES, 0x28, 6, 0), ("StateRequested", MESSAGES, 0x34, 2, 0), ("Data", MESSAGES, 0x54, 2, 0),
    ("Is58", MESSAGES, 0x58, 0, 0), ("Pick", MESSAGES, 0x68, 1, 0), ("Is6C", MESSAGES, 0x6C, 0, 0), ("Is48", 0x30AA_5140, 0x48, 0, 0),
    ("Text", 0x30AA_5148, 0x18, 2, 0), ("Cue", 0x30AA_5174, 0xC4, 3, 0), ("Resolve", WORLD, 0x04, 2, 0), ("Transform", WORLD, 0x3C, 6, 0),
    ("Flags", WORLD, 0x54, 2, 0), ("Type", WORLD, 0x60, 2, 0), ("Find", WORLD, 0xCC, 2, 0), ("Fade", WORLD, 0xD8, 5, 1),
    ("NewTimer", WORLD, 0xA8, 3, 0), ("FreeTimer", WORLD, 0xAC, 1, 0), ("StopTimer", WORLD, 0xB0, 1, 0), ("SetTimer", WORLD, 0xB8, 1, 1),
    ("RestartTimer", WORLD, 0xBC, 1, 0), ("PrepareMesh", MESHES, 0xA8, 3, 0), ("ChangeMesh", MESHES, 0xB0, 4, 0), ("SetMaterial", MESHES, 0xD4, 7, 0),
    ("Animate", THIS, 0x40, 7, 3), ("SetTarget", THIS, 0x44, 2, 0), ("BeginRound", THIS, 0xC4, 2, 0), ("AfterEgg", THIS, 0xCC, 1, 0),
    ("SandState", THIS, 0xE0, 2, 0), ("CountDamage", THIS, 0x100, 2, 0),
    // In the tables next to those that are called: nothing gets there.
    ("Delayed", MESSAGES, 0x4C, 0, 0), ("V64", THIS, 0x64, 0, 0), ("V48", THIS, 0x48, 0, 0),
];
/// The same for the module's own that stay as they are: name and address.
const MODULE_FUNCTIONS: [(&str, u32, usize, usize); 13] = [
    ("Progress", 0x308F_5174, 2, 0), ("StopEffect", 0x3083_E9B4, 3, 0), ("EggStep1", 0x304E_F0D0, 2, 0), ("EggStep2", 0x304D_AB2C, 2, 0),
    ("IsOff", 0x3072_D4D0, 1, 0), ("HealthBar", 0x3083_81D8, 3, 2), ("Sound", 0x3072_1BA0, 8, 0), ("Caption", 0x3053_DF94, 1, 3),
    ("EffectAt", 0x3076_D0A4, 6, 0), ("StartEffect", 0x3076_B488, 8, 0), ("HeavyState", 0x3012_1B48, 2, 0), ("SetState", 0x3078_73F4, 2, 0),
    ("Base", 0x3078_72C4, 3, 0),
];
/// Where the frame has a ninth argument, if a function takes one.
fn ninth(name: &str) -> Option<u32> {
    match name {
        "Sound" | "StartEffect" => Some(0x70),
        "Animate" => Some(0x78),
        _ => None,
    }
}

// Messages.
pub const LOAD: u32 = 0x1B;
pub const HIT: u32 = 0x43CB_755E;
pub const COMBO_ENDED: u32 = 0x4D98_1157;
pub const HIT_LANDED: u32 = 0x85AC_BF21;
pub const SHOW: u32 = 0xBF1F_CDA7;
pub const IS_GLIDING: u32 = 0x23DC_001C;
pub const MAY_FINISH: u32 = 0x49F2_622F;
pub const IS_BUSY: u32 = 0x7083_5B9B;
pub const GET_CLASS: u32 = 0x429B_8109;
const SURVIVOR_HIT: u32 = 0xEF6B_6588;

/// The game's memory. Nearly all of its 800 MB is never touched.
pub struct World {
    memory: Vec<u64>,
    /// Before any test.
    pristine: Regions,
    /// Comparisons made so far.
    pub compares: u64,
}
type Regions = Vec<Vec<u64>>;

impl World {
    /// The module, and an engine that can be called.
    fn new() -> Self {
        let mut world = Self { memory: vec![0; MEMORY_END as usize / 8], pristine: vec![], compares: 0 };
        let Some(path) = option_env!("GAMELOGIC_IMAGE") else { panic!("the tests are ignored without the image") };
        world.put(IMAGE, &std::fs::read(path).unwrap());
        for (i, (_, cell, place, ..)) in (0..).zip(ENGINE_FUNCTIONS) {
            let table = TABLES + 0x100 * CELLS.iter().position(|&c| c == cell).unwrap() as u32;
            world.put32(cell, table);
            world.put32(table + place, DESCRIPTORS + 8 * i);
            for other in [0, OTHERS] {
                world.put_words(DESCRIPTORS + 8 * (i + other), &[ENGINE + i + other, 0x0070_0000 + i + other]);
            }
        }
        world.pristine = world.regions();
        world
    }

    pub fn put(&mut self, address: u32, bytes: &[u8]) {
        for (at, &byte) in (address as usize..).zip(bytes) {
            let mut word = self.memory[at / 8].to_ne_bytes();
            word[at % 8] = byte;
            self.memory[at / 8] = u64::from_ne_bytes(word);
        }
    }
    pub fn put8(&mut self, address: u32, value: u8) {
        self.put(address, &[value]);
    }
    pub fn put16(&mut self, address: u32, value: u32) {
        self.put(address, &(value as u16).to_be_bytes());
    }
    pub fn put32(&mut self, address: u32, value: u32) {
        self.put(address, &value.to_be_bytes());
    }
    pub fn put_words(&mut self, address: u32, words: &[u32]) {
        for (at, &word) in (address..).step_by(4).zip(words) {
            self.put32(at, word);
        }
    }
    pub fn get8(&self, address: u32) -> u8 {
        self.memory[address as usize / 8].to_ne_bytes()[address as usize % 8]
    }
    pub fn get(&self, address: u32, size: u32) -> u32 {
        (address..address + size).fold(0, |value, at| value << 8 | u32::from(self.get8(at)))
    }
    pub fn get32(&self, address: u32) -> u32 {
        self.get(address, 4)
    }
    pub fn single(&self, address: u32) -> f32 {
        f32::from_bits(self.get32(address))
    }
    pub fn set_bits(&mut self, address: u32, clear: u32, set: u32) {
        self.put32(address, self.get32(address) & !clear | set);
    }

    pub fn regions(&self) -> Regions {
        REGIONS.map(|r| self.memory[r.start as usize / 8..r.end as usize / 8].to_vec()).into()
    }
    fn restore(&mut self, regions: &Regions) {
        for (range, words) in REGIONS.into_iter().zip(regions) {
            self.memory[range.start as usize / 8..range.end as usize / 8].copy_from_slice(words);
        }
        self.memory[STACK.start as usize / 8..STACK.end as usize / 8].fill(CANARY);
    }
    /// The caller's part of the stack, and how far down it was used.
    fn stack(&self) -> (Vec<u64>, u32) {
        let words = &self.memory[STACK.start as usize / 8..STACK.end as usize / 8];
        let lowest = words.iter().position(|&word| word != CANARY).unwrap_or(words.len());
        (words[(TOP - STACK.start) as usize / 8..].to_vec(), STACK.start + 8 * lowest as u32)
    }

    /// The module as it is in the file, and nothing in the objects but the engine's
    /// tables. Then what the document's tables have around a fight.
    pub fn base(&mut self) {
        let pristine = std::mem::take(&mut self.pristine);
        self.restore(&pristine);
        self.pristine = pristine;
        self.put(THIS + 4, &[0; 0x3000]);
        self.put_words(POINTER, &[CONFIG]);
        self.put_words(OTHER_POINTER, &[OTHER_CONFIG]);
        for (address, value) in [
            (HERO, HE), (SCORER, 0x8002), (METERS, 0x8010), (METERS + 4, 0x8011), (METERS + 8, 0x8012), (TIMER, 0x8006), (TIMER + 4, 0x8007),
            (HEALTH, 0x8003), (REMINDERS, 0x8004), (EGG_LISTENER, 0x8005), (LEVEL_MANAGER, 0x8001), (WIDGET_COUNT, 0x29), (WIDGET_TABLE, WIDGETS),
            (0, 0x8800), (WIDGET, 0x8900), (PHASE, 2), (LEVEL, 4), (DIFFICULTY, 2), (THIS + 0x10, 0x3F),
        ] {
            self.put32(address, value);
        }
        self.put_words(CONTROLS, &[0x9000, 0x9001, 0x9002, 0x9003, 0x9004, 0x9005, 0x9006, 0x9007]);
    }
}
const CANARY: u64 = 0x5AA5_5AA5_5AA5_5AA5;
// Handles.
pub const HE: u32 = 0x4001;
pub const OTHER: u32 = 0x5001;
pub const ALLY: u32 = 0x6001;

// ==== the engine ==============================================================

/// Everything about one call of the engine that a callee could see, and that has
/// a meaning: not the scratch registers, not LR, not where on the stack a payload
/// is, and not what is left of a stack frame around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub name: &'static str,
    /// Whether it was the second function of this name.
    other: bool,
    stack: u64,
    toc: u64,
    pub arguments: Vec<u32>,
    /// f1 and so on, as singles.
    pub singles: Vec<f64>,
    singles_bits: Vec<u64>,
    ninth: Option<u64>,
    pub payload: Vec<u8>,
    /// A hash of all memory that is compared, at this moment.
    memory: u64,
}
impl Call {
    /// Whether it was the function that [`exchange`] puts there.
    pub fn is_other(&self) -> bool {
        self.other
    }
}
/// Puts another function in the place of one of the engine's.
pub fn exchange(m: &Machine, name: &str) {
    let i = ENGINE_FUNCTIONS.iter().position(|function| function.0 == name).expect("one of them");
    let (_, cell, place, ..) = ENGINE_FUNCTIONS[i];
    m.write32(m.read32(cell) + place, DESCRIPTORS + 8 * (i as u32 + OTHERS));
}
/// What a pointer into the stack is in [`Call::arguments`].
pub const ON_STACK: u32 = 0x57AC_0000;

/// What somebody else writes in the middle of a call: where, how many bytes, what.
pub type Change = (u32, u32, fn(&mut Random) -> u32);

/// The engine and the rest of the game, for one run of one version.
pub struct Game<'a> {
    calls: RefCell<Vec<Call>>,
    /// How often one of the functions was called again, and how deep it is now.
    entered: Cell<u32>,
    depth: Cell<u32>,
    random: RefCell<Random>,
    reply: Reply<'a>,
}
/// What the engine does and returns for a call.
pub type Reply<'a> = &'a dyn Fn(&Game, &Machine, &str, &[u32]) -> u64;

pub fn one<T: Copy>(values: &[T], random: &mut Random) -> T {
    values[random.below(values.len() as u32) as usize]
}
/// Whether something happens that does in this many of 100 cases.
pub fn chance(random: &mut Random, percent: u32) -> bool {
    random.below(100) < percent
}
pub fn word(random: &mut Random) -> u32 {
    random.next_u64() as u32
}
/// Garbage in the half of a register that an address or a 32-bit number leaves.
fn high(random: &mut Random, low: u32) -> u64 {
    random.next_u64() << 32 | u64::from(low)
}

impl Game<'_> {
    fn call(&self, m: &mut Machine, target: u32) {
        let index = target.wrapping_sub(ENGINE);
        let (name, other, arguments, singles) = match MODULE_FUNCTIONS.iter().find(|f| f.1 == target) {
            Some(&(name, _, arguments, singles)) => (name, false, arguments, singles),
            None => {
                let known = ENGINE_FUNCTIONS.get((index % OTHERS) as usize).filter(|_| index < 2 * OTHERS);
                let &(name, _, _, arguments, singles) = known.unwrap_or_else(|| panic!("a call of {target:#x}"));
                (name, index >= OTHERS, arguments, singles)
            }
        };
        let mut arguments: Vec<u32> = m.c.gpr[3..3 + arguments].iter().map(|&r| r as u32).collect();
        if let "Fade" | "Animate" = name {
            arguments[3] = 0; // the originals leave r6 as it happens to be
        }
        let on_stack = |address: u32| STACK.contains(&address);
        let bytes = |address: u32, size: u32| (0..size).map(|i| m.read::<1>(address + i)[0]).collect::<Vec<_>>();
        let mut payload = match name {
            "Send" if arguments[3] != 0 => bytes(arguments[3], payload_size(arguments[2])),
            "SendSized" => bytes(arguments[3], arguments[4]),
            "Transform" => [2, 5].iter().filter(|&&i| arguments[i] != 0).flat_map(|&i| bytes(arguments[i], 12)).collect(),
            _ => vec![],
        };
        if name == "SendSized" && arguments[2] == HIT && on_stack(arguments[3]) {
            // The original leaves these as they happen to be, and nothing reads them.
            [0x1C, 0x1D, 0x1E, 0x1F, 0x7E, 0x7F, 0x8D, 0x8E, 0x8F].into_iter().for_each(|i| payload[i] = 0);
        }
        if name == "Send" && on_stack(arguments[1]) {
            payload.extend(bytes(arguments[1], 0x38));
        }
        let memory = REGIONS.into_iter().flat_map(|r| r.step_by(8)).fold(0u64, |hash, a| {
            (hash ^ u64::from_ne_bytes(m.read(a))).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29)
        });
        let call = Call {
            name, other, stack: m.c.gpr[1], toc: m.c.gpr[2], payload, memory,
            arguments: arguments.iter().map(|&a| if on_stack(a) { ON_STACK } else { a }).collect(),
            singles: m.c.fpr[1..=singles].to_vec(),
            singles_bits: m.c.fpr[1..=singles].iter().map(|f| f.to_bits()).collect(),
            ninth: ninth(name).map(|offset| u64::from_be_bytes(m.read(m.c.gpr[1] as u32 + offset))),
        };
        assert_eq!(m.c.gpr[1] % 16, 0, "{name}: the stack is not aligned");
        let count = {
            let mut calls = self.calls.borrow_mut();
            calls.push(call);
            assert!(calls.len() < 5_000, "it does not end");
            calls.len()
        };

        let result = (self.reply)(self, m, name, &arguments);
        // Whatever a callee may overwrite, it does.
        let mut garbage = Random(count as u64);
        for register in [0, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
            m.c.gpr[register] = garbage.next_u64();
        }
        m.c.fpr[..14].fill_with(|| f64::from_bits(garbage.next_u64()));
        m.c.cr = m.c.cr & 0x00FF_F000 | garbage.next_u64() as u32 & 0xFF00_0FFF;
        (m.c.ctr, m.c.lr, m.c.xer) = (garbage.next_u64(), garbage.next_u64(), garbage.next_u64() as u32);
        if index < 2 * OTHERS {
            m.c.gpr[2] = garbage.next_u64(); // another module's
        }
        m.c.gpr[3] = result;
    }

    /// Runs one of the functions from inside the engine: the version that runs
    /// anyway. What it left behind counts, too.
    pub fn run(&self, m: &Machine, function: Function, arguments: &[u32]) -> u64 {
        self.depth.set(self.depth.get() + 1);
        self.entered.set(self.entered.get() + 1);
        let mut c = m.c.clone();
        c.gpr[1] -= 0x400;
        c.gpr[2] = TOC.into();
        for (register, &argument) in c.gpr[3..].iter_mut().zip(arguments) {
            *register = argument.into();
        }
        let before = c.clone();
        m.run(function, &mut c);
        let kept = difference_after_call(&c, &before, Returns::Nothing);
        assert_eq!(kept, None, "{function:?} from inside: registers are not kept");
        self.depth.set(self.depth.get() - 1);
        if returns(function) == Returns::Nothing { 0 } else { c.gpr[3] }
    }
}

/// How many bytes of a message have a meaning, where the send does not say.
fn payload_size(message: u32) -> u32 {
    match message {
        COMBO_ENDED | 0x3EB => 4,
        IS_GLIDING | MAY_FINISH | IS_BUSY => 1,
        SURVIVOR_HIT => 8,
        0x3EC => 5,
        _ => 0,
    }
}

/// What the tables' engine does: a handle stays what it is, all else is 0.
pub fn plain(_: &Game, _: &Machine, name: &str, arguments: &[u32]) -> u64 {
    match name {
        "Resolve" if arguments[0] == ME => 0x7001,
        "Resolve" => arguments[0].into(),
        _ => 0,
    }
}

/// Any answer, and anybody may change anything while a function waits.
fn at_random(play: &Game, m: &Machine, name: &str, arguments: &[u32], changes: &[Change], top: &(Function, Vec<u32>)) -> u64 {
    let r = &mut Random(play.random.borrow_mut().next_u64());
    if !changes.is_empty() && chance(r, 35) {
        for _ in 0..r.below(3) + 1 {
            let (address, size, value) = one(changes, r);
            match size {
                1 => m.write(address, [value(r) as u8]),
                2 => m.write(address, (value(r) as u16).to_be_bytes()),
                _ => m.write32(address, value(r)),
            }
        }
    }
    if chance(r, 3) {
        // Another function, as somebody could put into the engine's table.
        let i = r.below(ENGINE_FUNCTIONS.len() as u32);
        let (_, cell, place, ..) = ENGINE_FUNCTIONS[i as usize];
        m.write32(m.read32(cell) + place, DESCRIPTORS + 8 * (i + OTHERS * r.below(2)));
    }
    if let "Send" | "SendSized" = name {
        let (message, payload) = (arguments[2], arguments[3]);
        if STACK.contains(&payload) && message != HIT {
            if chance(r, 50) {
                if let IS_GLIDING | MAY_FINISH | IS_BUSY | SHOW = message {
                    m.write(payload, [one(&[0, 1, 2, 3, 255], r)]);
                } else {
                    m.write32(payload, one(&[0, 5, 1000, 0x8000_0005, word(r)], r));
                }
            }
            if message == 0x3EC && name == "Send" {
                m.write(payload + 4, [one(&[0, 1, 1, 255], r)]);
            }
        }
    }
    if name == "Transform" {
        for vector in [2, 5].map(|i| arguments[i]).into_iter().filter(|&v| v != 0) {
            for i in 0..3 {
                let (near, far) = (between(r, -9.0, 9.0), between(r, -900.0, 900.0));
                m.write32(vector + 4 * i, one(&[near, near, far, far, 0, 0x8000_0000, 1f32.to_bits(), any_single(r)], r));
            }
        }
    }
    if play.depth.get() < 2 && chance(r, 4) {
        let (function, arguments) = match r.below(13) {
            0 => (Function::LandHit, vec![1, 1, 0, 0]),
            1 => (Function::EndCombo, vec![]),
            2 => (Function::PushMove, vec![r.below(4)]),
            3 => (Function::MarkLanded, vec![]),
            4 => (Function::SetState, vec![THIS, r.below(70)]),
            5 => (Function::UpdateRank, vec![r.below(50), 0]),
            6 => (Function::CollectEmblem, vec![r.below(900), 0]),
            7 => (Function::RefreshCombo, vec![]),
            8 => (Function::BestRank, vec![r.below(5), 0]),
            _ => top.clone(),
        };
        play.run(m, function, &arguments);
    }
    let low = match name {
        "Resolve" if arguments[0] != ME && chance(r, 75) => arguments[0],
        "Resolve" => one(&[HE, OTHER, 0x7001, NONE], r),
        "Type" => one(&[9, 0xA, 0xA, 0x11, 0x50], r),
        "Pick" => r.below(4) | one(&[0, 0x1_0000, 0xFFFF_0000], r),
        "Is58" | "Is6C" | "Is48" => one(&[0, 0, 1, 255, 256, 0x300], r),
        "IsOff" => one(&[0, 0, 1, 256], r),
        "Flags" => one(&[0, 0x20, 0x3F, 0xDF, NONE], r),
        "Data" => CONFIG,
        "Send" if arguments[2] == 0x3EB => r.below(8),
        "Send" if arguments[2] == GET_CLASS => one(&[0x3EF, 0x3F0, 0x3F1, 5], r),
        _ => word(r),
    };
    high(r, low)
}

// ==== comparing ===============================================================

/// What both versions did, if it was the same. Memory is left as they left it.
pub struct Outcome {
    pub c: PpuContext,
    pub calls: Vec<Call>,
    pub entered: u32,
}
impl Outcome {
    pub fn r3(&self) -> u32 {
        self.c.gpr[3] as u32
    }
    /// The messages that were sent, in order: to whom, which, and what with.
    pub fn sent(&self) -> Vec<(u32, u32, &[u8])> {
        self.calls.iter().filter(|call| call.name.starts_with("Send")).map(|call| (call.arguments[0], call.arguments[2], &call.payload[..])).collect()
    }
    pub fn call(&self, name: &str) -> Option<&Call> {
        self.calls.iter().find(|call| call.name == name)
    }
    pub fn names(&self) -> Vec<&'static str> {
        self.calls.iter().map(|call| call.name).collect()
    }
}

fn returns(function: Function) -> Returns {
    use Function::*;
    match function {
        RoundValue | OneShotValue => Returns::F1,
        ScaleDamage | PickAttack | CurrentState | RequestedState | RequestedStateToo | ScorpionOnHit | ScorpionBaseOnHit | ScorerOnMessage
        | MeterOnMessage | StateOnMessage | IsMoveBlocked | IsAttackerAllowed | SandOnHit | HeavySandOnHit | HeroOnHit => Returns::R3,
        _ => Returns::Nothing,
    }
}

/// Runs both versions from the same state, with the same engine.
pub fn try_compare(world: &mut World, function: Function, c: &PpuContext, traced: bool, seed: u64, reply: Reply) -> Result<Outcome, String> {
    struct Run {
        c: PpuContext,
        calls: Vec<Call>,
        stores: Vec<u32>,
        regions: Regions,
        stack: Vec<u64>,
        lowest: u32,
        entered: u32,
    }
    world.compares += 1;
    let before = world.regions();
    let mut run = |rust: bool| {
        world.restore(&before);
        let mut c = c.clone();
        let play = Game { calls: vec![].into(), entered: 0.into(), depth: 0.into(), random: Random(seed).into(), reply };
        let engine = |m: &mut Machine, target: u32| play.call(m, target);
        let mut stores = call_with_engine(function, &mut c, &mut world.memory, rust, Setting { engine: &engine, traced, god: false });
        stores.retain(|address| !STACK.contains(address));
        let (stack, lowest) = world.stack();
        Run { c, calls: play.calls.into_inner(), stores, regions: world.regions(), stack, lowest, entered: play.entered.get() }
    };
    let (original, rust) = (run(false), run(true));
    for i in 0..original.calls.len().max(rust.calls.len()) {
        // As text, as a NaN is not equal to itself: its bits are there as well.
        let [a, b] = [&rust, &original].map(|run| run.calls.get(i).map(|call| Call { singles: vec![], ..call.clone() }));
        if a != b {
            return Err(format!("call {i} differs: {a:x?}, original {b:x?}"));
        }
    }
    for ((range, rust), original) in REGIONS.into_iter().zip(&rust.regions).zip(&original.regions) {
        let Some(i) = (0..rust.len()).find(|&i| rust[i] != original[i]) else { continue };
        let at = range.start as usize + i * 8;
        return Err(format!("memory differs at {at:#x}: {:x?}, original {:x?}", rust[i].to_ne_bytes(), original[i].to_ne_bytes()));
    }
    // An original may store what is there already where Rust does not, never the
    // other way round. And nobody writes where it would not be noticed.
    if let Some(store) = rust.stores.iter().find(|a| original.stores.binary_search(a).is_err()) {
        return Err(format!("stores differ: only Rust writes {store:#x}"));
    }
    if let Some(store) = original.stores.iter().find(|a| !REGIONS.iter().any(|r| r.contains(a))) {
        return Err(format!("stores are not all looked at: {store:#x}"));
    }
    // The caller's frame: LR, and where a callee may keep its arguments.
    if let Some(i) = (0..rust.stack.len()).find(|&i| i > 2 && rust.stack[i] != original.stack[i]) {
        return Err(format!("the caller's stack differs at +{:#x}", 8 * i));
    }
    if rust.stack[14..].iter().any(|&word| word != CANARY) || rust.stack[..2] != [CANARY; 2] {
        return Err("the caller's stack was written to".into());
    }
    if rust.lowest < original.lowest {
        return Err(format!("the stack is used down to {:#x}, original {:#x}", rust.lowest, original.lowest));
    }
    if let Some(register) = difference_after_call(&rust.c, &original.c, returns(function)) {
        return Err(format!("registers differ: {register}"));
    }
    // Neither may change what the ABI keeps.
    if let Some(register) = difference_after_call(&rust.c, c, Returns::Nothing) {
        return Err(format!("not kept: {register}"));
    }
    Ok(Outcome { c: rust.c, calls: rust.calls, entered: rust.entered })
}

/// Registers full of garbage, but for the arguments.
fn context(random: &mut Random, arguments: &[u32]) -> PpuContext {
    let mut c = random.context();
    c.fpr.fill_with(|| f64::from_bits(random.next_u64()));
    (c.gpr[1], c.gpr[2]) = (TOP.into(), TOC.into());
    for (register, &argument) in c.gpr[3..].iter_mut().zip(arguments) {
        *register = high(random, argument);
    }
    c
}

thread_local!(static WORLD_OF_THREAD: RefCell<Option<World>> = const { RefCell::new(None) });
/// Runs a test on this thread's world. Making one takes a while.
pub fn with_world<R>(test: impl FnOnce(&mut World) -> R) -> R {
    WORLD_OF_THREAD.with_borrow_mut(|world| {
        let world = world.get_or_insert_with(World::new);
        world.base();
        test(world)
    })
}

/// One step with an engine that is told what to do: compared without and with every
/// access going to the runtime. Memory is left as after it.
#[track_caller]
pub fn step(world: &mut World, function: Function, arguments: &[u32], reply: Reply) -> Outcome {
    let before = world.regions();
    let c = context(&mut Random(world.compares), arguments);
    let mut compare = |traced| match try_compare(world, function, &c, traced, 0, reply) {
        Ok(outcome) => outcome,
        Err(error) => panic!("{function:?}, {arguments:x?}, traced {traced}: {error}"),
    };
    compare(true);
    world.restore(&before);
    let world_compare = try_compare(world, function, &c, false, 0, reply);
    world_compare.unwrap_or_else(|error| panic!("{function:?}, {arguments:x?}: {error}"))
}

// ==== any state ===============================================================

/// The bits of the single nearest to something in between.
fn between(r: &mut Random, low: f64, high: f64) -> u32 {
    let part = (r.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
    ((low + part * (high - low)) as f32).to_bits()
}
/// Special singles: NaNs of both kinds, infinities, zeros, the smallest and largest.
fn any_single(r: &mut Random) -> u32 {
    let any = word(r);
    one(&[0, 0x8000_0000, 0x3F80_0000, 0xBF80_0000, 0x3F00_0000, 0x42C8_0000, 1, 0x807F_FFFF, 0x0080_0000, 0x7F80_0000, 0xFF80_0000, 0x7FC1_2345,
        0xFFC0_0001, 0x7F81_2345, 0xFF80_0001, 0x7F7F_FFFF, 0x5015_02F9, 0xCF00_0000, 0x5F80_0000, any], r)
}
/// A state of an object: a u16.
type State = u32;

/// Makes one random state, for one function.
pub struct Maker<'a> {
    pub world: &'a mut World,
    pub r: &'a mut Random,
    /// Whether special numbers are everywhere.
    rich: bool,
    /// What the engine changes.
    changes: Vec<Change>,
}

fn handle(r: &mut Random) -> u32 {
    one(&[HE, HE, OTHER, NONE], r)
}
fn count(r: &mut Random) -> u32 {
    let any = word(r);
    one(&[0, 1, 2, 5, 100, NONE, any], r)
}
fn byte(r: &mut Random) -> u32 {
    one(&[0, 1, 255], r)
}
fn a_single(r: &mut Random) -> u32 {
    let (near, far) = (between(r, -5.0, 5.0), between(r, 0.0, 300.0));
    one(&[0, 0x3F80_0000, near, far], r)
}

/// Bytes with chosen fields, garbage in between.
struct Block {
    at: u32,
    bytes: Vec<u8>,
}
impl Block {
    fn put8(&mut self, offset: u32, value: u32) -> &mut Self {
        self.bytes[offset as usize] = value as u8;
        self
    }
    fn put16(&mut self, offset: u32, value: u32) -> &mut Self {
        self.bytes[offset as usize..][..2].copy_from_slice(&(value as u16).to_be_bytes());
        self
    }
    fn put(&mut self, offset: u32, value: u32) -> &mut Self {
        self.bytes[offset as usize..][..4].copy_from_slice(&value.to_be_bytes());
        self
    }
    /// Where a u16 says that something is.
    fn follow(&self, offset: u32) -> u32 {
        let at = offset as usize;
        offset + u32::from(u16::from_be_bytes([self.bytes[at], self.bytes[at + 1]]))
    }
}

impl Maker<'_> {
    fn one<T: Copy>(&mut self, values: &[T]) -> T {
        one(values, self.r)
    }
    fn chance(&mut self, percent: u32) -> bool {
        chance(self.r, percent)
    }
    fn word(&mut self) -> u32 {
        word(self.r)
    }
    /// A number with an edge.
    fn number(&mut self) -> u32 {
        let (any, small) = (self.word(), self.small());
        self.one(&[0, 1, 2, 3, 7, 40, 99, 100, 101, 250, 1000, 5000, 100_000, 0x7FFF_FFFF, 0x8000_0000, NONE, any, small, small])
    }
    fn small(&mut self) -> u32 {
        self.r.below(300)
    }
    fn handle(&mut self) -> u32 {
        self.one(&[HE, HE, HE, OTHER, ALLY, NONE, 0])
    }
    fn byte(&mut self) -> u32 {
        self.one(&[0, 0, 1, 1, 2, 255])
    }
    /// Any single.
    fn single(&mut self) -> u32 {
        if self.chance(if self.rich { 40 } else { 25 }) {
            return any_single(self.r);
        }
        let whole = (self.r.below(100) as f32 - 50.0).to_bits();
        let r = &mut *self.r;
        let values = [between(r, -3.0, 3.0), between(r, -500.0, 500.0), between(r, 0.0, 2e5), whole];
        self.one(&values)
    }
    /// One that makes sense, unless special numbers are everywhere.
    fn usual(&mut self) -> u32 {
        if self.rich && self.chance(40) {
            return any_single(self.r);
        }
        let whole = (self.r.below(20) as f32).to_bits();
        let r = &mut *self.r;
        let values = [between(r, 0.0, 3.0), between(r, 0.0, 90.0), whole];
        self.one(&values)
    }

    fn block(&mut self, at: u32, size: u32) -> Block {
        Block { at, bytes: (0..size).map(|_| self.r.next_u64() as u8).collect() }
    }
    fn write(&mut self, block: &Block) {
        self.world.put(block.at, &block.bytes);
    }
    fn put(&mut self, address: u32, words: &[u32]) {
        self.world.put_words(address, words);
    }

    // ---- around everybody ----

    fn globals(&mut self) {
        let handle = self.handle();
        let (phase, level, difficulty) = (self.one(&[2, 2, 2, 2, 2, 1, 3]), self.r.below(17), self.one(&[0, 1, 2, 2, 3, NONE]));
        self.put(HERO, &[handle]);
        self.put(PHASE, &[phase]);
        self.put(LEVEL, &[if level == 16 { NONE } else { level }, difficulty]);
    }
    /// An object with a state.
    fn object(&mut self, state: State) -> Block {
        let mut object = self.block(THIS, THIS_SIZE);
        let states = self.one(&[0, 8, 0x3A, 0x3B, 0x90, NONE]);
        object.put(0, TABLES + 0x100 * (CELLS.len() as u32 - 1)).put(0x10, states).put16(0x18, state);
        object
    }
    /// A hit of one of these kinds.
    fn hit(&mut self, kinds: &[u32], damage: &[u32]) {
        let mut hit = self.block(PAYLOAD, 0x9C);
        let damage = if damage.is_empty() || self.chance(33) { self.number() } else { self.one(damage) };
        let (kind, attacker, any) = (self.one(kinds), self.handle(), self.word());
        hit.put(0, kind).put(0x18, damage).put(0x44, attacker).put(0x4C, self.one(&[0, 0x1000, any]));
        for i in 0..6 {
            hit.put(0x20 + 4 * i, self.single());
        }
        self.write(&hit);
    }
    /// Classes of attackers, at an offset of a configuration.
    fn classes(&mut self, config: &mut Block, offset: u32) {
        let count = self.one(&[0, 1, 2, 3, 5]);
        config.put16(offset, self.one(&[8, 0x20])).put16(offset + 2, count);
        let first = config.follow(offset);
        for i in 0..6 {
            let any = self.word();
            config.put(first + 4 * i, self.one(&[0x3EF, 0x3F0, 0x3F1, 5, any]));
        }
    }

    // ---- an actor's numbers ----

    fn numbers(&mut self) -> Vec<u32> {
        let [mut block, mut out, mut modifiers] = [(THIS, 0x134), (TAB, 0x4C), (TAB + 0x100, 0x4C)].map(|(at, size)| self.block(at, size));
        for offset in (0..0x4C).step_by(4) {
            let is_word = matches!(offset, 0 | 0x3C..);
            let value = |m: &mut Self| if is_word { m.number() } else { m.single() };
            let part = [0, 0x8000_0000, self.single(), self.single(), between(self.r, -2.0, 2.0)];
            modifiers.put(offset, self.one(&part));
            out.put(offset, value(self));
            let [mut min, mut max] = [value(self), value(self)];
            if self.chance(60) {
                if is_word {
                    (min, max) = (min.min(max), min.max(max));
                } else {
                    (min, max) = (between(self.r, -900.0, 9.0), between(self.r, 9.0, 9000.0));
                }
            }
            block.put(0x50 + offset, value(self)).put(0x9C + offset, min).put(0xE8 + offset, max);
        }
        [&block, &out, &modifiers].into_iter().for_each(|b| self.write(b));
        vec![THIS, TAB, TAB + 0x100]
    }

    // ---- the Scorpion ----

    fn scorpion(&mut self) -> Vec<u32> {
        self.globals();
        let state = self.one(SCORPION_STATES);
        let mut him = self.object(state);
        him.put(0x14, state).put(0x10, if self.r.below(5) != 0 { 0x40 } else { 9 });
        let bits = [(0x0100_0000, 45), (0x8000_0000, 15), (0x0080_0000, 15), (0x0002_0000, 15)];
        let flags = [(0x0800_0000, 40), (0x0040_0000, 20)];
        let mut some = |all: &[(u32, u32)]| {
            let any = self.word() & !all.iter().map(|b| b.0).sum::<u32>();
            all.iter().fold(any, |bits, &(bit, percent)| if self.chance(percent) { bits | bit } else { bits })
        };
        let (bits, flags) = (some(&bits), some(&flags));
        let any = [self.word(), 1 + self.r.below(99_999), self.word() | 1, 1 + self.small()];
        let full = self.one(&[300, 1000, 20_000, 7, 1, any[1], any[0]]);
        let health = [self.small(), self.number()];
        him.put(0x1290, bits).put(0x1334, flags).put(0x528, POINTER).put(0x1294, OTHER_POINTER);
        him.put(0x1298, self.one(&[0, 1, 2, 2, 3, any[0]])).put(0x12A8, self.r.below(5));
        him.put(0x564, self.one(&[0, 1, full, full / 3, full / 2, full / 3 * 2, health[0], health[1]]));
        him.put(0x12AC, self.one(&[0, full / 6, full / 6 + 1, health[1]]));
        for i in 0..8 {
            him.put(0x574 + 4 * i, if self.chance(30) { self.single() } else { self.usual() });
        }
        self.write(&him);
        let mut config = self.block(CONFIG, 0x800);
        config.put(0x14, full).put(0xA0, self.one(&[1, 2, 3, 10, 100, any[3], any[2], 0]));
        self.write(&config);
        let mut config = self.block(OTHER_CONFIG, 0x800);
        config.put(0x14, full).put16(0x10C, self.one(&[8, 0x40, 0x100]));
        self.write(&config);
        self.changes = vec![
            (HERO, 4, handle), (THIS + 0x1290, 4, word), (THIS + 0x1334, 4, word), (THIS + 0x564, 4, count), (THIS + 0x1234, 4, count),
            (PAYLOAD, 4, |r| one(&[4, 0x26, 3], r)), (PAYLOAD + 0x18, 4, count), (PAYLOAD + 0x44, 4, handle), (THIS + 0x5F8, 4, count),
            (THIS + 0x12A8, 4, |r| r.below(4)), (EGG_LISTENER, 4, count), (THIS + 0x18, 2, |r| one(SCORPION_STATES, r)),
            (THIS + 0x1298, 4, |r| r.below(4)), (THIS + 0x12AC, 4, count), (CONFIG + 0x14, 4, count), (CONFIG + 0xA0, 4, count),
            (OTHER_CONFIG + 0x14, 4, count), (THIS + 0x1138, 4, handle), (PAYLOAD + 0x2C, 4, a_single), (PAYLOAD + 0x34, 4, a_single),
        ];
        vec![THIS]
    }
    fn scorpion_and_number(&mut self) -> Vec<u32> {
        self.scorpion();
        vec![THIS, self.number()]
    }
    fn round(&mut self) -> Vec<u32> {
        self.scorpion();
        if self.chance(10) {
            for i in 0..9 {
                let zero = self.one(&[0, 0, 0x8000_0000]);
                self.put(THIS + 0x574 + 4 * i, &[zero]);
            }
        }
        vec![THIS, self.one(&[0, 1, 2, 2, 3, 5])]
    }
    fn scorpion_hit(&mut self) -> Vec<u32> {
        self.scorpion();
        let small = self.small();
        self.hit(&[0x26, 0x26, 0x26, 0x3A, 6, 0x13, 4, 3, 1], &[0, 1, small]);
        vec![THIS, PAYLOAD]
    }

    // ---- objects with states ----

    fn stateful(&mut self) -> Vec<u32> {
        let state = self.one(&[0, 5, 0x10, 0x8001]);
        let object = self.object(state);
        self.write(&object);
        vec![THIS]
    }
    fn new_state(&mut self) -> Vec<u32> {
        let limit = self.number();
        let mut object = self.object(3);
        object.put(0x10, limit);
        self.write(&object);
        self.changes = vec![(THIS + 0x14, 4, count), (THIS + 0x10, 4, count)];
        let any = self.number();
        vec![THIS, self.one(&[0, limit, limit.wrapping_sub(1), limit.wrapping_add(1), any])]
    }
    fn any_message(&mut self) -> Vec<u32> {
        self.stateful();
        self.changes = vec![(THIS + 4, 4, count)];
        let any = self.word();
        vec![THIS, self.one(&[LOAD, LOAD, 0x1A, 0, any]), PAYLOAD]
    }

    // ---- combos ----

    /// The scorer with a sequence, and combos, some of which begin like it.
    fn combos(&mut self) -> Vec<u32> {
        self.globals();
        let length = self.one(&[0, 1, 1, 2, 3, 4, 5, 19, 20, 20]);
        let rows = self.one(&[0, 1, 3, 6, 12, 40]);
        let stride = self.one(&[0x18, 0x1C, 0x20]);
        let sequence: Vec<u32> = (0..20).map(|_| self.r.below(4)).collect();
        let mut config = self.block(CONFIG, 0x1C00);
        config.put16(4, 0x10).put(0x14, stride);
        let first = 0x14 + stride * rows.max(1) + 8;
        let mut moves_at = first;
        for i in 0..rows {
            let row = 0x14 + i * stride;
            let of_row = if self.chance(60) { length } else { 1 + self.r.below(4) };
            let the_same = self.chance(35);
            if i != 0 {
                config.put(row, self.word()); // only the first row's stride counts
            }
            if moves_at + 4 * of_row > 0x1B00 {
                moves_at = first;
            }
            config.put16(row + 4, moves_at - (row + 4)).put16(row + 6, of_row).put(row + 0xC, self.usual()).put(row + 0x14, self.single());
            for k in 0..of_row {
                config.put(moves_at + 4 * k, if the_same { sequence[k as usize] } else { self.r.below(4) });
            }
            if self.chance(80) {
                moves_at += 4 * of_row;
            }
        }
        self.write(&config);
        let mut state = self.block(MOVES, 0xA8 + 4 * 48);
        for (i, &action) in (0..).zip(&sequence) {
            state.put(8 * i, action).put8(8 * i + 4, if self.chance(30) { self.byte() } else { 0 });
        }
        state.put(0xA0, POINTER).put(0xA4, rows);
        for i in 0..48 {
            state.put(0xA8 + 4 * i, if self.chance(20) { self.single() } else { self.usual() });
        }
        self.write(&state);
        let sums = [0; 2].map(|_| if self.chance(20) { self.single() } else { self.usual() });
        self.put(WEIGHT_SUM, &sums);
        let mut this = self.block(THIS + 4, 0x7C);
        this.put(0x40 - 4, length);
        self.write(&this);
        let action = self.r.below(4);
        self.put(PAYLOAD, &[action]);
        self.changes = vec![(THIS + 0x40, 4, |r| r.below(20)), (PAYLOAD, 4, count), (SCORER, 4, handle), (WEIGHT_SUM, 4, a_single), (COMBO_COUNT, 4, a_single)];
        vec![THIS]
    }
    fn scorer_message(&mut self) -> Vec<u32> {
        self.combos();
        let any = self.word();
        vec![THIS, self.one(&[0x3E8, 0x3E9, 0x3EA, 0x3EA, 0x3EA, 0x3EA, 0x3EB, 0x3EC, 0x3ED, 0x3E7, 0x3EE, LOAD, any]), PAYLOAD]
    }
    fn a_move(&mut self) -> Vec<u32> {
        self.globals();
        self.changes = vec![(SCORER, 4, handle)];
        vec![self.number()]
    }

    /// The meter and the level's statistics, with any time since the last hit.
    fn meter(&mut self) -> Vec<u32> {
        self.globals();
        let mut live = self.block(LIVE, 0xA90);
        live.put(0x32C, self.one(&[0, 1, 40, 200]));
        for i in 0..200 {
            live.put(0xC + 4 * i, NONE);
        }
        for i in 0..3 {
            let small = [self.small(), self.small()];
            live.put(0x35C + 4 * i, self.one(&[0, 0, 1, 2, 5, 998, 999, 1000, NONE, small[0]]));
            live.put(0x354 + 4 * i, self.one(&[0, 1, 2, 7, NONE, small[1]]));
            live.put(0x358 + 4 * i, self.number()).put(0x350 + 4 * i, self.number());
        }
        self.write(&live);
        let any = [self.word(), self.word(), self.single()];
        let time = self.one(&[0, 59, 100, 3599, 3700, 20_000, any[0]]);
        let clock = if self.chance(80) { [time / 3600, time / 60 % 60, self.usual()] } else { any };
        self.put(HIT_CLOCK, &clock);
        let now = clock[0].wrapping_mul(3600).wrapping_add(clock[1].wrapping_mul(60)) as f32 + f32::from_bits(clock[2]);
        let window = self.one(&[1f32, 3.0, 5.0, f32::from_bits(any[2])]);
        self.put(WINDOW, &[window.to_bits()]);
        self.last_hit(now, window);
        let widgets = self.one(&[0x29, 0x29, 0x11, 0x10, 0]);
        self.put(WIDGET_COUNT, &[widgets]);
        let widget = self.block(WIDGET, 0x100);
        self.write(&widget);
        self.changes = vec![
            (HIT_COUNT, 4, |r| one(&[0, 1, 7], r)), (COMBOS, 4, |r| one(&[0, 1, 9, NONE], r)), (COMBOS + 4, 4, count), (LAST_HIT, 4, a_single),
            (WIDGET_COUNT, 4, |r| one(&[0x29, 0x10], r)), (METERS, 4, |r| one(&[0x8010, 0x8020], r)), (TIMER, 4, |r| r.below(99)),
            (WINDOW, 4, a_single), (SCORER, 4, handle), (HIT_CLOCK + 8, 4, a_single), (WIDGET, 4, count),
        ];
        vec![]
    }
    fn last_hit(&mut self, now: f32, window: f32) {
        let any = f32::from_bits(self.single());
        let last = self.one(&[now, now - window, now - window * 1.01, now - 0.5, any]);
        self.put(LAST_HIT, &[last.to_bits()]);
    }
    fn combo_over(&mut self) -> Vec<u32> {
        self.meter();
        vec![self.number(), self.r.below(3)]
    }
    fn landed(&mut self) -> Vec<u32> {
        self.meter();
        let meter = if self.chance(30) { self.r.below(3) } else { 0 };
        if meter == 1 && self.chance(50) {
            self.put(HIT_COUNT + 4, &[0]); // where the time of the last hit is
        }
        vec![self.one(&[0, 1, 1, 1, 2]), self.one(&[0x3A, 0, 1, 4, 0x26]), self.word(), meter]
    }
    fn meter_message(&mut self) -> Vec<u32> {
        self.meter();
        let mut config = self.block(CONFIG, 0x100);
        let (ranks_at, ranks) = (self.one(&[0x10, 0x24]), self.one(&[0, 1, 2, 3, 4, 6]));
        config.put(8, self.usual()).put16(0xC, ranks_at).put16(0xE, ranks);
        let mut hits = [0; 6].map(|_| self.r.below(60));
        hits.sort_unstable();
        for (i, hits) in (0..).zip(hits) {
            config.put(0xC + ranks_at + 4 * i, if self.chance(95) { hits } else { self.number() });
        }
        self.write(&config);
        self.put(METER_DATA, &[POINTER]);
        self.put(THIS + 4, &[CONFIG]);
        let (small, any) = (self.r.below(70), [self.number(), self.word()]);
        let payload = [self.one(&[small, any[0]]), self.one(&[0, 0, 1, any[1]])];
        self.put(PAYLOAD, &payload);
        let best = self.r.below(6);
        self.put(BEST_RANK, &[best]);
        let message = self.one(&[7, 7, LOAD, COMBO_ENDED, COMBO_ENDED, COMBO_ENDED, HIT_LANDED, 0x1C, COMBO_ENDED - 1, any[1]]);
        vec![THIS, message, PAYLOAD]
    }
    fn a_rank(&mut self) -> Vec<u32> {
        self.meter();
        let (i, value) = (self.r.below(4), self.number());
        let any = self.number();
        let old = self.one(&[value, value.wrapping_add(1), any]);
        self.put(BEST_RANK + 4 * i, &[old]);
        vec![value, i]
    }
    fn statistics(&mut self) -> Vec<u32> {
        self.meter();
        if self.chance(80) {
            let live = self.block(LIVE, 0xA90);
            self.write(&live);
        }
        for (at, size) in [(LEVEL_STATE, 0x24), (LEVEL_CLOCK, 12)] {
            let block = self.block(at, size);
            self.write(&block);
        }
        vec![]
    }
    fn copy(&mut self) -> Vec<u32> {
        let block = self.block(TAB, 0x400);
        self.write(&block);
        vec![TAB]
    }
    fn emblem(&mut self) -> Vec<u32> {
        self.meter();
        let table = self.r.below(2);
        let count = self.one(&[0, 5, 60, 200]);
        let mut ids: Vec<u32> = (0..count).map(|_| {
            let id = [self.word(), self.r.below(900), 200 * self.r.below(9) + 199];
            self.one(&id)
        }).collect();
        let mut places = [NONE; 200];
        let free = |places: &[u32; 200], id: u32| (0..200).map(|i| (id % 200 + i) as usize % 200).find(|&place| places[place] == NONE);
        for &id in &ids {
            if let Some(place) = free(&places, id) {
                places[place] = id;
            }
        }
        if self.chance(20) {
            // The same one twice: the first place counts.
            let id = ids.first().copied().unwrap_or(7);
            for _ in 0..2 {
                places[(id % 200 + self.r.below(40)) as usize % 200] = id;
            }
            ids = vec![id];
        }
        self.put(PLACES + 0x324 * table, &places);
        self.put(PLACES + 0x324 * table + 0x320, &[count]);
        self.changes = vec![(LEVEL, 4, |r| r.below(16))];
        let id = if !ids.is_empty() && self.chance(85) { self.one(&ids) } else { self.word() };
        vec![id, table]
    }
    fn action(&mut self) -> Vec<u32> {
        self.globals();
        let hero = self.one(&[1, 2, 3, 4, 4, 4]);
        self.put(HERO_IN_PLAY, &[hero]);
        self.changes = vec![(HERO, 4, handle), (HERO_IN_PLAY, 4, |r| r.below(5))];
        let any = self.word();
        let action = self.one(&[0x4F, 0x1E, 0x1F, 0x20, 0x4A, 0x4E, 0x4A, 0xD, 0x33, 0xD, 0x2D, 0x2D, 0, 5, any]);
        vec![action, self.word(), self.one(&[0, 1, 1, 2]), self.word()]
    }

    // ---- who else is hit ----

    fn metro(&mut self) -> Vec<u32> {
        self.globals();
        let state = self.one(&[2, 2, 2, 2, 1]);
        let mut metro = self.object(state);
        let small = [self.small(), self.number()];
        let full = self.one(&[100, 500, 1, 0, 0, small[0], NONE]);
        let warned = if self.chance(40) { self.byte() } else { 0 };
        let flags = self.word() & !0x40 | if self.chance(30) { 0x40 } else { 0 };
        metro.put(0x58, POINTER).put8(0xD4, warned).put(0x88, self.one(&[0, 0, 1])).put16(0x80, flags);
        metro.put(0x7C, self.one(&[full, full / 2, full / 4 * 3, (full / 4 * 3).wrapping_sub(1), small[1]]));
        self.write(&metro);
        let mut config = self.block(CONFIG, 0x200);
        config.put(0x44, full);
        self.write(&config);
        let mut payload = self.block(PAYLOAD, 12);
        let damage = [self.small(), self.small(), self.number()];
        payload.put(4, self.one(&[0, 0, 1, damage[0], damage[1], damage[2]]));
        self.write(&payload);
        self.changes = vec![(THIS + 0x7C, 4, count), (HERO, 4, handle), (THIS + 0x80, 2, word), (THIS + 0xD4, 1, byte), (THIS + 0xF8, 4, count),
            (THIS + 0x108, 1, byte), (CONFIG + 0x44, 4, count)];
        // The payload can be a part of the metro, and what is left can be written over a half of its health.
        vec![THIS, if self.chance(5) { THIS + self.one(&[0x72, 0x74, 0x76, 0x78, 0x7C]) } else { PAYLOAD }]
    }
    fn attacker(&mut self) -> Vec<u32> {
        self.globals();
        let mut config = self.block(CONFIG, 0x200);
        self.classes(&mut config, 0x40);
        self.write(&config);
        self.changes = vec![(CONFIG + 0x42, 2, |r| r.below(6)), (CONFIG + 0x48, 4, |r| one(&[0x3EF, 0x3F0, 5], r)), (CONFIG + 0x60, 4, |r| one(&[0x3EF, 0x3F0, 5], r))];
        vec![self.handle(), CONFIG + 0x40]
    }
    fn sand(&mut self) -> Vec<u32> {
        self.globals();
        let state = self.one(&[0x88, 0x89, 0x8A, 0x8B, 0x8C, 0x8E, 0x10, 0x28]);
        let mut enemy = self.object(state);
        enemy.put(0xEA0, CONFIG).put(0x534, OTHER_CONFIG).put(0xEC0, self.one(&[NONE, 0x9900])).put(0x1F4, self.handle());
        self.write(&enemy);
        let mut config = self.block(CONFIG, 0x200);
        config.put16(8, 0x40).put16(0xC, 0x60);
        self.write(&config);
        let mut config = self.block(OTHER_CONFIG, 0x200);
        self.classes(&mut config, 0x148);
        self.write(&config);
        self.changes = vec![
            (HERO, 4, handle), (THIS + 0xF1C, 4, word), (PAYLOAD, 4, |r| one(&[0x3C, 0x44, 0x45, 3], r)), (PAYLOAD + 0x44, 4, handle),
            (PAYLOAD + 0x18, 4, count), (THIS + 0x1F4, 4, handle), (THIS + 0xEB0, 4, count), (THIS + 0xEB4, 4, count), (THIS + 0xEB8, 4, count),
            (THIS + 0xEC4, 4, count), (THIS + 0xEC8, 4, count), (THIS + 0xECC, 4, count), (THIS + 0xEC0, 4, handle), (THIS + 0xD1C, 4, word),
            (THIS + 0x18, 2, |r| one(&[0x8E, 0x89, 0x10], r)),
        ];
        vec![THIS]
    }
    fn sand_hit(&mut self) -> Vec<u32> {
        self.sand();
        self.hit(SAND_KINDS, &[0]);
        vec![THIS, PAYLOAD]
    }
    fn heavy_hit(&mut self) -> Vec<u32> {
        self.globals();
        let state = self.one(&[0x2E, 0x2F, 0x30, 0x31, 0x28, 0x28, 0x14, 0x10]);
        let mut enemy = self.object(state);
        enemy.put8(0xA38, self.byte()).put(0x53C, POINTER).put(0x1F4, self.handle());
        if self.chance(50) {
            enemy.put(0x550, 0);
        }
        self.write(&enemy);
        let mut config = self.block(CONFIG, 0x200);
        config.put16(0xC, 0x40);
        for i in 0..6 {
            config.put(0x4C + 4 * i, self.single());
        }
        self.write(&config);
        self.hit(SAND_KINDS, &[0]);
        self.changes = vec![
            (HERO, 4, handle), (THIS + 0xA38, 1, byte), (PAYLOAD, 4, |r| one(&[0x3C, 0x44, 0x45, 3], r)), (PAYLOAD + 0x18, 4, count),
            (PAYLOAD + 0x44, 4, handle), (THIS + 0x550, 4, word), (THIS + 0x1F4, 4, handle), (THIS + 0xA28, 4, count),
            (THIS + 0x18, 2, |r| one(&[0x28, 0x14], r)),
        ];
        vec![THIS, PAYLOAD]
    }
    fn hero_hit(&mut self) -> Vec<u32> {
        self.globals();
        self.hit(&[1, 2, 3], &[]);
        let any = self.word() & !0x1000;
        let (flags, difficulty) = (self.one(&[0, 0, 0, 0x1000, any]), self.one(&[2, 2, 2, 1, 0]));
        self.put(PAYLOAD + 0x4C, &[flags]);
        self.put(DIFFICULTY, &[difficulty]);
        self.put(THIS + 0x48, &[POINTER]);
        let mut config = self.block(CONFIG, 0x200);
        config.put16(8, 0x40);
        for i in 0..8 {
            let usual = [0.25f32, 0.5, 1.0, 2.0].map(f32::to_bits);
            let part = between(self.r, 0.0, 3.0);
            config.put(0x48 + 4 * i, if self.chance(30) { self.single() } else { self.one(&[usual[0], usual[1], usual[2], usual[3], part]) });
        }
        self.write(&config);
        self.changes = vec![(PAYLOAD + 0x18, 4, count), (PAYLOAD + 0x4C, 4, word), (DIFFICULTY, 4, |r| r.below(3)), (LEVEL, 4, |r| r.below(14)),
            (HEALTH, 4, handle), (CONFIG + 0x48, 4, a_single)];
        vec![THIS, PAYLOAD]
    }
    fn worker_hit(&mut self) -> Vec<u32> {
        self.globals();
        self.hit(&[1, 2, 3], &[]);
        let state = self.one(&[4, 5, 6, 7, 8, 0x10]);
        let mut worker = self.object(state);
        let is_hit = if self.chance(30) { self.byte() } else { 0 };
        worker.put8(0x608, is_hit).put(0x600, self.one(&[NONE, 77])).put(0x10, self.one(&[0x11, 0x10, NONE]));
        self.write(&worker);
        self.changes = vec![(HERO, 4, handle), (THIS + 0x600, 4, count), (THIS + 0x18, 2, |r| r.below(20)), (LEVEL_MANAGER, 4, handle),
            (THIS + 0x608, 1, byte), (CONTROLS, 4, handle), (CONTROLS + 4, 4, handle)];
        vec![THIS, PAYLOAD]
    }
    fn survivor_hit(&mut self) -> Vec<u32> {
        self.globals();
        self.hit(&[1, 2, 3], &[]);
        let state = self.one(&[3, 4, 5, 0x10, 31, 32, 40, 63, 64, 70]);
        let mut survivor = self.object(state);
        let (any, ready) = (self.word(), if self.chance(40) { self.byte() } else { 1 });
        survivor.put(0x14, if self.chance(90) { state } else { 1 }).put8(0x644, ready).put(0x64C, self.one(&[NONE, NONE, any]));
        self.write(&survivor);
        self.changes = vec![(THIS + 0x18, 2, |r| r.below(20)), (PAYLOAD + 0x18, 4, count), (PAYLOAD + 0x44, 4, handle), (THIS + 0x648, 4, count),
            (LEVEL_MANAGER, 4, handle), (CONTROLS, 4, handle), (THIS + 0x644, 1, byte)];
        vec![THIS, PAYLOAD]
    }
    fn nothing(&mut self) -> Vec<u32> {
        self.globals();
        self.changes = vec![(SCORER, 4, handle)];
        vec![]
    }
}
const SCORPION_STATES: &[State] = &[4, 5, 8, 9, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x2F, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x10];
const SAND_KINDS: &[u32] = &[0x3C, 0x3C, 0x44, 0x44, 0x45, 3, 4, 0x26];

fn any_state(maker: &mut Maker, function: Function) -> Vec<u32> {
    use Function::*;
    match function {
        ApplyModifier => maker.numbers(),
        ScaleDamage | CountDamage | SendAround => maker.scorpion_and_number(),
        BeginRound => maker.round(),
        RoundValue | OneShotValue | PickAttack => maker.scorpion(),
        ScorpionOnHit | ScorpionBaseOnHit => maker.scorpion_hit(),
        BestRank | SetComboHandle => maker.a_rank(),
        ClearBlock => maker.copy(),
        ResetStats | StoreEssence => maker.statistics(),
        CurrentState | RequestedState | RequestedStateToo => maker.stateful(),
        ScorerOnMessage => maker.scorer_message(),
        FinishSequence | PushMove => maker.a_move(),
        ClearSequence | ScoreSequence | ResetWeights | MarkLanded => maker.nothing(),
        EndCombo | RefreshCombo => maker.meter(),
        MeterOnMessage => maker.meter_message(),
        IsMoveBlocked => maker.action(),
        UpdateRank => maker.combo_over(),
        LandHit => maker.landed(),
        CollectEmblem => maker.emblem(),
        DamageMetro => maker.metro(),
        IsAttackerAllowed => maker.attacker(),
        SandOnHit => maker.sand_hit(),
        RefreshSand => maker.sand(),
        HeavySandOnHit => maker.heavy_hit(),
        HeroOnHit => maker.hero_hit(),
        WorkerOnHit => maker.worker_hit(),
        SurvivorOnHit => maker.survivor_hit(),
        SetState => maker.new_state(),
        StateOnMessage => maker.any_message(),
        _ => unreachable!("not one of these"),
    }
}

/// Any state, any arguments, an engine that does anything. The numbers are how many
/// cases in an optimized build; `FUZZ_PART=n` makes it one in n of those.
pub fn fuzz(seed: u64, cases: &[(Function, u32)]) {
    let part: u32 = std::env::var("FUZZ_PART").map_or(1, |part| part.parse().expect("a number"));
    with_world(|world| {
        let mut random = Random(seed);
        for &(function, count) in cases {
            let count = if cfg!(debug_assertions) { count / 12 } else { count } / part;
            let (mut calls, mut entered, mut changed) = (0, 0, 0);
            for i in 0..count {
                world.base();
                let rich = random.below(10) == 0;
                let mut maker = Maker { world, r: &mut random, rich, changes: vec![] };
                let arguments = any_state(&mut maker, function);
                let changes = maker.changes;
                let c = context(&mut random, &arguments);
                let (traced, quiet, seed) = (random.below(4) != 0, random.below(4) == 0, random.next_u64());
                let top = (function, arguments.clone());
                let reply = |play: &Game, m: &Machine, name: &str, arguments: &[u32]| at_random(play, m, name, arguments, if quiet { &[] } else { &changes }, &top);
                let before = world.regions();
                let outcome = try_compare(world, function, &c, traced, seed, &reply)
                    .unwrap_or_else(|e| panic!("{function:?} {i}, {arguments:x?}, traced {traced}, quiet {quiet}, rich {rich}: {e}"));
                calls += outcome.calls.len();
                entered += outcome.entered;
                changed += u32::from(world.regions() != before);
            }
            println!("{function:?}: {count} cases, {calls} calls, called again {entered} times, memory changed {changed}");
        }
        println!("{} comparisons on this thread", world.compares);
    });
}
