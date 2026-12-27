//! `SkillsManager`, the Web of Destiny: Rust against the recompiled originals.
//!
//! The manager's functions call the engine, which is played here. Both versions
//! have to make the same calls in the same order, with the same arguments,
//! payloads, stack pointer and state of memory at each, and leave the same
//! memory. The engine answers by writing into the payloads, changes state in the
//! middle of calls, delivers the manager's messages to it, and runs the port's own
//! cheats (`port/cheats.mm`) from inside any call.
//!
//! The originals read constants and jump tables from the module's image, so that
//! is loaded from the local copy. Nothing of it is here.
//!
//! The tables are those of `docs/wave2_progression.md`.
#![cfg_attr(not(have_gamelogic_image), allow(dead_code, unused_imports))]

use differential::harness::{Function, Machine, Setting, call_with_engine};
use differential::{PpuContext, Random, Returns, difference_after_call};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;

// ==== the world ===============================================================

const IMAGE: u32 = 0x3000_0000;
const TOC: u32 = 0x30A8_C7B0;
const STATE: u32 = 0x30AB_4BB8;
const ROWS: u32 = STATE + 0x870;
const CHECKPOINT: u32 = STATE + 0x3570;
const UPGRADES: u32 = STATE + 0x3DE0;
const CATEGORIES: u32 = STATE + 0x49CC;
const COUNT: u32 = STATE + 0x4A24;
const COMPLETED: u32 = STATE + 0x4A28;
const THRESHOLD: u32 = STATE + 0x4A2C;
const NEXT_ORDER: u32 = STATE + 0x4A30;
const LAST_KIND: u32 = STATE + 0x4A34;

const WIDGET_COUNT: u32 = 0x30A2_4E5C;
const WIDGET_TABLE: u32 = 0x30AA_0404;
const LEVEL: u32 = 0x30A2_595C;
const WEB: u32 = 0x30A2_5984;
const SAVE_MANAGER: u32 = 0x30A2_AF28;
const HEALTH: u32 = 0x30A2_AF48;
const HERO: u32 = 0x30A2_AF54;
const OWNER_9_10: u32 = 0x30A2_AF58;
const OWNER_7: u32 = 0x30A2_AF68;
const SKILLS: u32 = 0x30A2_B3CC;
const COUNTER_TEXT: u32 = 0x30A2_B3D0;
const TIME_TEXT: u32 = 0x30A2_B3D4;
const KIND: u32 = 0x30A2_B3D8;
const DIRTY: u32 = 0x30A2_B3DC;
const DLC: u32 = 0x30AA_6AAC;
const EASY: u32 = 0x30AA_6AD0;
const NORMAL: u32 = 0x30AA_6AD2;
const HARD: u32 = 0x30AA_6AD4;
const BITS: u32 = 0x30AA_6C00;
const LIST_C: u32 = 0x30AA_6C04;
const LIST_A: u32 = 0x30AA_6C14;
const VIDEOS: u32 = 0x30AA_6C24;
const LIST_B: u32 = 0x30AA_6C34;
const COSTUMES: u32 = 0x30AA_6C54;
const AUTOSAVE: u32 = 0x30AA_B1E8;
const ESSENCE: u32 = 0x30AB_0424;
const ESSENCE_CHECKPOINT: u32 = 0x30AB_00A8;
const ESSENCE_START: u32 = 0x30AA_FD2C;
const ESSENCES: [u32; 3] = [ESSENCE, ESSENCE_CHECKPOINT, ESSENCE_START];

/// Made up, in low memory: the engine's tables, objects and buffers.
const TABLES: u32 = 0x1_0000;
const DESCRIPTORS: u32 = 0x1_0480;
const MANAGER: u32 = 0x1_0580;
const PAYLOADS: u32 = 0x1_0600; // 16 bytes for each level of calls
const WIDGETS: u32 = 0x1_1000;
const GALLERY: u32 = 0x1_3000;
const SAVED_RECORDS: u32 = 0x1_6000;
const SAVED_FLAGS: u32 = 0x1_6900;
const TEXT: u32 = 0x1_7000;
const STACK: Range<u32> = 0x2_0000..0x2_8000;
const MEMORY_END: u32 = 0x30AB_A000;

/// All memory that is compared: everything a version may write but the stack.
const REGIONS: [Range<u32>; 15] = [
    TABLES..0x1_8000,
    0..8, 0x30A2_4E58..0x30A2_4E60, 0x30A2_5958..0x30A2_5988, 0x30A2_AF28..0x30A2_AF70, 0x30A2_B3C8..0x30A2_B3E0, 0x30AA_0400..0x30AA_0408,
    0x30AA_5120..0x30AA_5168, 0x30AA_6AA8..0x30AA_6AD8, 0x30AA_6C00..0x30AA_6C60, 0x30AA_B1E8..0x30AA_B1F0, 0x30AA_FD28..0x30AA_FD30,
    0x30AB_00A8..0x30AB_00B0, 0x30AB_0420..0x30AB_0428, 0x30AB_4B00..0x30AB_9600,
];

/// The engine's functions: a name, the pointer to its table, the place in it, and
/// how many arguments it takes. Their addresses are `ENGINE + index`, and 16 more
/// for a second one of each, as somebody could put into the table.
const ENGINE: u32 = 0x4000_0000;
const ENGINE_FUNCTIONS: [(&str, u32, u32, usize); 8] = [
    ("Send", 0x30AA_5120, 0x00, 4), ("SendSized", 0x30AA_5120, 0x28, 6), ("Copy", 0x30AA_5138, 0x18, 3), ("HashToId", 0x30AA_5148, 0x18, 2),
    ("FindResource", 0x30AA_5148, 0x20, 2), ("ResolveEntity", 0x30AA_515C, 0x04, 2), ("Text", 0x30AA_513C, 0x40, 2), ("Format", 0x30AA_5164, 0x3C, 5),
];

const TRACK: u32 = 0x4D82_90EF;
const REVEAL: u32 = 0xB859_F4D0;
const UPGRADE: u32 = 0x23B4_D9CB;
const SAVE: u32 = 0xD877_2E78;

const fn row(id: u32) -> u32 {
    ROWS.wrapping_add(id.wrapping_mul(0x40))
}
const fn record(records: u32, id: u32) -> u32 {
    records.wrapping_add(id.wrapping_mul(12))
}
const fn upgrade(id: u32) -> u32 {
    UPGRADES.wrapping_add(id.wrapping_mul(28))
}

/// The game's memory. Nearly all of its 800 MB is never touched.
struct World {
    memory: Vec<u64>,
}

type Regions = Vec<Vec<u64>>;

