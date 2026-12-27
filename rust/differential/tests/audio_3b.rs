//! The 10 functions that start, run and end the audio: Rust against the recompiled
//! originals (step 3B of `docs/wave3_audio.md`).
//!
//! All they do is change state that others share and call others in a certain
//! order. So the test is everything they call: MultiStream, the system's modules
//! and system calls. It notes each call with its arguments, r1, r2, what the
//! arguments point at, and all shared memory as it is at that moment.
//! Then it answers, and changes that memory as threads and callees do. The notes
//! have to be the same, and so do results, registers, memory, and the addresses
//! stored to.
//!
//! The cases of the document (L, M, D, R) are played one by one below, and at the
//! end all ten run together with the Rust backend behind them.
#![cfg_attr(not(have_eboot_image), allow(dead_code, unused_imports))]

use differential::harness::{Function, Machine, SYSTEM_CALL, Setting, call_with_engine};
use differential::{PpuContext, Random, Returns, difference_after_call};
use shattered_core::audio_backend::{AudioOutput, BLOCK, Pumped};
use shattered_core::guest::GuestMemory;
use std::cell::{Cell, RefCell};
use std::ops::Range;

// ==== memory ==================================================================

const TOC: u32 = 0x006A_2EB8;
const MANAGER: u32 = 0x0075_D260;
const PORT: u32 = 0x788;
const ROUNDS: u32 = 0x78C;
const THREAD: u32 = 0x790;
const STOP: u32 = 0x798;
const RUNNING: u32 = 0x799;
const THREAD_ID: u32 = 0x7E0;
const MIXER_MEMORY: u32 = 0x7E8;

const STATE: u32 = 0x0078_E8E8;
const CURSOR: u32 = STATE + 0x10;
const PAUSED: u32 = STATE + 0x14;
const PROFILED: u32 = STATE + 0x18;
const UPDATING: u32 = STATE + 0x1C;
const CALLING_BACK: u32 = STATE + 0x20;
const LIST: u32 = STATE + 0x24;
const READY: u32 = STATE + 0x30;
const HAS_EFFECTS: u32 = STATE + 0x3C;
const PARITY: u32 = STATE + 0x44;
const SECOND_HALF: u32 = STATE + 0x48;
const BUFFER: u32 = STATE + 0x4C;
const STARTED: u32 = STATE + 0x50;
const CAPTURES: u32 = 0x0078_F180;
const BLOCKS: u32 = 0x006B_DC14;
const RECORDS: u32 = 0x0083_3BA0;
const TO_MEMORY: u32 = 0x0083_3F90;
const READ_INDEX: u32 = 0x0083_3F94;
const CHANNELS: u32 = 0x0083_3F98;
const RING: u32 = 0x0083_3F9C;
const PACKET: u32 = 0x0083_3FAC;
const SMALL_PACKETS: u32 = 0x0083_3FB0;
const FLAGS: u32 = 0x0083_3FB4;
const GUARDS: [u32; 2] = [0x0083_4288, 0x0083_42EC];
const COMMANDS: u32 = 0x0083_42F0;
const GUARD_COUNTER: u32 = 0x0083_42F8;
const UNDER_SPURS: u32 = 0x0083_4304;
const COMMAND_LIST: u32 = 0x0083_5E20;
const BUSY_FLAGS: u32 = 0x0083_9E20;

/// Everything shared, but for what a case makes.
const SHARED: [Range<u32>; 12] = [
    0x006A_0538..0x006A_0540, 0x006A_0888..0x006A_0890, 0x006B_DC10..0x006B_DC20, MANAGER..MANAGER + 0x7F0,
    0x0078_D108..0x0078_D110, STATE..STATE + 0x58, CAPTURES..CAPTURES + 8, RECORDS..RECORDS + 8,
    0x0083_3F90..0x0083_4400, 0x0083_5D00..0x0083_5F20, BUSY_FLAGS..BUSY_FLAGS + 8, 0x0087_7400..0x0087_7410,
];
const HEAP: u32 = 0x0100_0000;
const STACK: Range<u32> = 0x0102_0000..0x0102_1000;
const FRAME: u32 = STACK.end - 0x200; // r1
const MEMORY_END: u32 = 0x0102_2000;
const CANARY: u64 = 0x5AA5_5AA5_5AA5_5AA5;

struct World {
    memory: Vec<u64>,
    top: u32,
    r: Random,
    compares: u64,
    /// How many calls there were, and to how many different functions.
    calls: u64,
    called: std::collections::BTreeSet<u64>,
}

/// One call: what was called; r1, r2 and the arguments; and the memory then.
type Call = (u64, Vec<u64>, Vec<u8>);
/// What a function returns and does. It is told how many calls there were before.
type Play<'a> = &'a dyn Fn(&mut Machine, u32, usize) -> u64;

impl World {
    fn new(seed: u64) -> Self {
        let Some(eboot) = option_env!("EBOOT_IMAGE") else { panic!("the tests are ignored without the image") };
        let eboot = std::fs::read(eboot).unwrap();
        let mut w = Self {
            memory: vec![0; MEMORY_END as usize / 8], top: HEAP, r: Random(seed), compares: 0, calls: 0, called: Default::default(),
        };
        w.put(0x0001_0000, &eboot[..0x66_9B68]);
        w.put(0x0068_0000, &eboot[0x67_0000..0x67_0000 + 0x3_EA20]);
        (0..0x200).for_each(|i| w.memory[i] = w.r.next_u64()); // nobody is there
        w.p32(0, CALLBACKS + 0x100); // but for what a null pointer calls
        w.reset();
        w
    }
    /// Garbage in all that is shared, and nothing made yet.
    fn reset(&mut self) {
        self.memory[HEAP as usize / 8..self.top as usize / 8].fill(0);
        self.top = HEAP;
        for i in SHARED.into_iter().flat_map(|r| r.start / 8..r.end / 8) {
            self.memory[i as usize] = self.r.next_u64();
        }
    }
    fn put(&mut self, address: u32, bytes: &[u8]) {
        for (at, &byte) in (address as usize..).zip(bytes) {
            let mut word = self.memory[at / 8].to_ne_bytes();
            word[at % 8] = byte;
            self.memory[at / 8] = u64::from_ne_bytes(word);
        }
    }
    fn p8(&mut self, address: u32, value: u8) {
        self.put(address, &[value]);
    }
    fn p32(&mut self, address: u32, value: u32) {
        self.put(address, &value.to_be_bytes());
    }
    fn p64(&mut self, address: u32, value: u64) {
        self.put(address, &value.to_be_bytes());
    }
    fn get<const N: usize>(&self, address: u32) -> [u8; N] {
        std::array::from_fn(|i| self.memory[(address as usize + i) / 8].to_ne_bytes()[(address as usize + i) % 8])
    }
    fn g8(&self, address: u32) -> u8 {
        self.get::<1>(address)[0]
    }
    fn g32(&self, address: u32) -> u32 {
        u32::from_be_bytes(self.get(address))
    }
    /// Room for an object, full of garbage.
    fn new_(&mut self, bytes: u32) -> u32 {
        let at = self.top;
        self.top += ((bytes + 15) & !15) + 16;
        assert!(self.top < STACK.start, "too much");
        (at / 8..self.top / 8).for_each(|i| self.memory[i as usize] = self.r.next_u64());
        at
    }
    fn ranges(&self) -> Vec<Range<usize>> {
        SHARED.into_iter().chain(std::iter::once(HEAP..self.top)).map(|r| r.start as usize / 8..r.end as usize / 8).collect()
    }
    fn save(&self) -> Vec<u64> {
        self.ranges().into_iter().flat_map(|r| &self.memory[r]).copied().collect()
    }
    fn restore(&mut self, saved: &[u64]) {
        let mut at = 0;
        for range in self.ranges() {
            let words = range.len();
            self.memory[range].copy_from_slice(&saved[at..at + words]);
            at += words;
        }
    }

