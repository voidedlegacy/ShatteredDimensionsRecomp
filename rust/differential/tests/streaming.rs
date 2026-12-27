//! `LevelStreamingManager`, checkpoints and restarts: Rust against the recompiled
//! originals.
//!
//! Nearly all of these functions call the engine, which is played here. Both
//! versions have to make the same calls in the same order, with the same
//! arguments, payloads, stack pointer and state of memory at each, and leave the
//! same memory. The engine answers by writing into the payloads, changes state in
//! the middle of calls, and calls the functions again from inside others.
//!
//! The sequences go further: there the engine delivers messages, loads packages,
//! and plays a level's main control and the Hobgoblin's fight. The functions run
//! a whole level that way, with either version, and are compared after every step.
//!
//! The originals read constants and the table of all packages from the module's
//! image, so that is loaded from the local copy. Nothing of it is here: zones and
//! what they load are made up.
//!
//! The tables are those of `docs/wave2_streaming.md`.
#![cfg_attr(not(have_gamelogic_image), allow(dead_code, unused_imports))]

use differential::harness::{Function, Machine, Setting, call_with_engine, originals_used};
use differential::{PpuContext, Random, Returns, difference_after_call};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;

// ==== the world ===============================================================

const IMAGE: u32 = 0x3000_0000;
const TOC: u32 = 0x30A8_C7B0;
const NONE: u32 = u32::MAX;

const LOADING_SCREEN: u32 = 0x30A1_763C;
const PACKAGES: u32 = 0x30A1_7640;
const PACKAGE_SIZE: u32 = 0x110;
const PACKAGE_COUNT: u32 = 202;
const MANAGER_HANDLE: u32 = 0x30A2_4DF8;
const WIDGET_COUNT: u32 = 0x30A2_4E5C;
const SAVED_LEVEL: u32 = 0x30A2_5940;
const SAVED_CHECKPOINT: u32 = 0x30A2_5944;
const SAVED_DIFFICULTY: u32 = 0x30A2_5948;
const SOUNDS: [u32; 3] = [0x30A2_594C, 0x30A2_5950, 0x30A2_5954];
const LEVEL: u32 = 0x30A2_595C;
const DIFFICULTY: u32 = 0x30A2_5960;
const FADE: u32 = 0x30A2_596C;
const SAVE_MANAGER: u32 = 0x30A2_AF28;
const SAVED_HEALTH: u32 = 0x30A2_AF3C;
const HEALTH: u32 = 0x30A2_AF48;
const HERO: u32 = 0x30A2_AF54;
const CONTROL: u32 = 0x30A2_B3A0;
const ACTIVE: u32 = 0x30A2_B3A4;
const RESTART: u32 = 0x30A2_B3A8;
const HUD_OBJECT: u32 = 0x30A2_B3AC;
const SLOTS: u32 = 0x30A9_9B88;
const ENTITIES: u32 = SLOTS + 0x190;
const WIDGET_TABLE: u32 = 0x30AA_0404;
const REQUESTED_ZONE: u32 = 0x30AA_6BB8;
const DATA_PRESENT: u32 = 0x30AA_6BBC;
const DATA_START: u32 = 0x30AA_6BC0;
const LEVEL_INFO: u32 = 0x30AA_6E1C;
const PHASE: u32 = 0x30AA_6E40;
const DATA_LIVE: u32 = 0x30AA_6E48;
const DATA_CHECKPOINT: u32 = 0x30AA_6E88;
const RECORDED: u32 = 0x30AA_6EC8;
const SECTION: u32 = 0x30AA_6ED8;
const STATS: u32 = 0x30AA_F9A0;
const STATS_START: u32 = STATS + 0x38C;
const STATS_CHECKPOINT: u32 = STATS + 0x708;
const AUTOSAVE: u32 = 0x30AA_B1E8;
const ESSENCE: u32 = 0x30AB_0424;
const POSITION: u32 = 0x30AB_042C;
const COUNTS: u32 = 0x30AB_05C8;
const HUD_FLAG: u32 = 0x30AB_05DC;
const RESTART_ZONE: u32 = 0x30AB_05E0;

/// Made up, in low memory: the engine's tables, objects and buffers.
const TABLES: u32 = 0x1_0000;
const DESCRIPTORS: u32 = 0x1_0500;
const PAYLOADS: u32 = 0x1_0600; // 0xA0 bytes for each level of calls
const PAYLOAD_SIZE: u32 = 0xA0;
const WIDGETS: u32 = 0x1_1000;
const ROWS: u32 = 0x1_1800;
const ROW_COUNT: u32 = 26;
const RANGES: u32 = 0x1_1C00;
/// What the played control and fight know.
const PLAYED: u32 = 0x1_1F00;
const MANAGER: u32 = 0x1_4000;
/// From the start of its memory to the end of zone 64, were there one.
const AROUND_MANAGER: Range<u32> = MANAGER - 0x100..MANAGER + 0x2900;
const STACK: Range<u32> = 0x2_0000..0x3_0000;
const MEMORY_END: u32 = 0x30AB_A000;

const COUNT: u32 = MANAGER + 0xC4C;
const CURRENT: u32 = MANAGER + 0xC50;
const PREVIOUS: u32 = MANAGER + 0xC54;
const AREA_HANDLES: u32 = MANAGER + 0xC58;
const WAITING: u32 = MANAGER + 0xD98;
const SOON: u32 = MANAGER + 0xD9C;
const PENDING: u32 = MANAGER + 0xDA0;

/// All memory that is compared: everything a version may write but the stack.
const REGIONS: [Range<u32>; 14] = [
    0..0x100, TABLES..0x1_3000, AROUND_MANAGER, 0x30A1_7638..0x30A2_4CE8, 0x30A2_4DF8..0x30A2_4E60, 0x30A2_5940..0x30A2_5978, 0x30A2_AF28..0x30A2_AF58,
    0x30A2_B3A0..0x30A2_B3B0, SLOTS..SLOTS + 0x800, 0x30AA_0400..0x30AA_0408, 0x30AA_5120..0x30AA_5160, 0x30AA_6BB8..0x30AA_6EE0,
    0x30AA_B1E8..0x30AA_B1F0, 0x30AA_F9A0..0x30AB_05E8,
];
/// The part of it that is compared at every call, too: not what takes long.
const WATCHED: [Range<u32>; 8] = [
    ROWS..ROWS + 0x2E8, MANAGER..MANAGER + 0xDA8, 0x30A2_5940..0x30A2_5978, 0x30A2_AF28..0x30A2_AF58, 0x30A2_B3A0..0x30A2_B3B0,
    SLOTS..SLOTS + 0x1E0, 0x30AA_6BB8..0x30AA_6EE0, 0x30AB_0420..0x30AB_05E8,
];

/// The engine's functions: a name, the pointer to its table, the place in it, and
/// how many arguments it takes. Their addresses are `ENGINE + index`, and 16 more
/// for a second one of each, as somebody could put into the table.
const ENGINE: u32 = 0x4000_0000;
const ENGINE_FUNCTIONS: [(&str, u32, u32, usize); 11] = [
    ("Send", 0x30AA_5120, 0x00, 4), ("SendSized", 0x30AA_5120, 0x28, 6), ("SendDelayed", 0x30AA_5120, 0x4C, 7), ("System", 0x30AA_5120, 0x50, 1),
    ("Copy", 0x30AA_5138, 0x18, 3), ("QueryPackage", 0x30AA_5144, 0x24, 3), ("Resolve", 0x30AA_515C, 0x04, 2), ("Remove", 0x30AA_515C, 0x18, 2),
    ("GetTransform", 0x30AA_515C, 0x3C, 6), ("Enable", 0x30AA_515C, 0x78, 3), ("Find", 0x30AA_515C, 0xCC, 2),
];
/// The same for the module's own that stay as they are: name and address.
const MODULE_FUNCTIONS: [(&str, u32, usize); 14] = [
    ("Open", 0x3072_FA30, 2), ("Prefetch", 0x3073_0EEC, 2), ("Release", 0x3073_0370, 1), ("Spawn", 0x3075_0204, 4), ("Base", 0x3078_72C4, 3),
    ("ResetLevel", 0x308F_6DC0, 1), ("CommitRecords", 0x308F_7008, 0), ("SyncAllRecords", 0x308F_63E8, 0), ("RevertRecords", 0x308F_70C8, 0),
    ("LoadProgress", 0x308F_4EA8, 1), ("StoreProgress", 0x308F_4FE4, 0), ("StopSound", 0x3072_D758, 1), ("StartSound", 0x3072_D810, 1), ("Fade", 0x3083_3F4C, 1),
];

// Special handles.
const SELF: u32 = 0x8000_0001;
const FIRST: u32 = 0x8000_0002;
const NEXT: u32 = 0x8000_0003;

// Messages.
const ADD_ZONE: u32 = 0x3E8;
const RESET: u32 = 0x3E9;
const ENTER_ZONE: u32 = 0x3EA;
const GET_CURRENT: u32 = 0x3EB;
const ALL_OPEN: u32 = 0x3EC;
const NEXT_OPEN: u32 = 0x3ED;
const ANNOUNCE: u32 = 0x3EF;
const CLEAR_CURRENT: u32 = 0x3F0;
const REMOVE_AREAS: u32 = 0x3F1;
const IS_READY: u32 = 0x3F2;
const PACKAGE_OPENED: u32 = 0x6085_F2E6;
const ZONE_ENTERED: u32 = 0x8484_95D5;
const PACKAGE_LOADED: u32 = 0x1E0C_D921;
const SECTION_CHANGE: u32 = 0x565C_2425;
const SECTION_READY: u32 = 0x4F80_C570;
const SECTION_START: u32 = 0xF86C_1550;
const ZONE_ENTITY: u32 = 0x2A31_2297;
const NEXT_OPENED: u32 = 0x0A6A_A731;
const SHOW_WIDGET: u32 = 0xBF1F_CDA7;
const GET_HEALTH: u32 = 0x96F2_DD1A;
const REACHED: u32 = 0x089D_EC2E;
const CHECKPOINT_SET: u32 = 0xC4AA_6DD1;
const START_UP: u32 = 0x6C28_9373;
const POST_INIT: u32 = 0xC195_4E3B;

const fn zone(zone: u32) -> u32 {
    MANAGER.wrapping_add(0x1C).wrapping_add(zone.wrapping_mul(0x9C))
}
const fn action(zone_address: u32, index: u32) -> u32 {
    zone_address + 0x24 + 12 * index
}
const fn slot(index: u32) -> u32 {
    SLOTS + 8 * index
}
const fn row(id: u32) -> u32 {
    ROWS + 0x14 * id
}
const fn package(index: u32) -> u32 {
    PACKAGES + PACKAGE_SIZE * index
}

/// The game's memory. Nearly all of its 800 MB is never touched.
struct World {
    memory: Vec<u64>,
    /// Before any test.
    pristine: Regions,
    /// The IDs of all packages.
    ids: Vec<u32>,
}

type Regions = Vec<Vec<u64>>;

impl World {
    /// The module, and an engine that can be called.
    fn new() -> Self {
        let mut world = Self { memory: vec![0; MEMORY_END as usize / 8], pristine: vec![], ids: vec![] };
        let Some(path) = option_env!("GAMELOGIC_IMAGE") else { panic!("the tests are ignored without the image") };
        world.put(IMAGE, &std::fs::read(path).unwrap());
        for (i, (_, cell, place, _)) in (0..).zip(ENGINE_FUNCTIONS) {
            let table = TABLES + 0x10 * (cell - 0x30AA_5120);
            world.put32(cell, table);
            world.put32(table + place, DESCRIPTORS + 8 * i);
            for other in [0, 16] {
                world.put_words(DESCRIPTORS + 8 * (i + other), &[ENGINE + i + other, 0x0070_0000 + i + other]);
            }
        }
        world.ids = (0..PACKAGE_COUNT).map(|i| world.get32(package(i))).collect();
        assert_eq!(world.get32(package(PACKAGE_COUNT)), NONE, "the end of the table");
        assert!(world.ids.iter().all(|&id| id != NONE && id < 0x1_0000));
        world.pristine = world.regions();
        world
    }

    fn put(&mut self, address: u32, bytes: &[u8]) {
        for (at, &byte) in (address as usize..).zip(bytes) {
            let mut word = self.memory[at / 8].to_ne_bytes();
            word[at % 8] = byte;
            self.memory[at / 8] = u64::from_ne_bytes(word);
        }
    }
    fn put8(&mut self, address: u32, value: u8) {
        self.put(address, &[value]);
    }
    fn put32(&mut self, address: u32, value: u32) {
        self.put(address, &value.to_be_bytes());
    }
    fn put_words(&mut self, address: u32, words: &[u32]) {
        for (at, &word) in (address..).step_by(4).zip(words) {
            self.put32(at, word);
        }
    }
    fn get8(&self, address: u32) -> u8 {
        self.memory[address as usize / 8].to_ne_bytes()[address as usize % 8]
    }
    fn get(&self, address: u32, size: u32) -> u32 {
        (address..address + size).fold(0, |value, at| value << 8 | u32::from(self.get8(at)))
    }
    fn get32(&self, address: u32) -> u32 {
        self.get(address, 4)
    }

    fn regions(&self) -> Regions {
        REGIONS.map(|r| self.memory[r.start as usize / 8..r.end as usize / 8].to_vec()).into()
    }
    fn restore(&mut self, regions: &Regions) {
        for (range, words) in REGIONS.into_iter().zip(regions) {
            self.memory[range.start as usize / 8..range.end as usize / 8].copy_from_slice(words);
        }
        self.memory[STACK.start as usize / 8..STACK.end as usize / 8].fill(0x5AA5_5AA5_5AA5_5AA5);
    }

    fn put_slot(&mut self, index: u32, package: u32, state: u32, flags: u8) {
        self.put32(slot(index), state);
        self.put(slot(index) + 4, &(package as u16).to_be_bytes());
        self.put8(slot(index) + 6, flags);
    }
    fn put_row(&mut self, id: u32, words: [u32; 4], flags: u8) {
        self.put_words(row(id), &words);
        self.put8(row(id) + 0x10, flags);
    }
    /// What the package table says about a package.
    fn put_status(&mut self, id: u32, status: u32) {
        let index = self.ids.iter().position(|&i| i == id).expect("a package") as u32;
        self.put32(package(index) + 0xE8, status);
    }

    /// The fixture of the document's tables, but for what a test adds.
    fn base(&mut self) {
        let pristine = std::mem::take(&mut self.pristine);
        self.restore(&pristine);
        self.pristine = pristine;
        for i in 0..PACKAGE_COUNT {
            self.put32(package(i) + 0xE8, 0);
        }
        self.put(MANAGER, &[0; 0xDA4]);
        self.put(SLOTS, &[0; 0x800]);
        for z in 0..20 {
            self.put_words(zone(z), &[z, 4, NONE, NONE, NONE, NONE, NONE, 0x6000 + z, 0]);
            for i in 0..10 {
                self.put_words(action(zone(z), i), &[50, 7, 0x3200_0000]);
            }
            self.put_words(AREA_HANDLES + 16 * z, &[NONE; 4]);
            self.put32(ENTITIES + 4 * z, NONE);
        }
        for (i, (of, flags)) in (0..).zip([(0, 0), (1, 0), (1, 4), (2, 8), (2, 12), (3, 0), (3, 0), (3, 0)]) {
            self.put_row(i, [0xE000 + i, 0xA000 + i, of, NONE], flags);
        }
        for (address, value) in [
            (COUNT, 3), (CURRENT, 20), (PREVIOUS, 20), (MANAGER_HANDLE, 0x1001), (LOADING_SCREEN, 0x5001), (CONTROL, 0x2001), (HEALTH, 0x3001),
            (HERO, 0x4001), (SAVE_MANAGER, 0x9001), (FADE, 0x6100), (WIDGET_COUNT, 40), (WIDGET_TABLE, WIDGETS), (WIDGETS + 0x6B8, 0x6200),
            (ACTIVE, 255), (RESTART, 255), (LEVEL, 2), (SAVED_LEVEL, 2), (DIFFICULTY, 1), (SAVED_DIFFICULTY, 1), (SAVED_CHECKPOINT, 255),
            (REQUESTED_ZONE, 0), (RESTART_ZONE, 0), (SAVED_HEALTH, 33), (SECTION, 0), (PHASE, 2), (HUD_OBJECT, 0),
            (SOUNDS[0], NONE), (SOUNDS[1], NONE), (SOUNDS[2], 1), (PAYLOADS, 0x99),
        ] {
            self.put32(address, value);
        }
        for (address, value) in [(RECORDED, 0), (DATA_PRESENT, 0), (HUD_FLAG, 1), (AUTOSAVE, 1)] {
            self.put8(address, value);
        }
    }
}

// ==== the engine ==============================================================

/// Everything about one call of the engine that a callee could see, and that has
/// a meaning: not the scratch registers, not LR, not where on the stack a payload
/// is, and not what is left of a stack frame around it.
#[derive(Clone, Debug, PartialEq)]
struct Call {
    name: &'static str,
    /// Whether it was the second function of this name.
    other: bool,
    stack: u64,
    toc: u64,
    arguments: Vec<u32>,
    payload: Vec<u8>,
    /// The ninth argument and the seconds of a delayed message.
    delay: Option<(u64, u64)>,
    /// All memory that is watched, at this moment.
    memory: u64,
}
/// What a pointer into the stack is in [`Call::arguments`].
const ON_STACK: u32 = 0x57AC_0000;