impl World {
    /// The module, and an engine that can be called.
    fn new() -> Self {
        let mut world = Self { memory: vec![0; MEMORY_END as usize / 8] };
        let Some(path) = option_env!("GAMELOGIC_IMAGE") else { panic!("the tests are ignored without the image") };
        let image = std::fs::read(path).unwrap();
        world.put(IMAGE, &image);
        for (i, (_, cell, slot, _)) in (0..).zip(ENGINE_FUNCTIONS) {
            let table = TABLES + 0x10 * (cell - 0x30AA_5120);
            world.put32(cell, table);
            world.put32(table + slot, DESCRIPTORS + 8 * i);
            for other in [0, 16] {
                world.put_words(DESCRIPTORS + 8 * (i + other), &[ENGINE + i + other, 0x0070_0000 + i + other]);
            }
        }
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
    fn put16(&mut self, address: u32, value: u16) {
        self.put(address, &value.to_be_bytes());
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

    /// The fixture of the document's tables.
    fn base(&mut self) {
        self.put(STATE, &[0; 0x4A38]);
        for id in 0..180 {
            self.put32(row(id) + 0x30, u32::MAX);
            self.put32(row(id) + 0x3C, 3e37f32.to_bits());
        }
        self.apply(&ROW_7);
        for (address, value) in [
            (0, 0), (WEB, 0x1001), (SAVE_MANAGER, 0x1002), (HERO, 0x4001), (HEALTH, 0x4002), (OWNER_7, 0x4003), (OWNER_9_10, 0x4004), (SKILLS, 0x5001),
            (WIDGET_COUNT, 40), (WIDGET_TABLE, WIDGETS), (WIDGETS + 0xAC * 26, 0x2026), (WIDGETS + 0xAC * 27, 0x2027), (WIDGETS + 0xAC * 28, 0x2028),
            (MANAGER + 0x50, 0x3001), (LEVEL, 2), (BITS, 0), (KIND, 0), (DIRTY, 0), (AUTOSAVE, 1 << 24), (COUNTER_TEXT, 0xC0), (TIME_TEXT, 0xD0),
            (ESSENCE, 1000), (ESSENCE_CHECKPOINT, 800), (ESSENCE_START, 600), (COUNT, 180), (COMPLETED, 9), (THRESHOLD, 50), (NEXT_ORDER, 5 << 24),
        ] {
            self.put32(address, value);
        }
        self.put(EASY, &[0; 6]);
        self.put(LIST_C, &[0; 0x58]);
    }
    fn apply(&mut self, pokes: &[Poke]) {
        for &Poke(address, size, value) in pokes {
            self.put(address, &value.to_be_bytes()[4 - size..]);
        }
    }
}

/// A value for an address: how many bytes, and what.
#[derive(Clone, Copy, Debug)]
struct Poke(u32, usize, u32);

// What the tables change in row 7.
const fn state(value: u32) -> Poke {
    Poke(row(7) + 8, 4, value)
}
const fn flags(value: u32) -> Poke {
    Poke(row(7) + 4, 1, value)
}
const fn kind(value: u32) -> Poke {
    Poke(row(7), 4, value)
}
const fn level(value: u32) -> Poke {
    Poke(row(7) + 0x10, 4, value)
}
const fn reward(value: i32) -> Poke {
    Poke(row(7) + 0x28, 4, value as u32)
}
const fn mode(value: u32) -> Poke {
    Poke(row(7) + 0x2C, 4, value)
}
const fn target(value: u32) -> Poke {
    Poke(row(7) + 0x30, 4, value)
}
const fn progress(value: u32) -> Poke {
    Poke(row(7) + 0x34, 4, value)
}
const fn timer(value: f32) -> Poke {
    Poke(row(7) + 0x38, 4, value.to_bits())
}
const fn limit(value: f32) -> Poke {
    Poke(row(7) + 0x3C, 4, value.to_bits())
}
const ROW_7: [Poke; 10] = [kind(0), flags(8), state(1), level(1), reward(100), mode(1), target(10), progress(3), timer(2.5), limit(30.0)];
/// What makes a counter a timed row.
const TIMED: [Poke; 3] = [kind(1), target(u32::MAX), progress(0)];

/// Category, cost, required and flags of an upgrade.
fn an_upgrade(id: u32, category: u32, cost: u32, required: u32, flags: u32) -> [Poke; 4] {
    let at = upgrade(id);
    [Poke(at + 0xC, 4, category), Poke(at + 0x14, 2, cost), Poke(at + 0x16, 2, required), Poke(at + 0x18, 1, flags)]
}
/// An upgrade with these flags, and how many of the 5 of its category are owned.
fn of_category(id: u32, category: u32, flags: u32, owned: u32) -> Vec<Poke> {
    let mut pokes = an_upgrade(id, category, 1000, 20, flags).to_vec();
    if category < 11 {
        pokes.extend([Poke(CATEGORIES + 8 * category, 4, owned), Poke(CATEGORIES + 8 * category + 4, 4, 5)]);
    }
    pokes
}
/// A record: state, flags, progress and timer.
fn a_record(records: u32, id: u32, state: u32, flags: u32, progress: u32, timer: f32) -> [Poke; 4] {
    let at = record(records, id);
    [Poke(at, 2, state), Poke(at + 2, 2, flags), Poke(at + 4, 4, progress), Poke(at + 8, 4, timer.to_bits())]
}

// ==== the engine ==============================================================

/// Everything about one call of the engine that a callee could see, and that has
/// a meaning: not the scratch registers, not LR, and not what is left of a stack
/// frame around a payload.
#[derive(Clone, Debug, PartialEq)]
struct Call {
    name: &'static str,
    /// Whether it was the second function of this name.
    other: bool,
    stack: u64,
    toc: u64,
    arguments: Vec<u32>,
    payload: Vec<u8>,
    /// All memory that is compared, but for the first region, at this moment.
    memory: u64,
}

/// What the engine answers.
#[derive(Clone, Copy)]
struct Replies {
    /// The tracker's answers to "start" and "stop"; it says 0 to anything else.
    track: [u32; 2],
    /// The rows the web reveals.
    web: Option<[u32; 8]>,
    /// The reward, changed by the display.
    reward: Option<u32>,
    frozen: u64,
    /// What the hero's handle becomes, if not itself.
    hero: Option<u32>,
}
const SILENT: Replies = Replies { track: [0; 2], web: None, reward: None, frozen: 0, hero: None };

/// The engine and the rest of the game, for one run of one version.
struct Play {
    calls: Vec<Call>,
    replies: Replies,
    /// Without: the replies, and nothing else happens.
    random: Option<Random>,
    /// The row changes are most likely in: the one the test is about.
    hot: u32,
    /// Whether messages for the manager get there.
    delivers: bool,
    /// Which cheats to use, and inside which message.
    cheat: Option<(u32, u32)>,
    cheated: u32,
    /// How often the manager was called again, and how deep it is now.
    entered: u32,
    depth: u32,
}

impl Play {
    fn new(replies: Replies) -> Self {
        Self { calls: vec![], replies, random: None, hot: 7, delivers: false, cheat: None, cheated: 0, entered: 0, depth: 0 }
    }
    fn random(seed: u64, hot: u32) -> Self {
        let mut random = Random(seed);
        let delivers = random.below(3) == 0;
        Self { hot, delivers, random: Some(random), ..Self::new(SILENT) }
    }
}

/// How many bytes of a message have a meaning.
fn payload_size(sized: bool, message: u32) -> u32 {
    match message {
        TRACK => 16,
        REVEAL => 32,
        UPGRADE | 0x3E8 => 8,
        SAVE => 12,
        0x3EB | 0x3EE => 4,
        0x3EC | 0x3ED => if sized { 4 } else { 1 },
        0x3E9 | 0x3EA | 0x3F0 => 5,
        0x3EF => 9,
        _ => 0,
    }
}

fn play(play: &RefCell<Play>, m: &mut Machine, target: u32) {
    let (name, other, arguments) = match target {
        0x308D_3E00 => ("BaseOnMessage", false, 3),
        0x3082_9CB0 => ("CheckChallengeTrophies", false, 0),
        0x3082_9ACC => ("CheckUpgradeTrophies", false, 0),
        0x3083_867C => ("Refresh", false, 0),
        0x3083_87E8 => ("ShowBanner", false, 2),
        0x3072_CDE4 => ("IsFrozen", false, 0),
        _ => {
            let (name, _, _, arguments) = ENGINE_FUNCTIONS.get(target.wrapping_sub(ENGINE) as usize & !16).unwrap_or_else(|| panic!("a call of {target:#x}"));
            (*name, target & 16 != 0, *arguments)
        }
    };
    let mut p = play.borrow_mut();
    // Without a text to put in, the format is all there is.
    let arguments = if name == "Format" && p.calls.last().is_none_or(|c| c.name != "Text") { 2 } else { arguments };
    let arguments: Vec<u32> = m.c.gpr[3..3 + arguments].iter().map(|&r| r as u32).collect();
    let bytes = |m: &Machine, address: u32, size: u32| (0..size).map(|i| m.read::<1>(address + i)[0]).collect::<Vec<_>>();
    let sends = name.starts_with("Send");
    let payload = match name {
        _ if sends => bytes(m, arguments[3], payload_size(name == "SendSized", arguments[2])),
        "ShowBanner" => bytes(m, arguments[0], 20),
        _ => vec![],
    };
    let memory = REGIONS.into_iter().skip(1).flat_map(|r| r.step_by(8)).fold(0u64, |hash, a| {
        (hash ^ u64::from_ne_bytes(m.read(a))).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29)
    });
    p.calls.push(Call { name, other, stack: m.c.gpr[1], toc: m.c.gpr[2], arguments: arguments.clone(), payload, memory });
    assert!(p.calls.len() < 50_000, "it does not end");
    assert_eq!(m.c.gpr[1] % 16, 0, "{name}: the stack is not aligned");

    let replies = p.replies;
    let mut result = match name {
        "Copy" => {
            for i in (0..arguments[2]).step_by(4) {
                m.write::<4>(arguments[0] + i, m.read(arguments[1] + i));
            }
            0
        }
        "HashToId" => 0x0123_4567,
        "FindResource" => GALLERY.into(),
        "ResolveEntity" => replies.hero.unwrap_or(arguments[0]).into(),
        "IsFrozen" => replies.frozen,
        "BaseOnMessage" => 0x77,
        _ => 0,
    };
    if sends && p.random.is_none() {
        match arguments[2] {
            TRACK => {
                let kind = m.read32(arguments[3] + 8);
                m.write32(arguments[3] + 4, if let 1 | 2 = kind { replies.track[kind as usize - 1] } else { 0 });
            }
            REVEAL => for (at, id) in (arguments[3]..).step_by(4).zip(replies.web.into_iter().flatten()) {
                m.write32(at, id);
            },
            0x3EB => if let Some(reward) = replies.reward {
                m.write32(row(p.hot) + 0x28, reward);
            },
            _ => {}
        }
    }
    let mut cheat = None;
    if sends && p.cheat.is_some_and(|(message, _)| message == arguments[2]) {
        cheat = p.cheat.take().map(|(_, which)| which);
    }

    if let Some(mut random) = p.random.take() {
        if sends && random.below(10) < 7 {
            match arguments[2] {
                TRACK => m.write32(arguments[3] + 4, [0, 1, 1, 2, 2, 3][random.below(6) as usize]),
                REVEAL => for i in 0..8 {
                    if random.below(5) < 3 {
                        m.write32(arguments[3] + 4 * i, [0xFF, random.below(180), random.below(180), 179, 0][random.below(5) as usize]);
                    }
                },
                _ => {}
            }
        }
        let low = match name {
            "IsFrozen" => [0, 0, 0, 0, 1, 0x100, 255][random.below(7) as usize],
            "ResolveEntity" => if random.below(4) == 0 { 0 } else { arguments[0] },
            "FindResource" => if random.below(20) == 0 { 0 } else { GALLERY },
            _ => random.next_u64() as u32,
        };
        result = high(&mut random, low);
        // Anyone may change anything while the manager waits.
        if random.below(4) == 0 {
            for _ in 0..random.below(4) + 1 {
                let id = if random.below(2) == 0 { p.hot } else { random.below(180) };
                change(m, &mut random, id);
            }
            // What the manager was given may change as well: the message, the save
            // file and the levels done.
            match random.below(4) {
                0 => m.write32(PAYLOADS + 16 * p.depth, random.below(109)),
                1 => for _ in 0..8 {
                    m.write::<1>(SAVED_FLAGS + random.below(109), [random.next_u64() as u8]);
                },
                2 => m.write::<2>([EASY, NORMAL, HARD][random.below(3) as usize], (random.next_u64() as u16).to_be_bytes()),
                _ => {}
            }
        }
        // And call it again, or use a cheat.
        if p.depth < 2 && random.below(16) == 0 {
            p.entered += 1;
            p.depth += 1;
            let payload = PAYLOADS + 16 * p.depth;
            let message = if random.below(40) == 0 { 0x3F1 } else { message(&mut random) };
            let hot = if random.below(2) == 0 { p.hot } else { random.below(180) };
            for (at, word) in (payload..).step_by(4).zip(message_words(&mut random, message, hot)) {
                m.write32(at, word);
            }
            let mut c = m.c.clone();
            c.gpr[1] -= 0x400;
            (c.gpr[2], c.gpr[3], c.gpr[4], c.gpr[5]) = (TOC.into(), MANAGER.into(), message.into(), payload.into());
            p.random = Some(random);
            drop(p);
            m.run(Function::SkillsMessage, &mut c);
            p = play.borrow_mut();
            random = p.random.take().unwrap();
            p.depth -= 1;
            p.calls.push(returned(&c));
        }
        if p.depth == 0 && p.cheated == 0 && random.below(1000) == 0 {
            cheat = Some(random.below(16));
        }
        p.random = Some(random);
    }
    let to_manager = |m: &Machine| sends && arguments[0] == m.read32(SKILLS) && (0x3E8..=0x3F2).contains(&arguments[2]);
    if let Some(which) = cheat {
        p.cheated += 1;
        p.depth += 1;
        let mut c = m.c.clone();
        (c.gpr[4], c.gpr[5]) = (which.into(), ENGINE.into());
        let delivers = std::mem::replace(&mut p.delivers, true);
        drop(p);
        m.run(Function::Cheats, &mut c);
        p = play.borrow_mut();
        p.delivers = delivers;
        p.depth -= 1;
        p.calls.push(returned(&c));
    }
    if p.delivers && p.depth < 3 && to_manager(m) {
        p.entered += 1;
        p.depth += 1;
        drop(p);
        let mut c = m.c.clone();
        c.gpr[1] -= 0x200;
        (c.gpr[2], c.gpr[3], c.gpr[4], c.gpr[5]) = (TOC.into(), MANAGER.into(), arguments[2].into(), arguments[3].into());
        m.run(Function::SkillsMessage, &mut c);
        p = play.borrow_mut();
        p.depth -= 1;
        p.calls.push(returned(&c));
    }
    // Whatever a callee may overwrite, it does.
    let mut garbage = Random(p.calls.len() as u64);
    for register in [0, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
        m.c.gpr[register] = garbage.next_u64();
    }
    m.c.fpr[..14].fill_with(|| f64::from_bits(garbage.next_u64()));
    m.c.cr = m.c.cr & 0x00FF_F000 | garbage.next_u64() as u32 & 0xFF00_0FFF;
    (m.c.ctr, m.c.lr, m.c.xer) = (garbage.next_u64(), garbage.next_u64(), garbage.next_u64() as u32);
    if (ENGINE..ENGINE + 0x100).contains(&target) {
        m.c.gpr[2] = garbage.next_u64(); // another module's
    }
    m.c.gpr[3] = result;
}

/// What a call from inside the engine left behind counts, too.
fn returned(c: &PpuContext) -> Call {
    Call { name: "returned", other: false, stack: c.gpr[1], toc: c.gpr[2], arguments: vec![], payload: vec![], memory: 0 }
}

/// Garbage in the half of a register that an address or a 32-bit number leaves.
fn high(random: &mut Random, low: u32) -> u64 {
    random.next_u64() << 32 | u64::from(low)
}

/// One change of what the manager works with.
fn change(m: &Machine, random: &mut Random, id: u32) {
    let one_of = |random: &mut Random, values: &[u32]| values[random.below(values.len() as u32) as usize];
    let at = row(id);
    let (address, value) = match random.below(24) {
        0 | 1 => return m.write(at + 4, [random.next_u64() as u8]),
        2 | 3 => (at + 0x28, one_of(random, &[0, 70, 70u32.wrapping_neg(), 5000])),
        4 | 5 => (COMPLETED, if random.below(2) == 0 { m.read32(THRESHOLD) } else { random.below(181) }),
        6 => (BITS, one_of(random, &[0, 0x8000, 0x1_0000])),
        7 => (LEVEL, random.below(3)),
        8 | 9 => (at + 8, random.below(3)),
        10 => return m.write(AUTOSAVE, [random.below(2) as u8]),
        11 => (KIND, random.below(2) + 1),
        12 => (WIDGET_COUNT, one_of(random, &[26, 27, 28, 40])),
        13 => (SKILLS, random.next_u64() as u32),
        14 => (at + 0x34, random.below(20)),
        15 => (at + 0x30, one_of(random, &[0, 5, 10, u32::MAX])),
        16 => (at + 0x38, single(random)),
        17 => (at + 0x3C, single(random)),
        18 => (at + 0x2C, random.below(3)),
        19 => (at, random.below(3)),
        20 => (one_of(random, &[HERO, HEALTH, OWNER_7, OWNER_9_10, WEB, SAVE_MANAGER]), if random.below(2) == 0 { u32::MAX } else { random.next_u64() as u32 }),
        21 => (one_of(random, &[at + 0x14, at + 0x18, at + 0x20, COUNTER_TEXT, TIME_TEXT, THRESHOLD]), random.below(200)),
        22 => return m.write(upgrade(random.below(109)) + 0x18, [random.below(4) as u8]),
        // Another function, as somebody could put into the engine's table.
        _ => {
            let i = random.below(8);
            let (_, cell, slot, _) = ENGINE_FUNCTIONS[i as usize];
            (m.read32(cell) + slot, DESCRIPTORS + 8 * (i + 16 * random.below(2)))
        }
    };
    m.write32(address, value);
}

const MESSAGES: Range<u32> = 0x3E8..0x3F3;

fn message(random: &mut Random) -> u32 {
    MESSAGES.start + [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 0, 2, 6, 7][random.below(15) as usize]
}

/// A payload for a message, mostly about row `hot`.
fn message_words(random: &mut Random, message: u32, hot: u32) -> [u32; 3] {
    let byte = [0, 0, 1, 1, 2, 255][random.below(6) as usize] << 24 | random.next_u64() as u32 >> 8;
    match message {
        0x3E8 => [hot, [0, 1, 1, 5, 20, random.next_u64() as u32][random.below(6) as usize], 0],
        0x3EF => [hot, [2, 2, 2, 2, 1, 0, 3, u32::MAX][random.below(8) as usize], (random.next_u64() as u32 & 0xE8FF_FFFF) | random.below(8) << 24],
        0x3F0 => [random.below(109), byte, 0],
        _ => [hot, byte, 0],
    }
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
    cheated: u32,
}

fn returns(function: Function) -> Returns {
    use Function::*;
    match function {
        SkillsIsTracked | SkillsIsTrackedHere | SkillsIsCharacterUpgrade | SkillsUpgradeTier | SkillsMessage | SkillsAwardGallery | SkillsGetProgress
        | SkillsGetTarget | CostumeFilter => Returns::R3,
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
        stores.retain(|address| !STACK.contains(address));
        let Play { mut calls, entered, cheated, .. } = state.into_inner();
        if let Some(harm) = harm && rust {
            harm(&mut c, world, &mut calls, &mut stores);
        }
        (c, calls, stores, world.regions(), entered, cheated)
    };
    let (original, rust) = (run(false), run(true));
    for i in 0..original.1.len().max(rust.1.len()) {
        if rust.1.get(i) != original.1.get(i) {
            return Err(format!("call {i} differs: {:x?}, original {:x?}", rust.1.get(i), original.1.get(i)));
        }
    }
    for ((range, rust), original) in REGIONS.into_iter().zip(&rust.3).zip(&original.3) {
        if let Some(i) = (0..rust.len()).find(|&i| rust[i] != original[i]) {
            let at = range.start as usize + i * 8;
            return Err(format!("memory differs at {at:#x}: {:x?}, original {:x?}", rust[i].to_ne_bytes(), original[i].to_ne_bytes()));
        }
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
    Ok(Outcome { c: rust.0, calls: rust.1, entered: rust.4, cheated: rust.5 })
}

/// Registers full of garbage, but for the arguments.
fn context(random: &mut Random, arguments: &[u32]) -> PpuContext {
    let mut c = random.context();
    c.fpr.fill_with(|| f64::from_bits(random.next_u64()));
    (c.gpr[1], c.gpr[2]) = ((STACK.end - 0x100).into(), TOC.into());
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

/// Everything the tables have a name for: address, size, name.
fn fields() -> BTreeMap<u32, (u32, String)> {
    let mut all = BTreeMap::new();
    let mut add = |address, size, name: String| assert!(all.insert(address, (size, name)).is_none());
    for id in 0..180 {
        for (offset, size, name) in [(0, 4, "kind"), (4, 1, "flags"), (8, 4, "state"), (0x24, 1, "order"), (0x28, 4, "reward"), (0x34, 4, "progress"), (0x38, 4, "timer")] {
            add(row(id) + offset, size, format!("row{id}.{name}"));
        }
        for (records, letter) in [(STATE, "A"), (CHECKPOINT, "B")] {
            for (offset, size, name) in [(0, 2, "state"), (2, 2, "flags"), (4, 4, "progress"), (8, 4, "timer")] {
                add(record(records, id) + offset, size, format!("{letter}{id}.{name}"));
            }
        }
    }
    for id in 0..109 {
        add(upgrade(id) + 0x18, 1, format!("up{id}.flags"));
    }
    for category in 0..11 {
        add(CATEGORIES + 8 * category, 4, format!("owned[{category}]"));
    }
    for (address, size, name) in [
        (COMPLETED, 4, "completed"), (THRESHOLD, 4, "threshold"), (NEXT_ORDER, 1, "next_order"), (LAST_KIND, 4, "last_kind"), (LEVEL, 4, "LEVEL"),
        (BITS, 4, "BITS"), (KIND, 4, "KIND"), (DIRTY, 1, "DIRTY"), (ESSENCE, 4, "essence"), (ESSENCE_CHECKPOINT, 4, "ckpt"), (ESSENCE_START, 4, "start"), (HERO, 4, "HERO"),
    ] {
        add(address, size, name.into());
    }
    for (address, size, name) in [(LIST_A, 8, "listA"), (LIST_B, 16, "listB"), (LIST_C, 8, "listC"), (VIDEOS, 8, "videos"), (COSTUMES, 8, "costumes")] {
        for i in 0..size {
            add(address + i, 1, format!("{name}[{i}]"));
        }
    }
    all
}

/// A number the way the document writes it.
fn written(name: &str, value: u32) -> String {
    if name.ends_with("timer") {
        let seconds = f32::from_bits(value);
        return if seconds.is_nan() { format!("{value:08X}") } else { format!("{:?}", (f64::from(seconds) * 1e6).round() / 1e6) };
    }
    if name.contains("flags") || name.contains('[') && !name.starts_with("owned") || name == "BITS" { format!("{value:X}h") } else { (value as i32).to_string() }
}

/// What changed since `before`, in the words of the document. What it has no word
/// for is listed by its address.
fn changes(world: &mut World, before: &Regions) -> String {
    let after = world.regions();
    let mut addresses = vec![];
    for (range, (before, after)) in REGIONS.into_iter().zip(before.iter().zip(&after)) {
        for (at, (before, after)) in range.step_by(8).zip(before.iter().zip(after)).filter(|(_, (a, b))| a != b) {
            let (before, after) = (before.to_ne_bytes(), after.to_ne_bytes());
            addresses.extend((0..8).filter(|&i| before[i as usize] != after[i as usize]).map(|i| at + i));
        }
    }
    world.restore(before);
    let fields = fields();
    let mut changed: Vec<(u32, u32, String, u32)> = vec![];
    for address in addresses {
        let (&start, (size, name)) = fields.range(..=address).next_back().filter(|(start, (size, _))| address < **start + size).unwrap_or_else(|| panic!("{address:#x} changed"));
        if changed.last().is_none_or(|last| last.0 != start) {
            changed.push((start, *size, name.clone(), world.get(start, *size)));
        }
    }
    world.restore(&after);
    let mut all: Vec<_> = changed.into_iter().map(|(at, size, name, old)| format!("{name} {}→{}", written(&name, old), written(&name, world.get(at, size)))).collect();
    let mut shorten = |long: &[&str], short: &str, place: usize| {
        if long.iter().all(|&x| all.iter().any(|y| y == x)) {
            all.retain(|x| !long.contains(&&x[..]));
            all.insert(place, short.into());
        }
    };
    let done = ["row7.state 1→2", "row7.order 0→5", "completed 9→10", "next_order 5→6"];
    shorten(&done, "**done**", 0);
    if all.first().is_some_and(|x| x == "**done**") {
        let mut shorten = |long: [&str; 3]| if long.iter().all(|&x| all.iter().any(|y| y == x)) {
            all.retain(|x| !long.contains(&&x[..]));
            all.insert(1, "essence +100".into());
        };
        shorten(["start 600→700", "ckpt 800→900", "essence 1000→1100"]);
    }
    if ["A7.state", "B7.state"].iter().all(|state| all.iter().any(|x| x.starts_with(state))) {
        let stored = |records| {
            let at = record(records, 7);
            format!("{}, {}, {}, {}", world.get(at, 2), world.get(at + 2, 2), world.get32(at + 4) as i32, written("timer", world.get32(at + 8)))
        };
        assert_eq!(stored(STATE), stored(CHECKPOINT));
        all.retain(|x| !x.starts_with("A7.") && !x.starts_with("B7."));
        all.push(format!("A7 = B7 = {{{}}}", stored(STATE)));
    }
    if all.is_empty() { "nothing".into() } else { all.join(", ").replace("row7.", "") }
}

/// The calls, in the words of the document.
fn calls(calls: &[Call]) -> String {
    let word = |call: &Call, i: usize| i32::from_be_bytes(call.payload[4 * i..4 * i + 4].try_into().unwrap());
    let to = |call: &Call| match call.arguments[0] {
        0x2026 => "w26".into(),
        0x2027 => "w27".into(),
        0x2028 => "w28".into(),
        0x4001 => "hero".into(),
        0x4002 => "health".into(),
        0x4003 => "h7".into(),
        0x4004 => "h910".into(),
        0x5001 => "mgr".into(),
        other => format!("{other:X}h"),
    };
    let name = |call: &Call| match (call.name, call.arguments.get(2).copied().unwrap_or(0)) {
        ("Send", TRACK) => {
            assert_eq!((call.arguments[0], word(call, 1), word(call, 3)), (0x3001, 0, 0));
            format!("track({}, id {})", word(call, 2), word(call, 0))
        }
        ("Send", REVEAL) => {
            assert_eq!((call.arguments[0], &call.payload[4..]), (0x1001, &[0, 0, 0, 0xFF].repeat(7)[..]));
            "reveal → web".into()
        }
        ("Send", SAVE) => {
            assert_eq!((call.arguments[0], word(call, 0), word(call, 1), word(call, 2)), (0x1002, 0x1002, 0, 2));
            "autosave".into()
        }
        ("Send", UPGRADE) => format!("upgrade{{{}, {}}} → {}", word(call, 0), word(call, 1), to(call)),
        ("Send", id @ 0x3EB) => format!("{id:X} {{{}}} → {}", word(call, 0), to(call)),
        ("Send", id) => format!("{id:X} {{{}}} → {}", call.payload[0], to(call)),
        ("SendSized", id) => {
            assert_eq!(call.arguments[4..], [12, 2]);
            format!("sized {id:X} {{{}, {}, {}}} → {}", word(call, 0), word(call, 1), call.payload[8], to(call))
        }
        ("ShowBanner", _) => {
            assert_eq!([0, 1, 2, 3, 4].map(|i| word(call, i) as u32), [0, 0xFFAE_00FF, 4f32.to_bits(), u32::MAX, 0]);
            "banner".into()
        }
        ("CheckChallengeTrophies", _) => "trophyC".into(),
        ("CheckUpgradeTrophies", _) => "trophyU".into(),
        ("BaseOnMessage", _) => "base".into(),
        ("ResolveEntity", _) => "resolve".into(),
        ("IsFrozen", _) => "frozen?".into(),
        (name, _) => name.into(),
    };
    if calls.is_empty() { "none".into() } else { calls.iter().map(name).collect::<Vec<_>>().join(" · ") }
}

/// Runs one row of a table on the fixture. Returns what changed, the calls, and
/// what else there is to know.
fn table_row(world: &mut World, function: Function, arguments: &[u32], seconds: Option<f32>, setup: &[Poke], replies: Replies) -> (String, String, Outcome) {
    world.base();
    world.apply(setup);
    let before = world.regions();
    let mut c = context(&mut Random(7), arguments);
    if let Some(seconds) = seconds {
        c.fpr[1] = seconds.into();
    }
    let outcome = try_compare(world, function, &c, true, &|| Play::new(replies), None).unwrap_or_else(|e| panic!("{function:?}, {arguments:x?}, {setup:x?}: {e}"));
    (changes(world, &before), calls(&outcome.calls), outcome)
}

type StateRow<'a> = (u32, u32, &'a [Poke], &'a [Poke], Replies, &'a str, &'a str);

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn state_table() {
    let rows: [StateRow; 25] = [
        (2, 0x3, &[], &[], SILENT,
            "**done**, essence +100, flags 8h→2Ch, A7 = B7 = {2, 0, 3, 2.5}", "banner · reveal → web · 3EB {100} → w26 · trophyC · autosave"),
        (2, 0x2, &[], &[], SILENT,
            "**done**, essence +100, flags 8h→28h, A7 = B7 = {2, 0, 3, 2.5}", "reveal → web · 3EB {100} → w26 · trophyC · autosave"),
        (2, 0x1, &[], &[], SILENT,
            "**done**, essence +100, flags 8h→2Ch", "banner · reveal → web · 3EB {100} → w26 · trophyC"),
        (2, 0x0, &[], &[], SILENT,
            "**done**, essence +100, flags 8h→28h", "reveal → web · 3EB {100} → w26 · trophyC"),
        (2, 0x10, &[], &[], SILENT,
            "**done**, essence +100, flags 8h→28h, A7 = B7 = {2, 0, 3, 2.5}", "reveal → web · 3EB {100} → w26 · trophyC"),
        (2, 0x3, &[state(2)], &[], SILENT,
            "nothing", "none"),
        (2, 0x6, &[state(2)], &[], SILENT,
            "start 600→700, ckpt 800→900, essence 1000→1100, flags 8h→28h, order 0→5, completed 9→10, next_order 5→6, A7 = B7 = {2, 0, 3, 2.5}", "reveal → web · 3EB {100} → w26 · trophyC · autosave"),
        (1, 0x2, &[state(0)], &[], SILENT,
            "state 0→1, order 0→5, next_order 5→6, A7 = B7 = {1, 0, 3, 2.5}", "trophyC · autosave"),
        (1, 0x2, &[], &[], SILENT,
            "nothing", "none"),
        (0, 0x4, &[], &[], SILENT,
            "state 1→0, order 0→5, next_order 5→6", "trophyC"),
        (3, 0x0, &[], &[], SILENT,
            "state 1→3, order 0→5, next_order 5→6", "trophyC"),
        (u32::MAX, 0x0, &[], &[], SILENT,
            "nothing", "none"),
        (2, 0x0, &[reward(-700)], &[], SILENT,
            "**done**, start 600→0, ckpt 800→100, essence 1000→300, flags 8h→28h", "reveal → web · 3EB {-700} → w26 · trophyC"),
        (2, 0x0, &[reward(0)], &[], SILENT,
            "**done**, flags 8h→28h", "reveal → web · 3EB {0} → w26 · trophyC"),
        (2, 0x0, &[Poke(ESSENCE, 4, 0xFFFF_FFF0)], &[], SILENT,
            "**done**, start 600→700, ckpt 800→900, essence -16→84, flags 8h→28h", "reveal → web · 3EB {100} → w26 · trophyC"),
        (2, 0x0, &[], &[], Replies { reward: Some(40), ..SILENT },
            "**done**, start 600→640, ckpt 800→840, essence 1000→1040, flags 8h→28h, reward 100→40", "reveal → web · 3EB {100} → w26 · trophyC"),
        (2, 0x0, &[], &[], Replies { web: Some([3, 4, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]), ..SILENT },
            "**done**, essence +100, row3.flags 0h→20h, row4.flags 0h→20h", "reveal → web · 3EB {100} → w26 · trophyC"),
        (2, 0x0, &[], &[], Replies { web: Some([0xFF; 8]), ..SILENT },
            "**done**, essence +100", "reveal → web · 3EB {100} → w26 · trophyC"),
        (2, 0x0, &[Poke(THRESHOLD, 4, 10), Poke(KIND, 4, 1), Poke(LEVEL, 4, 2), Poke(BITS, 4, 0)], &an_upgrade(1, 1, 100, 30, 0), SILENT,
            "**done**, essence +100, KIND 1→2, flags 8h→28h, threshold 10→30, last_kind 0→1", "reveal → web · 3EB {100} → w26 · 3EC {1} → w28 · trophyC"),
        (2, 0x0, &[Poke(THRESHOLD, 4, 10), Poke(KIND, 4, 1), Poke(LEVEL, 4, 1), Poke(BITS, 4, 0)], &an_upgrade(1, 1, 100, 30, 0), SILENT,
            "**done**, essence +100, KIND 1→2, BITS 0h→18000h, flags 8h→28h, threshold 10→30, last_kind 0→1", "reveal → web · 3EB {100} → w26 · 3EC {1} → w28 · 3ED {1} → w28 · 3ED {1} → w27 · trophyC"),
        (2, 0x0, &[Poke(THRESHOLD, 4, 10), Poke(KIND, 4, 1), Poke(LEVEL, 4, 1), Poke(BITS, 4, 0x1_8000)], &an_upgrade(1, 1, 100, 30, 0), SILENT,
            "**done**, essence +100, KIND 1→2, flags 8h→28h, threshold 10→30, last_kind 0→1", "reveal → web · 3EB {100} → w26 · 3EC {1} → w28 · trophyC"),
        (2, 0x0, &[Poke(LEVEL, 4, 1)], &[], SILENT,
            "**done**, essence +100, BITS 0h→8000h, flags 8h→28h", "reveal → web · 3EB {100} → w26 · 3ED {1} → w27 · trophyC"),
        (2, 0x2, &[Poke(AUTOSAVE, 1, 0)], &[], SILENT,
            "**done**, essence +100, flags 8h→28h, A7 = B7 = {2, 0, 3, 2.5}", "reveal → web · 3EB {100} → w26 · trophyC"),
        (2, 0x0, &[Poke(WIDGET_COUNT, 4, 26)], &[], SILENT,
            "**done**, essence +100, flags 8h→28h", "reveal → web · 3EB {100} → 0h · trophyC"),
        (2, 0x0, &[Poke(NEXT_ORDER, 1, 0xFF)], &[], SILENT,
            "start 600→700, ckpt 800→900, essence 1000→1100, flags 8h→28h, state 1→2, order 0→255, completed 9→10, next_order 255→0", "reveal → web · 3EB {100} → w26 · trophyC"),
    ];
    with_world(|world| {
        for (i, (new, flags, setup, more, replies, changed, called)) in rows.into_iter().enumerate() {
            let got = table_row(world, Function::SkillsSetState, &[MANAGER, 7, new, flags], None, &[setup, more].concat(), replies);
            assert_eq!((&got.0[..], &got.1[..]), (changed, called), "row {}", i + 1);
        }
    });
}

type MessageRow<'a> = (u32, [u32; 3], &'a [Poke], Replies, &'a str, &'a str);

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn message_table() {
    let rows: [MessageRow; 47] = [
        (0x3E8, [7, 4, 0], &[], SILENT,
            "flags 8h→48h, progress 3→7", "track(5, id 7) · base"),
        (0x3E8, [7, 7, 0], &[], SILENT,
            "**done**, essence +100, flags 8h→6Ch, progress 3→10, A7 = B7 = {2, 0, 10, 2.5}", "banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · base"),
        (0x3E8, [7, 1000, 0], &[], SILENT,
            "**done**, essence +100, flags 8h→6Ch, progress 3→10, A7 = B7 = {2, 0, 10, 2.5}", "banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · base"),
        (0x3E8, [7, 4, 0], &[mode(0)], SILENT,
            "A7.progress 0→7, flags 8h→48h, progress 3→7, B7.progress 0→7", "track(5, id 7) · base"),
        (0x3E8, [7, 4, 0], &[state(2)], SILENT,
            "flags 8h→48h", "base"),
        (0x3E8, [7, 4, 0], &[state(0)], SILENT,
            "flags 8h→48h, progress 3→7", "base"),
        (0x3E8, [7, 4, 0], &[state(0), flags(0x28)], SILENT,
            "flags 28h→68h, progress 3→7", "track(5, id 7) · base"),
        (0x3E8, [7, 4, 0], &TIMED, SILENT,
            "flags 8h→48h, progress 0→4", "track(5, id 7) · base"),
        (0x3E8, [7, 4, 0], &[progress(12)], SILENT,
            "**done**, essence +100, flags 8h→6Ch, progress 12→16, A7 = B7 = {2, 0, 16, 2.5}", "banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · base"),
        (0x3E8, [7, 0, 0], &[target(0), progress(0)], SILENT,
            "**done**, essence +100, flags 8h→6Ch, A7 = B7 = {2, 0, 0, 2.5}", "banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · base"),
        (0x3E9, [7, 1 << 24, 0], &[a_record(STATE, 7, 1, 0, 3, 2.5), a_record(CHECKPOINT, 7, 1, 0, 3, 2.5)].concat(), SILENT,
            "flags 8h→48h, progress 3→0", "base"),
        (0x3E9, [7, 0, 0], &[a_record(STATE, 7, 1, 0, 3, 2.5), a_record(CHECKPOINT, 7, 1, 0, 3, 2.5)].concat(), SILENT,
            "A7.progress 3→0, flags 8h→48h, progress 3→0, B7.progress 3→0", "base"),
        (0x3E9, [7, 0, 0], &[a_record(STATE, 7, 1, 0, 3, 2.5), a_record(CHECKPOINT, 7, 1, 0, 3, 2.5), [state(2); 4]].concat(), SILENT,
            "flags 8h→48h", "base"),
        (0x3E9, [7, 0, 0], &[a_record(STATE, 7, 1, 0, 3, 2.5), a_record(CHECKPOINT, 7, 1, 0, 3, 2.5), [state(u32::MAX); 4]].concat(), SILENT,
            "A7.progress 3→0, flags 8h→48h, progress 3→0, B7.progress 3→0", "base"),
        (0x3EA, [7, 0, 0], &TIMED, SILENT,
            "flags 8h→49h", "track(1, id 7) · base"),
        (0x3EA, [7, 1 << 24, 0], &TIMED, Replies { track: [2, 0], ..SILENT },
            "flags 8h→59h, timer 2.5→0.0", "track(1, id 7) · base"),
        (0x3EA, [7, 1 << 24, 0], &[&TIMED[..], &[state(0)]].concat(), Replies { track: [2, 0], ..SILENT },
            "flags 8h→49h, timer 2.5→0.0", "base"),
        (0x3EA, [7, 1 << 24, 0], &[&TIMED[..], &[state(2)]].concat(), SILENT,
            "flags 8h→48h", "base"),
        (0x3EB, [7, 0, 0], &[&TIMED[..], &[flags(9)]].concat(), SILENT,
            "flags 9h→49h, timer 2.5→0.0", "base"),
        (0x3EC, [7, 0, 0], &[&TIMED[..], &[flags(9)]].concat(), SILENT,
            "flags 9h→48h", "base"),
        (0x3ED, [7, 0, 0], &[&TIMED[..], &[flags(0x19)]].concat(), Replies { track: [0, 1], ..SILENT },
            "flags 19h→48h, timer 2.5→0.0", "track(2, id 7) · base"),
        (0x3ED, [7, 0, 0], &[&TIMED[..], &[flags(0x19)]].concat(), SILENT,
            "flags 19h→58h, timer 2.5→0.0", "track(2, id 7) · base"),
        (0x3EE, [7, 0, 0], &[&TIMED[..], &[flags(9)]].concat(), SILENT,
            "**done**, essence +100, flags 9h→6Ch, timer 2.5→0.0, A7 = B7 = {2, 0, 0, 2.5}", "banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · track(2, id 7) · base"),
        (0x3EE, [7, 0, 0], &[&TIMED[..], &[flags(9), timer(30.0)]].concat(), SILENT,
            "**done**, essence +100, flags 9h→6Ch, timer 30.0→0.0, A7 = B7 = {2, 0, 0, 30.0}", "banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · track(2, id 7) · base"),
        (0x3EE, [7, 0, 0], &[&TIMED[..], &[flags(9), timer(31.0)]].concat(), SILENT,
            "flags 9h→48h, timer 31.0→0.0", "track(2, id 7) · base"),
        (0x3EE, [7, 0, 0], &[&TIMED[..], &[flags(0xB), timer(31.0)]].concat(), SILENT,
            "**done**, essence +100, flags Bh→6Eh, timer 31.0→0.0, A7 = B7 = {2, 0, 0, 31.0}", "banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · track(2, id 7) · base"),
        (0x3EE, [7, 0, 0], &[&TIMED[..], &[flags(0xB)]].concat(), SILENT,
            "flags Bh→4Ah, timer 2.5→0.0", "track(2, id 7) · base"),
        (0x3EE, [7, 0, 0], &[&TIMED[..], &[flags(0x18)]].concat(), Replies { track: [0, 1], ..SILENT },
            "flags 18h→48h", "track(2, id 7) · base"),
        (0x3EF, [7, 2, 2 << 24], &[], SILENT,
            "**done**, essence +100, flags 8h→28h, A7 = B7 = {2, 0, 3, 2.5}", "reveal → web · 3EB {100} → w26 · trophyC · autosave · base"),
        (0x3EF, [7, 2, 2 << 24], &[state(2)], SILENT,
            "nothing", "base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 0, 0, 0), SILENT,
            "up20.flags 0h→1h, owned[0] 0→1", "trophyU · base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 1, 0, 0), SILENT,
            "up20.flags 0h→1h, owned[1] 0→1", "upgrade{1, 20} → health · trophyU · base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 3, 0, 0), SILENT,
            "up20.flags 0h→1h, owned[3] 0→1", "upgrade{3, 20} → health · trophyU · base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 5, 0, 0), SILENT,
            "up20.flags 0h→1h, owned[5] 0→1", "resolve · upgrade{5, 20} → hero · trophyU · base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 6, 0, 0), Replies { hero: Some(0x999), ..SILENT },
            "HERO 16385→-1, up20.flags 0h→1h, owned[6] 0→1", "resolve · trophyU · base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 7, 0, 0), SILENT,
            "up20.flags 0h→1h, owned[7] 0→1", "upgrade{7, 20} → h7 · trophyU · base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 9, 0, 0), SILENT,
            "up20.flags 0h→1h, owned[9] 0→1", "upgrade{9, 20} → h910 · trophyU · base"),
        (0x3F0, [61, 1 << 24, 0], &of_category(61, 8, 0, 0), SILENT,
            "costumes[0] 0h→80h, up61.flags 0h→1h, owned[8] 0→1", "trophyU · base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 8, 0, 0), SILENT,
            "up20.flags 0h→1h, owned[8] 0→1", "trophyU · base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 11, 0, 0), SILENT,
            "up20.flags 0h→1h", "base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 1, 1, 1), SILENT,
            "nothing", "base"),
        (0x3F0, [20, 0, 0], &of_category(20, 1, 5, 1), SILENT,
            "up20.flags 5h→4h", "base"),
        (0x3F0, [20, 1 << 24, 0], &of_category(20, 1, 0, 5), SILENT,
            "up20.flags 0h→1h", "upgrade{1, 20} → health · trophyU · base"),
        (0x3F0, [0, 1 << 24, 0], &of_category(0, 1, 0, 0), SILENT,
            "up0.flags 0h→1h", "base"),
        (0x3F0, [20, 1 << 24, 0], &[of_category(20, 1, 0, 0), vec![Poke(HEALTH, 4, u32::MAX)]].concat(), SILENT,
            "up20.flags 0h→1h, owned[1] 0→1", "trophyU · base"),
        (0x3F2, [0, 0, 0], &[&TIMED[..], &[flags(0x19), Poke(row(9), 4, 1), Poke(row(9) + 4, 1, 0x19), Poke(row(8) + 4, 1, 0x19)]].concat(), Replies { track: [0, 1], ..SILENT },
            "flags 19h→8h, timer 2.5→0.0, row9.flags 19h→8h", "track(2, id 7) · track(2, id 9)"),
        (0x3F3, [0, 0, 0], &[], SILENT,
            "nothing", "base"),
    ];
    with_world(|world| {
        for (i, (id, words, setup, replies, changed, called)) in rows.into_iter().enumerate() {
            let payload = [0, 1, 2].map(|i| Poke(PAYLOADS + 4 * i, 4, words[i as usize]));
            let got = table_row(world, Function::SkillsMessage, &[MANAGER, id, PAYLOADS], None, &[setup, &payload].concat(), replies);
            assert_eq!((&got.0[..], &got.1[..]), (changed, called), "row {}", i + 1);
            assert_eq!(got.2.c.gpr[3], if id == 0x3F2 { 0 } else { 0x77 }, "row {}: the answer", i + 1);
        }
    });
}

type UpdateRow<'a> = (f32, &'a [Poke], Replies, &'a str, &'a str);

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn update_table() {
    let rows: [UpdateRow; 12] = [
        (1.0 / 30.0, &[&TIMED[..], &[timer(2.5), flags(0x9), Poke(LEVEL, 4, 2)]].concat(), SILENT,
            "timer 2.5→2.533333", "frozen?"),
        (1.0 / 30.0, &[&TIMED[..], &[timer(29.99), flags(0x9), Poke(LEVEL, 4, 2)]].concat(), SILENT,
            "flags 9h→8h, timer 29.99→30.023333", "frozen? · track(2, id 7)"),
        (1.0 / 30.0, &[&TIMED[..], &[timer(29.99), flags(0xB), Poke(LEVEL, 4, 2)]].concat(), SILENT,
            "flags Bh→Ah, timer 29.99→30.023333", "frozen? · sized 3EF {7, 2, 3} → mgr · track(2, id 7)"),
        (1.0 / 30.0, &[&TIMED[..], &[timer(29.99), flags(0xB), Poke(LEVEL, 4, 0)]].concat(), SILENT,
            "flags Bh→Ah, timer 29.99→30.023333", "frozen? · track(2, id 7)"),
        (1.0 / 30.0, &[&TIMED[..], &[timer(29.99), flags(0x19), Poke(LEVEL, 4, 2)]].concat(), Replies { track: [0, 1], ..SILENT },
            "flags 19h→8h, timer 29.99→30.023333", "frozen? · track(2, id 7)"),
        (0.5, &[&TIMED[..], &[timer(29.5), flags(0x9), Poke(LEVEL, 4, 2)]].concat(), SILENT,
            "timer 29.5→30.0", "frozen?"),
        (1.0 / 30.0, &[&TIMED[..], &[timer(29.99), flags(0x9), Poke(LEVEL, 4, 2)]].concat(), Replies { frozen: 1, ..SILENT },
            "nothing", "frozen?"),
        (1.0 / 30.0, &[&TIMED[..], &[timer(29.99), flags(0x9), Poke(LEVEL, 4, 2)]].concat(), Replies { frozen: 0x100, ..SILENT },
            "flags 9h→8h, timer 29.99→30.023333", "frozen? · track(2, id 7)"),
        (1.0 / 30.0, &[&TIMED[..], &[timer(2.5), flags(0x8), Poke(LEVEL, 4, 2)]].concat(), SILENT,
            "nothing", "none"),
        (1.0 / 30.0, &[&TIMED[..], &[timer(2.5), flags(0x9), kind(0), Poke(LEVEL, 4, 2)]].concat(), SILENT,
            "nothing", "none"),
        (0.0, &[&TIMED[..], &[timer(31.0), flags(0x9), Poke(LEVEL, 4, 2)]].concat(), SILENT,
            "flags 9h→8h", "frozen? · track(2, id 7)"),
        (f32::NAN, &[&TIMED[..], &[timer(2.5), flags(0x9), Poke(LEVEL, 4, 2)]].concat(), SILENT,
            "timer 2.5→7FC00000", "frozen?"),
    ];
    with_world(|world| {
        for (i, (seconds, setup, replies, changed, called)) in rows.into_iter().enumerate() {
            let got = table_row(world, Function::SkillsUpdate, &[MANAGER], Some(seconds), setup, replies);
            assert_eq!((&got.0[..], &got.1[..]), (changed, called), "row {}", i + 1);
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn record_tables() {
    let loads = [
        (0, 0, "flags 6Bh→7Bh, state 1→2, progress 3→77, timer 2.5→5.0"),
        (0, 1, "flags 6Bh→7Bh, state 1→2, progress 3→77, timer 2.5→5.0"),
        (0, 2, "flags 6Bh→7Bh, state 1→2, progress 3→77, timer 2.5→5.0"),
        (1, 0, "state 1→2"),
        (1, 1, "state 1→2, progress 3→77, timer 2.5→5.0"),
        (1, 2, "state 1→2, progress 3→0, timer 2.5→0.0"),
        (1, 3, "state 1→2"),
        (255, 1, "state 1→2, progress 3→77, timer 2.5→5.0"),
    ];
    let resets = [
        (1, [level(1), state(1), mode(1), flags(0x9)], 0, "row7.flags 9h→8h, row7.progress 3→0, row7.timer 2.5→0.0, up10.flags 5h→4h, up11.flags 5h→4h, up14.flags 5h→4h, up51.flags 5h→4h"),
        (1, [level(1), state(2), mode(1), flags(0x9)], 0, "up10.flags 5h→4h, up11.flags 5h→4h, up14.flags 5h→4h, up51.flags 5h→4h"),
        (1, [level(1), state(1), mode(0), flags(0x9)], 0, "up10.flags 5h→4h, up11.flags 5h→4h, up14.flags 5h→4h, up51.flags 5h→4h"),
        (1, [level(1), state(0), mode(2), flags(0x7B)], 1, "row7.flags 7Bh→7Ah, row7.progress 3→0, row7.timer 2.5→0.0"),
        (2, [level(1), state(1), mode(1), flags(0x9)], 0, "up106.flags 5h→4h"),
        (2, [level(1), state(1), mode(1), flags(0x9)], 4, "nothing"),
        (3, [level(3), state(1), mode(1), flags(0x9)], 0, "row7.flags 9h→8h, row7.progress 3→0, row7.timer 2.5→0.0, up42.flags 5h→4h"),
        (3, [level(3), state(1), mode(1), flags(0x9)], 2, "row7.flags 9h→8h, row7.progress 3→0, row7.timer 2.5→0.0"),
        (3, [level(3), state(1), mode(1), flags(0x9)], 4, "row7.flags 9h→8h, row7.progress 3→0, row7.timer 2.5→0.0, up42.flags 5h→4h"),
    ];
    with_world(|world| {
        for (partial, mode_, changed) in loads {
            let records = [a_record(STATE, 7, 2, 0xFFFF, 77, 5.0), a_record(CHECKPOINT, 7, 1, 0, 66, 6.0)].concat();
            let setup = [&records[..], &[flags(0x6B), mode(mode_)]].concat();
            // The other rows take their records, too, which are empty.
            let got = table_row(world, Function::SkillsLoadProgress, &[partial], None, &setup, SILENT);
            assert_eq!(got.0, changed, "partial {partial}, mode {mode_}");
        }
        // Which records a function stores the whole row into, and which only the flag.
        for (function, mode_, whole) in [
            (Function::SkillsStoreProgress, 0, [true, false]), (Function::SkillsStoreProgress, 1, [true, false]), (Function::SkillsStoreProgress, 2, [true, false]),
            (Function::SkillsSyncRecords, 0, [true, true]), (Function::SkillsSyncRecords, 1, [false, false]), (Function::SkillsSyncRecords, 2, [false, false]),
            (Function::SkillsSyncRow, 0, [true, true]), (Function::SkillsSyncRow, 1, [true, true]), (Function::SkillsSyncRow, 2, [true, true]),
        ] {
            let records = [a_record(STATE, 7, 1, 0xFFFF, 77, 5.0), a_record(CHECKPOINT, 7, 1, 0x20, 66, 6.0)].concat();
            table_row(world, function, &[7], None, &[&records[..], &[flags(0x7B), mode(mode_), state(2)]].concat(), SILENT);
            let stored = [STATE, CHECKPOINT].map(|records| {
                let at = record(records, 7);
                (world.get(at, 2), world.get(at + 2, 2), world.get32(at + 4), f32::from_bits(world.get32(at + 8)))
            });
            let now = (2, 0x10, 3, 2.5);
            let sync = function == Function::SkillsSyncRecords;
            let a = if whole[0] { now } else { (1, 0x10, 77, 5.0) };
            let b = if whole[1] { now } else { (1, if sync { 0x10 } else { 0x20 }, 66, 6.0) };
            assert_eq!(stored, [a, b], "{function:?}, mode {mode_}");
        }
        for (level, row, bits, changed) in resets {
            let upgrades = [10, 11, 14, 51, 106, 42].map(|id| Poke(upgrade(id) + 0x18, 1, 5));
            let got = table_row(world, Function::SkillsResetLevel, &[level], None, &[&row[..], &upgrades, &[Poke(BITS, 4, bits)]].concat(), SILENT);
            assert_eq!(got.0, if changed == "nothing" { changed.into() } else { changed.replace("row7.", "") }, "level {level}, {row:x?}, {bits:#x}");
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn query_tables() {
    const NONE: u32 = u32::MAX;
    with_world(|world| {
        let mut ask = |function, arguments: &[u32], setup: &[Poke]| {
            let (changed, called, outcome) = table_row(world, function, arguments, None, setup, SILENT);
            assert_eq!(called, "none");
            (outcome.c.gpr[3], changed)
        };
        let same = |value: u64| (value, "nothing".to_string());
        for (id, category, other) in [(0, 0, 1), (1, 0, 0), (1, 2, 0), (1, 4, 0), (1, 1, 1), (1, 3, 1), (1, 11, 1), (108, 0, 0), (109, 0, 1), (NONE, 0, 1)] {
            let setup = if id < 109 { an_upgrade(id, category, 1000, 20, 0).to_vec() } else { vec![] };
            assert_eq!(ask(Function::SkillsIsCharacterUpgrade, &[id], &setup), same(other), "{id}, {category}");
        }
        for (id, on, result) in [(7, 0x10, 1), (7, 0xEF, 0), (NONE, 0x10, 0)] {
            assert_eq!(ask(Function::SkillsIsTracked, &[id], &[flags(on)]), same(result));
        }
        for (id, on, of, result) in [(7, 0x10, 1, 0), (7, 0x10, 2, 1), (7, 0, 2, 0), (NONE, 0x10, 2, 0)] {
            assert_eq!(ask(Function::SkillsIsTrackedHere, &[id], &[flags(on), level(of)]), same(result));
        }
        for (id, on, before, changed) in [(7, 1, 8, "flags 8h→18h"), (7, 0, 0xFF, "flags FFh→EFh"), (7, 256, 8, "flags 8h→18h"), (NONE, 1, 8, "nothing")] {
            assert_eq!(ask(Function::SkillsSetTracked, &[id, on], &[flags(before)]).1, changed);
        }
        let touched = |value: u64| (value, "flags 8h→48h".to_string());
        assert_eq!(ask(Function::SkillsGetProgress, &[7], &[]), touched(3));
        assert_eq!(ask(Function::SkillsGetTarget, &[7], &[]), touched(10));
        assert_eq!(ask(Function::SkillsGetProgress, &[NONE], &[]), same(0));
        assert_eq!(ask(Function::SkillsGetTarget, &[NONE], &[]), same(0xFFFF_FFFF));
        assert_eq!(ask(Function::SkillsGetTarget, &[7], &[kind(1), target(NONE), flags(0x48)]), same(0xFFFF_FFFF));

        let tiers = [(1, [0, 1, 1], 0), (1, [1, 0, 0], 1), (1, [1, 1, 0], 2), (1, [1, 0, 1], 2), (1, [1, 1, 1], 3), (1, [3, 1, 1], 0), (1, [1, 3, 1], 2), (1, [5, 5, 5], 3), (2, [1, 1, 1], 3), (3, [1, 1, 0], 2), (4, [1, 0, 1], 2), (0, [1, 1, 1], 0), (5, [1, 1, 1], 0), (u32::MAX, [1, 1, 1], 0)];
        for (thing, on, tier) in tiers {
            let ids = [[58, 84, 86], [55, 71, 73], [57, 76, 80], [56, 62, 65]][if thing > 4 || thing == 0 { 0 } else { thing as usize - 1 }];
            let setup = [0, 1, 2].map(|i| Poke(upgrade(ids[i]) + 0x18, 1, on[i]));
            assert_eq!(ask(Function::SkillsUpgradeTier, &[thing], &setup), same(tier), "{thing}, {on:?}");
        }

        type Next<'a> = (u32, &'a [[u32; 5]], i32, u32);
        let next: [Next; 11] = [
        (9, &[], -1, 7),
        (9, &[[1, 0, 100, 20, 0]], 20, 1),
        (9, &[[1, 1, 100, 20, 0], [2, 0, 100, 20, 0]], 20, 2),
        (9, &[[1, 1, 100, 20, 0], [2, 4, 100, 10, 0]], 10, 1),
        (9, &[[1, 2, 100, 9, 0], [2, 5, 100, 30, 0]], 30, 2),
        (9, &[[1, 2, 100, 10, 1], [2, 3, 100, 30, 0]], 30, 2),
        (9, &[[1, 2, 0, 10, 0], [2, 3, 100, 30, 2]], 30, 2),
        (9, &[[0, 2, 100, 10, 0]], -1, 7),
        (9, &[[108, 2, 100, 10, 4]], 10, 1),
        (9, &[[1, 64, 100, 10, 0]], 10, 2),
        (200, &[[1, 0, 100, 180, 0]], -1, 7),
        ];
        for (completed, upgrades, threshold, next_kind) in next {
            let mut setup = vec![Poke(KIND, 4, 7), Poke(COMPLETED, 4, completed), Poke(THRESHOLD, 4, 1234)];
            for &[id, category, cost, required, flags] in upgrades {
                setup.extend(an_upgrade(id, category, cost, required, flags));
            }
            let mut expected = String::from(if next_kind == 7 { "" } else { "KIND 7→" });
            if next_kind != 7 {
                expected += &format!("{next_kind}, ");
            }
            assert_eq!(ask(Function::SkillsNextUnlock, &[], &setup).1, format!("{expected}threshold 1234→{threshold}"));
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn format_table() {
    let rows: [(&[Poke], &[u32]); 10] = [
        (&[], &[TEXT, 0xC0, 3, 10]), (&[state(2)], &[TEXT, 0xC0, 10, 10]), (&[state(2), progress(25)], &[TEXT, 0xC0, 10, 10]),
        (&[kind(1)], &[TEXT, 0xD0, 0, 28]), (&[kind(1), timer(0.0)], &[TEXT, 0xD0, 0, 30]), (&[kind(1), limit(90.0), timer(0.5)], &[TEXT, 0xD0, 1, 30]),
        (&[kind(1), limit(60.0), timer(0.001)], &[TEXT, 0xD0, 1, 0]), (&[kind(1), timer(31.0)], &[TEXT, 0xD0, 0, 0]),
        (&[kind(1), timer(f32::NAN)], &[TEXT, 0xD0, 35_791_394, 8]), (&[kind(2)], &[TEXT, 0xE0]),
    ];
    with_world(|world| {
        for (setup, expected) in rows {
            let (changed, _, outcome) = table_row(world, Function::SkillsFormatProgress, &[7, TEXT], None, &[setup, &[Poke(row(7) + 0x18, 4, 0xE0)]].concat(), SILENT);
            assert_eq!(changed, "nothing");
            let last = outcome.calls.last().unwrap();
            assert_eq!((last.name, &last.arguments[..expected.len()]), ("Format", expected), "{setup:x?}");
            assert_eq!(outcome.calls.len(), if expected.len() == 2 { 1 } else { 2 });
        }
    });
}

/// Puts a gallery in place, in which every level has the lists `of(level)`: A, B, C.
fn put_gallery(world: &mut World, of: impl Fn(u32) -> [Vec<u32>; 3]) {
    let (data, stride) = (GALLERY + 0x100, 0x20);
    world.put32(GALLERY, data);
    world.put16(data + 4, 8);
    let mut free = data + 0x400;
    for level in 0..14 {
        let entry = data + 12 + stride * level;
        world.put32(entry, stride);
        for (list, ids) in [8, 12, 4].into_iter().zip(of(level)) {
            world.put16(entry + list, (free - (entry + list)) as u16);
            world.put16(entry + list + 2, ids.len() as u16);
            world.put_words(free, &ids);
            free += 4 * ids.len() as u32;
        }
    }
    assert!(free < SAVED_RECORDS);
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn gallery_tables() {
    // Level, difficulty, which gallery, whether all is owned; result and changes.
    let levels: [(u32, i32, usize, bool, u64, &str); 10] = [
        (0, 0, 0, false, 1, "listA[0] 0h→8h, listA[1] 0h→2h"),
        (0, 1, 0, false, 3, "listA[0] 0h→8h, listA[1] 0h→2h, listB[0] 0h→20h, listB[15] 0h→80h"),
        (0, 2, 0, false, 7, "listC[0] 0h→1h, listC[7] 0h→80h, listA[0] 0h→8h, listA[1] 0h→2h, listB[0] 0h→20h, listB[15] 0h→80h"),
        (13, 2, 0, false, 7, "listC[0] 0h→1h, listC[7] 0h→80h, listA[0] 0h→8h, listA[1] 0h→2h, listB[0] 0h→20h, listB[15] 0h→80h"),
        (14, 2, 0, false, 0, "nothing"),
        (0, -1, 0, false, 0, "nothing"),
        (0, 2, 0, true, 0, "nothing"),
        (0, 2, 1, false, 7, "nothing"),
        (0, 2, 2, false, 0, "nothing"),
        (0, 2, 3, false, 0, "nothing"),
    ];
    // The levels done at each difficulty; the videos, and at which difficulty each
    // level counts.
    let videos = [
        (0x0, 0x0, 0x0, [0x00, 0x00, 0x00], "none"),
        (0x1, 0x0, 0x0, [0x00, 0x30, 0x00], "0:0"),
        (0x3FFF, 0x0, 0x0, [0xFF, 0xFF, 0x07], "all 0"),
        (0x0, 0x0, 0x3FFF, [0xFF, 0xFF, 0x07], "all 2"),
        (0x10E, 0x0, 0x0, [0x91, 0x42, 0x00], "1:0 2:0 3:0 8:0"),
        (0x100, 0x8, 0x6, [0x91, 0x42, 0x00], "1:2 2:2 3:1 8:0"),
        (0x2D0, 0x0, 0x0, [0x0A, 0x85, 0x00], "4:0 6:0 7:0 9:0"),
        (0x1C20, 0x0, 0x0, [0x64, 0x08, 0x01], "5:0 10:0 11:0 12:0"),
        (0x2000, 0x0, 0x0, [0x00, 0x00, 0x07], "13:0"),
        (0x1, 0x1, 0x0, [0x00, 0x30, 0x00], "0:1"),
        (0x3, 0x2, 0x1, [0x80, 0x30, 0x00], "0:2 1:1"),
        (0xC000, 0x0, 0x0, [0x00, 0x00, 0x00], "none"),
    ];
    with_world(|world| {
        for (level, difficulty, which, owned, result, changed) in levels {
            let galleries = [[vec![3, 9], vec![5, 127], vec![0, 63]], [vec![64], vec![128], vec![64]], [vec![], vec![], vec![]], [vec![3], vec![5], vec![0]]];
            world.base();
            put_gallery(world, |_| galleries[which].clone());
            let mut setup = vec![];
            if which == 3 {
                setup.push(Poke(GALLERY, 4, 0));
            }
            if owned {
                setup.extend([(LIST_A, 8), (LIST_A + 1, 2), (LIST_B, 0x20), (LIST_B + 15, 0x80), (LIST_C, 1), (LIST_C + 7, 0x80)].map(|(at, bits)| Poke(at, 1, bits)));
            }
            let got = table_row(world, Function::SkillsAwardGallery, &[level, difficulty as u32], None, &setup, SILENT);
            assert_eq!((&got.0[..], got.2.c.gpr[3]), (changed, result), "level {level}, difficulty {difficulty}, gallery {which}, {owned}");
        }
        world.base();
        put_gallery(world, |level| [vec![level], vec![level], vec![level]]);
        for (easy, normal, hard, expected, difficulties) in videos {
            table_row(world, Function::SkillsAwardVideos, &[], None, &[Poke(EASY, 2, easy), Poke(NORMAL, 2, normal), Poke(HARD, 2, hard)], SILENT);
            assert_eq!([0, 1, 2].map(|i| world.get8(VIDEOS + i)), expected, "{easy:x}, {normal:x}, {hard:x}");
            // A level's difficulty shows in how many of its lists it gave.
            let count = |level: u32| [LIST_A, LIST_B, LIST_C].into_iter().filter(|list| world.get8(list + level / 8) >> (level % 8) & 1 != 0).count();
            let given: Vec<_> = (0..14).filter(|&level| count(level) > 0).map(|level| format!("{level}:{}", count(level) - 1)).collect();
            let expected = match difficulties {
                "none" => vec![],
                "all 0" | "all 2" => (0..14).map(|level| format!("{level}:{}", &difficulties[4..])).collect(),
                some => some.split(' ').map(String::from).collect(),
            };
            assert_eq!(given, expected, "{easy:x}, {normal:x}, {hard:x}");
        }
    });
}

// ==== any state ===============================================================

/// A word that is not a signalling NaN: rows and records overlap for some numbers
/// that are not rows', and no timer is one.
fn word(random: &mut Random) -> u32 {
    let word = random.next_u64() as u32;
    if f32::from_bits(word).is_nan() { word | 0x0040_0000 } else { word }
}

fn single(random: &mut Random) -> u32 {
    const SECONDS: [f32; 17] = [
        0.0, -0.0, 1.0, 0.5, 1.0 / 30.0, 1.0 / 60.0, 59.9, 60.0, 90.0, 119.99, 600.0, 3599.0, 3e37, -1.0, 1e-40, f32::INFINITY, f32::NEG_INFINITY,
    ];
    match random.below(20) {
        0..12 => SECONDS[random.below(17) as usize].to_bits(),
        12 => [0x7FC0_0000, 0x7FC1_2345, 0xFFC0_0001][random.below(3) as usize],
        13..19 => (random.below(300_000) as f32 / 1000.0).to_bits(),
        _ => word(random),
    }
}

/// One of these.
fn one_of(random: &mut Random, values: &[u32]) -> u32 {
    values[random.below(values.len() as u32) as usize]
}

/// Any state of the manager and of all it works with.
fn random_state(world: &mut World, random: &mut Random) {
    let levels = [random.below(15), random.below(15), random.below(15)];
    let completed_of_ten = [1, 5, 9][random.below(3) as usize];
    let mut bytes = vec![0u8; 0x4A38];
    let mut put = |offset: u32, value: &[u8]| bytes[offset as usize..][..value.len()].copy_from_slice(value);
    for id in 0..180 {
        for records in [0, CHECKPOINT - STATE] {
            let state = if random.below(20) == 0 { random.next_u64() as u32 & 0xBFFF } else { one_of(random, &[0, 1, 1, 2, 2, 3]) } as u16;
            let flags = if random.below(5) == 0 { random.next_u64() as u16 } else { 0x10 * random.below(2) as u16 };
            put(records + 12 * id, &state.to_be_bytes());
            put(records + 12 * id + 2, &flags.to_be_bytes());
            let progress = if random.below(4) == 0 { word(random) } else { one_of(random, &[0, 1, 5]) };
            put(records + 12 * id + 4, &progress.to_be_bytes());
            put(records + 12 * id + 8, &single(random).to_be_bytes());
        }
        let mut words = [0; 16];
        words.fill_with(|| word(random));
        words[0] = if random.below(6) == 0 { word(random) } else { one_of(random, &[0, 0, 1, 1, 2]) };
        words[2] = match random.below(10) {
            i if i < completed_of_ten => 2,
            _ if random.below(20) == 0 => one_of(random, &[3, u32::MAX, 0x8000_0000, 7]),
            _ => random.below(2),
        };
        if random.below(10) != 0 {
            words[4] = one_of(random, &levels);
        }
        words[10] = one_of(random, &[0, 100, 250, 500, 1000, 2500, 0xFFFF_FF9C, 0xFFFF_FFFF, 0x8000_0000, 0x7FFF_FFFF]);
        words[11] = one_of(random, &[0, 1, 2, 2, 0, 1, 3]);
        let target = one_of(random, &[1, 5, 10, 100, u32::MAX, 0, words[12]]);
        words[12] = target;
        words[13] = one_of(random, &[0, 1, target, target.wrapping_sub(1), target / 2, words[13]]);
        words[15] = single(random);
        words[14] = if random.below(3) == 0 { words[15] } else { single(random) };
        for (at, value) in (0x870 + 0x40 * id..).step_by(4).zip(words) {
            put(at, &value.to_be_bytes());
        }
    }
    for id in 0..109 {
        let at = UPGRADES - STATE + 28 * id;
        for i in 0..7 {
            put(at + 4 * i, &word(random).to_be_bytes());
        }
        let category = if random.below(20) == 0 { one_of(random, &[11, 12, 31, 32, 63, 64, 65, 0x8000_0000, u32::MAX]) } else { random.below(11) };
        put(at + 0xC, &category.to_be_bytes());
        put(at + 0x14, &(one_of(random, &[0, 0, 100, 1000, 50_000, 65_535]) as u16).to_be_bytes());
        put(at + 0x16, &(one_of(random, &[0, 1, 10, 20, 50, 90, 120, 180, 65_535]) as u16).to_be_bytes());
        put(at + 0x18, &[if random.below(8) == 0 { random.next_u64() as u8 } else { random.below(6) as u8 }]);
    }
    for category in 0..11 {
        let total = random.below(21);
        let owned = one_of(random, &[0, total, total.wrapping_sub(1), total + 1, 3]);
        put(CATEGORIES - STATE + 8 * category, &owned.to_be_bytes());
        put(CATEGORIES - STATE + 8 * category + 4, &total.to_be_bytes());
    }
    let any = random.below(201);
    let completed = one_of(random, &[0, 5, 9, 19, 49, 89, 119, 179, 180, any]);
    put(COUNT - STATE, &180u32.to_be_bytes());
    put(COMPLETED - STATE, &completed.to_be_bytes());
    put(THRESHOLD - STATE, &one_of(random, &[completed + 1, completed + 1, completed, u32::MAX, 120]).to_be_bytes());
    put(NEXT_ORDER - STATE, &(random.next_u64() as u32).to_be_bytes());
    put(LAST_KIND - STATE, &random.below(3).to_be_bytes());
    world.put(STATE, &bytes);

    let mut set = |address, value| world.put32(address, value);
    for address in [SKILLS, COUNTER_TEXT, TIME_TEXT, 0] {
        set(address, word(random));
    }
    set(KIND, random.below(3));
    set(DIRTY, word(random));
    set(LEVEL, one_of(random, &[levels[0], levels[1], levels[2], 0, 1]));
    let any = random.next_u64() as u32;
    set(BITS, one_of(random, &[0, 7, 0x8000, 0x1_0000, 0x1_8000, any]));
    set(WIDGET_COUNT, one_of(random, &[0, 25, 26, 27, 28, 29, 40, 40, 40, 40, u32::MAX]));
    for place in [26, 27, 28] {
        set(WIDGETS + 0xAC * place, word(random));
    }
    set(MANAGER + 0x50, word(random));
    for address in [WEB, SAVE_MANAGER, HERO, HEALTH, OWNER_9_10, OWNER_7] {
        set(address, if random.below(4) == 0 { u32::MAX } else { word(random) });
    }
    set(AUTOSAVE, one_of(random, &[0, 1, 1, 255]) << 24);
    for address in ESSENCES {
        let any = random.next_u64() as u32;
        set(address, one_of(random, &[0, 50, 100, 5000, 99_999, 0xFFFF_FFF0, any]));
    }
    for at in (LIST_C..COSTUMES + 8).step_by(4) {
        set(at, random.next_u64() as u32 & random.next_u64() as u32);
    }
    let often = random.below(3);
    for levels in [EASY, NORMAL, HARD] {
        let some = random.next_u64() as u16 | if often > 0 { random.next_u64() as u16 } else { 0 };
        world.put16(levels, if often == 0 && random.below(2) == 0 { 0x3FFF } else { some });
    }
    for id in 0..180 {
        let state = one_of(random, &[0, 1, 2, 2, 3]) as u16;
        world.put16(SAVED_RECORDS + 12 * id, state);
        let flags = if random.below(3) == 0 { random.next_u64() as u16 } else { 0x10 * random.below(2) as u16 };
        world.put16(SAVED_RECORDS + 12 * id + 2, flags);
        world.put32(SAVED_RECORDS + 12 * id + 4, word(random));
        world.put32(SAVED_RECORDS + 12 * id + 8, single(random));
    }
    let saved: Vec<u8> = (0..109).map(|_| if random.below(7) == 0 { random.next_u64() as u8 } else { one_of(random, &[0, 1, 1, 3, 5, 4]) as u8 }).collect();
    world.put(SAVED_FLAGS, &saved);
}

/// A gallery with lists of up to six items, some of them out of range.
fn random_gallery(world: &mut World, random: &mut Random) {
    let mut seed = Random(random.next_u64());
    let seed = RefCell::new(&mut seed);
    put_gallery(world, |_| {
        let mut random = seed.borrow_mut();
        [63, 127, 63].map(|last| {
            let count = one_of(&mut random, &[0, 1, 3, 6]);
            (0..count).map(|_| if random.below(15) == 0 { one_of(&mut random, &[last + 1, last, 200, u32::MAX]) } else { random.below(last + 1) }).collect()
        })
    });
    if random.below(20) == 0 {
        world.put32(GALLERY, 0);
    }
}

/// A row, or a number that is not one.
fn row_id(random: &mut Random) -> u32 {
    if random.below(14) == 0 { one_of(random, &[0, 179, 180, 181, u32::MAX, u32::MAX - 1]) } else { random.below(180) }
}
/// The same for an upgrade.
fn upgrade_id(world: &mut World, random: &mut Random) -> u32 {
    let id = if random.below(10) == 0 { one_of(random, &[0, 1, 107, 108, 109, 110, u32::MAX, u32::MAX - 1]) } else { random.below(109) };
    if random.below(4) == 0 && id < 109 {
        world.put32(upgrade(id) + 0xC, 8);
    }
    if id > 108 {
        // Its category is part of something else, and leads anywhere.
        world.put32(upgrade(id) + 0xC, one_of(random, &[0, 1, 5, 8, 9, 11, u32::MAX]));
    }
    id
}

/// Arguments for a function, and a state that suits it. Returns the row or so that
/// it is about.
fn random_case(world: &mut World, random: &mut Random, function: Function) -> (PpuContext, u32) {
    use Function::*;
    const NONE: u32 = 999;
    let byte = one_of(random, &[0, 0, 1, 1, 2, 255, 0x100, 0x1FF]);
    let any = random.next_u64() as u32;
    let id = row_id(random);
    let mut hot = NONE;
    if random.below(5) < 2 {
        world.put32(LEVEL, 1);
    }
    let arguments = match function {
        SkillsLoadProgress => vec![byte],
        SkillsResetLevel => vec![if random.below(2) == 0 { random.below(5) } else { world.get32(row(random.below(180)) + 0x10) }],
        SkillsIsCharacterUpgrade => vec![upgrade_id(world, random)],
        SkillsUpgradeTier => vec![one_of(random, &[1, 2, 3, 4, 1, 2, 3, 4, 0, 5, u32::MAX, any])],
        SkillsSetTracked => vec![id, one_of(random, &[0, 1, 2, 256])],
        SkillsIsTracked | SkillsIsTrackedHere | SkillsGetProgress | SkillsGetTarget => vec![id],
        SkillsSyncRow => vec![random.below(180)],
        SkillsAwardCostume => vec![MANAGER, if random.below(6) == 0 { one_of(random, &[0, any, u32::MAX]) } else { 57 + random.below(30) }],
        SkillsSetState => {
            hot = random.below(180);
            if random.below(5) < 3 {
                world.put32(row(hot) + 8, random.below(2));
            }
            if random.below(2) == 0 {
                let next = world.get32(COMPLETED).wrapping_add(1);
                world.put32(THRESHOLD, next);
            }
            vec![MANAGER, hot, one_of(random, &[2, 2, 2, 2, 1, 0, 3, u32::MAX]), one_of(random, &[0, 1, 2, 3, 3, 4, 5, 6, 7, 0x10, 0x18, 0x12, 0x100, any])]
        }
        SkillsMessage => {
            hot = id;
            let message = match random.below(60) {
                0 => one_of(random, &[0x3E7, 0x3F3, 0, 1, u32::MAX, any]),
                1 => 0x3F1,
                _ => message(random),
            };
            let mut words = message_words(random, message, id);
            match message {
                0x3F0 => {
                    words[0] = upgrade_id(world, random);
                    if random.below(2) == 0 {
                        let flags = world.get8(upgrade(words[0]) + 0x18);
                        world.put8(upgrade(words[0]) + 0x18, flags & 0xFE);
                    }
                }
                0x3E8 | 0x3E9 => world.put32(row(id) + 8, one_of(random, &[0, 1, 1, 2, u32::MAX])),
                0x3EA..=0x3EE => {
                    world.put32(row(id), 1);
                    world.put32(row(id) + 8, one_of(random, &[0, 1, 1, 2]));
                    if random.below(3) != 0 {
                        world.put8(row(id) + 4, any as u8 | 1);
                    }
                }
                _ => {}
            }
            world.put_words(PAYLOADS, &words);
            vec![MANAGER, message, PAYLOADS]
        }
        SkillsUpdate => {
            for _ in 0..random.below(40) + 1 {
                hot = random.below(180);
                world.put32(row(hot), 1);
                world.put8(row(hot) + 4, random.next_u64() as u8 | 1);
                let timer = random.below(100_000) as f32 / 1000.0;
                let limit = [timer, timer + 1.0 / 60.0, timer + 1.0, timer - 1.0, 3e37][random.below(5) as usize];
                world.put32(row(hot) + 0x38, timer.to_bits());
                world.put32(row(hot) + 0x3C, limit.to_bits());
            }
            vec![MANAGER]
        }
        SkillsExport | SkillsLoadSave => vec![SAVED_RECORDS, SAVED_FLAGS],
        SkillsAwardGallery => {
            random_gallery(world, random);
            let level = if random.below(4) == 0 { one_of(random, &[0, 13, 14, i32::MAX as u32]) } else { random.below(14) };
            vec![level, one_of(random, &[0, 1, 2, 2, 3, u32::MAX])]
        }
        SkillsAwardVideos => {
            random_gallery(world, random);
            vec![]
        }
        SkillsFormatProgress => vec![random.below(180), TEXT],
        SkillsSendAddProgress => vec![id, any],
        SkillsSendResetProgress | SkillsSendStartTimer => vec![id, byte],
        SkillsSendSetState => vec![id, one_of(random, &[0, 1, 2, 2, 2]), one_of(random, &[0, 2, 3, 8, 0x18, 0x108, 0x100, any])],
        SkillsSendEndTimer | SkillsSendPauseTimer | SkillsSendResetTimer | SkillsSendCancelTimer => vec![id],
        SkillsSendSetUpgrade => vec![upgrade_id(world, random), byte],
        SkillsTrack => {
            hot = id;
            vec![MANAGER, id, random.below(3)]
        }
        SkillsUntrack => {
            hot = id;
            vec![MANAGER, id]
        }
        SkillsAwardUpgrade => vec![MANAGER, upgrade_id(world, random)],
        SkillsStoreProgress | SkillsSyncRecords | SkillsNextUnlock | SkillsCommit | SkillsRevert | SkillsResetAll | SkillsSendCancelAll => vec![],
        _ => unreachable!("{function:?} is not the manager's"),
    };
    let mut c = context(random, &arguments);
    if function == SkillsAwardUpgrade {
        // This copy compares the whole register with 0. The ones in use do not.
        c.gpr[4] = arguments[1] as i32 as u64;
    }
    if function == SkillsUpdate {
        c.fpr[1] = f32::from_bits(one_of(random, &[1.0f32 / 30.0, 1.0 / 60.0, 1.0 / 120.0, 0.1, 0.0, f32::NAN].map(f32::to_bits))).into();
    }
    (c, if hot < 180 { hot } else { random.below(180) })
}

/// Any state, any arguments, an engine that does anything. `counts` are the cases
/// for each function in an optimized build.
fn fuzz(seed: u64, counts: &[(Function, u32)]) {
    with_world(|world| {
        let mut random = Random(seed);
        let fixture = world.regions();
        for &(function, count) in counts {
            let count = if cfg!(debug_assertions) { count / 12 } else { count };
            let (mut calls, mut entered, mut cheated, mut changed) = (0, 0, 0, 0);
            for i in 0..count {
                // The next cases go on where the last one stopped.
                if i % 6 == 0 {
                    world.restore(&fixture);
                    random_state(world, &mut random);
                }
                let (c, hot) = random_case(world, &mut random, function);
                let (traced, regular, seed) = (random.below(4) != 0, random.below(8) == 0, random.next_u64());
                let script = || if regular { Play { hot, ..Play::new(SILENT) } } else { Play::random(seed, hot) };
                let before = world.get32(STATE + 0x4A28);
                let outcome = try_compare(world, function, &c, traced, &script, None)
                    .unwrap_or_else(|e| panic!("{function:?} {i}, r3 to r6 {:x?}, traced {traced}, regular {regular}: {e}", &c.gpr[3..7]));
                calls += outcome.calls.len();
                entered += outcome.entered;
                cheated += outcome.cheated;
                changed += u32::from(world.get32(STATE + 0x4A28) != before);
            }
            println!("{function:?}: {count} cases, {calls} calls, manager called again {entered} times, cheats {cheated}, completed changed {changed}");
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_records_and_queries() {
    use Function::*;
    fuzz(0x308F_4EA8, &[
        (SkillsLoadProgress, 4000), (SkillsStoreProgress, 2000), (SkillsSyncRecords, 3000), (SkillsSetTracked, 6000), (SkillsResetLevel, 6000),
        (SkillsIsTracked, 6000), (SkillsIsTrackedHere, 8000), (SkillsIsCharacterUpgrade, 8000), (SkillsUpgradeTier, 10_000),
        (SkillsSyncRow, 3000), (SkillsGetProgress, 4000), (SkillsGetTarget, 4000), (SkillsAwardCostume, 6000), (SkillsNextUnlock, 6000),
    ]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_state_changes() {
    fuzz(0x308F_73D0, &[(Function::SkillsSetState, 40_000)]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_messages() {
    fuzz(0x308F_88A4, &[(Function::SkillsMessage, 60_000)]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_whole_game() {
    use Function::*;
    fuzz(0x308F_7E1C, &[
        (SkillsUpdate, 5000), (SkillsCommit, 1500), (SkillsRevert, 1500), (SkillsExport, 1500), (SkillsLoadSave, 2500), (SkillsResetAll, 2500),
        (SkillsAwardGallery, 15_000), (SkillsAwardVideos, 5000),
    ]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_senders_and_parts() {
    use Function::*;
    fuzz(0x308F_5174, &[
        (SkillsFormatProgress, 15_000), (SkillsSendCancelAll, 500), (SkillsSendAddProgress, 3000), (SkillsSendResetProgress, 3000), (SkillsSendSetState, 5000),
        (SkillsSendEndTimer, 2000), (SkillsSendPauseTimer, 2000), (SkillsSendResetTimer, 2000), (SkillsSendCancelTimer, 2000), (SkillsSendStartTimer, 3000),
        (SkillsSendSetUpgrade, 5000), (SkillsTrack, 8000), (SkillsUntrack, 4000), (SkillsAwardUpgrade, 12_000),
    ]);
}

// ==== playing =================================================================

/// The port's cheats, in the order of its menu.
const ESSENCE_CHEAT: u32 = 1;
const COSTUMES_CHEAT: u32 = 2;
const UPGRADES_CHEAT: u32 = 4;
const EVERYTHING: u32 = 8;

/// The upgrades that come with costumes, and the bits of those: not one of 4, 9,
/// 14 and 17, which came as downloads.
const COSTUME_UPGRADES: [u32; 12] = [59, 61, 64, 67, 69, 72, 74, 75, 78, 81, 83, 85];
const WEB_COSTUMES: [u8; 3] = [0xAE, 0x39, 0x0D];

/// A game that is played by both versions, step by step, with an engine that
/// answers as the game's does, and delivers the manager's messages.
struct Game<'a> {
    world: &'a mut World,
    random: Random,
    steps: u32,
    calls: usize,
    entered: u32,
}

impl Game<'_> {
    /// A believable new game: 120 counters and 60 timed rows.
    fn new(world: &mut World, seed: u64) -> (Game<'_>, u32) {
        let mut random = Random(seed);
        world.base();
        random_state(world, &mut random);
        world.put32(0, 0);
        for (address, value) in [
            (SKILLS, 0x5001), (LEVEL, random.below(14) + 1), (WIDGET_COUNT, 40), (BITS, 0), (WEB, 0x1001), (SAVE_MANAGER, 0x1002), (HERO, 0x4001),
            (HEALTH, 0x4002), (OWNER_9_10, 0x4004), (OWNER_7, 0x4003), (ESSENCE, 0), (ESSENCE_CHECKPOINT, 0), (ESSENCE_START, 0),
            (COMPLETED, 0), (LAST_KIND, 0), (NEXT_ORDER, 0), (MANAGER + 0x50, 0x3001), (AUTOSAVE, 1 << 24),
        ] {
            world.put32(address, value);
        }
        world.put(LIST_C, &[0; 0x58]);
        let mut totals = [0; 11];
        for id in 0..109 {
            let web = COSTUME_UPGRADES.contains(&id);
            let category = if web { 8 } else { one_of(&mut random, &[0, 1, 2, 3, 4, 5, 6, 7, 9, 10]) };
            let (cost, required) = if id == 0 { (0, 0) } else if web { (1, 200) } else { (one_of(&mut random, &[500, 1000, 4000]), one_of(&mut random, &[10, 20, 40, 60, 90, 120, 180])) };
            world.apply(&an_upgrade(id, category, cost, required, 0));
            totals[category as usize] += u32::from(id != 0);
        }
        for (category, total) in (0..).zip(totals) {
            world.put_words(CATEGORIES + 8 * category, &[0, total]);
        }
        let mut rewards = 0;
        for id in 0..180 {
            let timed = id % 3 == 2;
            let reward = one_of(&mut random, &[0, 100, 250, 500]);
            rewards += reward;
            world.put32(row(id), timed.into());
            world.put8(row(id) + 4, 8);
            let target = if timed { u32::MAX } else { random.below(50) + 1 };
            let limit = [30f32, 60.0, 90.0][random.below(3) as usize];
            for (offset, value) in [(8, 0), (0x10, random.below(14) + 1), (0x28, reward), (0x2C, random.below(3)), (0x30, target), (0x34, 0), (0x38, 0), (0x3C, limit.to_bits())] {
                world.put32(row(id) + offset, value);
            }
        }
        random_gallery(world, &mut random);
        world.put32(GALLERY, GALLERY + 0x100);
        let mut game = Game { world, random, steps: 0, calls: 0, entered: 0 };
        game.step(Function::SkillsNextUnlock, &[]);
        for id in 0..180 {
            game.step(Function::SkillsSyncRow, &[id]);
        }
        (game, rewards)
    }

    fn play(&mut self, function: Function, arguments: &[u32], seconds: f32, cheat: Option<(u32, u32)>) -> Outcome {
        let mut c = context(&mut self.random, arguments);
        c.fpr[1] = seconds.into();
        let replies = Replies { track: [2, 1], ..SILENT };
        let script = || Play { delivers: true, cheat, ..Play::new(replies) };
        let outcome = try_compare(self.world, function, &c, self.steps % 4 == 0, &script, None).unwrap_or_else(|e| panic!("step {}, {function:?}, {arguments:x?}: {e}", self.steps));
        self.steps += 1;
        self.calls += outcome.calls.len();
        self.entered += outcome.entered;
        outcome
    }
    fn step(&mut self, function: Function, arguments: &[u32]) {
        self.play(function, arguments, 0.0, None);
    }
    fn message(&mut self, id: u32, words: [u32; 3], cheat: Option<(u32, u32)>) -> Outcome {
        self.world.put_words(PAYLOADS, &words);
        self.play(Function::SkillsMessage, &[MANAGER, id, PAYLOADS], 0.0, cheat)
    }
    fn send(&mut self, id: u32, words: [u32; 3]) {
        self.message(id, words, None);
    }
    fn cheat(&mut self, which: u32) -> Outcome {
        self.play(Function::Cheats, &[0, which, ENGINE], 0.0, None)
    }

    /// The same number from every row.
    fn rows(&self, offset: u32) -> Vec<u32> {
        (0..180).map(|id| self.world.get32(row(id) + offset)).collect()
    }
    fn is_timed(&self, id: u32) -> bool {
        self.world.get32(row(id)) == 1
    }
    /// What goes into a save file of each row.
    fn saved(&self) -> Vec<[u32; 4]> {
        (0..180).map(|id| [8, 0x34, 0x38, 4].map(|offset| if offset == 4 { u32::from(self.world.get8(row(id) + 4) >> 4 & 1) } else { self.world.get32(row(id) + offset) })).collect()
    }
    fn essences(&self) -> [u32; 3] {
        ESSENCES.map(|address| self.world.get32(address))
    }
    /// A few rows, each once.
    fn some_rows(&mut self, count: usize) -> Vec<u32> {
        let mut ids: Vec<u32> = (0..180).collect();
        for i in 0..count {
            ids.swap(i, i + self.random.below(180 - i as u32) as usize);
        }
        ids.truncate(count);
        ids
    }

    /// Everything is complete, and every reward was paid once.
    fn is_complete(&self, rewards: u32) {
        assert!(self.rows(8).iter().all(|&state| state == 2));
        for id in 0..180 {
            for records in [STATE, CHECKPOINT] {
                let at = record(records, id);
                assert_eq!([self.world.get(at, 2), self.world.get(at + 2, 2)], [2, 0], "record {id}");
                // The one completed around the cheat gets its records afterwards, the same.
                assert_eq!(self.world.get32(at + 4), self.world.get32(row(id) + 0x34), "record {id}");
            }
            let orders: Vec<_> = (0..180).map(|id| self.world.get8(row(id) + 0x24)).collect();
            assert!((0..180).all(|order| orders.contains(&order)), "the order of completion");
        }
        assert_eq!(self.world.get32(COMPLETED), 180);
        assert_eq!(self.essences(), [rewards; 3]);
    }
}

fn is_send(call: &Call, message: u32) -> bool {
    call.name.starts_with("Send") && call.arguments[2] == message
}

/// "Complete Web of Destiny & Unlock All Extras", twice: on a new game, and on one
/// that was played before.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn the_cheat_for_everything_twice() {
    with_world(|world| {
        let (mut steps, mut calls, mut entered) = (0, 0, 0);
        for seed in 0..if cfg!(debug_assertions) { 2 } else { 12 } {
            let (mut game, rewards) = Game::new(world, seed);
            if seed % 2 == 1 {
                for id in game.some_rows(40) {
                    if game.is_timed(id) {
                        game.send(0x3EA, [id, 1 << 24, 0]);
                        game.play(Function::SkillsUpdate, &[MANAGER], 1.0 / 30.0, None);
                        if game.random.below(2) == 0 {
                            game.send(0x3EE, [id, 0, 0]);
                        }
                    } else {
                        let half = game.world.get32(row(id) + 0x30) / 2;
                        game.send(0x3E8, [id, half, 0]);
                        if game.random.below(2) == 0 {
                            game.send(0x3E8, [id, 99, 0]);
                        }
                    }
                }
            }
            let left = game.rows(8).iter().filter(|&&state| state != 2).count();
            let progress: Vec<_> = game.rows(0x34);
            let first = game.cheat(EVERYTHING);
            assert_eq!(first.calls.iter().filter(|c| is_send(c, 0x3EF)).count(), left);
            assert_eq!(first.calls.iter().filter(|c| c.name == "ShowBanner").count(), 0, "the cheat is quiet");
            assert_eq!(first.calls.iter().filter(|c| is_send(c, SAVE)).count(), left);
            game.is_complete(rewards);
            for id in 0..180 {
                let expected = if game.is_timed(id) { progress[id as usize] } else { game.world.get32(row(id) + 0x30) };
                assert_eq!(game.world.get32(row(id) + 0x34), expected, "a timed row's target is no progress: {id}");
                // Only what was completed by playing had a banner.
                let never = if seed % 2 == 0 { 0x14 } else { 0x10 };
                assert_eq!(game.world.get8(row(id) + 4) & never, 0, "row {id} is still tracked, or had a banner");
            }
            assert!((1..109).all(|id| game.world.get8(upgrade(id) + 0x18) & 1 == 1));
            for category in 0..11 {
                let at = CATEGORIES + 8 * category;
                assert_eq!(game.world.get32(at), game.world.get32(at + 4), "category {category}");
            }
            assert_eq!([0, 1, 2].map(|i| game.world.get8(COSTUMES + i)), WEB_COSTUMES);
            assert_eq!([0, 1, 2].map(|i| game.world.get8(VIDEOS + i)), [0xFF, 0xFF, 7]);
            // Rows are completed before upgrades are owned: the last one that was found.
            assert_eq!(game.world.get32(THRESHOLD), 200);

            let before = game.world.regions();
            let second = game.cheat(EVERYTHING);
            assert_eq!(second.calls.iter().filter(|c| is_send(c, 0x3EF)).count(), 0);
            // It sends the upgrades again, which the manager has: only the tables of
            // the world outside of the stack are compared, and none of them changed.
            assert!(before == game.world.regions(), "the second time changes nothing");
            // And neither does playing on.
            for id in game.some_rows(10) {
                game.send(0x3E8, [id, 5, 0]);
                game.send(0x3EF, [id, 2, 3 << 24]);
            }
            game.is_complete(rewards);
            (steps, calls, entered) = (steps + game.steps, calls + game.calls, entered + game.entered);
        }
        println!("everything: {steps} steps, {calls} calls, {entered} of them to the manager");
    });
}

/// The cheat runs inside whatever message comes first: also in the middle of a
/// completion, at any of the messages that one sends.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn the_cheat_in_the_middle_of_a_completion() {
    with_world(|world| {
        let mut calls = 0;
        for seed in 0..if cfg!(debug_assertions) { 1 } else { 8 } {
            for inside in [REVEAL, 0x3EB, SAVE, 0x3EC, 0x3ED] {
                let (mut game, rewards) = Game::new(world, seed);
                // The first completion reaches a threshold, on the first level.
                game.world.apply(&[Poke(LEVEL, 4, 1), Poke(THRESHOLD, 4, 1)]);
                let id = 3 * game.random.below(60);
                let outcome = game.message(0x3E8, [id, 99, 0], Some((inside, EVERYTHING)));
                assert_eq!(outcome.cheated, 1, "{inside:#x} is never sent");
                game.is_complete(rewards);
                let before = game.world.regions();
                game.cheat(EVERYTHING);
                assert!(before == game.world.regions(), "{inside:#x}: the second time changes nothing");
                calls += game.calls;
            }
        }
        println!("everything, in the middle: {calls} calls");
    });
}

/// The other cheats, alone, twice, and one that has to wait.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn the_other_cheats() {
    with_world(|world| {
        let (mut game, _) = Game::new(world, 77);
        game.world.put_words(ESSENCE, &[0xFFFF_FFFF - 1000]);
        game.cheat(ESSENCE_CHEAT);
        assert_eq!(game.essences(), [3999, 0, 0], "the live one only, and it starts again");

        for _ in 0..2 {
            game.cheat(COSTUMES_CHEAT);
            assert_eq!([0, 1, 2].map(|i| game.world.get8(COSTUMES + i)), WEB_COSTUMES);
        }
        let states = game.rows(8);
        let first = game.cheat(UPGRADES_CHEAT);
        assert_eq!(first.calls.iter().filter(|c| is_send(c, 0x3F0)).count(), 108);
        assert_eq!(first.calls.iter().filter(|c| c.name == "CheckUpgradeTrophies").count(), 108);
        assert_eq!(first.entered, 108);
        assert!((1..109).all(|id| game.world.get8(upgrade(id) + 0x18) & 1 == 1));
        assert_eq!((game.world.get8(upgrade(0) + 0x18), game.rows(8) == states), (0, true));
        let before = game.world.regions();
        let second = game.cheat(UPGRADES_CHEAT);
        assert_eq!(second.calls.iter().filter(|c| c.name == "CheckUpgradeTrophies").count(), 0);
        assert!(before == game.world.regions());

        // Without a manager, or before it is set up, everything has to wait.
        for poke in [Poke(SKILLS, 4, 0), Poke(SKILLS, 4, u32::MAX), Poke(COUNT, 4, 0)] {
            game.world.apply(&[poke]);
            let outcome = game.cheat(EVERYTHING);
            assert!(outcome.calls.is_empty(), "{poke:?}");
            game.world.restore(&before);
        }
        println!("other cheats: {} steps, {} calls", game.steps, game.calls);
    });
}

/// Playing, a checkpoint, dying, saving and loading.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn an_honest_game() {
    with_world(|world| {
        let (mut steps, mut calls) = (0, 0);
        for seed in 0..if cfg!(debug_assertions) { 2 } else { 20 } {
            let (mut game, _) = Game::new(world, 1000 + seed);
            for id in game.some_rows(60) {
                if game.is_timed(id) {
                    game.step(Function::SkillsSendStartTimer, &[id, 1]);
                    for _ in 0..3 {
                        game.play(Function::SkillsUpdate, &[MANAGER], 0.1, None);
                    }
                    let end = [Function::SkillsSendEndTimer, Function::SkillsSendPauseTimer, Function::SkillsSendCancelTimer, Function::SkillsSendCancelAll];
                    let end = end[game.random.below(4) as usize];
                    game.step(end, &[id]);
                } else {
                    let target = game.world.get32(row(id) + 0x30);
                    game.step(Function::SkillsSendAddProgress, &[id, target / 2]);
                    game.step(Function::SkillsSendAddProgress, &[id, target]);
                    assert_eq!([8, 0x34].map(|offset| game.world.get32(row(id) + offset)), [2, target]);
                    // Again: nothing but the mark that it was about this row.
                    let before = game.world.regions();
                    game.step(Function::SkillsSendAddProgress, &[id, 5]);
                    game.step(Function::SkillsSendSetState, &[id, 2, 3]);
                    assert!(before == game.world.regions(), "row {id} was complete");
                }
            }
            game.step(Function::SkillsCommit, &[]);
            let (kept, essence) = (game.saved(), game.essences());
            let late = game.some_rows(60);
            for &id in &late {
                game.step(Function::SkillsSendAddProgress, &[id, 1]);
            }
            let (played, paid) = (game.saved(), game.essences());
            game.step(Function::SkillsRevert, &[]);
            let now = game.saved();
            for id in 0..180 {
                let i = id as usize;
                let survives = late.contains(&id) && kept[i][0] != 2 && (game.world.get32(row(id) + 0x2C) == 0 || played[i][0] == 2);
                assert_eq!(now[i][..2], if survives { played[i] } else { kept[i] }[..2], "row {id} after dying");
            }
            assert!(paid == game.essences() && paid[0] >= essence[0], "what was paid stays");

            game.step(Function::SkillsExport, &[SAVED_RECORDS, SAVED_FLAGS]);
            let saved = game.saved();
            let complete = saved.iter().filter(|row| row[0] == 2).count() as u32;
            assert_eq!(game.world.get32(COMPLETED), complete);
            // The game never loads without a reset. The count would be twice.
            game.step(Function::SkillsLoadSave, &[SAVED_RECORDS, SAVED_FLAGS]);
            assert_eq!(game.world.get32(COMPLETED), 2 * complete);
            game.step(Function::SkillsResetAll, &[]);
            assert_eq!((game.world.get32(COMPLETED), game.rows(8)), (0, vec![0; 180]));
            game.step(Function::SkillsLoadSave, &[SAVED_RECORDS, SAVED_FLAGS]);
            assert_eq!((game.world.get32(COMPLETED), game.saved()), (complete, saved));
            (steps, calls) = (steps + game.steps, calls + game.calls);
        }
        println!("honest games: {steps} steps, {calls} calls");
    });
}

/// Costumes that came as downloads: a new save has their bits, nothing here sets
/// or clears them, and the menu leaves them out without the download.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn downloaded_costumes_stay_owned_and_hidden() {
    const DOWNLOADED: [u32; 4] = [4, 9, 14, 17];
    with_world(|world| {
        // A list with one costume, as the menu finds it.
        let list = SAVED_RECORDS;
        world.put16(list + 4, 8);
        world.put32(list + 12, 0x20);
        let hidden = |world: &mut World, costume: u32, download: u8| {
            world.put8(DLC, download);
            world.put32(list + 12 + 0x18, costume);
            let mut c = context(&mut Random(costume.into()), &[]);
            (c.gpr[7], c.gpr[25], c.gpr[30]) = (list.into(), 0, 0x30A5_1750);
            let result = try_compare(world, Function::CostumeFilter, &c, true, &|| Play::new(SILENT), None).unwrap();
            result.c.gpr[3] == 1
        };
        for costume in 0..130 {
            for download in [0, 1, 255] {
                let left_out = download == 0 && 0x2_4210u64 >> (costume % 64) & 1 != 0;
                assert_eq!(hidden(world, costume, download), left_out, "{costume}, {download}");
            }
        }
        assert_eq!((0..20).filter(|&costume| hidden(world, costume, 0)).collect::<Vec<_>>(), DOWNLOADED);

        let owned = |world: &World, costume: u32| world.get8(COSTUMES + costume / 8) >> (costume % 8) & 1 != 0;
        for new_save in [true, false] {
            let (game, _) = Game::new(world, 4);
            let mut game = game;
            for costume in DOWNLOADED {
                let at = COSTUMES + costume / 8;
                let bits = game.world.get8(at) | u8::from(new_save) << (costume % 8);
                game.world.put8(at, bits);
            }
            game.cheat(COSTUMES_CHEAT);
            game.cheat(EVERYTHING);
            game.step(Function::SkillsExport, &[SAVED_RECORDS, SAVED_FLAGS]);
            game.step(Function::SkillsResetAll, &[]);
            game.step(Function::SkillsLoadSave, &[SAVED_RECORDS, SAVED_FLAGS]);
            for costume in DOWNLOADED {
                assert_eq!(owned(game.world, costume), new_save, "costume {costume}");
            }
            // Costumes 0, 6, 10 and 15 come from elsewhere.
            let shown = |world: &mut World, download| (0..20).filter(|&costume| owned(world, costume) && !hidden(world, costume, download)).collect::<Vec<_>>();
            let from_the_web = [1, 2, 3, 5, 7, 8, 11, 12, 13, 16, 18, 19];
            world.put16(list + 4, 8);
            world.put32(list + 12, 0x20);
            assert_eq!(shown(world, 0), from_the_web);
            assert_eq!(shown(world, 1).len(), from_the_web.len() + if new_save { 4 } else { 0 });
        }
    });
}

// ==== the tests' own test =====================================================

/// A manager that is wrong in any one way fails the comparison. (That one with a
/// bug in its source does is tried out of the repository: every one of those is a
/// build.)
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
        ("message", "call", &|_, _, calls, _| calls[2].arguments[2] ^= 1),
        ("place of a payload", "call", &|_, _, calls, _| calls[1].arguments[3] ^= 4),
        ("payload", "call", &|_, _, calls, _| calls[2].payload[3] ^= 1),
        ("last byte of a payload", "call", &|_, _, calls, _| *calls[1].payload.last_mut().unwrap() ^= 1),
        ("banner", "call", &|_, _, calls, _| calls[0].payload[7] ^= 1),
        ("state at a call", "call", &|_, _, calls, _| calls[3].memory ^= 1),
        ("stack pointer at a call", "call", &|_, _, calls, _| calls[0].stack ^= 16),
        ("r2 at a call", "call", &|_, _, calls, _| calls[1].toc ^= 1),
        ("function that somebody replaced", "call", &|_, _, calls, _| calls[1].other ^= true),
        ("state", "memory", &|_, w, _, _| flip(w, row(7) + 11)),
        ("flags", "memory", &|_, w, _, _| flip(w, row(7) + 4)),
        ("order", "memory", &|_, w, _, _| flip(w, row(7) + 0x24)),
        ("next order", "memory", &|_, w, _, _| flip(w, NEXT_ORDER)),
        ("number of completed rows", "memory", &|_, w, _, _| flip(w, COMPLETED + 3)),
        ("record A", "memory", &|_, w, _, _| flip(w, record(STATE, 7) + 1)),
        ("record B", "memory", &|_, w, _, _| flip(w, record(CHECKPOINT, 7) + 1)),
        ("essence", "memory", &|_, w, _, _| flip(w, ESSENCE + 3)),
        ("essence at the checkpoint", "memory", &|_, w, _, _| flip(w, ESSENCE_CHECKPOINT + 3)),
        ("essence at the start", "memory", &|_, w, _, _| flip(w, ESSENCE_START + 3)),
        ("other row", "memory", &|_, w, _, _| flip(w, row(8) + 4)),
        ("costume", "memory", &|_, w, _, _| flip(w, COSTUMES + 2)),
        ("store elsewhere", "stores", &|_, _, _, stores| stores.push(0x3000_0000)),
        ("store of what was there", "stores", &|_, _, _, stores| stores.push(row(8))),
        ("answer", "registers", &|c, _, _, _| c.gpr[3] ^= 1),
        ("high half of the answer", "registers", &|c, _, _, _| c.gpr[3] ^= 1 << 40),
        ("r14", "registers", &|c, _, _, _| c.gpr[14] ^= 1),
        ("LR", "registers", &|c, _, _, _| c.lr ^= 4),
    ];
    with_world(|world| {
        let mut caught = 0;
        for words in [[7, 2, 3 << 24], [7, 2, 7 << 24]] {
            for (name, part, fault) in faults {
                for harm in [None, Some(fault)] {
                    world.base();
                    world.put_words(PAYLOADS, &words);
                    let c = context(&mut Random(9), &[MANAGER, 0x3EF, PAYLOADS]);
                    match (harm, try_compare(world, Function::SkillsMessage, &c, true, &|| Play::new(SILENT), harm)) {
                        (None, Ok(outcome)) => assert_eq!(calls(&outcome.calls), "banner · reveal → web · 3EB {100} → w26 · trophyC · autosave · base"),
                        (Some(_), Err(error)) => {
                            assert!(error.contains(part), "a wrong {name}: {error}");
                            caught += 1;
                        }
                        (None, Err(error)) => panic!("unharmed: {error}"),
                        (Some(_), Ok(_)) => panic!("a wrong {name} passed"),
                    }
                }
            }
        }
        println!("faults in the challenges: {caught} caught");
        assert_eq!(caught, 2 * faults.len());
    });
}