    // Numbers.
    fn word(&mut self) -> u32 {
        self.r.next_u64() as u32
    }
    fn below(&mut self, limit: u32) -> u32 {
        self.r.below(limit)
    }
    fn one_in(&mut self, n: u32) -> bool {
        self.r.below(n) == 0
    }
    fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        pick(&mut self.r, values)
    }
}
fn pick<T: Copy>(random: &mut Random, values: &[T]) -> T {
    values[random.below(values.len() as u32) as usize]
}

// ==== calls ===================================================================

/// What a call is told: registers from r3 on, others, how many numbers, and what is
/// in the caller's frame (register, bytes). The rest is scratch.
type Arguments = (usize, &'static [usize], usize, &'static [(usize, u32)]);
fn arguments(target: u32, c: &PpuContext) -> Arguments {
    match target {
        0x004F_AA1C | 0x004F_BF40 | 0x004F_C28C | 0x004F_D6F8 | 0x004F_DA6C | 0x0050_D360 | 0x0051_D6C8 | 0x005A_CFD8 | 0x005A_D078 => (0, &[], 0, &[]),
        0x0006_F150 | 0x0009_0194 | 0x0009_2860 | 0x002B_7B18 | 0x002B_7B40 | 0x004B_C040 | 0x004F_B3B4 | 0x004F_B4C0 | 0x0051_D2A4
        | 0x005A_CFF8 | 0x005A_D018 | 0x005A_D058 => (1, &[], 0, &[]),
        0x004D_5F10 | 0x0051_C9A8 | 0x0051_DD0C | 0x0051_DFE4 | 0x005A_D038 | 0x005A_D738 => (2, &[], 0, &[]),
        0x004B_A4AC | 0x004D_5640 | 0x004D_ECCC | 0x0050_04A0 | 0x0050_0960 | 0x0050_8794 | 0x0050_8A14 | 0x005A_D5F8 => (3, &[], 0, &[]),
        0x0050_142C => (3, &[], 0, &[(5, 0x100)]),
        0x004F_BA78 => (2, &[], 0, &[(3, 0x1C), (4, 0x20)]),
        0x005A_D098 => (2, &[], 0, &[(3, 0x1C)]),
        0x004F_BC60 => (1, &[], 0, &[(3, 0x10)]),
        0x004F_E2B8 => (4, &[], 0, &[(4, 0x10), (6, 8)]),
        0x0050_1040 => (4, &[], 0, &[(6, 0x20)]),
        0x0050_2310 => (4, &[], 2, &[]),
        0x002B_4C80 => (6, &[], 0, &[]),
        0x005A_D7B8 => (7, &[], 0, &[]),
        0x0051_CC04 => (2, &[9, 10], 4, &[]),
        SYSTEM_CALL => match c.gpr[11] {
            0x2C => (2, &[11], 0, &[(4, 8)]),
            0x82 => (3, &[11], 0, &[]),
            0x8D => (1, &[11], 0, &[]),
            0xBE => (2, &[11], 0, &[]),
            other => panic!("system call {other:#x}"),
        },
        CALLBACKS.. => (5, &[], 0, &[]),
        other => panic!("{other:#010x} is not known"),
    }
}
/// The game's callbacks are from here on.
const CALLBACKS: u32 = 0x3000_0000;
fn is_import(target: u32) -> bool {
    (0x005A_CFD8..=0x005A_D7B8).contains(&target)
}
/// Its number, for the lists below.
fn id(target: u32, c: &PpuContext) -> u64 {
    if target == SYSTEM_CALL { c.gpr[11] } else { target.into() }
}

impl World {
    /// Runs one version. Returns its calls, and the bytes it stored to if `traced`.
    fn run(&mut self, function: Function, c: &mut PpuContext, rust: bool, traced: bool, narrow: bool, play: Play) -> (Vec<Call>, Vec<u32>) {
        let (calls, seed, ranges) = (RefCell::new(Vec::<Call>::new()), self.compares, self.ranges());
        let engine = |m: &mut Machine, target: u32| {
            let (count, others, numbers, frame) = arguments(target, m.c);
            let mut seen = vec![m.c.gpr[1], m.c.gpr[2]];
            // What comes from a register with garbage in its upper half can have it too.
            // These four are pointers, the first as the allocator returned it.
            let argument = |i: usize| if narrow || target == 0x004F_E2B8 { m.c.gpr[i] as u32 as u64 } else { m.c.gpr[i] };
            seen.extend((3..3 + count).chain(others.iter().copied()).map(argument));
            seen.extend(m.c.fpr[1..=numbers].iter().map(|x| x.to_bits()));
            for &(register, bytes) in frame {
                let at = m.c.gpr[register] as u32;
                seen.extend((at..at + bytes).step_by(4).map(|at| u64::from(m.read32(at))));
            }
            let mut memory = vec![];
            for range in &ranges {
                // In large pieces, as a debug build takes a while for each.
                let (mut at, end) = (range.start as u32 * 8, range.end as u32 * 8);
                while at + 1024 <= end {
                    memory.extend_from_slice(&m.read::<1024>(at));
                    at += 1024;
                }
                (at..end).step_by(8).for_each(|at| memory.extend_from_slice(&m.read::<8>(at)));
            }
            let nth = calls.borrow().len();
            assert!(nth < 5000, "it does not end: {:x?}", ids(&calls.borrow()[nth - 20..]));
            calls.borrow_mut().push((id(target, m.c), seen, memory));

            let result = play(m, target, nth);
            // Scratch registers are others now, and another module has its own r2.
            let mut random = Random(seed << 16 ^ nth as u64);
            for register in (0..1).chain(4..13) {
                m.c.gpr[register] = random.next_u64();
            }
            m.c.gpr[3] = result;
            if is_import(target) {
                m.c.gpr[2] = random.next_u64();
            }
            m.c.fpr[..14].fill_with(|| f64::from_bits(random.next_u64()));
            m.c.cr = m.c.cr & 0x00FF_F000 | random.next_u64() as u32 & 0xFF00_0FFF;
            (m.c.ctr, m.c.lr, m.c.xer) = (random.next_u64(), random.next_u64(), random.next_u64() as u32);
        };
        let mut stored = call_with_engine(function, c, &mut self.memory, rust, Setting { engine: &engine, traced, god: false });
        stored.retain(|address| !STACK.contains(address));
        (calls.into_inner(), stored)
    }