/// What the engine answers.
#[derive(Clone, Copy)]
struct Replies {
    query: u64,
    health: u32,
    /// What the hero's handle becomes, if not itself.
    hero: Option<u32>,
    /// What whoever hears of a new checkpoint makes of it.
    checkpoint: Option<u32>,
}
const PLAIN: Replies = Replies { query: 0, health: 57, hero: None, checkpoint: None };

/// What else happens during a call.
#[derive(Clone, Copy, PartialEq)]
enum Changes {
    ToTheManager,
    ToCheckpoints,
}

/// The engine and the rest of the game, for one run of one version.
struct Play {
    calls: Vec<Call>,
    replies: Replies,
    /// Without: the replies, and nothing else happens.
    random: Option<(Random, Changes)>,
    /// Whether there may be no current zone in the middle of a call.
    clears: bool,
    /// How often one of the functions was called again, and how deep it is now.
    entered: u32,
    depth: u32,
    /// A game that goes on, and what happens in it now.
    game: Option<(Game, Step)>,
}

impl Play {
    fn new(replies: Replies) -> Self {
        Self { calls: vec![], replies, random: None, clears: false, entered: 0, depth: 0, game: None }
    }
    fn random(seed: u64, changes: Changes, clears: bool) -> Self {
        Self { random: Some((Random(seed), changes)), clears, ..Self::new(PLAIN) }
    }
}

fn one<T: Copy>(values: &[T], random: &mut Random) -> T {
    values[random.below(values.len() as u32) as usize]
}
/// Whether something happens that does in this many of 100 cases.
fn chance(random: &mut Random, percent: u32) -> bool {
    random.below(100) < percent
}
fn word(random: &mut Random) -> u32 {
    random.next_u64() as u32
}
/// A word, or now and then the handle of nobody.
fn handle(random: &mut Random) -> u32 {
    if chance(random, 33) { NONE } else { word(random) }
}
/// Garbage in the half of a register that an address or a 32-bit number leaves.
fn high(random: &mut Random, low: u32) -> u64 {
    random.next_u64() << 32 | u64::from(low)
}

/// How many bytes of a message have a meaning.
fn payload_size(message: u32) -> u32 {
    match message {
        SECTION_CHANGE | SECTION_READY | ZONE_ENTITY | 0xF045_EB6E | NEXT_OPENED | REACHED | CHECKPOINT_SET | GET_HEALTH | ANNOUNCE | ENTER_ZONE | NEXT_OPEN
        | 0x0BFE_B9F4 => 4,
        0x0599_9555 | SHOW_WIDGET | 0xB2AF_8D77 => 1,
        0x6181_27E3 | 0xD877_2E78 => 12,
        0x5466_033F => 8,
        _ => 0,
    }
}

fn play(play: &RefCell<Play>, m: &mut Machine, target: u32) {
    if target == 0 {
        let step = play.borrow().game.as_ref().expect("a game").1.clone();
        return step.take(play, m);
    }
    let (name, other, arguments) = match MODULE_FUNCTIONS.iter().find(|f| f.1 == target) {
        Some(&(name, _, arguments)) => (name, false, arguments),
        None => {
            let index = target.wrapping_sub(ENGINE);
            let known = ENGINE_FUNCTIONS.get(index as usize & !16).filter(|_| index < 32);
            let (name, _, _, arguments) = known.unwrap_or_else(|| panic!("a call of {target:#x}"));
            (*name, index & 16 != 0, *arguments)
        }
    };
    let arguments: Vec<u32> = m.c.gpr[3..3 + arguments].iter().map(|&r| r as u32).collect();
    let on_stack = |address: u32| STACK.contains(&address);
    let bytes = |m: &Machine, address: u32, size: u32| (0..size).map(|i| m.read::<1>(address + i)[0]).collect::<Vec<_>>();
    let sends = name.starts_with("Send");
    let mut payload = match name {
        _ if sends && arguments[3] != 0 => bytes(m, arguments[3], payload_size(arguments[2])),
        "Open" | "Prefetch" => bytes(m, arguments[1], 32),
        _ => vec![],
    };
    if (sends || name == "Resolve") && on_stack(arguments[1]) {
        payload.extend(bytes(m, arguments[1], 0x38));
    }
    let delay = (name == "SendDelayed").then(|| (u64::from_be_bytes(m.read(m.c.gpr[1] as u32 + 0x70)), m.c.fpr[1].to_bits()));
    let memory = WATCHED.into_iter().flat_map(|r| r.step_by(8)).fold(0u64, |hash, a| {
        (hash ^ u64::from_ne_bytes(m.read(a))).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29)
    });
    let index = {
        let mut p = play.borrow_mut();
        let arguments = arguments.iter().map(|&a| if on_stack(a) { ON_STACK } else { a }).collect();
        p.calls.push(Call { name, other, stack: m.c.gpr[1], toc: m.c.gpr[2], arguments, payload, delay, memory });
        assert!(p.calls.len() < 20_000, "it does not end");
        p.calls.len() as u64
    };
    assert_eq!(m.c.gpr[1] % 16, 0, "{name}: the stack is not aligned");

    if name == "Copy" {
        for i in (0..arguments[2]).step_by(4) {
            m.write::<4>(arguments[0] + i, m.read(arguments[1] + i));
        }
    }
    let result = if play.borrow().game.is_some() {
        in_the_game(play, m, name, &arguments).into()
    } else if play.borrow().random.is_some() {
        at_random(play, m, name, &arguments)
    } else {
        as_told(play.borrow().replies, m, name, &arguments)
    };
    // Whatever a callee may overwrite, it does.
    let mut garbage = Random(index);
    for register in [0, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
        m.c.gpr[register] = garbage.next_u64();
    }
    m.c.fpr[..14].fill_with(|| f64::from_bits(garbage.next_u64()));
    m.c.cr = m.c.cr & 0x00FF_F000 | garbage.next_u64() as u32 & 0xFF00_0FFF;
    (m.c.ctr, m.c.lr, m.c.xer) = (garbage.next_u64(), garbage.next_u64(), garbage.next_u64() as u32);
    if target.wrapping_sub(ENGINE) < 0x100 {
        m.c.gpr[2] = garbage.next_u64(); // another module's
    }
    m.c.gpr[3] = result;
}

fn as_told(replies: Replies, m: &Machine, name: &str, arguments: &[u32]) -> u64 {
    match name {
        "Resolve" => match arguments[0] {
            SELF => 0x1001,
            special if special >> 31 != 0 => NONE.into(),
            0x4001 => replies.hero.unwrap_or(0x4001).into(),
            handle => handle.into(),
        },
        "Spawn" => 0x7001,
        "Find" => 0xF00D,
        "QueryPackage" => replies.query,
        "Base" => 77,
        "Send" if arguments[2] == GET_HEALTH => {
            m.write32(arguments[3], replies.health);
            0
        }
        "SendSized" if arguments[2] == CHECKPOINT_SET => {
            if let Some(checkpoint) = replies.checkpoint {
                m.write32(arguments[3], checkpoint);
            }
            0
        }
        _ => 0,
    }
}

/// Runs one of the functions from inside the engine: the version that runs anyway.
fn run(play: &RefCell<Play>, m: &Machine, function: Function, arguments: &[u32]) -> u64 {
    play.borrow_mut().depth += 1;
    play.borrow_mut().entered += 1;
    let mut c = m.c.clone();
    c.gpr[1] -= 0x400;
    c.gpr[2] = TOC.into();
    for (register, &argument) in c.gpr[3..].iter_mut().zip(arguments) {
        *register = argument.into();
    }
    m.run(function, &mut c);
    // What it left behind counts, too.
    let left = Call { name: "returned", other: false, stack: c.gpr[1], toc: c.gpr[2], arguments: vec![], payload: vec![], delay: None, memory: 0 };
    let mut p = play.borrow_mut();
    p.calls.push(left);
    p.depth -= 1;
    c.gpr[3]
}

/// Any answer, and anybody may change anything while a function waits.
fn at_random(play: &RefCell<Play>, m: &Machine, name: &str, arguments: &[u32]) -> u64 {
    let (mut random, changes) = play.borrow_mut().random.take().unwrap();
    let r = &mut random;
    if let "Send" | "SendSized" = name {
        let (message, payload) = (arguments[2], arguments[3]);
        if STACK.contains(&payload) && payload_size(message) >= 4 && chance(r, 25) {
            let garbage = if message == GET_HEALTH { word(r) } else { 3 };
            let small = r.below(26);
            m.write32(payload, one(&[small, m.read32(payload), garbage], r));
        }
        if message == SHOW_WIDGET && chance(r, 30) {
            m.write(payload, [word(r) as u8]);
        }
    }
    if name == "GetTransform" {
        for vector in &arguments[2..6] {
            for i in 0..3 {
                m.write32(vector + 4 * i, single(r));
            }
        }
    }
    if name != "Copy" && chance(r, 20) {
        for _ in 0..r.below(3) + 1 {
            match changes {
                Changes::ToTheManager => change_manager(m, r),
                Changes::ToCheckpoints => change_checkpoints(m, r),
            }
        }
        // Another function, as somebody could put into the engine's table.
        if chance(r, 10) {
            let i = r.below(ENGINE_FUNCTIONS.len() as u32);
            let (_, cell, place, _) = ENGINE_FUNCTIONS[i as usize];
            m.write32(m.read32(cell) + place, DESCRIPTORS + 8 * (i + 16 * r.below(2)));
        }
    }
    let (depth, clears) = (play.borrow().depth, play.borrow().clears);
    // With no current zone some of them go through memory without an end, unless
    // there is a small number where zone 20 would have its number of actions.
    let ends = m.read32(zone(m.read32(CURRENT)) + 0x20) <= 10;
    if depth < 2 && chance(r, 5) && (ends || changes == Changes::ToCheckpoints) {
        let (function, arguments) = again(m, r, changes, depth, clears);
        play.borrow_mut().random = Some((random, changes));
        run(play, m, function, &arguments);
        random = play.borrow_mut().random.take().unwrap().0;
    }
    let r = &mut random;
    let low = match name {
        "Resolve" => match arguments[0] {
            FIRST | NEXT => if chance(r, 25) { NONE } else { word(r) },
            SELF => if chance(r, 10) { SELF } else { word(r) },
            handle => if chance(r, 33) { word(r) } else { handle },
        },
        "QueryPackage" => one(&[0, 0, 1, 1, 0x100, 255], r),
        _ => word(r),
    };
    let result = high(r, low);
    play.borrow_mut().random = Some((random, changes));
    result
}

/// A call from inside another: of anything but what adds or forgets all zones.
fn again(m: &Machine, r: &mut Random, changes: Changes, depth: u32, clears: bool) -> (Function, Vec<u32>) {
    let payload = PAYLOADS + PAYLOAD_SIZE * (depth + 1);
    match (changes, r.below(4)) {
        (Changes::ToTheManager, 0) => (Function::OnPackageLoaded, vec![MANAGER, some_package(m, r)]),
        (Changes::ToTheManager, _) => {
            let message = one(&[ENTER_ZONE, ENTER_ZONE, ALL_OPEN, NEXT_OPEN, ANNOUNCE, REMOVE_AREAS, PACKAGE_OPENED, PACKAGE_LOADED, CLEAR_CURRENT], r);
            let message = if message == CLEAR_CURRENT && !clears { ENTER_ZONE } else { message };
            let word = if let NEXT_OPEN | PACKAGE_OPENED | PACKAGE_LOADED = message { some_package(m, r) } else { r.below(20) };
            m.write32(payload, word);
            (Function::OnMessage, vec![MANAGER, message, payload])
        }
        (Changes::ToCheckpoints, 0) => (Function::UpdateTriggers, vec![r.below(5), ROWS, 25]),
        (Changes::ToCheckpoints, 1) => (Function::SetStart, vec![r.below(20), r.below(26)]),
        (Changes::ToCheckpoints, _) => (Function::SetCheckpoint, vec![r.below(26), ROWS]),
    }
}

/// A zone that there is: the current one, if it can be.
fn some_zone(m: &Machine) -> u32 {
    let current = m.read32(CURRENT);
    zone(if current < 20 { current } else { 0 })
}
fn some_package(m: &Machine, r: &mut Random) -> u32 {
    m.read32(action(some_zone(m), r.below(4)))
}

/// One change of what the manager works with: mostly of the current zone.
fn change_manager(m: &Machine, r: &mut Random) {
    let (zone, slot) = (some_zone(m), slot(r.below(50)));
    let action = action(zone, r.below(5));
    let (address, value) = match r.below(13) {
        0 => (CURRENT, r.below(20)),
        1 => (zone + 0x20, one(&[0, 1, 3, 10], r)),
        2 => (PENDING, one(&[0, 0, 1, 5], r)),
        3 => (WAITING, r.below(3)),
        4 => (action + 4, r.below(8)),
        5 => (slot, r.below(5)),
        6 => return m.write(slot + 6, [r.below(4) as u8]),
        7 => (zone + 0x1C, word(r)),
        8 => (COUNT, r.below(20)),
        9 => (MANAGER_HANDLE, word(r)),
        // Whether this is the first zone.
        11 => (PREVIOUS, one(&[20, 20, 0, 3], r)),
        // The message itself.
        10 => (PAYLOADS, r.below(20)),
        _ => return m.write(action + 8, [r.below(51) as u8]),
    };
    m.write32(address, value);
}
fn change_checkpoints(m: &Machine, r: &mut Random) {
    let row = row(r.below(ROW_COUNT));
    let (address, value) = match r.below(13) {
        0 => (ACTIVE, if r.below(2) == 0 { 255 } else { r.below(26) }),
        1 => (RESTART, if r.below(2) == 0 { 255 } else { r.below(26) }),
        2 => return m.write(row + 0x10, [word(r) as u8]),
        3 => return m.write(RECORDED, [r.below(2) as u8]),
        4 => return m.write(AUTOSAVE, [r.below(2) as u8]),
        5 => (HERO, word(r)),
        6 => (LEVEL, r.below(15)),
        7 => (WIDGET_COUNT, one(&[9, 10, 11, 40], r)),
        8 => return m.write(HUD_FLAG, [r.below(2) as u8]),
        9 => (row + 8, r.below(5)),
        10 => {
            m.write32(HEALTH, one(&[NONE, 7], r));
            (CONTROL, word(r))
        }
        11 => {
            m.write32(SAVED_LEVEL, r.below(15));
            (REQUESTED_ZONE, r.below(21))
        }
        _ => (MANAGER_HANDLE, word(r)),
    };
    m.write32(address, value);
}

// ==== comparing ===============================================================

/// Changes what a version left, before it is compared: registers, memory, calls,
/// and where it stored.
type Harm<'a> = &'a dyn Fn(&mut PpuContext, &mut World, &mut Vec<Call>, &mut Vec<u32>);

/// What both versions did, if it was the same. Memory is left as they left it.
struct Outcome {
    c: PpuContext,
    calls: Vec<Call>,
    entered: u32,
    /// How often Rust left something to an original.
    originals: u64,
    game: Option<Game>,
}

fn returns(function: Function) -> Returns {
    use Function::*;
    match function {
        GetCheckpoint | GetCheckpointOrZero | HasCheckpoint | OnMessage | StartLoads | CheckpointForArea | IsZoneReady | Play => Returns::R3,
        _ => Returns::Nothing,
    }
}

/// Runs both versions from the same state, with the same engine.
fn try_compare(world: &mut World, function: Function, c: &PpuContext, traced: bool, script: &dyn Fn() -> Play, harm: Option<Harm>) -> Result<Outcome, String> {
    let before = world.regions();
    let mut run = |rust: bool| {
        world.restore(&before);
        let mut c = c.clone();
        let state = RefCell::new(script());
        let engine = |m: &mut Machine, target: u32| play(&state, m, target);
        let mut stores = call_with_engine(function, &mut c, &mut world.memory, rust, Setting { engine: &engine, traced, god: false });
        let originals = originals_used();
        stores.retain(|address| !STACK.contains(address));
        let Play { mut calls, entered, game, .. } = state.into_inner();
        if let Some(harm) = harm.filter(|_| rust) {
            harm(&mut c, world, &mut calls, &mut stores);
        }
        (c, calls, stores, world.regions(), entered, game.map(|game| game.0), originals)
    };
    let (original, rust) = (run(false), run(true));
    for i in 0..original.1.len().max(rust.1.len()) {
        if rust.1.get(i) != original.1.get(i) {
            return Err(format!("call {i} differs: {:x?}, original {:x?}", rust.1.get(i), original.1.get(i)));
        }
    }
    for ((range, rust), original) in REGIONS.into_iter().zip(&rust.3).zip(&original.3) {
        let Some(i) = (0..rust.len()).find(|&i| rust[i] != original[i]) else { continue };
        let at = range.start as usize + i * 8;
        return Err(format!("memory differs at {at:#x}: {:x?}, original {:x?}", rust[i].to_ne_bytes(), original[i].to_ne_bytes()));
    }
    // An original may store what is there already where Rust does not, never the
    // other way round. And nobody writes where it would not be noticed.
    if let Some(store) = rust.2.iter().find(|a| original.2.binary_search(a).is_err()) {
        return Err(format!("stores differ: only Rust writes {store:#x}"));
    }
    if let Some(store) = original.2.iter().find(|a| **a < MEMORY_END && !REGIONS.iter().any(|r| r.contains(a))) {
        return Err(format!("stores are not all looked at: {store:#x}"));
    }
    if let Some(register) = difference_after_call(&rust.0, &original.0, returns(function)) {
        return Err(format!("registers differ: {register}"));
    }
    for (name, kept) in [("r1", rust.0.gpr[1] == c.gpr[1]), ("r2", rust.0.gpr[2] == c.gpr[2]), ("LR", rust.0.lr == c.lr)] {
        if !kept {
            return Err(format!("{name} is not kept"));
        }
    }
    if rust.5 != original.5 {
        return Err(format!("the game differs: {:x?}, original {:x?}", rust.5, original.5));
    }
    Ok(Outcome { c: rust.0, calls: rust.1, entered: rust.4, originals: rust.6, game: rust.5 })
}