    fn try_compare(&mut self, function: Function, words: &[(usize, u32)], singles: &[f64], harm: Harm, play: Play) -> Result<(PpuContext, Vec<Call>), String> {
        self.compares += 1;
        let traced = self.compares % 3 == 0 || harm == Harm::Store;
        let garbage = self.compares % 4 == 0;
        let mut context = self.r.context();
        for &(register, word) in words {
            // The mixer's own test for 0 takes all 64 bits, so 0 stays 0.
            context.gpr[register] = if garbage && word != 0 { self.r.next_u64() << 32 | u64::from(word) } else { word.into() };
        }
        context.fpr[1..=singles.len()].copy_from_slice(singles);
        (context.gpr[1], context.gpr[2]) = (FRAME.into(), TOC.into());

        let stack = STACK.start as usize / 8..STACK.end as usize / 8;
        let first_touched = |w: &Self, from: u32| (from / 8..STACK.end / 8).find(|&i| w.memory[i as usize] != CANARY).map(|i| i * 8);
        self.memory[stack.clone()].fill(CANARY);
        let before = self.save();
        let mut original = context.clone();
        let original_did = self.run(function, &mut original, false, traced, garbage, play);
        let expected = self.save();
        if let Some(at) = first_touched(self, FRAME + 0x70) {
            return Err(format!("the original writes to the stack at {at:#x}"));
        }
        self.restore(&before);
        self.memory[stack].fill(CANARY);
        let mut rust = context;
        let mut rust_did = self.run(function, &mut rust, true, traced, garbage, play);
        self.calls += original_did.0.len() as u64;
        self.called.extend(original_did.0.iter().map(|call| call.0));

        match harm {
            Harm::Nothing => {}
            Harm::Result => rust.gpr[3] ^= 1 << 32,
            Harm::Kept => rust.gpr[14] ^= 1,
            Harm::Float => rust.fpr[31] = 0.5,
            Harm::Memory => self.memory[STATE as usize / 8] ^= 1 << 17,
            Harm::Stack => self.memory[STACK.end as usize / 8 - 4] ^= 1,
            Harm::Store => rust_did.1.push(HEAP),
            Harm::Call => _ = rust_did.0.pop(),
            Harm::Order => rust_did.0.swap(0, 1),
            Harm::Argument => rust_did.0[1].1[0] ^= 1,
            Harm::Moment => rust_did.0[1].2[0] ^= 1,
        }
        // Its r3 is scratch.
        let returns = if function == Function::ApplyStreamGains { Returns::Nothing } else { Returns::R3 };
        // First, as it says the most.
        for (i, (rust, original)) in rust_did.0.iter().zip(&original_did.0).enumerate() {
            if (rust.0, &rust.1) != (original.0, &original.1) {
                return Err(format!("call {i} differs: {:x} {:x?}, original {:x} {:x?}", rust.0, rust.1, original.0, original.1));
            }
            if rust.2 != original.2 {
                let byte = rust.2.iter().zip(&original.2).position(|(rust, original)| rust != original).unwrap();
                let at = self.ranges().into_iter().flatten().nth(byte / 8).unwrap() * 8 + byte % 8;
                return Err(format!("at call {i}, of {:x}, memory differs at {at:#x}", rust.0));
            }
        }
        if rust_did.0.len() != original_did.0.len() {
            return Err(format!("{} calls, original {}", rust_did.0.len(), original_did.0.len()));
        }
        if let Some(register) = difference_after_call(&rust, &original, returns) {
            return Err(format!("registers differ: {register}"));
        }
        let left = self.save();
        if let Some(i) = (0..left.len()).find(|&i| left[i] != expected[i]) {
            let at = self.ranges().into_iter().flatten().nth(i).unwrap() as u32 * 8;
            let [rust, original] = [left[i], expected[i]].map(u64::from_be);
            return Err(format!("memory differs at {at:#x}: {rust:016x}, original {original:016x}"));
        }
        if rust_did.1 != original_did.1 {
            return Err(format!("stores differ: {:x?}, original {:x?}", rust_did.1, original_did.1));
        }
        match first_touched(self, FRAME + 0x18) {
            Some(at) => Err(format!("Rust writes to the stack at {at:#x}")),
            None => Ok((original, original_did.0)),
        }
    }
    #[track_caller]
    fn compare(&mut self, function: Function, words: &[(usize, u32)], singles: &[f64], play: Play) -> (PpuContext, Vec<Call>) {
        let seed = self.r.0;
        self.try_compare(function, words, singles, Harm::Nothing, play)
            .unwrap_or_else(|error| panic!("{function:?}, case {} (random {seed:#x}), {words:x?}: {error}", self.compares))
    }
    /// Fails if anything was ever written that is not compared.
    fn finish(mut self) {
        self.reset();
        let mut pristine = Self::new(0);
        for i in (0..0x200).chain(SHARED.into_iter().flat_map(|r| r.start / 8..r.end / 8)).chain(STACK.start / 8..STACK.end / 8) {
            pristine.memory[i as usize] = self.memory[i as usize];
        }
        let stray = (0..self.memory.len()).find(|&i| self.memory[i] != pristine.memory[i]);
        assert_eq!(stray.map(|i| format!("{:#x}", i * 8)), None, "a write far from where it belongs");
    }
}
/// What is changed in what Rust did before it is compared.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Harm {
    Nothing,
    Result,
    Kept,
    Float,
    Memory,
    Stack,
    Store,
    Call,
    Order,
    Argument,
    Moment,
}

// ==== the rest of the game ====================================================

/// The three of the C library that they need, for real, in the frame and in what a
/// case has made (up to `top`).
fn library(m: &mut Machine, target: u32, top: u32) -> Option<u64> {
    let [to, from, bytes] = [3, 4, 5].map(|i| m.c.gpr[i] as u32);
    // The mixer's buffers can be anywhere: only what is put back is written to.
    let within = |at: u32, range: Range<u32>| at >= range.start && u64::from(at) + u64::from(bytes) <= range.end.into();
    let inside = |at| within(at, HEAP..top) || within(at, STACK);
    match target {
        0x004B_A4AC if inside(to) && within(from, 0..MEMORY_END) => (0..bytes).for_each(|i| m.write::<1>(to + i, m.read(from + i))),
        0x004D_ECCC if inside(to) => (0..bytes).for_each(|i| m.write(to + i, [from as u8])),
        0x004D_5640 => {
            let mut ended = false;
            for i in 0..bytes {
                let byte = if ended { 0 } else { m.read::<1>(from + i)[0] };
                ended |= byte == 0;
                m.write(to + i, [byte]);
            }
        }
        0x004B_A4AC | 0x004D_ECCC => {}
        _ => return None,
    }
    Some(m.c.gpr[3])
}