/// Registers full of garbage, but for the arguments.
fn context(random: &mut Random, arguments: &[u32]) -> PpuContext {
    let mut c = random.context();
    c.fpr.fill_with(|| f64::from_bits(random.next_u64()));
    (c.gpr[1], c.gpr[2]) = ((STACK.end - 0x400).into(), TOC.into());
    for (register, &argument) in c.gpr[3..].iter_mut().zip(arguments) {
        *register = high(random, argument);
    }
    c
}

thread_local!(static WORLD: RefCell<Option<World>> = const { RefCell::new(None) });
/// Runs a test on this thread's world, with the tables' fixture in it. Making one
/// takes a while.
fn with_world<R>(test: impl FnOnce(&mut World) -> R) -> R {
    WORLD.with_borrow_mut(|world| {
        let world = world.get_or_insert_with(World::new);
        world.base();
        test(world)
    })
}

// ==== the tables ==============================================================

/// Package `P1`, `P2` and so on of the tables.
fn p(world: &World, number: u32) -> u32 {
    world.ids[29 + number as usize]
}
/// A package and what a zone does about it.
type Actions<'a> = &'a [(u32, u32)];

impl World {
    fn put_actions(&mut self, z: u32, actions: Actions) {
        self.put32(zone(z) + 0x20, actions.len() as u32);
        for (i, &(package, kind)) in (0..).zip(actions) {
            self.put_words(action(zone(z), i), &[p(self, package), kind]);
        }
    }
    /// Gives a zone's actions the slots that have their packages.
    fn link(&mut self, z: u32) {
        for i in 0..self.get32(zone(z) + 0x20) {
            let action = action(zone(z), i);
            if let Some(index) = (0..50).find(|&index| self.get(slot(index) + 4, 2) == self.get32(action)) {
                self.put8(action + 8, index as u8);
            }
        }
    }
    /// Zone 0 = (P1, 0) (P2, 2), both open, and zone 1 as told.
    fn two_zones(&mut self, actions: Actions, in_memory: &[u32]) {
        self.put_actions(0, &[(1, 0), (2, 2)]);
        for i in 1..3 {
            self.put_slot(i - 1, p(self, i), 4, 0);
            self.put_status(p(self, i), 2);
        }
        self.link(0);
        self.put_actions(1, actions);
        for &i in in_memory {
            self.put_status(p(self, i), 1);
        }
    }
    /// Zone 0 = (P1, 0), and that is open.
    fn one_zone(&mut self) {
        self.put_actions(0, &[(1, 0)]);
        self.put_slot(0, p(self, 1), 4, 0);
        self.put_status(p(self, 1), 2);
        self.link(0);
    }
}

/// Everything the tables have a name for: address, size, name.
fn fields() -> BTreeMap<u32, (u32, String)> {
    let mut all = BTreeMap::new();
    let mut add = |address, size, name: String| assert!(all.insert(address, (size, name)).is_none());
    for z in 0..20 {
        for i in 0..10 {
            for (offset, size, name) in [(0, 4, "package"), (4, 4, "kind"), (8, 1, "slot")] {
                add(action(zone(z), i) + offset, size, format!("zone{z}.action{i}.{name}"));
            }
        }
    }
    for i in 0..51 {
        for (offset, size, name) in [(0, 4, "state"), (4, 2, "package"), (6, 1, "flags")] {
            add(slot(i) + offset, size, format!("slot{i}.{name}"));
        }
    }
    for i in 0..8 {
        add(row(i) + 0xC, 4, format!("row{i}.trigger"));
        add(row(i) + 0x10, 1, format!("row{i}.flags"));
    }
    for (address, size, name) in [
        (COUNT, 4, "count"), (CURRENT, 4, "current"), (PREVIOUS, 4, "previous"), (WAITING, 4, "waiting"), (SOON, 4, "soon"), (PENDING, 4, "pending"),
        (ACTIVE, 4, "active"), (RESTART, 4, "restart"), (CONTROL, 4, "control"), (HUD_OBJECT, 4, "hud_object"), (RESTART_ZONE, 4, "restart_zone"),
        (REQUESTED_ZONE, 4, "requested_zone"), (SECTION, 4, "section"), (PHASE, 4, "phase"), (SAVED_LEVEL, 4, "saved_level"),
        (SAVED_CHECKPOINT, 4, "saved_checkpoint"), (SAVED_DIFFICULTY, 4, "saved_difficulty"), (SAVED_HEALTH, 4, "saved_health"), (HERO, 4, "hero"),
        (SOUNDS[0], 4, "sound1"), (SOUNDS[1], 4, "sound2"), (SOUNDS[2], 4, "sound3"), (RECORDED, 1, "recorded"), (DATA_PRESENT, 1, "data_present"),
        (HUD_FLAG, 1, "hud_flag"), (WIDGETS + 0x6B8 + 0xA4, 1, "widget shown"), (RANGES + 0x50, 4, "object0.state"),
    ] {
        add(address, size, name.into());
    }
    all
}

/// What changed since `before`, in the words of the document.
fn changes(world: &mut World, before: &Regions) -> String {
    let after = world.regions();
    let fields = fields();
    let values = |world: &World| fields.iter().map(|(&at, (size, _))| world.get(at, *size)).collect::<Vec<_>>();
    let new = values(world);
    world.restore(before);
    let old = values(world);
    let mut changed = vec![];
    for (((_, name), &old), &new) in fields.values().zip(&old).zip(&new).filter(|((_, a), b)| a != b) {
        let written = |value: u32| match value {
            _ if name.contains("flags") => format!("{value:X}h"),
            _ if name.ends_with("package") => (1..60).find(|&i| p(world, i) == value).map_or(value.to_string(), |i| format!("P{i}")),
            _ if value != NONE && (["control", "hero", "hud_object"].contains(&&name[..]) || name.ends_with("trigger")) => format!("{value:X}h"),
            _ => (value as i32).to_string(),
        };
        changed.push(match name.strip_suffix(".slot") {
            Some(action) if old == 50 => format!("{} slot→{new}", action.replace("zone", "z").replace("action", "a")),
            _ => format!("{name} {}→{}", written(old), written(new)),
        });
    }
    world.restore(&after);
    if changed.is_empty() { "nothing".into() } else { changed.join(", ") }
}

/// The calls, in the words of the document.
fn calls(world: &World, calls: &[Call]) -> String {
    let package = |id: u32| (1..60).find(|&i| p(world, i) == id).map_or(id.to_string(), |i| format!("P{i}"));
    let receiver = |handle: u32| match handle {
        0x1001 => "mgr".into(),
        0x2001 => "control".into(),
        0x3001 => "health".into(),
        0x4001 => "hero".into(),
        0x5001 => "loading screen".into(),
        0x6000..0x6014 => format!("Z{}", handle - 0x6000),
        0x6100 => "fade".into(),
        0x6200 => "widget 10".into(),
        0x9001 => "save".into(),
        NONE => "-1".into(),
        _ if handle >> 28 == 8 => "broadcast".into(),
        _ => format!("{handle:X}h"),
    };
    let block = |address| match address {
        DATA_LIVE => "live",
        DATA_CHECKPOINT => "checkpoint",
        DATA_START => "start",
        _ => "?",
    };
    let one = |call: &Call| {
        let a = &call.arguments;
        let words: Vec<u32> = call.payload.chunks_exact(4).map(|w| u32::from_be_bytes(w.try_into().unwrap())).collect();
        Some(match call.name {
            "Send" | "SendSized" | "SendDelayed" => {
                let (to, number) = (receiver(a[0]), |i: usize| (words[i] as i32).to_string());
                let text = match a[2] {
                    SECTION_CHANGE => format!("SectionChange {{{}}}", number(0)),
                    SECTION_READY => format!("SectionReady {{{}}}", number(0)),
                    0x0BFE_B9F4 => format!("SectionStreamingFinish {{{}}}", number(0)),
                    ZONE_ENTITY => format!("2A312297h {{entity word {}}}", (a[3] - ENTITIES) / 4),
                    0xF045_EB6E => format!("F045EB6Eh {{{}}}", package(words[0])),
                    NEXT_OPENED => format!("0A6AA731h {{{}}}", package(words[0])),
                    NEXT_OPEN => format!("3ED {{{}}}", package(words[0])),
                    0x0599_9555 => format!("Activate {{{}}}", call.payload[0]),
                    SHOW_WIDGET => format!("Show {{{}}}", call.payload[0]),
                    0xB2AF_8D77 => format!("PreRespawn {{{}}}", call.payload[0]),
                    0x7165_6E97 => "Respawn".into(),
                    0x10AD_F418 => "PostRespawn".into(),
                    0x6181_27E3 => format!("SetListener {{{} s}}", f32::from_bits(words[2])),
                    0x5466_033F => "RemoveListener".into(),
                    0xE6D9_252C => "RemoveObject".into(),
                    0x6FA5_A884 => "Reset".into(),
                    0xD877_2E78 => return Some(format!("Save {{{}}}", number(2))),
                    GET_HEALTH => return Some("health?".into()),
                    CHECKPOINT_SET => format!("C4AA6DD1h {{{}}}", number(0)),
                    id if id > 0xFFFF => format!("{id:X}h"),
                    id if words.is_empty() => format!("{id:X}"),
                    id => format!("{id:X} {{{}}}", number(0)),
                };
                match call.delay {
                    None => format!("{text} → {to}"),
                    Some((_, 0)) => format!("later {text} → {to}"),
                    Some((_, seconds)) => format!("later {text} → {to} at {:.2} s", f64::from_bits(seconds)),
                }
            }
            "Open" if words[0] == NONE => format!("open {}, no requester", package(a[0])),
            "Open" => format!("open {}", package(a[0])),
            "Prefetch" => format!("prefetch {} ({})", package(a[0]), words[7]),
            "Release" => format!("release {}", package(a[0])),
            "QueryPackage" => format!("query {}", package(a[0])),
            "Resolve" if a[0] == SELF => return None,
            "Resolve" => format!("resolve {}", receiver(a[0])),
            "Spawn" => format!("spawn {:X}h under {}", a[0], receiver(a[1])),
            "Copy" => format!("copy {}→{}", block(a[1]), block(a[0])),
            "Enable" => if a[2] == 0 { "disable" } else { "enable" }.into(),
            "Remove" => "drop".into(),
            "GetTransform" => "transform".into(),
            "System" => format!("system {:X}h", 0x4C + a[0]),
            "ResetLevel" | "LoadProgress" => format!("{}({})", call.name, a[0]),
            name if name.chars().skip(1).any(char::is_uppercase) => name.into(),
            name => name.to_lowercase(),
        })
    };
    let all: Vec<String> = calls.iter().filter_map(one).collect();
    let all = all.join(" · ").replace("CommitRecords · copy live→checkpoint · copy checkpoint→start · Save {3}", "**commit+save**");
    if all.is_empty() { "none".into() } else { all }
}

/// Runs a function as the tables do. Returns what changed, the calls, and r3.
fn look(world: &mut World, function: Function, arguments: &[u32], replies: Replies) -> (String, String, u64) {
    let before = world.regions();
    let c = context(&mut Random(7), arguments);
    let outcome = try_compare(world, function, &c, true, &|| Play::new(replies), None).unwrap_or_else(|e| panic!("{function:?} {arguments:x?}: {e}"));
    assert_eq!(outcome.originals, 0, "nothing is out of range here");
    (changes(world, &before), calls(world, &outcome.calls), outcome.c.gpr[3])
}
#[track_caller]
fn expect(row: usize, (expected, called): (&str, &str), (changes, calls, _): (String, String, u64)) {
    assert_eq!((changes.as_str(), calls.as_str()), (expected, called), "row {}", row + 1);
}