/// Plays all of it at random, but so that every loop ends.
struct Chaos {
    seed: u64,
    /// The object that AudioMgr's functions are for.
    manager: u32,
    /// Another table of streams, and other flags.
    tables: [u32; 2],
    /// Where the port's read index is.
    index: u32,
    /// Bytes that streams' records and flags are for.
    streams: u32,
    /// The stream whose gains are set, or 0.
    stream: u32,
    /// Where the memory of the case ends.
    top: u32,
    /// No changes but those the callees are there for.
    calm: bool,
}
impl Chaos {
    fn play(&self, m: &mut Machine, target: u32, nth: usize) -> u64 {
        let r = &mut Random(self.seed ^ (nth as u64 + 1).wrapping_mul(0xD134_2543_DE82_EF95));
        let garbage = if r.below(2) == 0 { r.next_u64() << 32 } else { 0 };
        let manager = |offset| self.manager + offset;
        let late = r.below(5) == 0 || nth > 60;
        if !self.calm {
            (0..r.below(3)).for_each(|_| self.change(m, r));
            if self.stream != 0 && r.below(2) == 0 {
                let (offset, value) = pick(r, &[(0xC, 0), (0xC, 0x801), (0x10, 0), (0x10, 0xFFFF_FFFE), (0xC8, 7), (0xC8, u32::MAX), (0xCC, 5), (0xCC, u32::MAX)]);
                m.write32(self.stream + offset, value);
            }
        }
        if let Some(result) = library(m, target, self.top) {
            return result;
        }
        let word = r.next_u64() as u32;
        garbage | u64::from(match target {
            0x004F_BC60 | 0x002B_4C80 => word,
            0x004F_E2B8 => pick(r, &[0, 0, 0, 0, 0, 5, 0x8000_0000]),
            0x0009_2860 => pick(r, &[1, 1, 1, 0xFF, 0x8000_0000, 0]),
            0x005A_D7B8 => {
                let id = pick(r, &[0xFFFF_FFFF, 5, 0x0001_0000, u64::MAX, 0x1_FFFF_FFFF, 0xFFFF_FFFE, 0]);
                m.write(m.c.gpr[3] as u32, id.to_be_bytes());
                pick(r, &[0, 0, 0, 7, 0x8000_0000])
            }
            0x005A_D098 => {
                m.write32(m.c.gpr[4] as u32, r.below(8));
                word
            }
            0x005A_D038 => {
                (0..8).for_each(|i| m.write32(m.c.gpr[4] as u32 + 4 * i, r.next_u64() as u32));
                word
            }
            0x004F_DA6C | 0x004F_BF40 => {
                if late {
                    m.write(manager(STOP), [pick(r, &[1, 0x80])]);
                }
                pick(r, &[0, 0x5800_0000, word])
            }
            0x0051_C9A8 => {
                [3, 4].into_iter().for_each(|i| m.write32(m.c.gpr[i] as u32, pick(r, &[0, 5, 100, 0x7FFF_FFFF, 0xFFFF_FFFF, word])));
                word
            }
            SYSTEM_CALL => {
                match (m.c.gpr[11], m.c.gpr[3]) {
                    (0x2C, _) => return garbage | pick(r, &[0, 0x8001_0002, 0x8001_0002, 0x8001_0003, 0x2]),
                    (0x8D, 0) if late => m.write(manager(RUNNING), [0]),
                    (0x8D, 10) if late => m.write32(UPDATING, 0),
                    // Two loops wait for this long, for different things.
                    (0x8D, 1000) if late => m.write32(CALLING_BACK, 0),
                    (0x8D, 800) if nth > 400 => {
                        [(BLOCKS, 8), (CURSOR, 0), (READ_INDEX, self.index), (self.index + 4, 3)].into_iter().for_each(|(at, value)| m.write32(at, value));
                    }
                    (0x8D, 800) => {
                        let index = m.read32(m.read32(READ_INDEX) + 4);
                        m.write32(self.index + 4, if index >= 40 { 0 } else { index + 1 });
                    }
                    _ => {}
                }
                word
            }
            _ => pick(r, &[0, 1, word]),
        })
    }
    /// Something that another thread, or a callee, could do.
    fn change(&self, m: &Machine, r: &mut Random) {
        let word = r.next_u64() as u32;
        let (at, value) = match r.below(34) {
            0 => (CURSOR, r.below(9)),
            1 => (PROFILED, r.below(2)),
            2 => (LIST, pick(r, &[0, 1, word])),
            3 => (PARITY, r.below(2)),
            4 => (SECOND_HALF, r.below(2)),
            5 => (BUFFER, pick(r, &[0, 1, 0x8000_0000, 0xFFFF_FFFF])),
            6 => (UNDER_SPURS, r.below(2)),
            7 => (PACKET, pick(r, &[0x80, 0x100, 0x200, 0x400])),
            8 => (TO_MEMORY, pick(r, &[0, 0, 1])),
            9 => (BLOCKS, pick(r, &[8, 16, 9])),
            10 => (COMMANDS, 2 * r.below(8)),
            11 => (HAS_EFFECTS, r.below(2)),
            12 => (CAPTURES, word),
            13 => (CALLING_BACK, r.below(2)),
            14 => (0x0083_3FA0, word),
            15 => (0x0083_4100 + 0x10, pick(r, &[0, 1, word])),
            16 => (pick(r, &[0x0083_3FC8, 0x0083_3FCC, 0x0083_4298, 0x0083_429C, 0x0083_42A4, 0x0083_42B0, 0x0083_42B4, 0x0083_42A0]), self.tables[0] + 8 * r.below(8)),
            17 => (pick(r, &[0x0083_5D00, 0x0083_5D04, 0x0083_4308]), word),
            18 => (COMMAND_LIST + 4 * r.below(14), word),
            19 => (self.manager + PORT, word),
            20 => (self.manager + MIXER_MEMORY, word),
            21 => (self.manager + THREAD_ID + 4 * r.below(2), word),
            22 => return m.write(self.manager + RUNNING, [r.below(2) as u8]),
            23 => (MANAGER + ROUNDS, word),
            24 => (MANAGER + PORT, word),
            25 => (STATE, r.below(self.streams + 1)),
            26 => (RECORDS, pick(r, &self.tables)),
            27 => (FLAGS, pick(r, &self.tables)),
            28..32 => return m.write(m.read32(FLAGS) + r.below(self.streams), [pick(r, &[0, 1, 0x80, 0xFF])]),
            32 => (self.index + 4, r.below(8)),
            _ => (STARTED, 1),
        };
        m.write32(at, value);
    }
}

impl World {
    fn chaos(&mut self, manager: u32) -> Chaos {
        const STREAMS: u32 = 6;
        // Two tables that are records or flags, whatever they are used for.
        let tables = [(); 2].map(|()| {
            let table = self.new_(STREAMS * 0x490);
            for i in 0..STREAMS {
                let callback = self.new_(8);
                let toc = self.word();
                self.p32(callback, CALLBACKS + 0x10 * i);
                self.p32(callback + 4, toc);
                let garbage = self.word() & 0xFF;
                let descriptor = self.pick(&[0, callback, callback]);
                self.p32(table + 0x490 * i + 0x28, if descriptor == 0 && garbage & 3 != 0 { 0 } else { garbage });
                self.p32(table + 0x490 * i + 0x2C, descriptor);
            }
            table
        });
        let flags = self.new_(STREAMS);
        for i in 0..STREAMS {
            let flag = self.pick(&[0, 1, 2, 0x7F, 0x80, 0xFF]);
            self.p8(flags + i, flag);
        }
        self.p32(FLAGS, flags);
        self.p32(RECORDS, tables[0]);
        let count = self.pick(&[0, 1, STREAMS, STREAMS, u32::MAX, 0x8000_0000]);
        self.p32(STATE, count);
        let updating = self.pick(&[0, 0, 1, u32::MAX]);
        self.p32(UPDATING, updating);
        let index = self.new_(8);
        let calm = self.one_in(4);
        Chaos { seed: self.r.next_u64(), manager, tables: [tables[0], tables[1]], index, streams: STREAMS, stream: 0, top: self.top, calm }
    }
    /// The static one, or another.
    fn manager(&mut self) -> u32 {
        let manager = if self.one_in(2) { MANAGER } else { self.new_(0x7F0) };
        let (stop, running) = (self.pick(&[0, 0, 0, 1, 0xFF]), self.pick(&[0, 1, 1, 0xFF]));
        self.p8(manager + STOP, stop);
        self.p8(manager + RUNNING, running);
        manager
    }
    fn heap_pointers(&mut self) {
        let spurs = self.new_(8);
        self.p32(0x006A_088C, spurs);
    }
    /// A mixer that is ready to run.
    fn mixer(&mut self, index: u32, tables: [u32; 2]) {
        for (at, value) in [
            (READY, 0x01AB_CDEF), (READ_INDEX, index), (BUSY_FLAGS, tables[1]), (GUARDS[0], tables[0]), (GUARDS[1], tables[1]),
        ] {
            self.p32(at, value);
        }
        let blocks = self.pick(&[8, 8, 8, 16, 32, 9, 7]);
        let small = self.one_in(3);
        for (at, values) in [
            (PAUSED, &[0, 0, 0, 0, 0, 0, 0, 1][..]), (PROFILED, &[0, 1]), (HAS_EFFECTS, &[0, 1]), (CAPTURES, &[0, 0, 1, 0x31234]),
            (LIST, &[0, 1]), (PARITY, &[0, 1]), (SECOND_HALF, &[0, 0, 1]), (BUFFER, &[0, 1]), (STARTED, &[0, 1, 1]),
            (CALLING_BACK, &[0, 0, 1]), (TO_MEMORY, &[0, 0, 0, 1]), (UNDER_SPURS, &[0, 1, 1]), (CHANNELS, &[2, 8]),
            (SMALL_PACKETS, if small { &[1, 2] } else { &[0] }), (PACKET, if small { &[0x80, 0x100, 0x200, 0x400] } else { &[0x400, 0x400, 0x80] }),
            (COMMANDS, &[0, 0, 2, 6, 8, u32::MAX]), (GUARD_COUNTER, &[0, 0x5D, 0x5E, 0x5F, 0x7FFF_FFFF, u32::MAX]),
            (0x0083_4110, &[0, 1]),
        ] {
            let value = self.pick(values);
            self.p32(at, value);
        }
        let no_port = self.one_in(20);
        self.p32(BLOCKS, if no_port { u32::MAX } else { blocks });
        let (cursor, read) = (self.below(blocks), self.below(blocks));
        self.p32(CURSOR, cursor);
        self.p32(index, 0);
        self.p32(index + 4, read);
        for at in [0x0083_3FC8, 0x0083_3FCC, 0x0083_4298, 0x0083_429C, 0x0083_42B0] {
            let buffer = self.new_(0x900);
            self.p32(at, buffer);
        }
        // Guards that are as they should be, but for a byte or two.
        for guard in GUARDS {
            let guard_bytes = self.new_(0x80);
            (0..0x80).for_each(|i| self.p8(guard_bytes + i, 0x55));
            if self.one_in(2) {
                let (at, byte) = (self.below(0x80), self.word() as u8);
                self.p8(guard_bytes + at, byte);
            }
            self.p32(guard, guard_bytes);
        }
        let ring = self.pick(&[0x5800_0000, 0x5820_0000]);
        self.p32(RING, ring);
    }
}

// ==== everything at random ====================================================

/// A test for each function. `FUZZ_PART=n` runs one in n of the cases.
fn cases(count: u64) -> u64 {
    count / std::env::var("FUZZ_PART").ok().and_then(|part| part.parse().ok()).unwrap_or(1u64)
}
fn fuzz(function: Function, count: u64) -> World {
    let mut w = World::new(0x3B00 + function as u64);
    for _ in 0..cases(count) {
        w.reset();
        any_case(&mut w, function, Harm::Nothing).unwrap_or_else(|error| panic!("{function:?}, case {}: {error}", w.compares));
    }
    println!("{function:?}: {} cases, {} calls to {} functions, 0 differences", w.compares, w.calls, w.called.len());
    w
}
/// One case for this function.
fn any_case(w: &mut World, function: Function, harm: Harm) -> Result<(PpuContext, Vec<Call>), String> {
    use Function::*;
    let manager = w.manager();
    w.heap_pointers();
    let mut chaos = w.chaos(manager);
    let mut singles = vec![];
    let words = match function {
        AudioThreadRun => vec![(3, manager + THREAD)],
        AudioDeletingDestructor if w.one_in(4) => vec![(3, 0)],
        AudioInitialize | AudioDestructor | AudioDeletingDestructor | AudioDestroy => vec![(3, manager)],
        ApplyStreamGains => {
            let (stream, gains) = (w.new_(0xD0), w.new_(0x1C));
            chaos.stream = stream;
            let source = [w.new_(0x40), w.new_(0x40), w.new_(0x40)];
            let asset = w.pick(&[source[0], source[0], source[0], 0, 0xFFFF_FFFE]);
            for (at, values) in [
                (source[0] + 0x30, &[1, 2, 6][..]), (source[0] + 0x3C, &[1, 2, 6]), (source[2] + 0x30, &[1, 2, 6]),
                (stream + 0xC, &[0, 1, 0x800, 0x801, 0xFFFF_F7FE]), (stream + 0xCC, &[u32::MAX, 0, 5, 0x8000_0000, 0xFFFF_FFFE]),
                (stream + 0xC8, &[0, 5, u32::MAX, 0x0008_0001]),
            ] {
                let value = w.pick(values);
                w.p32(at, value);
            }
            w.p32(stream + 0x10, asset);
            w.p32(stream + 0x84, source[1]);
            w.p32(source[1] + 8, source[2]);
            for i in 0..7 {
                let gain = single(w);
                w.p32(gains + 4 * i, gain);
            }
            singles = (0..2).map(|_| wide(single(w))).collect();
            vec![(3, stream), (4, gains)]
        }
        ConfigurePort => {
            let mode = w.pick(&[0, 0, 0, 0, 1, 0x8000_0000]);
            w.p32(TO_MEMORY, mode);
            let (parameters, config) = (w.new_(0x20), w.new_(0x20));
            vec![(3, w.pick(&[parameters, parameters, parameters, 0])), (4, w.pick(&[config, config, config, 0]))]
        }
        NeededMemory => {
            let limits = w.new_(0x10);
            let (streams, buses, slots, flags) = (w.below(0x200) + 1, w.below(0x20), w.below(8), w.word());
            let small = w.pick(&[0, 0, 0, 0x10, 0x20, 0x40, 0x30, 0x70]);
            let edge = [w.pick(&[1, 2, 0x200, streams]), w.pick(&[0, 0x1F, buses]), w.pick(&[0, 7, slots]), flags & !0x70 | small];
            (limits..).step_by(4).zip(edge).for_each(|(at, value)| w.p32(at, value));
            vec![(3, if w.one_in(20) { 0 } else { limits })]
        }
        SignalSpu => {
            w.mixer(chaos.index, chaos.tables);
            chaos.top = w.top;
            vec![]
        }
        GenerateCallbacks => vec![],
        _ => unreachable!(),
    };
    w.try_compare(function, &words, &singles, harm, &|m, target, nth| chaos.play(m, target, nth))
}

/// A single: one in eight is special.
fn single(w: &mut World) -> u32 {
    const SPECIAL: [u32; 12] = [
        0, 0x8000_0000, 0x3F80_0000, 1, 0x0080_0000, 0x7F7F_FFFF, 0x7F80_0000, 0xFF80_0000, 0x7FC0_0000, 0xFFC5_4321, 0x7F80_0001, 0xFFA0_0010,
    ];
    if w.one_in(8) { w.pick(&SPECIAL) } else { (w.below(1 << 20) as f32 / (1 << 19) as f32).to_bits() }
}
fn wide(bits: u32) -> f64 {
    let x = f32::from_bits(bits);
    if x.is_nan() {
        f64::from_bits(u64::from(bits & 0x8000_0000) << 32 | 0x7FF0_0000_0000_0000 | u64::from(bits & 0x007F_FFFF) << 29)
    } else {
        x.into()
    }
}

macro_rules! fuzz {
    ($($name:ident: $function:ident, $count:expr, $calls:expr;)*) => {$(
        #[test]
        #[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
        fn $name() {
            let w = fuzz(Function::$function, $count);
            // Everything it can call was called.
            if w.compares >= 1000 {
                assert_eq!(w.called.len(), $calls, "{:x?}", w.called);
            }
            w.finish();
        }
    )*};
}
fuzz! {
    initialize: AudioInitialize, 12_000, 16;
    thread_run: AudioThreadRun, 12_000, 5;
    destructor: AudioDestructor, 24_000, 7;
    deleting_destructor: AudioDeletingDestructor, 6_000, 2;
    destroy: AudioDestroy, 3_000, 1;
    apply_stream_gains: ApplyStreamGains, 40_000, 1;
    configure_port: ConfigurePort, 12_000, 1;
    needed_memory: NeededMemory, 40_000, 1;
    signal_spu: SignalSpu, 40_000, 21;
    generate_callbacks: GenerateCallbacks, 24_000, 10;
}

const ALL: [Function; 10] = [
    Function::AudioInitialize, Function::AudioThreadRun, Function::AudioDestructor, Function::AudioDeletingDestructor,
    Function::AudioDestroy, Function::ApplyStreamGains, Function::ConfigurePort, Function::NeededMemory, Function::SignalSpu,
    Function::GenerateCallbacks,
];

/// The comparison sees each kind of difference.
#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn differences_are_seen() {
    let mut w = World::new(1);
    for function in ALL {
        for harm in [Harm::Result, Harm::Kept, Harm::Float, Harm::Memory, Harm::Stack, Harm::Store, Harm::Call, Harm::Order, Harm::Argument, Harm::Moment] {
            if harm == Harm::Result && function == Function::ApplyStreamGains {
                continue;
            }
            // One with two different calls, where there is one.
            let seen = (0..200).any(|_| {
                w.reset();
                let seed = w.r.0;
                let calls = any_case(&mut w, function, Harm::Nothing).unwrap().1;
                if calls.len() < 2 && matches!(harm, Harm::Order | Harm::Argument | Harm::Moment) || calls.is_empty() {
                    return false;
                }
                // The same case again: the count decides whether r3 has garbage above.
                w.compares += 3 * 4 * 5 - 1;
                w.r = Random(seed);
                w.reset();
                w.r = Random(seed);
                any_case(&mut w, function, harm).is_err()
            });
            let makes_one_call = matches!(function, Function::AudioDestroy | Function::ConfigurePort | Function::NeededMemory);
            let needs_two = matches!(harm, Harm::Order | Harm::Argument | Harm::Moment);
            assert_eq!(seen, !(makes_one_call && needs_two), "{function:?}, {harm:?}");
        }
    }
}

// ==== the cases of the document ===============================================