const PREPARED: [(&str, &str); 9] = [
    ("z0.a0 slot→0, slot0.state 0→1, slot0.package 0→P1", "query P1"),
    ("z0.a0 slot→0, slot0.state 0→2, slot0.package 0→P1", "query P1"),
    ("z0.a0 slot→0, slot0.state 0→1, slot0.package 0→P1", "query P1"),
    ("z0.a0 slot→0, slot0.state 0→3, slot0.package 0→P1", "none"),
    ("z0.a0 slot→0, slot0.state 0→4, slot0.package 0→P1", "none"),
    ("z0.a0 slot→1", "none"),
    ("z0.a0 slot→0, z0.a1 slot→0, slot0.state 0→1, slot0.package 0→P1", "query P1 · query P1"),
    ("slot50.state -1→3", "none"),
    ("nothing", "none"),
];
const ENTERED: [(&str, &str); 13] = [
    (
        "z0.a0 slot→0, current 20→0, waiting 0→1, slot0.state 0→2, slot0.package 0→P1, slot0.flags 0h→1h",
        "query P1 · prefetch P1 (2) · Activate {1} → loading screen · SectionChange {0} → Z0",
    ),
    ("z0.a0 slot→0, current 20→0, pending 0→1, slot0.state 0→4, slot0.package 0→P1", "open P1 · SectionChange {0} → Z0"),
    ("z0.a0 slot→0, current 20→0, slot0.state 0→4, slot0.package 0→P1", "later 3EC → mgr · SectionChange {0} → Z0"),
    ("z0.a0 slot→0, current 20→0, waiting 0→1, soon 0→1, slot0.state 0→2, slot0.package 0→P1, slot0.flags 0h→1h", "query P1 · prefetch P1 (2) · SectionChange {0} → Z0"),
    (
        "z0.a0 slot→0, z0.a1 slot→1, current 20→0, waiting 0→2, soon 0→1, slot0.state 0→2, slot0.package 0→P1, slot0.flags 0h→1h, slot1.state 0→2, slot1.package 0→P2, slot1.flags 0h→1h",
        "query P1 · query P2 · prefetch P1 (2) · prefetch P2 (2) · Activate {1} → loading screen · SectionChange {0} → Z0",
    ),
    (
        "z1.a0 slot→1, z1.a1 slot→2, current 0→1, previous 20→0, slot0.state 4→1, slot2.state 0→2, slot2.package 0→P3",
        "release P1 · query P3 · later 3EC → mgr · prefetch P3 (3) · SectionChange {1} → Z1",
    ),
    (
        "z1.a0 slot→1, z1.a1 slot→2, current 0→1, previous 20→0, waiting 0→1, slot0.state 4→1, slot2.state 0→2, slot2.package 0→P4, slot2.flags 0h→1h",
        "release P1 · query P4 · prefetch P4 (2) · Activate {1} → loading screen · SectionChange {1} → Z1",
    ),
    (
        "z1.a0 slot→2, z1.a1 slot→3, z1.a2 slot→4, z1.a3 slot→5, z1.a4 slot→6, z1.a5 slot→7, current 0→1, previous 20→0, pending 0→4, slot0.state 4→1, slot1.state 4→1, slot2.state 0→4, slot2.package 0→P3, slot3.state 0→4, slot3.package 0→P4, slot4.state 0→4, slot4.package 0→P5, slot5.state 0→4, slot5.package 0→P6, slot6.state 0→2, slot6.package 0→P7, slot7.state 0→2, slot7.package 0→P8",
        "release P1 · release P2 · query P7 · query P8 · open P4 · open P3 · open P5 · open P6 · prefetch P7 (3) · prefetch P8 (3) · SectionChange {1} → Z1",
    ),
    (
        "z1.a0 slot→2, current 0→1, previous 20→0, slot0.state 4→1, slot1.state 4→1, slot2.state 0→2, slot2.package 0→P7",
        "release P1 · release P2 · query P7 · prefetch P7 (3) · SectionChange {1} → Z1",
    ),
    ("current 0→1, previous 20→0, slot0.state 4→1, slot1.state 4→1", "release P1 · release P2 · SectionChange {1} → Z1"),
    (
        "z1.a0 slot→2, current 0→1, previous 20→0, slot0.state 4→1, slot1.state 4→1, slot2.state 0→3, slot2.package 0→P3",
        "release P1 · release P2 · later 3EC → mgr · SectionChange {1} → Z1",
    ),
    ("nothing", "none"),
    ("z1.a0 slot→1, current 0→1, previous 20→0, waiting 2→0, slot0.state 4→1", "release P1 · SectionChange {1} → Z1"),
];
const LOADED: [(&str, &str); 11] = [
    ("waiting 1→0, pending 0→1, slot0.state 2→4", "open P1 · later SectionStreamingFinish {0} → Z0"),
    ("waiting 2→1, slot0.state 2→3", "none"),
    ("waiting 1→0, pending 0→2, slot0.state 3→4, slot1.state 2→4", "open P2 · open P1 · later SectionStreamingFinish {0} → Z0"),
    ("slot1.state 2→4", "open P2, no requester · later 3ED {P2} → mgr · later SectionStreamingFinish {0} → Z0"),
    ("slot1.state 2→3, slot1.flags 0h→2h", "none"),
    ("waiting 1→0, pending 0→1, slot0.state 2→4, slot1.state 3→2", "open P1 · open P2 · prefetch P2 (3)"),
    ("slot1.state 2→3", "F045EB6Eh {P2} → Z0 · later SectionStreamingFinish {0} → Z0"),
    ("waiting 1→0, pending 0→1, slot0.state 2→4, slot1.state 1→2, slot2.state 1→2", "open P1 · prefetch P3 (3) · prefetch P2 (3)"),
    ("slot1.state 2→3", "later SectionStreamingFinish {0} → Z0"),
    ("slot50.state -1→3", "later SectionStreamingFinish {0} → Z0"),
    ("slot0.state 2→3", "none"),
];
const ANSWERED: [(&str, &str, &str); 15] = [
    ("77", "current 20→0", "later 3EC → mgr · SectionChange {0} → Z0 · base"),
    ("7", "nothing", "none"),
    ("77", "nothing", "SectionReady {0} → Z0 · 2A312297h {entity word 0} → Z0 · base"),
    ("77", "nothing", "0A6AA731h {P2} → Z0 · base"),
    ("77", "zone0.action0.kind 0→3, zone0.action1.kind 1→3, zone0.action4.kind 4→3", "base"),
    ("77", "current 7→20, previous 6→20", "base"),
    ("77", "nothing", "RemoveObject → 71h · RemoveObject → 72h · RemoveObject → -1 · RemoveObject → -1 · base"),
    ("1", "nothing", "none"),
    ("0", "nothing", "none"),
    ("77", "pending 2→1", "base"),
    ("77", "pending 1→0", "later 3EC → mgr · base"),
    ("77", "pending 0→-1", "base"),
    ("77", "current 0→2, previous 20→1, slot0.state 4→1", "release P1 · SectionChange {1} → Z1 · SectionChange {2} → Z2 · base"),
    ("77", "nothing", "base"),
    ("77", "nothing", "base"),
];
const CHECKPOINTS_SET: [(&str, &str); 17] = [
    (
        "row0.flags 0h→1h, saved_checkpoint 255→0, saved_health 33→-1, active 255→0, restart 255→0, recorded 0→1",
        "transform · C4AA6DD1h {0} → control · ResetLevel(2) · **commit+save**",
    ),
    (
        "row2.flags 4h→5h, saved_checkpoint 255→2, saved_health 33→-1, active 255→2, requested_zone 0→1",
        "transform · C4AA6DD1h {2} → control · ResetLevel(2) · CommitRecords · copy live→checkpoint · copy checkpoint→start",
    ),
    (
        "row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→-1, active 255→1, requested_zone 0→1, restart_zone 0→1",
        "transform · C4AA6DD1h {1} → control · LoadProgress(1) · copy checkpoint→live",
    ),
    (
        "widget shown 0→1, row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1",
        "transform · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · **commit+save**",
    ),
    (
        "widget shown 0→1, row1.trigger 7001h→-1, row1.flags 2h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1",
        "RemoveListener → 7001h · RemoveObject → 7001h · transform · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · **commit+save**",
    ),
    (
        "row2.flags 4h→5h, saved_checkpoint 255→2, saved_health 33→57, active 1→2, requested_zone 0→1",
        "transform · C4AA6DD1h {2} → control · health? · StoreProgress · copy live→checkpoint",
    ),
    (
        "widget shown 0→1, row3.flags 8h→9h, saved_checkpoint 255→3, saved_health 33→-1, active 1→3, restart 1→3, requested_zone 0→2, restart_zone 0→2",
        "transform · C4AA6DD1h {3} → control · Show {1} → widget 10 · **commit+save**",
    ),
    (
        "row4.flags Ch→Dh, saved_checkpoint 255→4, saved_health 33→-1, active 1→4, requested_zone 0→2",
        "transform · C4AA6DD1h {4} → control · StoreProgress · copy live→checkpoint",
    ),
    ("nothing", "none"),
    ("row0.flags 0h→1h", "none"),
    (
        "row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→-1, requested_zone 0→1, restart_zone 0→1",
        "transform · C4AA6DD1h {1} → control · LoadProgress(1) · copy checkpoint→live",
    ),
    (
        "row2.flags 4h→5h, saved_checkpoint 255→2, saved_health 33→57, active 255→2, requested_zone 0→1",
        "transform · C4AA6DD1h {2} → control · health? · StoreProgress · copy live→checkpoint",
    ),
    (
        "widget shown 0→1, row1.flags 0h→1h, saved_checkpoint 255→1, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1",
        "transform · C4AA6DD1h {1} → control · Show {1} → widget 10 · **commit+save**",
    ),
    (
        "row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1",
        "transform · C4AA6DD1h {1} → control · health? · **commit+save**",
    ),
    (
        "widget shown 0→1, row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1",
        "transform · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · CommitRecords · copy live→checkpoint · copy checkpoint→start",
    ),
    (
        "widget shown 0→1, row1.flags 0h→1h, saved_level 2→5, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1",
        "transform · ResetLevel(2) · CommitRecords · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · **commit+save**",
    ),
    (
        "widget shown 0→1, row1.flags 0h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→3, restart 0→3, requested_zone 0→1, restart_zone 0→2",
        "transform · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · **commit+save**",
    ),
];
const TRIGGERED: [(&str, &str); 7] = [
    (
        "row1.trigger -1→7001h, row1.flags 0h→2h, row2.trigger -1→7001h, row2.flags 4h→6h",
        "resolve hero · spawn A001h under hero · SetListener {0 s} → 7001h · resolve hero · spawn A002h under hero · SetListener {0 s} → 7001h",
    ),
    (
        "row1.trigger 7101h→-1, row1.flags 2h→0h, row2.trigger 7102h→-1, row2.flags 2h→0h, row3.trigger -1→7001h, row3.flags 8h→Ah, row4.trigger -1→7001h, row4.flags Ch→Eh",
        "RemoveListener → 7101h · RemoveObject → 7101h · RemoveListener → 7102h · RemoveObject → 7102h · resolve hero · spawn A003h under hero · SetListener {0 s} → 7001h · resolve hero · spawn A004h under hero · SetListener {0 s} → 7001h",
    ),
    ("nothing", "none"),
    ("nothing", "none"),
    ("row0.trigger -1→7001h, row0.flags 0h→2h, hero 4001h→-1", "resolve hero · spawn A000h under -1 · SetListener {0 s} → 7001h"),
    (
        "widget shown 0→1, row1.trigger 7001h→-1, row1.flags 2h→1h, saved_checkpoint 255→1, saved_health 33→57, active 0→1, restart 0→1, requested_zone 0→1, restart_zone 0→1; returns 1",
        "RemoveListener → 7001h · RemoveObject → 7001h · transform · C4AA6DD1h {1} → control · health? · Show {1} → widget 10 · **commit+save**",
    ),
    ("nothing; returns 0", "none"),
];
const RESTARTED: [(&str, &str); 11] = [
    ("saved_checkpoint 255→6, requested_zone 0→3", "none"),
    ("saved_level 2→5, saved_checkpoint 255→6, requested_zone 0→3", "ResetLevel(2) · CommitRecords"),
    ("saved_checkpoint 255→3, saved_health 33→57, active 4→255, requested_zone 0→2", "SyncAllRecords · RevertRecords · copy start→checkpoint · copy checkpoint→live"),
    ("control 2001h→-1, active 4→255, restart 3→255, hud_object 0h→F00Dh, recorded 1→0, hud_flag 1→0", "find"),
    (
        "saved_health 33→57, phase 2→1",
        "system 50h · fade · LoadProgress(1) · copy checkpoint→live · later PreRespawn {0} → broadcast at 0.10 s · later Respawn → fade at 0.15 s · later PostRespawn → broadcast at 0.20 s",
    ),
    ("phase 2→1", "system 50h · later PreRespawn {1} → broadcast at 0.10 s · later Respawn → fade at 0.15 s · later PostRespawn → broadcast at 0.20 s"),
    (
        "saved_health 33→57, phase 2→1",
        "system 50h · fade · LoadProgress(1) · copy checkpoint→live · later PreRespawn {0} → broadcast at 0.10 s · later Respawn → fade at 0.15 s · later PostRespawn → broadcast at 0.20 s",
    ),
    ("nothing", "system 50h · fade · 3F0 → mgr · 3EF {1} → mgr · 3EA {1} → mgr"),
    ("nothing", "system 50h · fade · 3F0 → mgr · 3EF {19} → mgr · 3EA {19} → mgr"),
    ("nothing", "system 50h · fade"),
    (
        "saved_health 33→57, phase 2→1",
        "system 50h · fade · LoadProgress(1) · copy checkpoint→live · later PreRespawn {0} → broadcast at 0.10 s · later Respawn → fade at 0.15 s · later PostRespawn → broadcast at 0.20 s",
    ),
];
const RANGED: [(&str, &str); 6] = [
    ("object0.state 0→1", "enable · Reset → EEh · 9F745AB0h → EEh"),
    ("object0.state 1→2", "ABE47D47h → EEh · disable"),
    ("nothing", "none"),
    ("object0.state 2→3", "ABE47D47h → EEh · disable · drop"),
    ("nothing", "none"),
    ("object0.state 0→3", "ABE47D47h → EEh · disable · drop"),
];

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn tables_without_calls() {
    with_world(|world| {
        /// Actions of zone 0, slots from row 0, and whether it is ready.
        type Ready<'a> = (Actions<'a>, &'a [(u32, u32)], u64);
        const READY: [Ready; 13] = [
            (&[(1, 0)], &[(1, 4)], 1), (&[(1, 0)], &[(1, 3)], 0), (&[(1, 6)], &[(1, 3)], 1), (&[(1, 6)], &[(1, 4)], 0), (&[(1, 2)], &[(1, 3)], 0),
            (&[(1, 2)], &[(1, 4)], 1), (&[(1, 5)], &[(1, 3)], 0), (&[(1, 7)], &[(1, 3)], 0), (&[], &[(1, 1)], 1), (&[(1, 0)], &[], 1),
            (&[(1, 0)], &[(2, 4)], 1), (&[(1, 0), (2, 1)], &[(1, 4), (2, 2)], 0), (&[(1, 0), (2, 1)], &[(2, 4), (1, 4)], 1),
        ];
        let ready = |world: &mut World| look(world, Function::IsZoneReady, &[MANAGER, 0], PLAIN).2;
        for (actions, slots, expected) in READY {
            world.base();
            world.put_actions(0, actions);
            for (i, &(package, state)) in (0..).zip(slots) {
                world.put_slot(i, p(world, package), state, 0);
            }
            assert_eq!(ready(world), expected, "{actions:?} {slots:?}");
        }
        world.base();
        world.put_actions(0, &[(1, 0)]);
        (0..50).for_each(|i| world.put_slot(i, p(world, 2), 4, 0));
        assert_eq!(ready(world), 1, "50 rows with something else");
        world.put_slot(0, p(world, 1), 3, 0);
        world.put32(action(zone(0), 0), p(world, 1) | 0x1_0000);
        assert_eq!(ready(world), 1, "all 32 bits of a package count");
        world.put_actions(0, &[(1, 0)]);
        world.put_slot(0, p(world, 1), 0, 0);
        assert_eq!(ready(world), 0, "a freed row that still has the name");

        for (active, restart, expected) in [
            (255, 255, [255, 0, 0]), (5, 255, [5, 1, 5]), (255, 5, [5, 1, 5]), (5, 3, [5, 1, 5]), (0, 3, [0, 1, 0]), (255, 0, [0, 1, 0]), (NONE, 3, [NONE, 1, NONE]),
        ] {
            world.base();
            world.put32(ACTIVE, active);
            world.put32(RESTART, restart);
            let answers = [Function::GetCheckpoint, Function::HasCheckpoint, Function::GetCheckpointOrZero].map(|f| look(world, f, &[], PLAIN).2);
            assert_eq!(answers, expected.map(u64::from), "{active} {restart}");
        }
        for (flag, widgets, expected) in [
            (1, 11, "widget shown 7→1, hud_flag 2→1"), (0, 40, "widget shown 7→0, hud_flag 2→0"), (256, 40, "widget shown 7→0, hud_flag 2→0"), (1, 10, "hud_flag 2→1"),
        ] {
            world.base();
            world.put8(HUD_FLAG, 2);
            world.put8(WIDGETS + 0x6B8 + 0xA4, 7);
            world.put8(0xA4, 9);
            world.put32(WIDGET_COUNT, widgets);
            assert_eq!(look(world, Function::SetHudFlag, &[flag], PLAIN).0, expected);
            assert_eq!(world.get8(0xA4), if widgets > 10 { 9 } else { 1 });
        }
        world.base();
        world.put_actions(0, &[0, 1, 2, 3, 4, 5, 6, 7].map(|i| (i + 1, i)));
        look(world, Function::PromoteActions, &[MANAGER, 0], PLAIN);
        assert_eq!([0, 1, 2, 3, 4, 5, 6, 7].map(|i| world.get32(action(zone(0), i) + 4)), [3, 3, 2, 3, 3, 5, 6, 7]);
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn tables_of_zones() {
    with_world(|world| {
        for (i, expected) in PREPARED.into_iter().enumerate() {
            world.base();
            world.put_actions(0, if i == 6 { &[(1, 0), (1, 2)] } else { &[(1, 0)] });
            let status = match i {
                3 | 7 => 1,
                4 | 5 | 8 => 2,
                _ => 0,
            };
            world.put_status(p(world, 1), status);
            match i {
                5 => [2, 1].into_iter().zip(0..).for_each(|(package, at)| world.put_slot(at, p(world, package), 4, 0)),
                7 => (0..50).for_each(|at| world.put_slot(at, p(world, 2), 4, 0)),
                8 => {
                    world.put_slot(3, p(world, 1), 4, 0);
                    world.link(0);
                }
                _ => {}
            }
            let replies = Replies { query: [0, 1, 0x100].get(i).copied().unwrap_or(0), ..PLAIN };
            expect(i, expected, look(world, Function::PrepareZone, &[MANAGER, 0], replies));
        }

        const ZONE_1: [Actions; 8] = [
            &[(2, 0), (3, 2)], &[(2, 0), (4, 3)], &[(3, 0), (4, 1), (5, 3), (6, 4), (7, 2), (8, 6)], &[(7, 2)], &[], &[(3, 5)], &[(2, 0)], &[(2, 0)],
        ];
        for (i, expected) in ENTERED.into_iter().enumerate() {
            world.base();
            if i < 5 {
                world.put_actions(0, [&[(1, 0)][..], &[(1, 0)], &[(1, 0)], &[(1, 3)], &[(1, 3), (2, 0)]][i]);
                world.put_status(p(world, 1), [0, 1, 2, 0, 0][i]);
            } else {
                world.two_zones(ZONE_1[i - 5], [&[][..], &[], &[3, 4, 5, 6], &[], &[], &[3], &[], &[]][i - 5]);
                world.put32(CURRENT, u32::from(i == 11));
            }
            if i == 12 {
                world.put32(WAITING, 2);
                world.put32(PENDING, 3);
            }
            expect(i, expected, look(world, Function::EnterZone, &[MANAGER, u32::from(i >= 5)], PLAIN));
        }

        /// Zone 0, the slots (package, state, flags), waiting, and what arrives.
        type Loaded<'a> = (Actions<'a>, &'a [(u32, u32, u8)], u32, u32);
        const LOADS: [Loaded; 11] = [
            (&[(1, 0)], &[(1, 2, 1)], 1, 1), (&[(1, 0), (2, 1)], &[(1, 2, 1), (2, 2, 1)], 2, 1), (&[(1, 0), (2, 1)], &[(1, 3, 1), (2, 2, 1)], 1, 2),
            (&[(1, 0), (2, 2)], &[(1, 4, 0), (2, 2, 0)], 0, 2), (&[(1, 0), (2, 2)], &[(1, 2, 1), (2, 2, 0)], 1, 2),
            (&[(1, 0), (2, 2)], &[(1, 2, 1), (2, 3, 2)], 1, 1), (&[(1, 0), (2, 6)], &[(1, 4, 0), (2, 2, 0)], 0, 2),
            (&[(1, 0), (2, 6), (3, 2)], &[(1, 2, 1), (2, 1, 0), (3, 1, 0)], 1, 1), (&[(1, 0)], &[(1, 4, 0), (2, 2, 0)], 0, 2),
            (&[(1, 0)], &[(1, 4, 0)], 0, 5), (&[(1, 0)], &[(1, 2, 0)], 1, 1),
        ];
        for (i, expected) in LOADED.into_iter().enumerate() {
            let (actions, slots, waiting, arrives) = LOADS[i];
            world.base();
            world.put_actions(0, actions);
            for (at, &(package, state, flags)) in (0..).zip(slots) {
                world.put_slot(at, p(world, package), state, flags);
            }
            world.link(0);
            world.put32(CURRENT, 0);
            world.put32(WAITING, waiting);
            expect(i, expected, look(world, Function::OnPackageLoaded, &[MANAGER, p(world, arrives)], PLAIN));
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn tables_of_messages() {
    with_world(|world| {
        for (i, (result, changed, called)) in ANSWERED.into_iter().enumerate() {
            world.base();
            let [p1, p2] = [1, 2].map(|i| p(world, i));
            let (message, payload, current) = [
                (ENTER_ZONE, 0, 20), (GET_CURRENT, 0, 7), (ALL_OPEN, 0, 0), (NEXT_OPEN, p2, 0), (ANNOUNCE, 0, 0), (CLEAR_CURRENT, 0, 7), (REMOVE_AREAS, 1, 0), (IS_READY, 0, 5),
                (IS_READY, 0, 5), (PACKAGE_OPENED, p1, 0), (PACKAGE_OPENED, p1, 0), (PACKAGE_OPENED, p1, 0), (ZONE_ENTERED, 0xB1, 0), (ZONE_ENTERED, 0xB2, 0), (0x3EE, 1, 0),
            ][i];
            world.one_zone();
            world.put32(CURRENT, current);
            world.put32(PAYLOADS, payload);
            match i {
                4 => world.put_actions(0, &[0, 1, 2, 3, 4, 5, 6, 7].map(|i| (i + 1, i))),
                5 => world.put32(PREVIOUS, 6),
                6 => world.put_words(AREA_HANDLES + 16, &[0x71, 0x72]),
                8 => world.put32(slot(0), 3),
                9 => world.put32(PENDING, 2),
                10 => world.put32(PENDING, 1),
                12 | 13 => [1, 2].into_iter().for_each(|z| world.put_words(zone(z) + 4, &[2, 0xB0, 0xB1, 0xB2, 0xB3])),
                _ => {}
            }
            let (changes, calls, r3) = look(world, Function::OnMessage, &[MANAGER, message, PAYLOADS], PLAIN);
            assert_eq!(r3.to_string(), result, "row {}", i + 1);
            expect(i, (changed, called), (changes, calls, r3));
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn tables_of_checkpoints() {
    /// What a restart brings back.
    fn fixture(world: &mut World, active: u32, restart: u32, recorded: u8) {
        world.base();
        world.put32(ACTIVE, active);
        world.put32(RESTART, restart);
        world.put8(RECORDED, recorded);
        for snapshot in [STATS_START, STATS_CHECKPOINT] {
            world.put32(snapshot + 4, 57);
        }
    }
    with_world(|world| {
        for (i, expected) in CHECKPOINTS_SET.into_iter().enumerate() {
            let (id, active, restart, recorded) = [
                (0, 255, 255, 0), (2, 255, 255, 0), (1, 255, 1, 1), (1, 0, 0, 1), (1, 0, 0, 1), (2, 1, 1, 1), (3, 1, 1, 1), (4, 1, 1, 1), (1, 0, 0, 1),
                (0, 1, 1, 1), (1, 1, 1, 1), (2, 255, 1, 1), (1, 0, 0, 1), (1, 0, 0, 1), (1, 0, 0, 1), (1, 0, 0, 1), (1, 0, 0, 1),
            ][i];
            fixture(world, active, restart, recorded);
            if let 2 | 10 = i {
                world.put32(STATS_CHECKPOINT + 4, NONE);
            }
            match i {
                4 => {
                    world.put32(row(1) + 0xC, 0x7001);
                    world.put8(row(1) + 0x10, 2);
                }
                8 => world.put8(row(1) + 0x10, 1),
                12 => world.put32(HEALTH, NONE),
                13 => world.put8(HUD_FLAG, 0),
                14 => world.put8(AUTOSAVE, 0),
                15 => world.put32(LEVEL, 5),
                _ => {}
            }
            let replies = Replies { checkpoint: (i == 16).then_some(3), ..PLAIN };
            expect(i, expected, look(world, Function::SetCheckpoint, &[id, ROWS], replies));
        }

        for (i, (expected, called)) in TRIGGERED.into_iter().enumerate() {
            fixture(world, 255, 255, 0);
            match i {
                1 => for id in [1, 2] {
                    world.put32(row(id) + 0xC, 0x7100 + id);
                    world.put8(row(id) + 0x10, 2);
                },
                2 => {
                    world.put8(row(1) + 0x10, 1);
                    world.put32(row(2) + 4, NONE);
                }
                3 => world.put32(row(1) + 8, -2i32 as u32),
                5 => {
                    fixture(world, 0, 0, 1);
                    world.put32(row(1) + 0xC, 0x7001);
                    world.put8(row(1) + 0x10, 2);
                }
                _ => {}
            }
            let (changes, calls, r3) = if i < 5 {
                let replies = Replies { hero: (i == 4).then_some(5), ..PLAIN };
                look(world, Function::UpdateTriggers, &[[1, 2, 1, -2i32 as u32, 0][i], ROWS, if i == 4 { 1 } else { 8 }], replies)
            } else {
                look(world, Function::CheckpointForArea, &[0xA001, ROWS, 8], PLAIN)
            };
            let changes = if i < 5 { changes } else { format!("{changes}; returns {r3}") };
            expect(i, (expected, called), (changes, calls, r3));
        }

        for (i, expected) in RESTARTED.into_iter().enumerate() {
            let (active, restart) = if let 2 | 3 = i { (4, 3) } else { (255, 255) };
            fixture(world, active, restart, u8::from(i == 2 || i == 3));
            match i {
                1 => world.put32(LEVEL, 5),
                2 => world.put32(RESTART_ZONE, 2),
                4.. => {
                    world.put32(REQUESTED_ZONE, [2, 2, 2, 1, 19, 20, NONE][i - 4]);
                    world.put32(SECTION, 2);
                }
                _ => {}
            }
            let seen = match i {
                0 | 1 => look(world, Function::SetStart, &[3, 6], PLAIN),
                2 => look(world, Function::RestartLevel, &[], PLAIN),
                3 => look(world, Function::ResetCheckpoints, &[], PLAIN),
                _ => look(world, Function::ReloadCheckpoint, &[PAYLOADS, [0, 1, 256, 0, 0, 0, 0][i - 4]], PLAIN),
            };
            expect(i, expected, seen);
        }

        for (i, expected) in RANGED.into_iter().enumerate() {
            let (end, old, checkpoint) = [(6, 0, 2), (6, 1, 3), (6, 2, 5), (6, 2, 6), (6, 0, 255), (3, 0, 3)][i];
            fixture(world, checkpoint, 255, 0);
            world.put(RANGES, &[0; 0x54]);
            world.put32(RANGES, 0xEE);
            world.put_words(RANGES + 0x3C, &[3, end, 1, 2, 3, old]);
            expect(i, expected, look(world, Function::UpdateRangeObjects, &[RANGES, 1], PLAIN));
        }
    });
}

// ==== any state ===============================================================

/// A number as the game has them, or one of the odd ones.
fn single(random: &mut Random) -> u32 {
    const ODD: [f32; 8] = [0.0, -0.0, 1.0, -1.0, 0.5, 1e-40, f32::INFINITY, f32::NEG_INFINITY];
    match random.below(20) {
        0 => one(&[0x7FC1_2345, 0x7FA1_2345, 0xFF80_0001], random),
        1..8 => one(&ODD, random).to_bits(),
        _ => (random.below(1_000_000) as f32 / 1000.0 - 500.0).to_bits(),
    }
}

/// How much of an action's package IDs come from the same few.
struct Pool(Vec<u32>);
impl Pool {
    fn package(&self, r: &mut Random) -> u32 {
        if chance(r, 93) { one(&self.0, r) } else { one(&[50, 0, NONE, 0x1_0001, 0xFFFF, word(r)], r) }
    }
}

fn random_actions(world: &mut World, r: &mut Random, at: u32, pool: &Pool) {
    let kinds = one(&[&[0, 1, 2, 3, 4, 5, 6, 7][..], &[0, 1, 3, 4], &[2, 6], &[3], &[0, 1, 2, 3, 4, 5, 6]], r);
    for i in 0..10 {
        let action = action(at, i);
        let kind = if chance(r, 97) { one(kinds, r) } else { one(&[8, NONE, 0x8000_0000], r) };
        world.put_words(action, &[pool.package(r), kind]);
        let slot = [50, 50, r.below(50), r.below(50), 3, 7, if chance(r, 10) { r.below(256) } else { 50 }];
        world.put8(action + 8, one(&slot, r) as u8);
    }
}

/// Zones, slots and packages. The game gets to a part of these states at most.
fn random_manager(world: &mut World, r: &mut Random) -> Pool {
    let packages = one(&[0, 3, 8, 8, 20, 20, PACKAGE_COUNT], r);
    let pool = Pool((0..one(&[3, 6, 12, 60], r)).map(|_| world.ids[r.below((packages + 3).min(PACKAGE_COUNT)) as usize]).collect());
    for i in 0..packages {
        world.put32(package(i) + 0xE8, one(&[0, 0, 1, 1, 2, 2, 3, 5, 6, word(r)], r));
    }
    world.put32(package(packages), NONE);

    for at in AROUND_MANAGER.step_by(4) {
        world.put32(at, word(r));
    }
    let areas: Vec<u32> = (0..6).map(|_| word(r)).chain([NONE]).collect();
    for z in 0..20 {
        let at = zone(z);
        world.put_words(at, &[z, one(&[0, 1, 2, 3, 4, 4], r)]);
        for i in 0..4 {
            world.put32(at + 8 + 4 * i, one(&areas, r));
        }
        world.put32(at + 0x1C, handle(r));
        world.put32(at + 0x20, one(&[0, 1, 2, 3, 5, 7, 10], r));
        random_actions(world, r, at, &pool);
    }
    // What zone 20 would have for its number of actions, so that there is an end.
    world.put32(zone(20) + 0x20, r.below(4));
    let previous = if chance(r, 60) { 20 } else { r.below(20) };
    world.put_words(COUNT, &[one(&[0, 1, 5, 19, 20], r), r.below(20), previous]);
    world.put_words(WAITING, &[0; 3].map(|_| one(&[0, 0, 1, 1, 2, 3, NONE], r)));

    let used = one(&[0, 1, 10, 40, 50, 50], r);
    for i in 0..256 {
        let state = if i >= 50 { word(r) } else if i >= used { 0 } else { one(&[1, 2, 3, 4, 4, 3, 4, if chance(r, 20) { 0 } else { NONE }], r) };
        let package = if used < 50 || chance(r, 60) { pool.package(r) } else { word(r) };
        world.put_slot(i, package, state, one(&[0, 1, 2, 3, word(r) as u8], r));
        world.put8(slot(i) + 7, word(r) as u8);
    }
    world.put32(MANAGER_HANDLE, handle(r));
    world.put32(LOADING_SCREEN, word(r));
    pool
}

/// Makes the slots what the current zone's actions want, so that it can be ready.
fn agree(world: &mut World, r: &mut Random) {
    let zone = zone(world.get32(CURRENT));
    let (all, waited) = (one(&[4, 3, 1, 2, 4], r), chance(r, 40));
    let mut packages = vec![];
    for i in 0..10 {
        let action = action(zone, i);
        let (package, kind) = (world.get32(action) & 0xFFFF, world.get32(action + 4));
        let index = packages.iter().position(|&p| p == package).unwrap_or_else(|| {
            packages.push(package);
            packages.len() - 1
        }) as u32;
        let state = match r.below(10) {
            0..5 => if kind == 6 { 3 } else { 4 },
            5..8 => all,
            _ => r.below(4) + 1,
        };
        let flags = r.below(4) as u8;
        world.put_slot(index, package, state, if waited { flags | 1 } else { flags });
        world.put8(action + 8, index as u8);
    }
    if waited {
        world.put32(WAITING, 1);
    }
    if chance(r, 70) {
        world.put32(action(zone, 0), world.get32(action(zone, 0)) & 0xFFFF);
    }
}
fn random_zones(world: &mut World, r: &mut Random) -> Pool {
    let pool = random_manager(world, r);
    if chance(r, 60) {
        agree(world, r);
    }
    if chance(r, 15) {
        // All slots are taken, by others.
        (0..50).for_each(|i| world.put_slot(i, 40_000 + i, r.below(4) + 1, 0));
    }
    pool
}

/// A zone, and now and then one that there is not: with a few actions, or this
/// would not end.
fn zone_id(world: &mut World, r: &mut Random, pool: &Pool) -> u32 {
    if chance(r, 93) {
        return if chance(r, 50) { world.get32(CURRENT) } else { r.below(20) };
    }
    let z = one(&[20, 20, 21, 22, 64, NONE], r);
    random_actions(world, r, zone(z), pool);
    world.put32(zone(z) + 0x20, r.below(4));
    z
}

/// The level's table and the words about checkpoints. Returns some of the zones
/// and areas in it.
fn random_checkpoints(world: &mut World, r: &mut Random) -> ([u32; 3], [u32; 3]) {
    let (zones, areas) = ([0; 3].map(|_| r.below(5)), [0; 3].map(|_| word(r)));
    let reached = one(&[10, 50, 90], r);
    for id in 0..ROW_COUNT {
        let mut flags = one(&[0, 2, 2], r) | one(&[0, 4], r) | one(&[0, 8], r) | u8::from(chance(r, reached));
        if chance(r, 20) {
            flags |= word(r) as u8 & 0xF0;
        }
        let zone = if chance(r, 25) { -2i32 as u32 } else { one(&zones, r) };
        let area = if chance(r, 25) { NONE } else { one(&areas, r) };
        world.put_row(id, [word(r), area, zone, word(r)], flags);
        world.put(row(id) + 0x11, &(word(r) as u16).to_be_bytes());
    }
    for address in [ACTIVE, RESTART] {
        let id = one(&[255, 255, r.below(26), r.below(7), 0], r);
        world.put32(address, if address == ACTIVE && chance(r, 10) { NONE } else { id });
    }
    for i in (0..0x764).step_by(4) {
        world.put32(WIDGETS + i, word(r));
    }
    for i in (0..0x100).step_by(4) {
        world.put32(i, word(r));
    }
    for address in [CONTROL, HERO, HEALTH, SAVE_MANAGER, SOUNDS[0], SOUNDS[1], SOUNDS[2]] {
        world.put32(address, handle(r));
    }
    for address in [HUD_OBJECT, FADE, MANAGER_HANDLE, LEVEL_INFO, LEVEL_INFO + 4] {
        world.put32(address, word(r));
    }
    for at in (0..0x40).step_by(4) {
        for block in [DATA_START, DATA_LIVE, DATA_CHECKPOINT] {
            world.put32(block + at, word(r));
        }
    }
    for address in [HUD_FLAG, AUTOSAVE, RECORDED, DATA_PRESENT] {
        world.put8(address, one(&[0, 1, 1, 255], r));
    }
    let (levels, section) = ([r.below(15), r.below(15)], r.below(21));
    for (address, value) in [
        (RESTART_ZONE, r.below(21)), (WIDGET_COUNT, one(&[0, 9, 10, 11, 40], r)), (SECTION, section), (PHASE, r.below(5)),
        (REQUESTED_ZONE, one(&[r.below(21), 19, 20, 21, NONE, section], r)), (SAVED_LEVEL, one(&levels, r)), (LEVEL, one(&levels, r)),
        (DIFFICULTY, r.below(4)), (SAVED_DIFFICULTY, r.below(4)), (SAVED_CHECKPOINT, one(&[255, 0, r.below(26)], r)),
    ] {
        world.put32(address, value);
    }
    (zones, areas)
}

fn random_statistics(world: &mut World, r: &mut Random) {
    for at in (STATS..STATS + 0xA84).step_by(4).chain([ESSENCE, SAVED_HEALTH, SAVED_HEALTH + 4]) {
        world.put32(at, if r.below(8) == 0 { single(r) } else { word(r) });
    }
    world.put_words(COUNTS, &[word(r), word(r), single(r)]);
    // These are singles.
    for at in [STATS + 0x384, STATS + 0x388, STATS_START + 0x358, STATS_START + 0x35C, STATS_START + 0x378, STATS_CHECKPOINT + 0x358] {
        world.put32(at, single(r));
    }
    world.put_words(STATS_CHECKPOINT + 0x35C, &[single(r)]);
    world.put_words(STATS_CHECKPOINT + 0x378, &[single(r)]);
    for i in 0..12 {
        world.put32(POSITION + 4 * i, single(r));
    }
}

fn random_ranges(world: &mut World, r: &mut Random) {
    for i in 0..8 {
        let at = RANGES + 0x54 * i;
        for word_at in (0..0x3C).step_by(4) {
            world.put32(at + word_at, word(r));
        }
        let first = r.below(13);
        let actions = [0; 3].map(|_| r.below(4));
        world.put_words(at + 0x3C, &[first, first + r.below(7), actions[0], actions[1], actions[2], r.below(4)]);
    }
}

/// A payload for a message to the manager: of a zone, a package, an area.
fn random_message(world: &mut World, r: &mut Random, message: u32) {
    let pool = random_zones(world, r);
    let current = zone(world.get32(CURRENT));
    let word = match message {
        ADD_ZONE => {
            let count = if chance(r, 10) { one(&[20, 21, 22], r) } else { r.below(20) };
            world.put32(COUNT, count);
            for at in (0..0x9C).step_by(4) {
                world.put32(PAYLOADS + at, word(r));
            }
            random_actions(world, r, PAYLOADS, &pool);
            world.put_words(PAYLOADS, &[r.below(20), one(&[0, 1, 2, 3, 4, 4, 4, 6], r)]);
            world.put32(PAYLOADS + 0x20, one(&[0, 1, 3, 7, 10], r));
            return;
        }
        ENTER_ZONE => {
            before_entering(world, r, &pool);
            zone_id(world, r, &pool)
        }
        PACKAGE_LOADED => {
            if chance(r, 85) { world.get32(action(current, r.below(4))) } else { pool.package(r) }
        }
        ZONE_ENTERED => world.get32(zone(r.below(20)) + 8 + 4 * r.below(4)),
        PACKAGE_OPENED => {
            world.put32(PENDING, one(&[0, 1, 1, 2, NONE], r));
            pool.package(r)
        }
        NEXT_OPEN => pool.package(r),
        _ => zone_id(world, r, &pool),
    };
    world.put32(PAYLOADS, word);
}

/// Often no zone is current when one is entered, and then zones whose packages
/// were all announced are different.
fn before_entering(world: &mut World, r: &mut Random, pool: &Pool) {
    if chance(r, 40) {
        world.put32(CURRENT, 20);
    }
    if chance(r, 30) {
        world.put32(CURRENT, 20);
        for z in 0..20 {
            world.put32(zone(z) + 0x20, r.below(4) + 1);
            for i in 0..4 {
                let package = pool.package(r);
                world.put_words(action(zone(z), i), &[package, one(&[3, 3, 3, 2, 6, 0], r)]);
            }
        }
        world.put32(package(0), NONE);
    }
}

/// The state and the arguments for one of the functions.
fn random_case(world: &mut World, r: &mut Random, function: Function, message: u32) -> Vec<u32> {
    use Function::*;
    let byte = one(&[0, 0, 1, 1, 2, 255, 0x100, 0x1FF], r);
    match function {
        OnMessage => {
            random_message(world, r, message);
            vec![MANAGER, message, PAYLOADS]
        }
        Reset | ClearSlotFlags | ClearCurrent | SendZoneReady | RemoveAllAreas | ReleaseUnlisted | ReleaseAll => {
            random_zones(world, r);
            vec![MANAGER]
        }
        IsZoneReady | PromoteActions | PrepareZone => {
            // Parts that do not check a zone, whichever version.
            random_zones(world, r);
            vec![MANAGER, if chance(r, 70) { world.get32(CURRENT) } else { r.below(20) }]
        }
        OpenActions | PrefetchActions => {
            random_zones(world, r);
            vec![MANAGER, world.get32(CURRENT), r.below(8), byte]
        }
        EnterZone | StartLoads => {
            let pool = random_zones(world, r);
            before_entering(world, r, &pool);
            let zone = zone_id(world, r, &pool);
            if function == StartLoads {
                world.put32(PREVIOUS, world.get32(CURRENT));
                world.put32(CURRENT, zone);
            }
            vec![MANAGER, zone]
        }
        OnPackageLoaded => {
            random_message(world, r, PACKAGE_LOADED);
            if chance(r, 5) {
                world.put32(CURRENT, 20);
            }
            vec![MANAGER, world.get32(PAYLOADS)]
        }
        _ => {
            random_manager(world, r);
            let (zones, areas) = random_checkpoints(world, r);
            random_statistics(world, r);
            random_ranges(world, r);
            let id = if chance(r, 60) { r.below(26) } else { r.below(9) };
            match function {
                SetCheckpoint => {
                    if chance(r, 75) {
                        world.put8(row(id) + 0x10, world.get8(row(id) + 0x10) & !1);
                    }
                    if chance(r, 30) {
                        world.put32(ACTIVE, id);
                    } else if chance(r, 30) {
                        world.put_words(ACTIVE, &[255, 255]);
                    }
                    vec![id, ROWS]
                }
                CheckpointForArea => vec![one(&[areas[0], areas[1], areas[2], NONE, 5], r), ROWS, one(&[0, 1, 5, 25, 26], r)],
                UpdateTriggers => vec![one(&[zones[0], zones[1], zones[2], NONE, -2i32 as u32], r), ROWS, one(&[0, 1, 5, 25], r)],
                RemoveTriggers => vec![ROWS, one(&[0, 1, 5, 25], r)],
                UpdateRangeObjects => vec![RANGES, one(&[0, 1, 4, 8], r)],
                SetStart => vec![one(&[r.below(20), 20, NONE], r), id],
                ReloadCheckpoint => vec![if r.below(2) == 0 { 0 } else { word(r) }, byte],
                SendCheckpointReached | BroadcastCheckpoint => vec![id],
                SetHudFlag => vec![byte],
                ClearStats => vec![0],
                _ => vec![word(r)],
            }
        }
    }
}

/// Any state, any arguments, an engine that does anything. `cases` are functions,
/// the message if it has one, and how many cases in an optimized build. The
/// environment variable STREAMING_CASES multiplies those.
fn fuzz(seed: u64, cases: &[(Function, u32, u32)]) {
    let more: u32 = std::env::var("STREAMING_CASES").map_or(1, |times| times.parse().expect("a number"));
    with_world(|world| {
        let mut random = Random(seed.wrapping_add(more.into()));
        for &(function, message, count) in cases {
            let count = if cfg!(debug_assertions) { count / 12 } else { count } * more;
            let (mut calls, mut entered, mut left, mut changed) = (0, 0, 0, 0);
            for i in 0..count {
                world.base();
                let arguments = random_case(world, &mut random, function, message);
                let c = context(&mut random, &arguments);
                let (traced, regular, seed) = (random.below(4) != 0, random.below(4) == 0, random.next_u64());
                let changes = match function {
                    _ if function as u32 >= Function::Reset as u32 && function != Function::FindHudObject => Changes::ToTheManager,
                    Function::OnMessage | Function::EnterZone | Function::StartLoads | Function::OnPackageLoaded => Changes::ToTheManager,
                    _ => Changes::ToCheckpoints,
                };
                let clears = message != ADD_ZONE;
                let script = || if regular { Play::new(PLAIN) } else { Play::random(seed, changes, clears) };
                let before = world.regions();
                let outcome = try_compare(world, function, &c, traced, &script, None)
                    .unwrap_or_else(|e| panic!("{function:?} {message:X} {i}, {arguments:x?}, traced {traced}, regular {regular}: {e}"));
                calls += outcome.calls.len();
                entered += outcome.entered;
                left += u32::from(outcome.originals != 0);
                changed += u32::from(world.regions() != before);
            }
            println!("{function:?} {message:X}: {count} cases, {calls} calls, called again {entered} times, left to the original {left}, memory changed {changed}");
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_without_calls() {
    use Function::*;
    fuzz(0x308B_BED0, &[
        (GetCheckpoint, 0, 600), (GetCheckpointOrZero, 0, 600), (HasCheckpoint, 0, 600), (SetMainControl, 0, 120), (SetHudFlag, 0, 600), (SetLevelInfo, 0, 120),
        (ClearStats, 0, 240), (StoreCheckpointStats, 0, 360), (StoreBothStats, 0, 360), (RestoreCheckpointStats, 0, 360), (RestoreLevelStats, 0, 360),
        (Reset, 0, 240), (ClearSlotFlags, 0, 120), (ClearCurrent, 0, 60), (IsZoneReady, 0, 3000), (PromoteActions, 0, 1200),
    ]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_parts_of_zones() {
    use Function::*;
    fuzz(0x3073_2294, &[
        (PrepareZone, 0, 2400), (SendZoneReady, 0, 600), (RemoveAllAreas, 0, 240), (OpenActions, 0, 2400), (PrefetchActions, 0, 1200),
        (ReleaseUnlisted, 0, 1200), (ReleaseAll, 0, 480), (FindHudObject, 0, 120),
    ]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_zones() {
    use Function::*;
    fuzz(0x3073_41E8, &[(EnterZone, 0, 6000), (StartLoads, 0, 5000), (OnPackageLoaded, 0, 8000)]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_messages() {
    let messages = [
        (ADD_ZONE, 1800), (RESET, 360), (ENTER_ZONE, 2400), (GET_CURRENT, 240), (ALL_OPEN, 480), (NEXT_OPEN, 360), (ANNOUNCE, 960), (CLEAR_CURRENT, 120),
        (REMOVE_AREAS, 480), (IS_READY, 1800), (PACKAGE_OPENED, 600), (ZONE_ENTERED, 1800), (PACKAGE_LOADED, 3000), (0x3EE, 60), (0x3F3, 60), (0, 60), (NONE, 60),
    ];
    fuzz(0x3073_55D4, &messages.map(|(message, count)| (Function::OnMessage, message, count)));
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_checkpoints() {
    use Function::*;
    fuzz(0x308B_C77C, &[
        (SetCheckpoint, 0, 8000), (CheckpointForArea, 0, 2400), (UpdateTriggers, 0, 3000), (RemoveTriggers, 0, 960), (UpdateRangeObjects, 0, 2400),
        (SetStart, 0, 600), (RestartLevel, 0, 840), (ResetCheckpoints, 0, 600), (ReloadCheckpoint, 0, 3000), (SendCheckpointReached, 0, 360), (BroadcastCheckpoint, 0, 480),
    ]);
}

/// Zones that there are not, and one too many: Rust leaves those to the original
/// before it did anything, and no others.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn zones_out_of_range_are_left_to_the_original() {
    /// What there is to read at such a zone: three actions.
    fn fixture(world: &mut World, z: u32) {
        world.base();
        world.two_zones(&[(2, 0), (3, 2)], &[3]);
        world.put32(CURRENT, 0);
        if z > 19 {
            for (i, kind) in [0, 3, 4].into_iter().enumerate() {
                world.put_words(action(zone(z), i as u32), &[p(world, i as u32 + 4), kind, (i as u32 + 4) << 24]);
            }
            world.put32(zone(z) + 0x20, 3);
        }
        world.put32(PAYLOADS, z);
    }
    let mut left = 0;
    let mut check = |world: &mut World, what: &str, function: Function, arguments: &[u32], out: bool| {
        for seed in 0..if cfg!(debug_assertions) { 4 } else { 40 } {
            let before = world.regions();
            let c = context(&mut Random(seed), arguments);
            let script = || if seed == 0 { Play::new(PLAIN) } else { Play::random(seed, Changes::ToTheManager, false) };
            let outcome = try_compare(world, function, &c, seed % 2 == 0, &script, None).unwrap_or_else(|e| panic!("{what}, {seed}: {e}"));
            // Nothing else can go out of range as long as nobody changes anything.
            if seed == 0 {
                assert_eq!(outcome.originals != 0, out, "{what}");
            }
            assert!(outcome.originals != 0 || !out, "{what}");
            left += outcome.originals;
            world.restore(&before);
        }
    };
    with_world(|world| {
        for z in [0, 1, 19, 20, 21, 22, 64, NONE] {
            let out = z > 19;
            for message in [ENTER_ZONE, ANNOUNCE, REMOVE_AREAS, IS_READY] {
                fixture(world, z);
                check(world, &format!("message {message:X} {{{z}}}"), Function::OnMessage, &[MANAGER, message, PAYLOADS], out);
            }
            fixture(world, z);
            check(world, &format!("EnterZone({z})"), Function::EnterZone, &[MANAGER, z], out);
            for (function, package) in [(Function::StartLoads, 0), (Function::OnPackageLoaded, p(world, 5))] {
                fixture(world, z);
                world.put32(CURRENT, z);
                check(world, &format!("{function:?} with zone {z}"), function, &[MANAGER, package], out);
            }
        }
        // No zone is current, and is entered: that is nothing at all.
        fixture(world, 20);
        world.put32(CURRENT, 20);
        check(world, "nothing to nothing", Function::EnterZone, &[MANAGER, 20], false);
        check(world, "nothing to nothing", Function::OnMessage, &[MANAGER, ENTER_ZONE, PAYLOADS], false);
        for count in [0, 18, 19, 20, 21, 22, 40] {
            fixture(world, 0);
            world.put32(COUNT, count);
            world.put_words(PAYLOADS, &[5, 2, 0xB0, 0xB1, NONE, NONE, NONE, 0x6005, 1, p(world, 1), 0, 0x3200_0000]);
            check(world, &format!("zone number {}", count + 1), Function::OnMessage, &[MANAGER, ADD_ZONE, PAYLOADS], count > 19);
        }
        // The rest of the messages have no zone, whatever their word is.
        for message in [ALL_OPEN, NEXT_OPEN, CLEAR_CURRENT, GET_CURRENT, PACKAGE_OPENED, ZONE_ENTERED, PACKAGE_LOADED, 0x3EE] {
            fixture(world, NONE);
            check(world, &format!("message {message:X}"), Function::OnMessage, &[MANAGER, message, PAYLOADS], false);
        }
    });
    println!("left to the originals {left} times");
}

/// Rows past the end of the level's table are whatever memory has there. The
/// original goes on with it, and so does Rust.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn checkpoints_past_the_table() {
    with_world(|world| {
        for id in [8, 25, 31, 255, NONE] {
            for active in [0, 3, 255, NONE] {
                world.base();
                world.put32(ACTIVE, active);
                world.put8(RECORDED, 1);
                let c = context(&mut Random(3), &[id, ROWS]);
                try_compare(world, Function::SetCheckpoint, &c, true, &|| Play::new(PLAIN), None).unwrap_or_else(|e| panic!("{id} after {active}: {e}"));
                let taken = active == 255 || id >= active;
                assert_eq!(world.get32(ACTIVE), if taken { id } else { active }, "{id} after {active}");
            }
        }
    });
}

// ==== a game that goes on =====================================================

const THE_MANAGER: u32 = 0x1001;
const THE_CONTROL: u32 = 0x2001;
/// The Hobgoblin's fight.
const THE_MONITOR: u32 = 0x2002;
const THE_HEALTH: u32 = 0x3001;
/// Whoever was found last.
const FOUND: u32 = 0x8000_0006;
/// The list of who listens for checkpoints asks for this.
const LISTENS_FOR_CHECKPOINTS: u32 = 0x8_0000;
const NO_CHECKPOINT: u32 = 255;
const NO_ZONE: u32 = 20;

/// What the played control and fight know. It is in the game's memory, so it is
/// compared like the rest.
const ROWS_USED: u32 = PLAYED;
/// Who already heard that the section starts: a bit for each.
const JOINED: u32 = PLAYED + 4;
const FIGHT_PHASE: u32 = PLAYED + 8;
const LIFE: u32 = PLAYED + 0xC;
const LIFE_AT_CHECKPOINT: u32 = PLAYED + 0x10;
const LAST_ENTITY: u32 = PLAYED + 0x14;
/// Payloads of messages that the game itself sends.
const GAME_PAYLOADS: Range<u32> = 0x1_2000..0x1_3000;

/// The part of the game that is not in its memory.
#[derive(Clone, Debug, PartialEq)]
struct Game {
    /// Messages on their way: to whom, which, and their words.
    queue: Vec<(u32, u32, Vec<u32>)>,
    /// Whose code runs, from the outside in.
    me: Vec<u32>,
    spawned: u32,
    goblin: bool,
    payloads: u32,
    /// How many messages were delivered from inside another function.
    nested: u32,
}

/// What a test does next.
#[derive(Clone)]
enum Step {
    Message(u32, u32, Vec<u32>),
    /// Somebody's code calls a function.
    Call(u32, Function, Vec<u32>),
    /// The level's main control is created.
    Init,
}

impl Step {
    fn take(self, play: &RefCell<Play>, m: &mut Machine) {
        game(play, |game| game.payloads = GAME_PAYLOADS.start);
        m.c.gpr[3] = match self {
            Step::Message(to, message, words) => {
                let payload = put(play, m, &words);
                deliver(play, m, to, message, payload).into()
            }
            Step::Call(who, function, arguments) => {
                game(play, |game| game.me.push(who));
                let result = run(play, m, function, &arguments);
                game(play, |game| game.me.pop());
                if let Returns::R3 = returns(function) { result } else { 0 }
            }
            Step::Init => {
                game(play, |game| game.me.push(THE_CONTROL));
                game(play, |game| game.queue.push((THE_CONTROL, START_UP, vec![])));
                run(play, m, Function::SetHudFlag, &[1]);
                run(play, m, Function::SetMainControl, &[THE_CONTROL]);
                let saved = m.read32(SAVED_CHECKPOINT);
                if saved < m.read32(ROWS_USED) {
                    run(play, m, Function::SetCheckpoint, &[saved, ROWS]);
                }
                game(play, |game| game.me.pop());
                0
            }
        };
    }
}

fn game<R>(play: &RefCell<Play>, f: impl FnOnce(&mut Game) -> R) -> R {
    f(&mut play.borrow_mut().game.as_mut().expect("a game").0)
}

/// A payload of the game's own.
fn put(play: &RefCell<Play>, m: &Machine, words: &[u32]) -> u32 {
    let size = 4 * words.len() as u32;
    let payload = game(play, |game| {
        let payload = game.payloads;
        game.payloads = (payload + size + 16) & !15;
        payload
    });
    assert!(payload + size <= GAME_PAYLOADS.end, "too many payloads");
    for (at, &word) in (payload..).step_by(4).zip(words) {
        m.write32(at, word);
    }
    payload
}

/// Runs whoever handles a message. The manager is what is tested.
fn deliver(play: &RefCell<Play>, m: &Machine, to: u32, message: u32, payload: u32) -> u32 {
    game(play, |game| {
        game.nested += u32::from(!game.me.is_empty());
        game.me.push(to);
    });
    let answer = match to {
        THE_MANAGER => run(play, m, Function::OnMessage, &[MANAGER, message, payload]) as u32,
        THE_CONTROL => {
            control(play, m, message, payload);
            0
        }
        THE_MONITOR => {
            monitor(play, m, message, payload);
            0
        }
        _ => panic!("nobody has the handle {to:#x}"),
    };
    game(play, |game| game.me.pop());
    answer
}
fn send_words(play: &RefCell<Play>, m: &Machine, to: u32, message: u32, words: &[u32]) -> u32 {
    let payload = if words.is_empty() { 0 } else { put(play, m, words) };
    deliver(play, m, to, message, payload)
}

/// What the main control of a level does with a message, as far as it has to do
/// with zones and checkpoints.
fn control(play: &RefCell<Play>, m: &Machine, message: u32, payload: u32) {
    let word = if payload == 0 { 0 } else { m.read32(payload) };
    let (goblin, rows) = (game(play, |game| game.goblin), m.read32(ROWS_USED));
    // That of the Hobgoblin's level keeps the fight at checkpoints.
    if goblin && message == REACHED && m.read::<1>(row(word) + 0x10)[0] & 1 == 0 {
        let life = put(play, m, &[0]);
        deliver(play, m, THE_MONITOR, ALL_OPEN, life);
        m.write(DATA_PRESENT, [1]);
        m.write32(DATA_LIVE, m.read32(life));
    }
    if goblin && message == POST_INIT {
        if m.read::<1>(DATA_PRESENT)[0] != 0 {
            send_words(play, m, THE_MONITOR, CLEAR_CURRENT, &[m.read32(DATA_LIVE)]);
        } else {
            send_words(play, m, THE_MONITOR, ADD_ZONE, &[]);
        }
    }
    let join = |section: u32| {
        for (bit, who) in [(1, THE_CONTROL), (2, THE_MONITOR)] {
            if m.read32(JOINED) & bit == 0 && (who == THE_CONTROL || goblin) {
                m.write32(JOINED, m.read32(JOINED) | bit);
                send_words(play, m, who, SECTION_START, &[section]);
            }
        }
    };
    match message {
        REACHED => _ = run(play, m, Function::SetCheckpoint, &[word, ROWS]),
        ZONE_ENTERED => _ = run(play, m, Function::CheckpointForArea, &[word, ROWS, rows]),
        SECTION_START => _ = run(play, m, Function::UpdateTriggers, &[word, ROWS, rows]),
        CHECKPOINT_SET => _ = run(play, m, Function::BroadcastCheckpoint, &[word]),
        START_UP => {
            let zone = m.read32(REQUESTED_ZONE);
            if zone < NO_ZONE {
                send_words(play, m, THE_MANAGER, CLEAR_CURRENT, &[]);
                send_words(play, m, THE_MANAGER, ANNOUNCE, &[zone]);
                send_words(play, m, THE_MANAGER, ENTER_ZONE, &[zone]);
            }
        }
        SECTION_CHANGE => m.write32(SECTION, word),
        ZONE_ENTITY => m.write32(LAST_ENTITY, word),
        SECTION_READY => {
            m.write32(JOINED, 0);
            join(word);
        }
        NEXT_OPENED => join(m.read32(SECTION)),
        _ => {}
    }
}

/// The Hobgoblin's fight: a phase for some zones, and the life that is left.
fn monitor(play: &RefCell<Play>, m: &Machine, message: u32, payload: u32) {
    let phase = || {
        let phase = match send_words(play, m, THE_MANAGER, GET_CURRENT, &[]) {
            0..=3 => 0,
            4..=6 => 1,
            7..=11 => 2,
            _ => {
                let checkpoint = run(play, m, Function::GetCheckpoint, &[]) as u32;
                if checkpoint > 16 && run(play, m, Function::HasCheckpoint, &[]) as u8 != 0 {
                    return;
                }
                3
            }
        };
        m.write32(FIGHT_PHASE, phase);
    };
    let refill = || {
        let life = 1000 * (m.read32(FIGHT_PHASE) + 1);
        m.write32(LIFE_AT_CHECKPOINT, life);
        m.write32(LIFE, life);
    };
    match message {
        ADD_ZONE => {
            phase();
            refill();
        }
        CLEAR_CURRENT => {
            phase();
            m.write32(LIFE, m.read32(payload));
            m.write32(LIFE_AT_CHECKPOINT, m.read32(payload));
        }
        ALL_OPEN => m.write32(payload, m.read32(LIFE)),
        REACHED => m.write32(LIFE_AT_CHECKPOINT, m.read32(LIFE)),
        SECTION_START => {
            let starts_over = m.read32(PHASE) != 2 && m.read::<1>(DATA_PRESENT)[0] == 0;
            if starts_over || matches!(m.read32(payload), 0 | 5 | 7 | 12) {
                phase();
                refill();
            }
        }
        _ => {}
    }
}

/// The engine of the played game.
fn in_the_game(play: &RefCell<Play>, m: &mut Machine, name: &str, arguments: &[u32]) -> u32 {
    let words = |payload: u32, size: u32| -> Vec<u32> { (0..size / 4).map(|i| m.read32(payload + 4 * i)).collect() };
    let set_status = |id: u32, status: u32| {
        let index = (0..PACKAGE_COUNT).find(|&i| m.read32(package(i)) == id).expect("a package");
        m.write32(package(index) + 0xE8, status);
    };
    match name {
        "Send" | "SendSized" => {
            let (to, message, payload) = (arguments[0], arguments[2], arguments[3]);
            match to {
                SELF => {
                    let words = if payload == 0 { vec![] } else { words(payload, payload_size(message)) };
                    game(play, |game| game.queue.push((*game.me.last().unwrap(), message, words)));
                }
                THE_MANAGER | THE_CONTROL => return deliver(play, m, to, message, payload),
                FOUND => return deliver(play, m, THE_MONITOR, message, payload),
                THE_HEALTH if message == GET_HEALTH => m.write32(payload, 57),
                _ => {}
            }
        }
        "SendDelayed" => {
            if let THE_MANAGER | THE_CONTROL = arguments[0] {
                let words = if arguments[3] == 0 { vec![] } else { words(arguments[3], arguments[4]) };
                game(play, |game| game.queue.push((arguments[0], arguments[2], words)));
            }
        }
        "Open" => {
            if m.read32(arguments[1]) == THE_MANAGER {
                game(play, |game| game.queue.push((THE_MANAGER, PACKAGE_OPENED, vec![arguments[0]])));
            }
            set_status(arguments[0], 2);
        }
        "Prefetch" => game(play, |game| game.queue.push((THE_MANAGER, PACKAGE_LOADED, vec![arguments[0]]))),
        "Release" => set_status(arguments[0], 0),
        "Spawn" => return game(play, |game| {
            game.spawned += 1;
            0x7000 + game.spawned
        }),
        "Resolve" => return match arguments[0] {
            SELF => game(play, |game| *game.me.last().unwrap()),
            FIRST if m.read32(arguments[1] + 0x20) == LISTENS_FOR_CHECKPOINTS && game(play, |game| game.goblin) => THE_MONITOR,
            FIRST | NEXT => NONE,
            handle => handle,
        },
        "Find" => return arguments[1],
        _ => {}
    }
    0
}

/// A level: its name, and for each checkpoint its zone and its flags.
struct Level {
    name: &'static str,
    zones: &'static [i32],
    flags: &'static [u8],
}
const fn level(name: &'static str, zones: &'static [i32], flags: &'static [u8]) -> Level {
    assert!(zones.len() == flags.len());
    Level { name, zones, flags }
}
const HOBGOBLIN: usize = 2;
/// The document's checkpoint tables. A row of zone -2 is of no zone at all.
#[rustfmt::skip]
const LEVELS: [Level; 14] = [
    level("Tutorial", &[0, 1, 2, 3, 3], &[0, 4, 4, 4, 4]),
    level("Kraven", &[0, 1, 2, 3, 4, 5, 6, 7, 7, 8, 9, 9, 10, 11, 11, 11, 11, 11, 12], &[0, 0, 4, 0, 0, 0, 0, 0, 4, 0, 4, 12, 0, 4, 4, 4, 4, 4, 8]),
    level("Hobgoblin", &[0, 1, 3, 3, 4, 5, 5, 5, 5, 6, 7, 8, 10, 10, 11, 12, 12], &[0, 4, 12, 0, 4, 0, 4, 4, 0, 4, 0, 4, 4, 0, 4, 4, 8]),
    level("Electro", &[0, 1, 2, 2, 2, 2, 3, 4, 5, 6, 7, 8, 8, 8, 9, 10, 11, 12, 12, 12, 12, 13, 13],
        &[0, 4, 0, 0, 8, 0, 4, 0, 0, 4, 4, 4, 8, 0, 4, 4, 4, 0, 4, 4, 4, 4, 8]),
    level("Vulture", &[0, 0, 0, 1, 2, 2, -2, 3, 4, 4, 5, 5, 5, 5, 5, 5, -2, 6, 7, 7, -2, -2, 8, 8, 8],
        &[0, 4, 4, 0, 0, 4, 0, 8, 0, 4, 4, 4, 4, 4, 4, 0, 0, 0, 0, 4, 0, 0, 8, 12, 12]),
    level("Juggernaut", &[0, 1, 1, 2, 3, 4, 5, 6, 7, 8, 8, 9], &[8, 0, 4, 0, 0, 4, 0, 4, 0, 4, 4, 8]),
    level("Scorpion", &[0, 1, 2, 2, 2, 2, 3, 4, 5, 6, 6, 6, 6, 7, 8, 8, 9], &[0, 4, 0, 4, 4, 0, 4, 8, 0, 4, 4, 0, 0, 4, 8, 0, 8]),
    level("Deadpool", &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 4, 4, 5, 5],
        &[0, 0, 4, 4, 4, 0, 4, 4, 4, 4, 8, 0, 0, 4, 4, 0, 4, 4, 4, 0, 4, 0, 4, 8, 12]),
    level("Hammerhead", &[0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 6, 6, 6, 6, 6, 6, 7, 8, 8, -2], &[0, 4, 4, 4, 0, 0, 0, 8, 0, 0, 4, 4, 4, 4, 4, 0, 0, 8, 12, 0]),
    level("Sandman", &[0, 0, 1, 2, 2, 3, 4, 5, 6, 6, 6, 7, 8, 9, 10], &[0, 12, 0, 0, 4, 0, 12, 4, 0, 4, 4, 0, 4, 4, 8]),
    // In order of visits: the player chooses the way.
    level("Lady Octopus",
        &[0, 1, 4, 2, 2, 2, 2, 3, 6, 5, 3, 6, 4, 5, 15, 15, 15, 15, 9, 9, 9, 10, 10, 13, 13, 13, 13, 13, 14, 14, 14, 7, 8, 11, 12, 16, 16],
        &[0, 4, 0, 0, 0, 0, 0, 12, 12, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 4, 4, 4, 4, 0, 0, 0, 4, 4, 4, 4, 4, 4, 8, 8]),
    level("Carnage", &[0, 0, 0, 1, 2, 2, 2, 3, 4, 4, 4, 5, 6, 6, 6, 6, 7, 8, 9], &[0, 4, 4, 4, 0, 4, 4, 4, 0, 4, 4, 4, 4, 8, 12, 0, 4, 4, 8]),
    level("Osborn", &[0, 0, 0, 0, 1, 1, 2, 2, 2, 2, 3, 4, 4, 4, 4, 5, 6, 6, 7, 8], &[0, 4, 4, 4, 0, 4, 0, 4, 4, 4, 0, 0, 4, 4, 0, 4, 0, 4, 4, 8]),
    level("Mysterio", &[0, 0, 0, 0, 1, 2, 3], &[0, 4, 4, 4, 12, 12, 12]),
];
const TRANSIENT: u8 = 4;
const FULL_HEALTH: u8 = 8;

impl Level {
    fn zone_count(&self) -> u32 {
        self.zones.iter().max().unwrap().unsigned_abs() + 1
    }
    /// The zone of a checkpoint, if it has one.
    fn zone(&self, id: u32) -> Option<u32> {
        self.zones[id as usize].try_into().ok()
    }
    fn is(&self, id: u32, flag: u8) -> bool {
        self.flags[id as usize] & flag != 0
    }
    /// Whether the hero has to touch something for it.
    fn has_trigger(&self, id: u32) -> bool {
        id % 3 != 0 && self.zone(id).is_some()
    }
    fn ids(&self) -> Range<u32> {
        0..self.zones.len() as u32
    }
}

/// A level that is played with both versions, which are compared after each step.
struct Played<'a> {
    world: &'a mut World,
    level: &'static Level,
    game: Game,
    steps: u32,
    calls: usize,
}

/// How a level starts: from the beginning, or from a save.
#[derive(Clone, Copy)]
struct Start {
    checkpoint: u32,
    zone: u32,
    goblin: bool,
}
const NEW_GAME: Start = Start { checkpoint: NO_CHECKPOINT, zone: 0, goblin: false };

impl<'a> Played<'a> {
    /// What loading a level does, up to the first moment that the hero can move.
    fn start(world: &'a mut World, level: usize, start: Start) -> Self {
        let game = Game { queue: vec![], me: vec![], spawned: 0, goblin: start.goblin, payloads: 0, nested: 0 };
        let mut it = Self { world, level: &LEVELS[level], game, steps: 0, calls: 0 };
        let (w, number) = (&mut *it.world, level as u32);
        w.base();
        random_statistics(w, &mut Random(0x5747 + u64::from(number)));
        for i in 0..32 {
            w.put32(DATA_LIVE + 4 * i, 0x100 + i);
        }
        for (address, value) in [
            (LEVEL, number), (SAVED_LEVEL, number), (PHASE, 0), (SECTION, NONE), (SOUNDS[2], NONE), (ROWS_USED, it.level.zones.len() as u32), (JOINED, 0),
        ] {
            w.put32(address, value);
        }
        for id in it.level.ids() {
            let area = if it.level.has_trigger(id) { 0xA000 + id } else { NONE };
            w.put_row(id, [0xE000 + id, area, it.level.zones[id as usize] as u32, NONE], it.level.flags[id as usize]);
        }
        it.step(Step::Call(THE_MANAGER, Function::ResetCheckpoints, vec![]));
        it.message(THE_MANAGER, RESET, &[]);
        if start.checkpoint != NO_CHECKPOINT {
            it.world.put32(SAVED_CHECKPOINT, start.checkpoint);
            it.world.put32(REQUESTED_ZONE, start.zone);
        }
        for z in 0..it.level.zone_count() {
            let packages = it.packages(z);
            let mut words = vec![z, 2, 0xB000 + 16 * z, 0xB001 + 16 * z, NONE, NONE, NONE, THE_CONTROL, packages.len() as u32];
            for i in 0..10 {
                let (package, kind) = packages.get(i).copied().unwrap_or((50, 7));
                words.extend([package, kind, 0x3200_0000]);
            }
            it.message(THE_MANAGER, ADD_ZONE, &words);
        }
        it.step(Step::Init);
        if start.goblin {
            it.message(THE_CONTROL, POST_INIT, &[]);
        }
        it.pump();
        it.world.put32(PHASE, 2);
        it
    }

    /// The packages of a zone and what becomes of them: its own, one that all
    /// share, those of the next zone, and one of the zone before.
    fn packages(&self, z: u32) -> Vec<(u32, u32)> {
        let id = |i: u32| self.world.ids[i as usize];
        let mut all = vec![(id(30 + 2 * z), 0), (id(31 + 2 * z), 1), (id(20), 0)];
        if z + 1 < self.level.zone_count() {
            all.extend([(id(32 + 2 * z), 2), (id(100 + z), 6)]);
        }
        if z > 0 {
            all.push((id(28 + 2 * z), 4));
        }
        all
    }

    fn step(&mut self, step: Step) -> u32 {
        let c = context(&mut Random(self.steps.into()), &[]);
        let script = || Play { game: Some((self.game.clone(), step.clone())), ..Play::new(PLAIN) };
        let outcome = try_compare(self.world, Function::Play, &c, self.steps % 4 == 0, &script, None)
            .unwrap_or_else(|e| panic!("{}, step {}: {e}", self.level.name, self.steps));
        assert_eq!(outcome.originals, 0, "nothing here is out of range");
        self.steps += 1;
        self.calls += outcome.calls.len();
        self.game = outcome.game.unwrap();
        outcome.c.gpr[3] as u32
    }
    fn message(&mut self, to: u32, message: u32, words: &[u32]) -> u32 {
        self.step(Step::Message(to, message, words.to_vec()))
    }
    /// Delivers one of the messages on their way.
    fn deliver(&mut self, index: usize) {
        let (to, message, words) = self.game.queue.remove(index);
        if message == PACKAGE_LOADED {
            self.world.put_status(words[0], 1);
        }
        self.message(to, message, &words);
    }
    /// Until nothing happens any more. Says how many messages that took.
    fn pump(&mut self) -> u32 {
        self.pump_with(|_| 0)
    }
    fn pump_with(&mut self, mut next: impl FnMut(usize) -> usize) -> u32 {
        let mut count = 0;
        while !self.game.queue.is_empty() {
            self.deliver(next(self.game.queue.len()));
            count += 1;
            assert!(count < 400, "{}: it does not end", self.level.name);
        }
        count
    }

    /// The hero comes into a zone.
    fn walk(&mut self, z: u32) {
        self.message(THE_MANAGER, ZONE_ENTERED, &[0xB000 + 16 * z]);
    }
    /// As `level_warp` does it, with or without 0x3F0 first.
    fn travel(&mut self, z: u32, clear: bool) {
        if clear {
            self.message(THE_MANAGER, CLEAR_CURRENT, &[]);
        }
        self.message(THE_MANAGER, ANNOUNCE, &[z]);
        self.message(THE_MANAGER, ENTER_ZONE, &[z]);
    }
    /// The hero gets to a checkpoint: touches its trigger, or some code says so.
    fn reach(&mut self, id: u32) {
        if self.level.has_trigger(id) {
            self.message(THE_CONTROL, ZONE_ENTERED, &[0xA000 + id]);
        } else {
            self.say_reached(id);
        }
    }
    fn say_reached(&mut self, id: u32) {
        self.step(Step::Call(THE_CONTROL, Function::SendCheckpointReached, vec![id]));
    }
    fn die(&mut self, fresh: bool) {
        self.step(Step::Call(THE_CONTROL, Function::ReloadCheckpoint, vec![PAYLOADS, fresh.into()]));
    }
    fn restart(&mut self) {
        self.step(Step::Call(THE_CONTROL, Function::RestartLevel, vec![]));
    }

    fn get(&self, address: u32) -> u32 {
        self.world.get32(address)
    }
    /// The hero is in this zone, and everything of it is there.
    #[track_caller]
    fn assert_in(&mut self, z: u32) {
        let what = format!("{}, step {}", self.level.name, self.steps);
        assert_eq!((self.get(CURRENT), self.get(SECTION)), (z, z), "{what}: the zone");
        assert_eq!((self.get(PENDING), self.get(WAITING)), (0, 0), "{what}: still loading");
        assert_eq!(self.message(THE_MANAGER, IS_READY, &[z]), 1, "{what}: zone {z} is not ready");
        for (id, _) in self.packages(z).into_iter().filter(|(_, kind)| matches!(kind, 0 | 1 | 3 | 4)) {
            let index = self.world.ids.iter().position(|&i| i == id).unwrap() as u32;
            assert_eq!(self.get(package(index) + 0xE8), 2, "{what}: package {id} is not open");
        }
    }
    /// Which checkpoints the hero goes on from after a death, and after a restart.
    #[track_caller]
    fn assert_checkpoints(&self, active: u32, restart: u32) {
        assert_eq!((self.get(ACTIVE), self.get(RESTART)), (active, restart), "{}, step {}: the checkpoints", self.level.name, self.steps);
    }
}

/// How much was played, for a test to print.
#[derive(Default)]
struct Tally {
    games: u32,
    steps: u32,
    calls: usize,
    nested: u32,
}
impl Tally {
    fn add(&mut self, played: Played) {
        self.games += 1;
        self.steps += played.steps;
        self.calls += played.calls;
        self.nested += played.game.nested;
    }
    fn print(&self, what: &str) {
        println!("{what}: {} games, {} steps, {} calls, {} messages delivered inside other functions", self.games, self.steps, self.calls, self.nested);
    }
}

/// From a new game through all zones and checkpoints of every level, with a death
/// at each.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn all_levels_from_start_to_end() {
    with_world(|world| {
        let mut tally = Tally::default();
        for (number, level) in LEVELS.iter().enumerate() {
            let mut game = Played::start(world, number, NEW_GAME);
            game.assert_in(0);
            game.assert_checkpoints(NO_CHECKPOINT, NO_CHECKPOINT);
            for id in level.ids() {
                let has_trigger = game.world.get8(row(id) + 0x10) & 2 != 0;
                assert_eq!(has_trigger, level.has_trigger(id) && level.zone(id) == Some(0), "{}: trigger {id}", level.name);
            }
            let mut restart = NO_CHECKPOINT;
            for id in level.ids() {
                if let Some(z) = level.zone(id).filter(|&z| game.get(CURRENT) != z) {
                    game.walk(z);
                    game.pump();
                    game.assert_in(z);
                }
                game.reach(id);
                if !level.is(id, TRANSIENT) {
                    restart = id;
                }
                game.assert_checkpoints(id, restart);
                assert_eq!(game.get(RESTART_ZONE), level.zones[restart as usize] as u32);
                assert_eq!(game.get(SAVED_CHECKPOINT), id);
                // All of it at the first one, too: that clears what was saved.
                assert_eq!(game.get(SAVED_HEALTH), if id == 0 || level.is(id, FULL_HEALTH) { NONE } else { 57 }, "{} {id}", level.name);
                assert_eq!(game.world.get8(row(id) + 0x10) & 3, 1, "reached, and without a trigger");

                let z = game.get(CURRENT);
                game.die(false);
                game.pump();
                // Without a zone, the place to go on is up to the level.
                assert_eq!(game.get(PHASE), if level.zone(id).is_some() { 1 } else { 2 });
                game.world.put32(PHASE, 2);
                game.assert_in(z);
                game.assert_checkpoints(id, restart);
            }
            // Back to a checkpoint that was passed: nothing.
            game.reach(0);
            game.assert_checkpoints(level.ids().end - 1, restart);
            tally.add(game);
        }
        tally.print("from start to end");
    });
}

/// Every level from every checkpoint, as from a save; then a death in another
/// zone, one in the same zone, and the level from its start.
fn go_on(levels: Range<usize>) {
    with_world(|world| {
        let mut tally = Tally::default();
        for number in levels {
            let level = &LEVELS[number];
            for id in level.ids().filter(|id| !cfg!(debug_assertions) || id % 5 == number as u32 % 5) {
                let transient = level.is(id, TRANSIENT);
                let restart = if transient { NO_CHECKPOINT } else { id };
                let start = Start { checkpoint: id, zone: level.zones[id as usize] as u32, goblin: number == HOBGOBLIN };
                let mut game = Played::start(world, number, start);
                game.assert_checkpoints(id, restart);
                assert_eq!(game.world.get8(RECORDED), u8::from(!transient));
                let Some(z) = level.zone(id) else {
                    assert_eq!(game.get(CURRENT), NO_ZONE);
                    tally.add(game);
                    continue;
                };
                game.assert_in(z);

                let other = (z + 1) % level.zone_count();
                game.walk(other);
                game.pump();
                game.assert_in(other);
                game.die(false);
                game.pump();
                game.assert_in(z);
                assert_eq!(game.get(PHASE), 2);
                game.die(false);
                game.pump();
                game.assert_in(z);
                assert_eq!(game.get(PHASE), 1);
                game.assert_checkpoints(id, restart);

                game.restart();
                game.assert_checkpoints(NO_CHECKPOINT, restart);
                let first = if transient { 0 } else { z };
                assert_eq!((game.get(REQUESTED_ZONE), game.get(SAVED_CHECKPOINT)), (first, restart));
                game.die(true);
                game.pump();
                game.assert_in(first);
                tally.add(game);
            }
        }
        tally.print("from every checkpoint");
    });
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn games_go_on_at_every_checkpoint_1() {
    go_on(0..5);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn games_go_on_at_every_checkpoint_2() {
    go_on(5..10);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn games_go_on_at_every_checkpoint_3() {
    go_on(10..14);
}

/// The last checkpoint of the Hobgoblin's level is after the nightmare. Whoever
/// goes on from there has the life of that moment.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn the_hobgoblin_after_the_nightmare() {
    with_world(|world| {
        let mut tally = Tally::default();
        let mut game = Played::start(world, HOBGOBLIN, Start { checkpoint: 15, zone: 12, goblin: true });
        game.assert_in(12);
        assert_eq!((game.get(FIGHT_PHASE), game.get(LIFE)), (3, 4000));
        game.world.put32(LIFE, 1234);
        game.say_reached(16);
        game.assert_checkpoints(16, 16);
        assert_eq!((game.world.get8(DATA_PRESENT), game.get(DATA_LIVE), game.get(DATA_CHECKPOINT)), (1, 1234, 1234));
        assert_eq!((game.get(LIFE_AT_CHECKPOINT), game.get(SAVED_HEALTH)), (1234, NONE));
        for life in [5, 0] {
            // The fight goes on, and is lost.
            game.world.put32(LIFE, life);
            game.world.put32(DATA_LIVE, 99);
            game.die(false);
            game.pump();
            assert_eq!((game.get(DATA_LIVE), game.get(PHASE)), (1234, 1));
            game.message(THE_CONTROL, POST_INIT, &[]);
            assert_eq!((game.get(FIGHT_PHASE), game.get(LIFE)), (3, 1234));
            game.world.put32(PHASE, 2);
        }
        // The same after a restart of the level: its last real checkpoint is this.
        game.restart();
        game.assert_checkpoints(NO_CHECKPOINT, 16);
        assert_eq!((game.get(REQUESTED_ZONE), game.get(SAVED_CHECKPOINT)), (12, 16));
        game.die(true);
        game.pump();
        game.assert_in(12);
        tally.add(game);
        tally.print("after the nightmare");
    });
}

/// Saves with checkpoints that a level does not have, and jumps between zones.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn unusual_ways_into_a_zone() {
    with_world(|world| {
        let mut tally = Tally::default();
        for checkpoint in [17, 18, 254, 255] {
            for zone in [0, 4] {
                let mut game = Played::start(world, HOBGOBLIN, Start { checkpoint, zone, goblin: true });
                game.assert_checkpoints(NO_CHECKPOINT, NO_CHECKPOINT);
                game.assert_in(if checkpoint == NO_CHECKPOINT { 0 } else { zone });
                tally.add(game);
            }
        }
        for (from, to) in [(0, 5), (5, 0), (12, 3), (3, 4), (4, 3)] {
            let mut game = Played::start(world, HOBGOBLIN, NEW_GAME);
            game.travel(from, true);
            game.pump();
            game.assert_in(from);
            game.travel(to, false);
            game.pump();
            game.assert_in(to);
            assert_eq!(game.get(PREVIOUS), from);
            game.travel(to, false);
            assert_eq!(game.pump(), 0, "it is there already");
            game.travel(to, true);
            game.pump();
            game.assert_in(to);
            assert_eq!(game.get(PREVIOUS), NO_ZONE);
            tally.add(game);
        }
        tally.print("unusual ways");
    });
}

/// The hero turns back while things load, dies at any time, and messages arrive
/// in any order.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn games_in_any_order() {
    with_world(|world| {
        let mut tally = Tally::default();
        let mut quiet = 0;
        let count = if cfg!(debug_assertions) { 28 } else { 420 };
        for seed in 0..count {
            let r = &mut Random(seed);
            let number = seed as usize % LEVELS.len();
            let mut game = Played::start(world, number, Start { goblin: number == HOBGOBLIN, ..NEW_GAME });
            for _ in 0..r.below(8) + 2 {
                for _ in 0..r.below(7) {
                    if !game.game.queue.is_empty() {
                        game.deliver(r.below(game.game.queue.len() as u32) as usize);
                    }
                }
                let z = r.below(game.level.zone_count());
                match r.below(20) {
                    0..8 => game.walk(z),
                    8..13 => game.travel(z, r.below(2) == 0),
                    13..16 => game.reach(r.below(game.level.ids().end)),
                    16..19 => game.die(r.below(2) == 0),
                    _ => game.restart(),
                }
            }
            game.pump_with(|length| r.below(length as u32) as usize);
            quiet += u32::from(game.get(PENDING) == 0 && game.get(WAITING) == 0);
            tally.add(game);
        }
        tally.print("any order");
        println!("nothing left to load: {quiet} of {count}");
    });
}

// ==== whether differences are noticed =========================================

/// Something is wrong with what Rust did, one thing at a time, and the comparison
/// says so.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn a_wrong_manager_is_caught() {
    fn flip(world: &mut World, address: u32) {
        world.put8(address, world.get8(address) ^ 1);
    }
    let faults: [(&str, &str, Harm); 32] = [
        ("missing call", "call", &|_, _, calls, _| { calls.remove(0); }),
        ("missing last call", "call", &|_, _, calls, _| { calls.pop(); }),
        ("extra call", "call", &|_, _, calls, _| { let last = calls.last().unwrap().clone(); calls.push(last); }),
        ("order of calls", "call", &|_, _, calls, _| calls.swap(1, 2)),
        ("receiver", "call", &|_, _, calls, _| calls[1].arguments[0] ^= 1),
        ("function", "call", &|_, _, calls, _| calls[1].name = "Copy"),
        ("payload", "call", &|_, _, calls, _| calls.iter_mut().find(|c| !c.payload.is_empty()).unwrap().payload[3] ^= 1),
        ("last byte of a payload", "call", &|_, _, calls, _| *calls.iter_mut().rfind(|c| !c.payload.is_empty()).unwrap().payload.last_mut().unwrap() ^= 1),
        ("state at a call", "call", &|_, _, calls, _| calls[3].memory ^= 1),
        ("stack pointer at a call", "call", &|_, _, calls, _| calls[0].stack ^= 16),
        ("r2 at a call", "call", &|_, _, calls, _| calls[1].toc ^= 1),
        ("function that somebody replaced", "call", &|_, _, calls, _| calls[1].other ^= true),
        ("delay", "call", &|_, _, calls, _| calls[2].delay = Some((0, 1))),
        ("current zone", "memory", &|_, w, _, _| flip(w, CURRENT + 3)),
        ("previous zone", "memory", &|_, w, _, _| flip(w, PREVIOUS + 3)),
        ("number of packages to open", "memory", &|_, w, _, _| flip(w, PENDING + 3)),
        ("zone that waits", "memory", &|_, w, _, _| flip(w, WAITING + 3)),
        ("state of a slot", "memory", &|_, w, _, _| flip(w, slot(1) + 3)),
        ("package of a slot", "memory", &|_, w, _, _| flip(w, slot(1) + 5)),
        ("flags of a slot", "memory", &|_, w, _, _| flip(w, slot(1) + 6)),
        ("kind of an action", "memory", &|_, w, _, _| flip(w, action(zone(1), 0) + 7)),
        ("slot of an action", "memory", &|_, w, _, _| flip(w, action(zone(1), 0) + 8)),
        ("package's status", "memory", &|_, w, _, _| flip(w, package(3) + 0xEB)),
        ("checkpoint", "memory", &|_, w, _, _| flip(w, ACTIVE + 3)),
        ("checkpoint's flags", "memory", &|_, w, _, _| flip(w, row(2) + 0x10)),
        ("statistics", "memory", &|_, w, _, _| flip(w, STATS_CHECKPOINT + 0x37B)),
        ("store elsewhere", "stores", &|_, _, _, stores| stores.push(IMAGE)),
        ("store of what was there", "stores", &|_, _, _, stores| stores.push(row(7))),
        ("answer", "registers", &|c, _, _, _| c.gpr[3] ^= 1),
        ("high half of the answer", "registers", &|c, _, _, _| c.gpr[3] ^= 1 << 40),
        ("r14", "registers", &|c, _, _, _| c.gpr[14] ^= 1),
        ("LR", "registers", &|c, _, _, _| c.lr ^= 4),
    ];
    let mut caught = 0;
    for (name, part, fault) in faults {
        for harm in [None, Some(fault)] {
            with_world(|world| {
                world.two_zones(&[(2, 0), (3, 0), (4, 2)], &[3]);
                world.put32(CURRENT, 0);
                world.put32(PAYLOADS, 1);
                let c = context(&mut Random(9), &[MANAGER, ENTER_ZONE, PAYLOADS]);
                match (harm, try_compare(world, Function::OnMessage, &c, true, &|| Play::new(PLAIN), harm)) {
                    (None, Ok(outcome)) => assert!(outcome.calls.len() > 4),
                    (Some(_), Err(error)) => {
                        assert!(error.contains(part), "a wrong {name}: {error}");
                        caught += 1;
                    }
                    (None, Err(error)) => panic!("unharmed: {error}"),
                    (Some(_), Ok(_)) => panic!("a wrong {name} passed"),
                }
            });
        }
    }
    println!("faults in zones: {caught} caught");
    assert_eq!(caught, faults.len());
}