/// A quiet world: zeros in all that is shared.
fn quiet(seed: u64) -> World {
    let mut w = World::new(seed);
    for i in SHARED.into_iter().flat_map(|r| r.start / 8..r.end / 8) {
        w.memory[i as usize] = 0;
    }
    w
}
fn ids(calls: &[Call]) -> Vec<u64> {
    calls.iter().map(|call| call.0).collect()
}
/// Argument n of a call, from 0.
fn argument(call: &Call, n: usize) -> u64 {
    call.1[2 + n]
}

const START: [u64; 23] = [
    0x004F_B4C0, 0x005A_CFD8, 0x005A_D098, 0x005A_D038, 0x004F_BA78, 0x004F_BC60, 0x002B_4C80, 0x004F_E2B8, // up to SPURS
    0x004B_A4AC, 0x0050_142C, 0x0050_142C, 0x0050_0960, 0x0050_0960, 0x0050_04A0, 0x0050_2310, 0x0050_2310, 0x0009_2860, // the effects
    0x004D_5640, 0x005A_D7B8, 0, 0, 0, 0,
];
/// L1 to L7: starting.
#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn l_starting() {
    // Name, how far it gets, r3, running, and what is different.
    let nothing: &[(u32, u64)] = &[];
    for (name, calls, result, running, different, id) in [
        ("L1", 19, 1, 1, nothing, 0x1234u64),
        ("L2", 19, 1, 1, &[(0x005A_CFD8, 0x8031_0701), (0x005A_D098, 0x8031_0701)], 0x1234),
        ("L3", 8, 0, 9, &[(0x004F_E2B8, 5)], 0x1234),
        ("L4", 17, 0, 9, &[(0x0009_2860, 0)], 0x1234),
        ("L5", 19, 0, 0, nothing, 0xFFFF_FFFF),
        ("L6", 19, 0, 1, &[(0x005A_D7B8, 7)], 0x1234),
        ("L7", 19, 1, 1, &[(0x004F_B4C0, 0x108)], 0x1234),
    ] {
        let mut w = quiet(3);
        w.heap_pointers();
        w.p8(MANAGER + STOP, 9);
        w.p8(MANAGER + RUNNING, 9);
        w.p32(0x0078_D108, 0x1_0000);
        let play = |m: &mut Machine, target: u32, _: usize| {
            if target == 0x005A_D7B8 {
                m.write(m.c.gpr[3] as u32, id.to_be_bytes());
            }
            let usual = match target {
                0x0009_2860 => 1,
                0x004F_BC60 => 0x34_18E1,
                0x002B_4C80 => 0x4000_0080,
                _ => 0,
            };
            library(m, target, HEAP).unwrap_or(different.iter().find(|d| d.0 == target).map_or(usual, |d| d.1))
        };
        let (c, made) = w.compare(Function::AudioInitialize, &[(3, MANAGER)], &[], &play);
        assert_eq!(ids(&made), START[..calls], "{name}");
        assert_eq!((c.gpr[3], w.g8(MANAGER + RUNNING)), (result, running), "{name}");
        assert_eq!(w.g32(MANAGER + 4), if name == "L7" { 8 } else { 0 });
        assert_eq!(w.g32(MANAGER + MIXER_MEMORY), 0x4000_0080);
        assert_eq!(argument(&made[6], 1), 0x34_18E1);
        if name == "L1" {
            assert_eq!(w.g8(MANAGER + STOP), 0);
            assert_eq!(w.get::<16>(MANAGER + 0x7A0), *b"AudioMgr Thread\0");
            assert_eq!(made[18].1[2..9], [MANAGER + 0x7E0, 0x0069_44E0, MANAGER + THREAD, 0, 0x1_4000, 1, 0x005C_C518].map(u64::from));
            // The parameters of the port, then of the mixer.
            assert_eq!(made[2].1[4..11], [0, 8, 0, 8, 0, 0, 0]);
            assert_eq!(made[5].1[3..7], [0xEC, 5, 5, 0x8A]);
        }
        w.finish();
    }
}

/// M1 to M3: the thread.
#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn m_the_thread() {
    const RING: u32 = 0x5800_0000;
    let (start, stop, mix, call_back, sleep) = (0x005A_D058, 0x005A_D018, 0x004F_DA6C, 0x004F_BF40, 0x8D);
    for (name, count, packets, calls, after) in [
        ("M1", 7, &[][..], vec![start, stop], 7),
        ("M1", 0, &[], vec![start, stop], 0),
        ("M2", 7, &[0, RING, 0], vec![start, mix, sleep, call_back, mix, call_back, mix, sleep, call_back, stop], 10),
        ("M3", 0xFFFF_FFFE, &[RING; 3], vec![start, mix, call_back, mix, call_back, mix, call_back, stop], 1),
    ] {
        let mut w = quiet(4);
        w.p32(MANAGER + PORT, 3);
        w.p32(MANAGER + ROUNDS, count);
        w.p8(MANAGER + STOP, packets.is_empty().into());
        let round = Cell::new(0);
        let play = |m: &mut Machine, target: u32, nth: usize| match target {
            0x004F_DA6C => {
                round.set(if nth == 1 { 1 } else { round.get() + 1 });
                if round.get() == packets.len() {
                    m.write(MANAGER + STOP, [1]);
                }
                packets[round.get() - 1].into()
            }
            _ => 0,
        };
        let (c, made) = w.compare(Function::AudioThreadRun, &[(3, MANAGER + THREAD)], &[], &play);
        assert_eq!(ids(&made), calls, "{name}");
        assert!(made.iter().filter(|call| call.0 == sleep).all(|call| argument(call, 0) == 1000));
        assert_eq!([argument(&made[0], 0), argument(made.last().unwrap(), 0)], [3, 3]);
        assert_eq!((c.gpr[3], w.g32(MANAGER + ROUNDS)), (0, after), "{name}");
        w.finish();
    }
}

/// D1 to D5: ending.
#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn d_ending() {
    let end = [0x004F_D6F8, 0x002B_7B40, 0x005A_CFF8, 0x005A_D078];
    let (join, sleep, base) = (0x2C, 0x8D, 0x0006_F150);
    // Name, running, what the join says, after how many sleeps the thread is over
    // (0: with the join, 99: never), and all calls.
    for (name, running, joined, sleeps, calls) in [
        ("D1", 0, 0, 0, [&end[..], &[base]].concat()),
        ("D2", 1, 0, 0, [&[join], &end[..], &[base]].concat()),
        ("D3", 1, 0x8001_0002, 1, [&[join, sleep], &end[..], &[base]].concat()),
        ("D3", 1, 0x8001_0002, 4, [&[join, sleep, sleep, sleep, sleep], &end[..], &[base]].concat()),
        ("D4", 1, 0x8001_0003, 99, [&[join], &end[..], &[join, base]].concat()),
    ] {
        let mut w = quiet(5);
        w.p8(MANAGER + RUNNING, running);
        w.p32(MANAGER + PORT, 3);
        w.p32(MANAGER + MIXER_MEMORY, 0x4000_0080);
        w.put(MANAGER + THREAD_ID, &0x1_2345_6789u64.to_be_bytes());
        let play = |m: &mut Machine, target: u32, nth: usize| {
            if target == SYSTEM_CALL && nth == sleeps {
                m.write(MANAGER + RUNNING, [0]);
            }
            if target == SYSTEM_CALL && m.c.gpr[11] == join { joined } else { 0 }
        };
        let (_, made) = w.compare(Function::AudioDestructor, &[(3, MANAGER)], &[], &play);
        assert_eq!(ids(&made), calls, "{name}");
        for call in &made {
            match call.0 {
                0x2C => assert_eq!(argument(call, 0), 0x1_2345_6789, "all 64 bits of the thread's ID"),
                0x8D => assert_eq!(argument(call, 0), 0),
                0x002B_7B40 => assert_eq!(argument(call, 0), 0x4000_0080),
                0x005A_CFF8 => assert_eq!(argument(call, 0), 3),
                _ => {}
            }
        }
        assert_eq!((w.g8(MANAGER + STOP), w.g32(MANAGER), w.g32(MANAGER + THREAD)), (1, 0x005E_5518, 0x005E_5220));
        w.finish();
    }
    let mut w = quiet(5);
    let play = |_: &mut Machine, _: u32, _: usize| 77;
    let (c, made) = w.compare(Function::AudioDeletingDestructor, &[(3, 0)], &[], &play);
    assert_eq!((c.gpr[3], made.len()), (0, 0), "D5");
    let (_, made) = w.compare(Function::AudioDeletingDestructor, &[(3, MANAGER)], &[], &play);
    assert_eq!(made.iter().map(|call| (call.0, argument(call, 0))).collect::<Vec<_>>(), [(0x0009_0194, MANAGER.into()), (0x002B_7B18, MANAGER.into())]);
    let (_, made) = w.compare(Function::AudioDestroy, &[(3, MANAGER)], &[], &play);
    assert_eq!((ids(&made), argument(&made[0], 0)), (vec![0x0009_0194], MANAGER.into()));
    w.finish();
}

/// A world with a mixer for this ring, and its index and cursor.
fn ring(blocks: u32, channels: u32, index: u32, cursor: Option<u32>) -> (World, u32) {
    let mut w = quiet(6);
    let at = w.new_(8);
    w.p64(at, index.into());
    for (address, value) in [
        (READY, 1 << 24), (BLOCKS, blocks), (READ_INDEX, at), (CHANNELS, channels), (RING, 0x5800_0000), (PACKET, 0x400),
        (UNDER_SPURS, 1), (CURSOR, cursor.unwrap_or(77)), (STARTED, cursor.is_some().into()),
    ] {
        w.p32(address, value);
    }
    (w, at)
}
/// Signals once. The index moves by one block every `every` sleeps. Returns the slot,
/// the lag it reported, and how often it slept.
fn signal(w: &mut World, index: u32, every: usize) -> (u32, u32, usize) {
    let blocks = w.g32(BLOCKS);
    let slept = Cell::new(0);
    let play = |m: &mut Machine, target: u32, nth: usize| {
        slept.set(if nth == 0 { 0 } else { slept.get() });
        if target == 0x0051_C9A8 {
            (3..5).for_each(|i| m.write32(m.c.gpr[i] as u32, 7 * i as u32));
        }
        if target == SYSTEM_CALL {
            assert_eq!([m.c.gpr[11], m.c.gpr[3]], [0x8D, 800]);
            slept.set(slept.get() + 1);
            if slept.get() % every == 0 {
                m.write32(index + 4, (m.read32(index + 4) + 1) % blocks);
            }
        }
        0
    };
    let (c, made) = w.compare(Function::SignalSpu, &[], &[], &play);
    let traced = made.iter().find(|call| call.0 == 0x0051_CC04).unwrap();
    let lag = f64::from_bits(traced.1[7]) as u32;
    let step = 0x400 * w.g32(CHANNELS);
    assert_eq!((c.gpr[3] as u32 - 0x5800_0000) % step, 0);
    ((c.gpr[3] as u32 - 0x5800_0000) / step, lag, made.iter().filter(|call| call.0 == 0x8D).count())
}

/// R1 to R9: the ring.
#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn r_the_ring() {
    // R1, R7 and R8: always two behind, on rings of any size. The first packet goes
    // to where the cursor was before anybody set it.
    for (blocks, channels) in [(8, 8), (8, 2), (16, 8), (32, 2), (9, 8), (7, 8)] {
        let (mut w, index) = ring(blocks, channels, 0, None);
        w.p32(CURSOR, 0);
        for packet in 0..40 {
            let (slot, lag, slept) = signal(&mut w, index, 7);
            assert_eq!((slot, lag, slept), (2 * packet % blocks, 2, 14), "{blocks} blocks, packet {packet}");
        }
        w.finish();
    }
    // R2, R3: it starts somewhere else.
    for (start, cursor) in [(5, 7), (7, 1)] {
        let (mut w, index) = ring(8, 8, start, None);
        w.p32(CURSOR, 0);
        assert_eq!(signal(&mut w, index, 7).0, 0);
        assert_eq!(w.g32(CURSOR), cursor);
        w.finish();
    }
    // R4 to R6: cursor, index, then slot, lag and sleeps.
    for (cursor, start, expected) in [(6, 7, (6, 2, 7)), (6, 1, (6, 3, 0)), (2, 2, (2, 2, 14))] {
        let (mut w, index) = ring(8, 8, start, Some(cursor));
        assert_eq!(signal(&mut w, index, 7), expected, "cursor {cursor}, index {start}");
        w.finish();
    }
    // R9: paused, and with no port yet.
    for (address, value, error) in [(PAUSED, 1, 0x007A_1201), (BLOCKS, u32::MAX, 0x007A_1203)] {
        let (mut w, _) = ring(8, 8, 3, Some(0));
        w.p32(address, value);
        let (c, made) = w.compare(Function::SignalSpu, &[], &[], &|_, _, _| 55);
        assert_eq!((c.gpr[3], ids(&made)), (0, vec![0x004F_B3B4, 0x0051_CC04]));
        assert_eq!([argument(&made[0], 0), argument(&made[1], 1)], [error; 2]);
        w.finish();
    }
}

/// The memory the mixer asks for, by the document's formula.
#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn needed_memory_of_the_game() {
    let mut w = quiet(7);
    let limits = w.new_(0x10);
    for ([streams, buses, slots, flags], expected) in [
        ([0xEC, 5, 5, 0x8A], 0x34_18E1u64), ([1, 0, 0, 0], 0x2_5473), ([236, 5, 5, 0x9A], u64::MAX), ([236, 5, 5, 0xAA], u64::MAX), ([236, 5, 5, 0xCA], u64::MAX),
    ] {
        (limits..).step_by(4).zip([streams, buses, slots, flags]).for_each(|(at, value)| w.p32(at, value));
        let (c, made) = w.compare(Function::NeededMemory, &[(3, limits)], &[], &|_, _, _| 5);
        assert_eq!(c.gpr[3], expected, "{flags:#x}");
        assert_eq!(argument(&made[0], 0), if expected == u64::MAX { 0x007A_1202 } else { 0 });
    }
    w.finish();
}

// ==== all ten, with the backend ===============================================

/// Where the port's ring is, behind everything else, and its read index.
const PORT_RING: u32 = 0x0110_0000;
const PORT_INDEX: u32 = PORT_RING + 0x10_0000;
const PERIOD: u64 = 5333; // microseconds, a little less than one

/// The harness's memory, for the backend.
struct Ram<'a, 'b>(&'a Machine<'b>);
impl GuestMemory for Ram<'_, '_> {
    fn read_u8(&self, address: u32) -> u8 { self.0.read::<1>(address)[0] }
    fn read_u16(&self, address: u32) -> u16 { u16::from_be_bytes(self.0.read(address)) }
    fn read_u32(&self, address: u32) -> u32 { self.0.read32(address) }
    fn read_u64(&self, address: u32) -> u64 { u64::from_be_bytes(self.0.read(address)) }
    fn write_u8(&self, address: u32, value: u8) { self.0.write(address, [value]) }
    fn write_u16(&self, address: u32, value: u16) { self.0.write(address, value.to_be_bytes()) }
    fn write_u32(&self, address: u32, value: u32) { self.0.write32(address, value) }
    fn write_u64(&self, address: u32, value: u64) { self.0.write(address, value.to_be_bytes()) }
}

/// A system for one version: the backend, a clock, and a device that plays.
struct Host {
    output: Box<AudioOutput>,
    /// In microseconds.
    now: Cell<u64>,
    /// When the device asks next.
    asks: Cell<u64>,
    /// The left channel, once for each block.
    heard: RefCell<Vec<f32>>,
    packets: Cell<u32>,
}
impl Host {
    fn new() -> Self {
        let output = Box::new(AudioOutput::new(PORT_RING));
        output.set_device(true);
        Self { output, now: Cell::new(0), asks: Cell::new(PERIOD), heard: RefCell::default(), packets: Cell::new(0) }
    }
    fn sleep(&self, m: &Machine, microseconds: u64) {
        let until = self.now.get() + microseconds;
        while self.now.get() < until {
            self.now.set(self.now.get() + 100);
            while !matches!(self.output.pump(&Ram(m), self.now.get() * 1000), Pumped::SleepUntil(_)) {}
            if self.now.get() >= self.asks.get() {
                self.asks.set(self.asks.get() + PERIOD);
                let mut block = [0.0; 2 * BLOCK];
                self.output.read(&mut block);
                assert!(block.iter().all(|&x| x == block[0]), "a block in pieces");
                self.heard.borrow_mut().push(block[0]);
            }
        }
    }
}
/// How loud the SPU program plays packet n: never the same twice in a row.
fn loudness(packet: u32) -> f32 {
    (packet % 100 + 1) as f32 / 128.0
}

/// The game starts its audio, plays 60 packets while a stream's callback sets its
/// volume, and ends it. Every function runs inside the one that calls it.
#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn all_of_it_with_the_backend() {
    const PACKETS: u32 = 60;
    let mut w = quiet(8);
    w.memory.resize(PORT_INDEX as usize / 8 + 1, 0);
    w.heap_pointers();
    let (record, flags, callback, stream, gains, asset) = (w.new_(0x490), w.new_(8), w.new_(8), w.new_(0xD0), w.new_(0x1C), w.new_(0x40));
    for (at, value) in [
        (STATE, 1), (RECORDS, record), (FLAGS, flags), (record + 0x28, 0), (record + 0x2C, callback), (callback, CALLBACKS), (callback + 4, 0x1234_5678),
        (stream + 0x10, asset), (stream + 0xC, 0), (asset + 0x3C, 2),
    ] {
        w.p32(at, value);
    }
    w.p64(flags, 0);
    (0..7).for_each(|i| w.p32(gains + 4 * i, 0.5f32.to_bits()));

    let hosts = [Host::new(), Host::new()];
    let play = |m: &mut Machine, target: u32, _: usize| -> u64 {
        let host = &hosts[usize::from(m.rust)];
        let [r3, r4] = [3, 4].map(|i| m.c.gpr[i] as u32);
        // The ones that are replaced too.
        let own = match target {
            0x0009_0194 => Some(Function::AudioDestructor),
            0x004F_BA78 => Some(Function::ConfigurePort),
            0x004F_BC60 => Some(Function::NeededMemory),
            0x004F_BF40 => Some(Function::GenerateCallbacks),
            0x004F_DA6C => Some(Function::SignalSpu),
            _ => None,
        };
        if let Some(function) = own {
            let mut c = m.c.clone();
            m.run(function, &mut c);
            let result = c.gpr[3];
            *m.c = c;
            return result;
        }
        if let Some(result) = library(m, target, HEAP) {
            return result;
        }
        match target {
            0x005A_CFD8 => host.output.init().unwrap(),
            0x005A_D098 => host.output.port_open(&Ram(m), r3, r4).unwrap(),
            0x005A_D038 => host.output.port_config(&Ram(m), r3, r4).unwrap(),
            0x005A_D058 => {
                // As it was when the port was opened: the other version has played.
                (0..0x1_0000).step_by(4).chain([0x10_0000, 0x10_0004]).for_each(|at| m.write32(PORT_RING + at, 0));
                host.output.port_start(r3).unwrap();
            }
            0x005A_D018 => host.output.port_stop(r3).unwrap(),
            0x004F_D6F8 => {
                // From here on the ring is anybody's.
                m.write32(PORT_INDEX + 4, 99);
                host.sleep(m, 10 * PERIOD);
                assert_eq!(m.read32(PORT_INDEX + 4), 99);
            }
            0x005A_CFF8 => host.output.port_close(r3).unwrap(),
            0x005A_D078 => host.output.quit().unwrap(),
            0x002B_4C80 => return 0x4000_0080,
            0x002B_7B40 => assert_eq!(r3, 0x4000_0080),
            0x0009_2860 => return 1,
            0x004F_E2B8 => {
                for (at, value) in [(READY, 1 << 24), (STARTED, 0), (PACKET, 0x400), (UNDER_SPURS, 1)] {
                    m.write32(at, value);
                }
            }
            0x005A_D7B8 => m.write(r3, 0x1234u64.to_be_bytes()),
            // The SPU program: two blocks of 8 channels, of which two play.
            0x005A_D738 => {
                let [cursor, ring] = [0x4C, 0x58].map(|offset| m.read32(0x0083_4100 + offset));
                assert_eq!((ring, m.read32(0x0083_4100 + 0x5C)), (PORT_RING, 8));
                let sample = loudness(host.packets.get()).to_bits();
                for frame in 0..2 * BLOCK as u32 {
                    let at = ring + (cursor * BLOCK as u32 + frame) % (8 * BLOCK as u32) * 32;
                    [at, at + 4].into_iter().for_each(|at| m.write32(at, sample));
                }
                host.packets.set(host.packets.get() + 1);
            }
            0x004F_C28C => m.write(flags, [1]),
            0x0051_C9A8 => [r3, r4].into_iter().for_each(|at| m.write32(at, 5)),
            // The stream's callback, on a frame of its own.
            CALLBACKS => {
                assert_eq!(m.c.gpr[2] as u32, 0x1234_5678);
                let mut c = m.c.clone();
                (c.gpr[2], c.gpr[3], c.gpr[4], c.fpr[1], c.fpr[2]) = (TOC.into(), stream.into(), gains.into(), 0.5, 0.25);
                m.run(Function::ApplyStreamGains, &mut c);
                if host.packets.get() == PACKETS {
                    m.write(MANAGER + STOP, [1]);
                }
            }
            0x0050_1040 if m.c.gpr[4] == 0 => {
                assert_eq!([0, 3, 7].map(|i| f32::from_bits(m.read32(m.c.gpr[6] as u32 + 4 * i))), [0.25, 0.0, 0.25]);
            }
            SYSTEM_CALL if m.c.gpr[11] == 0x8D => host.sleep(m, m.c.gpr[3]),
            // The thread's entry function has cleared the flag.
            SYSTEM_CALL if m.c.gpr[11] == 0x2C => m.write(MANAGER + RUNNING, [0]),
            _ => {}
        }
        0
    };

    let (c, made) = w.compare(Function::AudioInitialize, &[(3, MANAGER)], &[], &play);
    assert_eq!((c.gpr[3], made.len(), w.g8(MANAGER + RUNNING)), (1, 21, 1)); // 19, and two inside
    assert_eq!([BLOCKS, READ_INDEX, CHANNELS, RING].map(|at| w.g32(at)), [8, PORT_INDEX, 8, PORT_RING]);
    let (c, made) = w.compare(Function::AudioThreadRun, &[(3, MANAGER + THREAD)], &[], &play);
    assert_eq!((c.gpr[3], w.g32(MANAGER + ROUNDS)), (0, PACKETS));
    let count = |target| made.iter().filter(|call| call.0 == u64::from(target)).count();
    assert_eq!([0x004F_DA6C, 0x004F_BF40, CALLBACKS, 0x0050_1040].map(count), [60, 60, 60, 180]);
    let (_, made) = w.compare(Function::AudioDeletingDestructor, &[(3, MANAGER)], &[], &play);
    assert_eq!(ids(&made), [0x0009_0194, 0x2C, 0x004F_D6F8, 0x002B_7B40, 0x005A_CFF8, 0x005A_D078, 0x0006_F150, 0x002B_7B18]);

    // Both sounded the same, and as they should: nothing missing in the middle.
    let heard = hosts.map(|host| {
        assert_eq!(host.packets.get(), PACKETS);
        host.heard.into_inner()
    });
    assert_eq!(heard[0], heard[1]);
    let played: Vec<f32> = heard[1].iter().copied().skip_while(|&x| x == 0.0).take_while(|&x| x != 0.0).collect();
    let expected: Vec<f32> = (0..2 * PACKETS).map(|block| loudness(block / 2)).collect();
    assert!(played.len() >= 2 * PACKETS as usize - 8, "{} blocks", played.len());
    assert_eq!(played, expected[..played.len()]);
    println!("{} blocks played without a gap, {} calls", played.len(), w.calls);
    w.memory.truncate(MEMORY_END as usize / 8);
    w.finish();
}
