//! The 45 audio functions that only compute: Rust against the recompiled originals
//! (step 3A of `docs/wave3_audio.md`).
//!
//! Every case builds what a function works on in memory that is full of garbage:
//! cues, streams, trees of categories, curves, graphs. Both versions have to leave
//! the same registers and the same memory, store to the same addresses, make the
//! same calls, and leave the stack of their caller alone. Among the numbers are
//! infinities, NaNs of every kind, and values one bit beside a limit.
//!
//! Powers and sines are the game's own on both sides, with their tables from the
//! EBOOT, so the tests need its image. Turning the speakers is played here.
#![cfg_attr(not(have_eboot_image), allow(dead_code, unused_imports))]

use differential::harness::{Function, Machine, Setting, call_with_engine};
use differential::{PpuContext, Random, Returns, difference_after_call};
use std::cell::RefCell;
use std::ops::Range;

fn returns(function: Function) -> Returns {
    use Function::*;
    match function {
        CurveEvaluate | CueAudibleGain | EnvelopeEvaluate | CueGetVariable | ClampFloat => Returns::F1,
        NearestPortal | FindListenerEnvironment | StreamGain | CategoryVolume | CueFade | StreamPitch | CategoryPitch | FindCue
        | PlayPositionDelta | NextSyncPoint | StreamsInStep | VoicePriority | SpuImageLayout => Returns::R3,
        _ => Returns::Nothing,
    }
}
/// Whether Rust's version has a stack frame. The others must not touch the stack.
fn calls_something(function: Function) -> bool {
    matches!(function, Function::SpeakerPan | Function::CueVolumeProduct | Function::CueFade | Function::StreamPitch)
}

// ==== memory ==================================================================

const EBOOT_TOC: u32 = 0x006A_2EB8;
const MANAGER: u32 = 0x0075_D260;
const MANAGER_END: u32 = MANAGER + 0x7F0;
/// Points at the mixer's table of routes.
const ROUTES: u32 = 0x0083_4298;
/// Whatever a case makes is from here on.
const HEAP: u32 = 0x0100_0000;
const STACK: Range<u32> = 0x0102_0000..0x0102_1000;
const FRAME: u32 = STACK.end - 0x200; // r1
const MEMORY_END: u32 = 0x0102_2000;
const CANARY: u64 = 0x5AA5_5AA5_5AA5_5AA5;
const UPDATE_SPEAKERS: u32 = 0x0007_2C58;
const NONE: u32 = u32::MAX;

/// The arguments of one call.
#[derive(Clone, Default, Debug)]
struct Case {
    words: Vec<(usize, u32)>,
    singles: Vec<f64>,
}
fn case(words: &[(usize, u32)], singles: &[f64]) -> Case {
    Case { words: words.into(), singles: singles.into() }
}

struct World {
    memory: Vec<u64>,
    /// Where the next object goes.
    top: u32,
    r: Random,
    compares: u64,
    /// Calls Rust made to what is played here.
    calls: u64,
}

impl World {
    fn new(seed: u64) -> Self {
        let mut w = Self { memory: vec![0; MEMORY_END as usize / 8], top: HEAP, r: Random(seed), compares: 0, calls: 0 };
        let Some(eboot) = option_env!("EBOOT_IMAGE") else { panic!("the tests are ignored without the image") };
        let eboot = std::fs::read(eboot).unwrap();
        // Its two segments that are loaded.
        w.put(0x0001_0000, &eboot[..0x66_9B68]);
        w.put(0x0068_0000, &eboot[0x67_0000..0x67_0000 + 0x3_EA20]);
        // Nobody is at 0, but the originals look there.
        (0..0x200).for_each(|i| w.memory[i] = w.r.next_u64());
        w.reset();
        w
    }
    /// Nothing made yet.
    fn reset(&mut self) {
        self.memory[HEAP as usize / 8..self.top as usize / 8].fill(0);
        self.memory[STACK.start as usize / 8..STACK.end as usize / 8].fill(CANARY);
        self.memory[MANAGER as usize / 8..MANAGER_END as usize / 8].fill(0);
        self.top = HEAP;
        self.p32(ROUTES, 0);
    }
    fn put(&mut self, address: u32, bytes: &[u8]) {
        for (at, &byte) in (address as usize..).zip(bytes) {
            let mut word = self.memory[at / 8].to_ne_bytes();
            word[at % 8] = byte;
            self.memory[at / 8] = u64::from_ne_bytes(word);
        }
    }
    fn get<const N: usize>(&self, address: u32) -> [u8; N] {
        std::array::from_fn(|i| self.memory[(address as usize + i) / 8].to_ne_bytes()[(address as usize + i) % 8])
    }
    fn p8(&mut self, address: u32, value: u8) {
        self.put(address, &[value]);
    }
    fn p16(&mut self, address: u32, value: u16) {
        self.put(address, &value.to_be_bytes());
    }
    fn p32(&mut self, address: u32, value: u32) {
        self.put(address, &value.to_be_bytes());
    }
    fn ps(&mut self, address: u32, words: &[u32]) {
        (address..).step_by(4).zip(words).for_each(|(at, &word)| self.p32(at, word));
    }
    /// Plain numbers, as singles.
    fn pf(&mut self, address: u32, numbers: &[f32]) {
        (address..).step_by(4).zip(numbers).for_each(|(at, x)| self.p32(at, x.to_bits()));
    }
    fn g16(&self, address: u32) -> u16 {
        u16::from_be_bytes(self.get(address))
    }
    fn g32(&self, address: u32) -> u32 {
        u32::from_be_bytes(self.get(address))
    }
    fn gf(&self, address: u32) -> f32 {
        f32::from_bits(self.g32(address))
    }
    /// Room for an object, full of garbage, with some more behind it.
    fn new_(&mut self, bytes: u32) -> u32 {
        let at = self.top;
        self.top += ((bytes + 15) & !15) + 16 * self.r.below(2);
        assert!(self.top + 0x100 < STACK.start, "too much");
        for i in at / 8..self.top / 8 {
            self.memory[i as usize] = self.r.next_u64();
        }
        at
    }
    /// The same, full of zeros.
    fn zeros(&mut self, bytes: u32) -> u32 {
        let at = self.new_(bytes);
        self.memory[at as usize / 8..self.top as usize / 8].fill(0);
        at
    }
    fn manager(&mut self) -> u32 {
        for i in MANAGER / 8..MANAGER_END / 8 {
            self.memory[i as usize] = self.r.next_u64();
        }
        MANAGER
    }
    /// The nodes of a list, `count` of them, linked at `next`, each made by `node`.
    fn list(&mut self, count: u32, bytes: u32, next: u32, mut node: impl FnMut(&mut Self, u32)) -> u32 {
        (0..count).fold(0, |first, _| {
            let at = self.new_(bytes);
            node(self, at);
            self.p32(at + next, first);
            at
        })
    }

    // What is compared, as indices of words.
    fn ranges(&self) -> [Range<usize>; 3] {
        [HEAP..self.top, MANAGER..MANAGER_END, ROUTES..ROUTES + 8].map(|r| r.start as usize / 8..r.end as usize / 8)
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
        self.memory[STACK.start as usize / 8..STACK.end as usize / 8].fill(CANARY);
    }
    /// The first word of the stack at or above `from` that was written to.
    fn stack_from(&self, from: u32) -> Option<u32> {
        (from / 8..STACK.end / 8).find(|&i| self.memory[i as usize] != CANARY).map(|i| i * 8)
    }

    /// The registers for a case: garbage in everything it does not say, and in the
    /// upper halves of what it does.
    fn context(&mut self, function: Function, case: &Case) -> PpuContext {
        let mut c = self.r.context();
        for &(register, word) in &case.words {
            // One of them counts with 64 bits, and its callers make it from 32.
            let garbage = if self.r.below(4) == 0 || (function, register) == (Function::SpeakerPan, 7) { 0 } else { self.r.next_u64() };
            c.gpr[register] = garbage << 32 | u64::from(word);
        }
        c.fpr[1..=case.singles.len()].copy_from_slice(&case.singles);
        c.gpr[1] = FRAME.into();
        c.gpr[2] = EBOOT_TOC.into();
        c
    }
    /// Runs one version. Returns the calls it made and the bytes it stored to.
    fn run(&mut self, function: Function, c: &mut PpuContext, rust: bool, traced: bool) -> (Vec<[u64; 4]>, Vec<u32>) {
        let calls = RefCell::new(Vec::new());
        let seed = self.compares;
        let engine = |m: &mut Machine, target: u32| {
            assert_eq!(target, UPDATE_SPEAKERS);
            let seen = (MANAGER..MANAGER_END).step_by(8).fold(0u64, |hash, at| (hash ^ u64::from_ne_bytes(m.read(at))).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29));
            calls.borrow_mut().push([target.into(), m.c.gpr[1], m.c.gpr[3] as u32 as u64, seen]);
            // The listeners and the speakers are others now, and the scratch registers.
            let mut random = Random(seed ^ 0x5EED);
            for _ in 0..random.below(20) {
                m.write32(MANAGER + 0x330 + 4 * random.below(84), single(&mut random, 1.0));
                m.write32(MANAGER + 0x8C + 4 * random.below(64), single(&mut random, 9.0));
            }
            m.write(MANAGER + 0x740, [0]);
            for register in (0..1).chain(3..13) {
                m.c.gpr[register] = random.next_u64();
            }
            m.c.fpr[..14].fill_with(|| f64::from_bits(random.next_u64()));
            m.c.cr = m.c.cr & 0x00FF_F000 | random.next_u64() as u32 & 0xFF00_0FFF;
            (m.c.ctr, m.c.lr, m.c.xer) = (random.next_u64(), random.next_u64(), random.next_u64() as u32);
        };
        let mut stored = call_with_engine(function, c, &mut self.memory, rust, Setting { engine: &engine, traced, god: false });
        stored.retain(|address| !STACK.contains(address));
        (calls.into_inner(), stored)
    }

    /// Runs both versions. What they do not agree on is the error.
    fn try_compare(&mut self, function: Function, case: &Case, harm: Harm) -> Result<PpuContext, String> {
        self.compares += 1;
        let traced = self.compares % 3 == 0 || harm == Harm::Store;
        let context = self.context(function, case);
        let before = self.save();
        let mut original = context.clone();
        let original_did = self.run(function, &mut original, false, traced);
        let expected = self.save();
        // Above its caller's 0x70 bytes nothing is the callee's.
        if let Some(at) = self.stack_from(FRAME + 0x70) {
            return Err(format!("the original writes to the stack at {at:#x}"));
        }
        self.restore(&before);
        let mut rust = context;
        let mut rust_did = self.run(function, &mut rust, true, traced);
        self.calls += rust_did.0.len() as u64;
        match harm {
            Harm::Nothing => {}
            Harm::Result if returns(function) == Returns::F1 => rust.fpr[1] = f64::from_bits(rust.fpr[1].to_bits() ^ 1),
            Harm::Result => rust.gpr[3] ^= 1 << 32,
            Harm::Kept => rust.gpr[14] ^= 1,
            Harm::Memory => self.memory[HEAP as usize / 8] ^= 1 << 17,
            Harm::Stack => self.memory[STACK.end as usize / 8 - 4] ^= 1,
            Harm::Store => rust_did.1.push(HEAP),
            Harm::Call => rust_did.0.push([0; 4]),
        }
        if let Some(register) = difference_after_call(&rust, &original, returns(function)) {
            return Err(format!("registers differ: {register}"));
        }
        let left = self.save();
        if let Some(i) = (0..left.len()).find(|&i| left[i] != expected[i]) {
            let at = self.ranges().into_iter().flatten().nth(i).unwrap() as u32 * 8;
            let [rust, original] = [left[i], expected[i]].map(u64::from_be);
            return Err(format!("memory differs at {at:#x}: {rust:016x}, original {original:016x}"));
        }
        if rust_did != original_did {
            return Err(format!("calls or stores differ: {rust_did:x?}, original {original_did:x?}"));
        }
        let from = if calls_something(function) { FRAME + 0x18 } else { STACK.start };
        match self.stack_from(from) {
            Some(at) => Err(format!("Rust writes to the stack at {at:#x}")),
            None => Ok(original),
        }
    }
    /// The same, failing the test.
    #[track_caller]
    fn compare(&mut self, function: Function, case: &Case) -> PpuContext {
        let seed = self.r.0;
        self.try_compare(function, case, Harm::Nothing)
            .unwrap_or_else(|error| panic!("{function:?}, case {} (random {seed:#x}), {case:x?}: {error}", self.compares))
    }
    /// Fails if anything was ever written that is not compared.
    fn finish(mut self) {
        self.reset();
        let mut pristine = Self::new(0);
        pristine.memory[..0x200].copy_from_slice(&self.memory[..0x200]);
        let stray = (0x200..self.memory.len()).find(|&i| self.memory[i] != pristine.memory[i]);
        assert_eq!(stray.map(|i| format!("{:#x}", i * 8)), None, "a write far from where it belongs");
    }
}
/// What is changed in Rust's results before they are compared.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Harm {
    Nothing,
    Result,
    Kept,
    Memory,
    Stack,
    Store,
    Call,
}

// ==== numbers =================================================================

const FAR: u32 = 0x7F7F_FFFF;
const SPECIAL: [u32; 20] = [
    0, 0x8000_0000, 0x3F80_0000, 0xBF80_0000, 0x3F00_0000, 0x4000_0000, 1, 0x8000_0001, 0x0080_0000, FAR, 0xFF7F_FFFF, // zeros, small, large
    0x7F80_0000, 0xFF80_0000, 0x7FC0_0000, 0xFFC0_0000, 0x7FC1_2345, 0xFFC5_4321, 0x7F80_0001, 0xFFA0_0010, 0x7FBF_FFFF, // infinities, NaNs
];

fn pick<T: Copy>(random: &mut Random, values: &[T]) -> T {
    values[random.below(values.len() as u32) as usize]
}
fn between(random: &mut Random, low: f32, high: f32) -> f32 {
    low + (high - low) * (random.below(1 << 24) as f32 / (1 << 24) as f32)
}
/// A single: one in sixteen special, the rest up to `most` either way.
fn single(random: &mut Random, most: f32) -> u32 {
    if random.below(16) == 0 { pick(random, &SPECIAL) } else { between(random, -most, most).to_bits() }
}
fn wide(bits: u32) -> f64 {
    // Not `f64::from`: that is free to change a NaN.
    let x = f32::from_bits(bits);
    if x.is_nan() {
        f64::from_bits(u64::from(bits & 0x8000_0000) << 32 | 0x7FF0_0000_0000_0000 | u64::from(bits & 0x007F_FFFF) << 29)
    } else {
        x.into()
    }
}
fn near(random: &mut Random, bits: u32) -> u32 {
    bits.wrapping_add(random.below(5)).wrapping_sub(2)
}

impl World {
    fn one_in(&mut self, n: u32) -> bool {
        self.r.below(n) == 0
    }
    fn word(&mut self) -> u32 {
        self.r.next_u64() as u32
    }
    fn below(&mut self, limit: u32) -> u32 {
        self.r.below(limit)
    }
    fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        pick(&mut self.r, values)
    }
    /// A single, up to this either way.
    fn x(&mut self, most: f32) -> u32 {
        single(&mut self.r, most)
    }
    fn xs<const N: usize>(&mut self, most: f32) -> [u32; N] {
        std::array::from_fn(|_| self.x(most))
    }
    fn within(&mut self, low: f32, high: f32) -> f32 {
        between(&mut self.r, low, high)
    }
    fn near(&mut self, bits: u32) -> u32 {
        near(&mut self.r, bits)
    }
    /// Like a gain: often 0 or 1.
    fn gain(&mut self) -> u32 {
        match self.below(24) {
            0 => self.pick(&SPECIAL),
            1..5 => 0,
            5..11 => 1f32.to_bits(),
            11..20 => self.within(0.0, 1.0).to_bits(),
            _ => self.within(0.0, 2.0).to_bits(),
        }
    }
    fn gains<const N: usize>(&mut self) -> [u32; N] {
        std::array::from_fn(|_| self.gain())
    }
    fn revision(&mut self) -> u16 {
        let any = self.word() as u16;
        self.pick(&[0, 1, 0xFFFF, 0xFFFE, any])
    }
    /// For a floating-point register: rarely not a single.
    fn number(&mut self, bits: u32) -> f64 {
        match self.below(40) {
            0 => f64::from_bits(self.r.next_u64()),
            1 => f64::from(self.within(-3.0, 3.0)) * 1.000_000_01,
            _ => wide(bits),
        }
    }
    /// Flags with these bits, or without them.
    fn flags(&mut self, bits: u32, set: bool) -> u32 {
        let word = self.word();
        if set { word | bits } else { word & !bits }
    }
}

// ==== cases ===================================================================

impl World {
    fn channels(&mut self) -> u32 {
        let any = self.word();
        self.pick(&[1, 2, 6, 8, 1, 2, 6, 8, 0, 3, 4, 5, 7, 9, NONE, any])
    }
    fn matrix(&mut self) -> Case {
        let (x, channels) = (self.x(1.0), self.channels());
        let x = self.number(x);
        case(&[(3, self.new_(0x120)), (4, channels)], &[x])
    }
    fn listeners(&mut self) {
        for i in 0..4 {
            let (position, velocity) = (self.xs::<3>(50.0), self.xs::<3>(10.0));
            self.ps(MANAGER + 0x8C + 0x40 * i, &position);
            self.ps(MANAGER + 0x19C + 0xC * i, &velocity);
            for k in 0..7 {
                let (angle, height) = (self.within(0.0, 6.3), self.within(-0.3, 0.3));
                let direction = if self.one_in(30) { self.xs(1.0) } else { [angle.cos(), height, angle.sin()].map(f32::to_bits) };
                self.ps(MANAGER + 0x330 + 0x54 * i + 0xC * k, &direction);
            }
        }
    }
    /// A position beside this one, or at it.
    fn beside(&mut self, from: u32, most: f32) -> [u32; 3] {
        std::array::from_fn(|i| {
            let x = self.g32(from + 4 * i as u32);
            match self.below(16) {
                0 => self.x(most),
                1..4 => x,
                _ => (f32::from_bits(x) + self.within(-most, most)).to_bits(),
            }
        })
    }
    fn pan(&mut self) -> Case {
        self.manager();
        self.listeners();
        let outdated = if self.one_in(5) { self.pick(&[1, 255]) } else { 0 };
        self.p8(MANAGER + 0x740, outdated);
        let listener = self.pick(&[0, 0, 1, 2, 3, NONE]);
        let (position, gains) = (self.new_(12), self.new_(0x40));
        let channels = self.pick(&[1, 2, 2, 2, 5, 5, 6, 7, 7, 3, 4, 8, 0]);
        let from = MANAGER + 0x8C + 0x40 * (listener & 3);
        let mut at = self.beside(from, 9.0);
        if self.one_in(3) {
            // Above or below, or just not.
            at[1] = self.x(50.0);
            for i in [0, 2] {
                let away = self.pick(&[0.01, -0.01, 0.0, 0.009, 0.011]);
                at[i] = (self.gf(from + 4 * i as u32) + away).to_bits();
                at[i] = if away.abs() == 0.01 { self.near(at[i]) } else { at[i] };
            }
        }
        if self.one_in(20) {
            self.ps(MANAGER + 0x330 + 0x54 * (listener & 3), &[0; 21]);
        }
        self.ps(position, &at);
        case(&[(3, MANAGER), (4, gains), (5, position), (6, listener), (7, channels)], &[])
    }
    /// A curve, and the numbers of its points.
    fn curve(&mut self) -> (u32, Vec<u32>) {
        let count = self.pick(&[1, 2, 2, 3, 4, 5, 8, 12]);
        let mut x = self.within(-5.0, 5.0);
        let mut xs: Vec<u32> = (0..count).map(|_| {
            let point = x;
            x += self.pick(&[0.0, 1.0, 1.0, 0.3]) + if self.one_in(3) { 0.0 } else { self.within(0.0, 3.0) };
            point.to_bits()
        }).collect();
        if self.one_in(30) {
            let i = self.below(count);
            xs[i as usize] = self.x(5.0);
        }
        let (curve, at, ys) = (self.new_(0x24), self.new_(4 * count + 4), self.new_(4 * count + 4));
        self.ps(at, &xs);
        for i in 0..count {
            let y = self.x(20.0);
            self.p32(ys + 4 * i, y);
        }
        let has_cutoff = self.one_in(4);
        let flags = self.flags(0x1000_0000, has_cutoff);
        let cutoff = self.pick(&xs);
        self.ps(curve, &[flags, count]);
        self.ps(curve + 0x18, &[cutoff, at, ys]);
        (curve, xs)
    }
    fn on_curve(&mut self, xs: &[u32]) -> u32 {
        let (point, first, last) = (self.pick(xs), f32::from_bits(xs[0]), f32::from_bits(xs[xs.len() - 1]));
        match self.below(6) {
            0 => point,
            1 => self.near(point),
            2 => self.within(first - 1.0, last + 1.0).to_bits(),
            3 | 4 => self.within(first, last).to_bits(),
            _ => self.x(10.0),
        }
    }
    fn curve_case(&mut self) -> Case {
        let (curve, xs) = self.curve();
        let (cursor, unused) = (self.new_(4), self.word());
        let count = xs.len() as u32;
        let here = match self.below(20) {
            0 => self.pick(&[NONE, count, 0x8000_0000, 0x7FFF_FFFF]),
            1..6 => 0,
            6..9 => count - 1,
            _ => self.below(count),
        };
        self.p32(cursor, here);
        let x = self.on_curve(&xs);
        let x = self.number(x);
        case(&[(3, unused), (4, curve), (5, cursor)], &[x])
    }
    fn blend(&mut self) -> Case {
        let [a, b, to] = [12; 3].map(|bytes| self.new_(bytes));
        let gain = self.new_(4);
        for position in [a, b] {
            let at = self.xs::<3>(10.0);
            self.ps(position, &at);
        }
        let gains = self.gains::<2>().map(|gain| self.number(gain));
        case(&[(3, a), (5, b), (7, to), (8, gain)], &gains)
    }
    fn nearest(&mut self) -> Case {
        let root = self.new_(0x2C);
        self.p32(root + 0x24, 0);
        self.p32(root + 0x1C, 0);
        let mut nodes = vec![root];
        for _ in 0..self.below(7) + 1 {
            let (node, at, gain) = (self.new_(0x2C), self.xs::<3>(20.0), self.gain());
            let distance = match self.below(10) {
                0 => self.pick(&SPECIAL),
                1 => FAR,
                _ => self.within(0.0, 40.0).to_bits(),
            };
            let parent = if self.one_in(30) { 0 } else { self.pick(&nodes) };
            self.ps(node, &at);
            self.ps(node + 0x1C, &[distance, gain, parent]);
            nodes.push(node);
        }
        nodes.remove(0);
        if !self.one_in(8) {
            nodes.sort_by(|&a, &b| self.gf(a + 0x1C).total_cmp(&self.gf(b + 0x1C)));
        }
        if self.one_in(20) {
            nodes.clear();
        }
        let (list, rows, position) = (self.new_(0x18), self.new_(8 * nodes.len() as u32 + 8), self.new_(12));
        self.p32(list + 4, nodes.len() as u32);
        self.p32(list + 0x14, rows);
        for (row, &node) in (rows..).step_by(8).zip(&nodes) {
            self.p32(row + 4, node);
        }
        let (at, room) = (self.xs::<3>(20.0), if self.one_in(20) { NONE } else { self.below(9) });
        self.ps(position, &at);
        case(&[(3, MANAGER), (4, position), (5, room), (6, list), (7, self.new_(4)), (8, self.new_(12)), (9, self.new_(4))], &[])
    }
    fn portals(&mut self) -> Case {
        let count = self.pick(&[0, 1, 2, 4, 6, 8, 10]);
        let (graph, nodes) = (self.new_(0x28), self.new_(0x2C * (count + 1)));
        self.p32(graph + 0x18, nodes);
        self.p32(graph + 0x24, count);
        // On a grid many ways are equally long.
        let (grid, degree) = (self.one_in(3), self.below(3) + 1);
        for i in 0..=count {
            let node = nodes + 0x2C * i;
            let at = if grid { [0; 3].map(|_| (self.below(5) as f32 - 2.0).to_bits()) } else { self.xs(20.0) };
            let is_open = !self.one_in(3);
            let flags = self.flags(0x1_0000, is_open);
            self.ps(node, &at);
            self.p32(node + 0x18, flags);
            let edges = if count == 0 { 0 } else { self.below(if i < count { degree + 1 } else { 5 }) };
            let first = self.list(edges, 0x10, 0xC, |w, edge| {
                let to = nodes + 0x2C * w.below(count);
                let cost = match w.below(8) {
                    0 => FAR,
                    1 => w.x(10.0),
                    _ if grid => (w.below(5) as f32).to_bits(),
                    _ => w.within(0.0, 20.0).to_bits(),
                };
                w.ps(edge, &[to, cost]);
            });
            self.p32(node + 0x28, first);
        }
        let (position, at) = (self.new_(12), self.xs::<3>(20.0));
        self.ps(position, &at);
        case(&[(3, graph), (4, position)], &[])
    }
    fn environment(&mut self) -> Case {
        self.manager();
        let (mut ids, mut revisions) = (vec![9], vec![self.word() & 0xFFFF]);
        for i in 0..4 {
            let (id, revision) = (self.below(5), self.revision());
            self.p32(MANAGER + 0x4E8 + 0x14 * i, id);
            self.p16(MANAGER + 0x4E4 + 0x14 * i, revision);
            ids.push(id);
            revisions.push(revision.into());
        }
        case(&[(3, MANAGER), (4, self.new_(4)), (5, self.pick(&ids)), (6, self.pick(&revisions))], &[])
    }
    fn audible(&mut self) -> Case {
        let (cue, count) = (self.new_(0xB0), self.below(5));
        let streams = self.new_(4 * count + 4);
        let [silent, inaudible] = [10; 2].map(|n| self.one_in(n));
        let (flags, state, gains) = (self.flags(0x0100_0000, silent), self.flags(0xC00, inaudible), self.gains::<6>());
        let first = if self.one_in(12) { 0 } else { streams };
        self.ps(cue, &[flags, state]);
        self.ps(cue + 0x10, &[count, first]);
        self.ps(cue + 0x90, &gains);
        for i in 0..count {
            let (stream, any) = (self.new_(8), self.word());
            let state = self.pick(&[0x100, 0x1000, 0x1100, any, any & !0x1100]);
            self.p32(stream + 4, state);
            self.p32(streams + 4 * i, stream);
        }
        case(&[(3, cue)], &[])
    }
    fn doppler(&mut self) -> Case {
        self.manager();
        self.listeners();
        let (cue, settings) = (self.new_(0x1E4), self.new_(0x40));
        let listener = self.pick(&[0, 1, 2, 3, 0, 1, 2, NONE]);
        let (other, factor, revision) = (if self.one_in(15) { self.word() } else { 0 }, self.gain(), self.revision());
        self.p32(cue + 0x198, listener);
        self.p32(cue + 0x1E0, other);
        self.p32(cue + 0x11C, settings);
        self.p32(settings + 0x34, factor);
        self.p16(cue + 0xE8, revision);
        let (at, mut velocity) = (self.beside(MANAGER + 0x8C + 0x40 * (listener & 3), 9.0), self.xs::<3>(60.0));
        if self.one_in(8) {
            velocity = [0, 4, 8].map(|i| self.g32(MANAGER + 0x19C + 0xC * (listener & 3) + i));
            let old = self.pick(&[0, 0x8000_0000]);
            self.p32(cue + 0xF8, old);
        }
        self.ps(cue + 0x38, &at);
        self.ps(cue + 0x74, &velocity);
        case(&[(3, cue)], &[])
    }
    fn moving_cue(&mut self) -> (u32, u32) {
        let (cue, owner) = (self.new_(0x1E4), self.new_(0x50));
        let [direction, at, last, velocity] = [1.0, 50.0, 50.0, 10.0].map(|most| self.xs::<3>(most));
        let (has_owner, speed) = (!self.one_in(10), self.x(10.0));
        self.p32(cue + 0x24, if has_owner { owner } else { 0 });
        self.ps(owner + 0x40, &direction);
        self.ps(cue + 0x38, &at);
        self.ps(cue + 0x68, &last);
        self.ps(cue + 0x74, &velocity);
        self.p32(cue + 0x1DC, speed);
        (cue, owner)
    }
    fn velocity(&mut self) -> Case {
        let (cue, _) = self.moving_cue();
        let mut flags = self.word() & !0x60_1003 | self.pick(&[1, 0x1000, 0x1001, 1, 0]);
        for (n, bit) in [(3, 0x40_0000), (20, 0x20_0000), (20, 2)] {
            flags |= if self.one_in(n) { bit } else { 0 };
        }
        self.p32(cue, flags);
        if self.one_in(4) {
            // It stands still, and did, or not quite.
            let at = [0x38, 0x3C, 0x40].map(|offset| self.g32(cue + offset));
            self.ps(cue + 0x68, &at);
            self.ps(cue + 0x74, &[0; 3]);
            if self.one_in(2) {
                let (i, x) = (self.below(3), self.x(1.0));
                self.p32(cue + 0x74 + 4 * i, x);
            }
        }
        let any = [self.x(1.0), self.within(0.001, 0.1).to_bits()];
        let seconds = self.pick(&[0x3C88_8889, 0x3D08_8889, 0, 0x8000_0000, any[0], any[1], any[1]]);
        case(&[(3, cue)], &[self.number(seconds)])
    }
    fn set_velocity(&mut self) -> Case {
        let (cue, owner) = self.moving_cue();
        let mut velocity = self.xs::<3>(5.0);
        if self.one_in(3) {
            [velocity[0], velocity[1]] = [0; 2].map(|_: u32| self.pick(&[0, 0x8000_0000]));
        }
        let singles = velocity.map(|x| self.number(x));
        let mut old = velocity;
        if self.one_in(3) {
            // What a speed along the direction gives.
            let [x, y, z] = velocity.map(f32::from_bits);
            let speed = if x == 0.0 && y == 0.0 { z } else { z.mul_add(z, x.mul_add(x, y * y)).sqrt() };
            old = [0x40, 0x44, 0x48].map(|offset| (self.gf(owner + offset) * speed).to_bits());
        }
        if self.one_in(2) {
            self.ps(cue + 0x74, &old);
            if self.one_in(3) {
                let (i, x) = (self.below(3), self.x(5.0));
                self.p32(cue + 0x74 + 4 * i, x);
            }
        }
        case(&[(3, cue), (7, self.pick(&[0, 1, 1, 255, 0x100]))], &singles)
    }
    fn pitch_sum(&mut self) -> Case {
        let cue = self.new_(0x1E4);
        let is_new = !self.one_in(10);
        let (flags, revision, count) = (self.flags(0x100, is_new), self.revision(), self.below(6));
        let mut values = Vec::new();
        let first = self.list(count, 0x1C, 0x18, |w, variable| {
            values.push(w.x(10.0));
            w.p32(variable + 8, *values.last().unwrap());
        });
        let sum = values.iter().rev().fold(0.0, |sum, &x| sum + f32::from_bits(x));
        let old = if self.one_in(3) { sum.to_bits() } else { self.x(10.0) };
        self.p32(cue, flags);
        self.p32(cue + 0x1BC, first);
        self.p32(cue + 0xF0, old);
        self.p16(cue + 0xE8, revision);
        case(&[(3, cue)], &[])
    }
    fn volume_product(&mut self) -> Case {
        let cue = self.new_(0x1E4);
        let is_new = !self.one_in(10);
        let (flags, revision, count, old) = (self.flags(0x80, is_new), self.revision(), self.below(4), self.gain());
        let first = self.list(count, 0x1C, 0x18, |w, variable| {
            let volume = match w.below(8) {
                0 => w.near((-100f32).to_bits()),
                1 => w.pick(&[0, (-100f32).to_bits(), 10f32.to_bits(), (-10f32).to_bits()]),
                2 => w.x(200.0),
                _ => w.within(-100.0, 12.0).to_bits(),
            };
            w.p32(variable + 8, volume);
        });
        self.p32(cue, flags);
        self.p32(cue + 0x1B8, first);
        self.p32(cue + 0x94, old);
        self.p16(cue + 0x8C, revision);
        case(&[(3, cue)], &[])
    }
    fn envelope(&mut self, cue: u32, envelope: u32) {
        let count = self.below(6) + 2;
        let mut x = 0.0;
        let mut xs: Vec<f32> = (0..count + 4).map(|_| {
            let point = x;
            x += if self.one_in(10) { 0.0 } else { self.within(0.05, 2.0) };
            point
        }).collect();
        let last = xs[count as usize - 1];
        if self.one_in(25) {
            let i = self.below(count);
            xs[i as usize] = f32::NAN;
        }
        let (at, ys) = (self.new_(4 * count + 16), self.new_(4 * count + 16));
        self.pf(at, &xs);
        let gains = self.gains::<12>();
        self.ps(ys, &gains[..count as usize + 4]);
        let start = if self.one_in(30) { self.x(3.0) } else { self.within(0.0, 3.0).to_bits() };
        let into = if self.one_in(5) { let i = self.below(count); xs[i as usize] } else { self.within(-0.2, last) };
        let time = f32::from_bits(start) + into;
        let end = match self.below(10) {
            0 => time,
            1 => f32::from_bits(self.x(5.0)),
            _ => time + self.within(-0.5, 0.5),
        };
        let (stream, cursor) = (self.stream_with_revisions(), if self.one_in(2) { 0 } else { self.below(count) });
        let equal = gains[count as usize - 1];
        for offset in [0xA0, 0xBC] {
            let old = if self.one_in(3) { equal } else { self.gain() };
            self.p32(stream + offset, old);
        }
        self.pf(cue + 0x150, &[time]);
        self.ps(envelope + 4, &[stream, start, end.to_bits(), count, cursor, at, ys]);
    }
    fn stream_with_revisions(&mut self) -> u32 {
        let stream = self.new_(0xC0);
        for offset in [0x90, 0xB0] {
            let revision = self.revision();
            self.p16(stream + offset, revision);
        }
        stream
    }
    fn envelope_case(&mut self) -> Case {
        let (cue, envelope) = (self.new_(0x1E4), self.new_(0x20));
        self.envelope(cue, envelope);
        case(&[(3, cue), (4, envelope)], &[])
    }
    fn step(&mut self, envelope: u32) -> Case {
        let cue = self.new_(0x1E4);
        for offset in [0x15C, 0x17C] {
            let stream = self.stream_with_revisions();
            self.p32(cue + offset, stream);
        }
        self.envelope(cue, cue + envelope);
        case(&[(3, cue)], &[])
    }
    fn pitch_step(&mut self) -> Case {
        self.step(0x178)
    }
    fn volume_step(&mut self) -> Case {
        self.step(0x158)
    }
    fn fade(&mut self) -> Case {
        let (cue, gain) = (self.new_(0x1E4), self.new_(4));
        let (state, kind, any) = (self.pick(&[4, 8, 4, 8, 2]), self.pick(&[0, 1, 2, 0, 1, 2, 3, NONE]), self.within(0.01, 5.0));
        let (start, duration) = (self.within(0.0, 20.0), self.pick(&[0.0, 1.0, any, any]));
        let end = start + duration;
        let time = match self.below(8) {
            0 => start.to_bits(),
            1 => end.to_bits(),
            2 => self.near(end.to_bits()),
            3 => self.x(20.0),
            _ => (start + duration * self.within(0.0, 1.0)).to_bits(),
        };
        self.p32(cue + 4, state);
        self.p32(cue + 0xFC, kind);
        self.pf(cue + 0x100, &[start, end]);
        if self.one_in(25) {
            let (i, x) = (self.below(2), self.x(20.0));
            self.p32(cue + 0x100 + 4 * i, x);
        }
        self.p32(cue + 0x150, time);
        case(&[(3, cue), (4, gain)], &[])
    }
    fn cue_with_variables(&mut self) -> (u32, u32) {
        let (cue, ids) = (self.new_(0x1E4), [self.word(), self.word(), self.word()]);
        for first in [0x1B8, 0x1BC, 0x1C0] {
            let count = self.below(4);
            let list = self.list(count, 0x1C, 0x18, |w, variable| {
                let (curve, xs) = w.curve();
                let (id, value, cursor) = (w.pick(&ids), w.x(10.0), w.below(xs.len() as u32));
                w.ps(variable, &[id, value]);
                w.p32(variable + 0xC, cursor);
                w.p32(variable + 0x14, curve);
            });
            self.p32(cue + first, list);
        }
        let any = self.word();
        (cue, self.pick(&[ids[0], ids[1], ids[2], any]))
    }
    fn get_variable(&mut self) -> Case {
        let (cue, id) = self.cue_with_variables();
        case(&[(3, cue), (4, id)], &[])
    }
    fn set_variable(&mut self) -> Case {
        let (cue, id) = self.cue_with_variables();
        let x = self.x(10.0);
        case(&[(3, cue), (4, id)], &[self.number(x)])
    }
    /// A manager's table of cues. Returns it, an ID, a category and a value that
    /// some of the cues have.
    fn table(&mut self) -> (u32, u32, u32, u32) {
        let (manager, count, value) = (self.new_(0x40), self.pick(&[1, 3, 7]), self.gain());
        let buckets = self.new_(4 * count);
        self.ps(manager + 0x38, &[buckets, count]);
        self.ps(buckets, &[0; 7][..count as usize]);
        let (categories, mut ids) = ([self.word(), self.word()], vec![self.word()]);
        for _ in 0..self.below(10) {
            let (cue, id) = (self.new_(0x1E4), self.word());
            let bucket = buckets + 4 * (id % count);
            let next = self.g32(bucket);
            self.p32(cue + 0x10C, id);
            self.p32(cue + 0x1C, next);
            self.p32(bucket, cue);
            let [own, other] = [5; 2].map(|n| self.one_in(n));
            let (flags, category) = (self.flags(0x200, own), self.pick(&categories));
            self.p32(cue, flags);
            self.p32(cue + 0x1E0, if other { 5 } else { 0 });
            self.p32(cue + 0x118, category);
            for (revision, set) in [(0x8C, 0x90), (0xE8, 0xEC)] {
                let (count, old) = (self.revision(), if self.one_in(5) { value } else { self.gain() });
                self.p16(cue + revision, count);
                self.p32(cue + set, old);
            }
            ids.push(id);
        }
        (manager, self.pick(&ids), self.pick(&categories), value)
    }
    fn find(&mut self) -> Case {
        let (manager, id, ..) = self.table();
        case(&[(3, manager), (4, id)], &[])
    }
    fn all_volume(&mut self) -> Case {
        let (manager, _, _, value) = self.table();
        let message = self.new_(8);
        self.p32(message, value);
        case(&[(3, manager), (4, message)], &[])
    }
    fn category_volume_command(&mut self) -> Case {
        let (manager, _, category, value) = self.table();
        let message = self.new_(8);
        self.ps(message, &[category, value]);
        case(&[(3, manager), (4, message)], &[])
    }
    fn cue_command(&mut self) -> Case {
        let (manager, id, _, value) = self.table();
        let (message, at) = (self.new_(8), self.new_(4));
        self.p32(message + 4, id);
        self.p32(at, value);
        case(&[(3, manager), (4, message), (5, at)], &[])
    }
    fn push(&mut self) -> Case {
        let (source, unused) = (self.new_(0x30), self.word());
        let (new, last) = (self.gains::<2>(), self.gains::<2>());
        for (i, (new_at, last_at)) in [(0x20, 0x18), (0x24, 0x14)].into_iter().enumerate() {
            let same = self.one_in(3);
            self.p32(source + new_at, new[i]);
            self.p32(source + last_at, if same { new[i] } else { last[i] });
        }
        for at in [0xC, 0x10] {
            let cue = self.new_(0xF0);
            for (i, (revision, set)) in [(0x8C, 0x90), (0xE8, 0xEC)].into_iter().enumerate() {
                let (count, old) = (self.revision(), if self.one_in(4) { new[i] } else { self.gain() });
                self.p16(cue + revision, count);
                self.p32(cue + set, old);
            }
            let is_there = !self.one_in(5);
            self.p32(source + at, if is_there { cue } else { 0 });
        }
        case(&[(3, unused), (4, source)], &[])
    }
    fn setter(&mut self) -> Case {
        let (stream, x) = (self.stream_with_revisions(), self.x(10.0));
        for offset in (0x94..0xC0).step_by(4).filter(|&offset| offset != 0xB0) {
            let old = if self.one_in(3) { x } else { self.x(10.0) };
            self.p32(stream + offset, old);
        }
        case(&[(3, stream)], &[self.number(x)])
    }
    fn region(&mut self) -> Case {
        let (stream, asset, region, count) = (self.new_(0x90), self.new_(8), self.new_(0x28), self.below(5));
        let [has_asset, has_region] = [5; 2].map(|n| !self.one_in(n));
        self.p32(asset + 4, count);
        self.p32(stream + 0x10, if has_asset { asset } else { 0 });
        self.p32(stream + 0x84, if has_region { region } else { 0 });
        let any = self.below(7);
        let index = self.pick(&[0, count, count.wrapping_sub(1), any]);
        let ends = self.xs::<2>(10.0).map(|x| self.number(x));
        case(&[(3, stream), (4, index)], &ends)
    }
    /// A category in a tree.
    fn category(&mut self) -> u32 {
        let mut parent = 0;
        for _ in 0..self.below(4) + 1 {
            let (category, gains, octaves) = (self.new_(0x74), self.gains::<5>(), self.xs::<2>(1.0));
            let [volume, pitch] = [0; 2].map(|_: u32| if self.one_in(3) { self.revision() } else { self.below(2) as u16 });
            self.p32(category + 0x28, parent);
            self.p16(category + 0x42, volume);
            self.p16(category + 0x66, pitch);
            self.ps(category + 0x48, &gains);
            self.ps(category + 0x68, &octaves);
            parent = category;
        }
        if self.one_in(3) {
            for (seen, own) in [(0x40, 0x42), (0x64, 0x66)] {
                let sum = self.tree_sum(parent, own);
                self.p16(parent + seen, sum);
            }
        }
        parent
    }
    fn tree_sum(&self, category: u32, own: u32) -> u16 {
        std::iter::successors(Some(category), |&c| Some(self.g32(c + 0x28)).filter(|&c| c != 0))
            .fold(0, |sum, c| sum.wrapping_add(self.g16(c + own)))
    }
    fn category_case(&mut self) -> Case {
        let category = self.category();
        case(&[(3, category)], &[])
    }
    /// A stream with its cue, and that one's category. There are two ways to have one,
    /// and a cue can have both, with a category each, or none.
    fn stream(&mut self) -> (u32, u32, Option<u32>) {
        self.manager();
        let (stream, cue, categories) = (self.new_(0xF0), self.new_(0x1E4), [self.category(), self.category()]);
        let (first, second) = (self.new_(0xC), self.new_(0x5C));
        let has_cue = !self.one_in(25);
        let there = [(first + 8, 2, categories[0]), (second + 0x58, 5, categories[1])].map(|(at, n, category)| {
            let is_there = self.below(n) != 0;
            self.p32(at, if is_there { category } else { 0 });
            is_there
        });
        let linked = [(0x1E0, 3, first), (0x120, 6, second)].map(|(at, n, object)| {
            let is_there = self.below(n) != 0;
            self.p32(cue + at, if is_there { object } else { 0 });
            is_there
        });
        self.p32(stream + 0x40, if has_cue { cue } else { 0 });
        (stream, cue, (0..2).find(|&i| there[i] && linked[i]).map(|i| categories[i]))
    }
    /// Says the stream has seen the revisions, but maybe for one.
    fn seen(&mut self, stream: u32, watched: &[(u32, u32)], category: Option<(u16, u32)>) {
        if self.one_in(3) {
            return;
        }
        for &(revision, seen) in watched {
            let revision = self.g16(revision);
            self.p16(stream + seen, revision);
        }
        let last = category.map(|(sum, seen)| {
            self.p16(stream + seen, sum);
            seen
        });
        if !self.one_in(4) {
            let places: Vec<u32> = watched.iter().map(|w| w.1).chain(last).collect();
            let (place, revision) = (self.pick(&places), self.revision());
            self.p16(stream + place, revision);
        }
    }
    /// What the original computes for this case, at `place`. Nothing stays changed.
    fn outcome(&mut self, function: Function, case: &Case, place: u32) -> u32 {
        let (before, mut c) = (self.save(), self.context(function, case));
        self.run(function, &mut c, false, false);
        let result = self.g32(place);
        self.restore(&before);
        result
    }
    fn gain_case(&mut self) -> Case {
        let (stream, cue, category) = self.stream();
        for (at, count) in [(MANAGER + 0xC, 3), (cue + 0x90, 7), (cue + 0xE0, 1), (stream + 0x94, 5)] {
            for i in 0..count {
                let gain = if self.one_in(3) { 1f32.to_bits() } else { self.gain() };
                self.p32(at + 4 * i, gain);
            }
        }
        let (any, limit) = (self.word(), self.near(0x3CA3_D70A));
        let (state, dry, wet) = (self.pick(&[0x100, 0x1000, any, 1]), self.gain(), self.gain());
        let (dry, wet) = (self.pick(&[dry, dry, limit, 0x3CA3_D70A]), self.pick(&[wet, self.g32(cue + 0xE0)]));
        self.p32(stream + 4, state);
        self.ps(stream + 0x34, &[dry, wet]);
        if self.one_in(12) {
            self.p16(stream + 0x90, 0xFFFF);
        }
        let sum = category.map(|category| (self.tree_sum(category, 0x42), 0x26));
        self.seen(stream, &[(MANAGER + 8, 0x1C), (cue + 0x8C, 0x22), (stream + 0x90, 0x1E), (cue + 0xCE, 0x20)], sum);
        let case = case(&[(3, stream)], &[]);
        if self.one_in(3) {
            // It has these values, but for the revisions.
            let (dry, wet) = (self.outcome(Function::StreamGain, &case, stream + 0x34), self.g32(cue + 0xE0));
            self.ps(stream + 0x34, &[dry, wet]);
        }
        case
    }
    fn pitch_case(&mut self) -> Case {
        let (stream, cue, category) = self.stream();
        for at in [MANAGER + 0x1C, cue + 0xEC, stream + 0xB4] {
            for i in 0..3 {
                let octaves = if self.one_in(2) { 0 } else { self.x(3.0) };
                self.p32(at + 4 * i, octaves);
            }
        }
        let (doppler, any) = (if self.one_in(3) { 0 } else { self.x(1.0) }, self.word());
        self.p32(cue + 0xF8, doppler);
        let sum = category.map(|category| (self.tree_sum(category, 0x66), 0x2C));
        self.seen(stream, &[(MANAGER + 0x18, 0x2E), (cue + 0xE8, 0x2A), (stream + 0xB0, 0x28)], sum);
        let case = case(&[(3, stream), (4, self.pick(&[48000, 44100, 32000, any, 0]))], &[]);
        if self.one_in(3) {
            let frequency = self.outcome(Function::StreamPitch, &case, stream + 0x3C);
            self.p32(stream + 0x3C, frequency);
        }
        case
    }
    fn delta(&mut self) -> Case {
        let (stream, any) = (self.new_(0xD0), self.word());
        let size = self.pick(&[0x4000, 0x10000, any, any & 0xF_FFFF | 1]);
        let old = if size == 0 { 0 } else { any % size };
        let next = self.word();
        let next = self.pick(&[old, next % size.max(1), next]);
        self.p32(stream + 0xC0, old);
        case(&[(3, stream), (4, any), (5, self.word()), (6, next), (7, size)], &[])
    }
    fn sync(&mut self) -> Case {
        let (stream, a, b, count) = (self.new_(0x84), self.new_(0x10), self.new_(0x14), self.pick(&[0, 1, 2, 3, 5, 8]));
        let at = self.new_(4 * count + 4);
        let mut points: Vec<u32> = (0..=count).map(|_| {
            let (any, shift) = (self.word(), self.below(25));
            self.pick(&[any >> shift, any % 100, any % 100])
        }).collect();
        if !self.one_in(3) {
            points.sort_unstable();
        }
        self.ps(at, &points);
        self.p32(stream + 0x80, a);
        self.p32(a + 0xC, b);
        self.p32(b + 0x10, at);
        points.extend([100, NONE, 0, 50]);
        case(&[(3, stream), (4, count), (5, self.word()), (6, self.pick(&points)), (7, self.pick(&points))], &[])
    }
    fn group(&mut self) -> Case {
        let (group, table, count, buckets) = (self.new_(0x1C), self.new_(8), self.below(6), self.pick(&[1, 3, 5]));
        let (ids, tables, at) = (self.new_(4 * count + 4), self.new_(4 * count + 4), self.new_(4 * buckets));
        self.ps(at, &[0; 5][..buckets as usize]);
        self.ps(table, &[at, buckets]);
        self.p32(group + 4, count);
        self.p32(group + 8, ids);
        let (channels, rate, shift) = (self.pick(&[1, 2, 6]), self.pick(&[48000, 44100, 32000]), self.below(20) + 8);
        let bytes = self.below(1 << shift) & !15;
        for i in 0..=count {
            let id = self.word();
            self.p32(ids + 4 * i, id);
            self.p32(tables + 4 * i, table);
            if self.one_in(20) || i == count {
                continue;
            }
            let (wave, bucket) = (self.new_(0x40), at + 4 * (id % buckets));
            let next = self.g32(bucket);
            self.p32(wave, id);
            self.p32(wave + 0xC, next);
            self.p32(bucket, wave);
            let rows = self.below(12);
            let fields = [
                (0x24, if self.one_in(25) { 0 } else { 9 }),
                (0x30, if self.one_in(25) { self.pick(&[3, 0]) } else { channels }),
                (0x38, if self.one_in(25) { self.pick(&[22050, 0]) } else { rate }),
                (0x3C, bytes + self.pick(&[0, 0, 16, 16 * channels, 16 * channels * rows])),
            ];
            fields.into_iter().for_each(|(offset, value)| self.p32(wave + offset, value));
        }
        case(&[(3, group), (4, self.below(count.max(1))), (5, tables)], &[])
    }
    fn voices(&mut self) -> Case {
        let voice = |w: &mut Self| {
            let (stream, cue, asset) = (w.new_(0x54), w.new_(0x9C), w.new_(0x3C));
            let (any, gains) = (w.word(), w.gains::<2>());
            let fields = [
                (stream + 0xC, w.pick(&[0, 1, 0x800, 0x7FE, any])),
                (stream + 0x10, w.pick(&[asset, asset, 0])),
                (stream + 0x34, w.pick(&[0, 0x8000_0000, 0x3F80_0000, gains[0]])),
                (stream + 0x40, w.pick(&[cue, cue, 0])),
                (stream + 0x48, w.pick(&[1, 2, any])),
                (stream + 0x50, w.pick(&[1, 2, any])),
                (cue + 0x98, w.pick(&[0, 0x3F80_0000, gains[1]])),
                (asset + 0x38, w.pick(&[48000, 44100, 0, any])),
            ];
            fields.into_iter().for_each(|(at, value)| w.p32(at, value));
            stream
        };
        let streams = [voice(self), voice(self)];
        case(&[(3, self.word()), (4, self.pick(&[0, 1, 2, 3, 4, 5, 6, NONE])), (5, streams[0]), (6, streams[1])], &[])
    }
    fn route(&mut self) -> Case {
        let table = self.new_(0xA00);
        self.p32(ROUTES, table);
        case(&[(3, self.below(512)), (4, self.below(32))], &[])
    }
    fn image(&mut self) -> Case {
        let (count, header, layout) = (self.pick(&[0, 1, 3, 6, 9]), self.pick(&[0x34, 0x100]), self.new_(0x20));
        let file = self.new_(header + 0x28 * count + 0x20);
        let magic = if self.one_in(12) { self.pick(&[*b"\x7fEMF", *b"\x7fFLF", *b"\0ELF"]) } else { *b"\x7fELF" };
        let machine = if self.one_in(12) { 0x15 } else { 0x17 };
        self.put(file, &magic);
        self.p16(file + 0x12, machine);
        self.p32(file + 0x20, header);
        self.p16(file + 0x30, count as u16);
        for i in 0..count {
            let (kind, flags, size) = (self.pick(&[1, 8, 1, 0, 9]), self.pick(&[2, 6, 3, 0, 1, 7]), self.below(0x3000));
            let (address, offset) = (self.below(0x4000), 0x80 + self.below(0x4000));
            let size = if self.one_in(3) { 0 } else { size };
            self.ps(file + header + 0x28 * i + 4, &[kind, flags, address, offset, size]);
        }
        case(&[(3, file), (4, layout)], &[])
    }
    fn clamp(&mut self) -> Case {
        let [x, low, high] = [self.x(10.0), self.x(2.0), self.x(2.0)];
        let x = self.pick(&[x, x, low, high]);
        let singles = [x, low, high].map(|x| self.number(x));
        case(&[], &singles)
    }
}

// ==== every function, with random cases =======================================

/// How many cases: more in release builds. `FUZZ_PART=n` makes it one in n.
fn cases(weight: u32) -> u32 {
    let part = std::env::var("FUZZ_PART").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
    (weight * if cfg!(debug_assertions) { 2 } else { 25 } / part).max(100)
}

fn fuzz(function: Function, weight: u32, make: fn(&mut World) -> Case) {
    let mut w = World::new(function as u64);
    let (count, mut results, mut stores) = (cases(weight), std::collections::BTreeSet::new(), 0);
    for _ in 0..count {
        w.reset();
        let case = make(&mut w);
        let before = w.save();
        let c = w.compare(function, &case);
        if returns(function) != Returns::Nothing && results.len() < 2 {
            results.insert(if returns(function) == Returns::F1 { c.fpr[1].to_bits() } else { c.gpr[3] });
        }
        stores += u32::from(w.save() != before);
    }
    // The cases have to get somewhere.
    let only_reads = matches!(function, Function::CueAudibleGain | Function::CueGetVariable | Function::FindCue
        | Function::NextSyncPoint | Function::VoicePriority | Function::ClampFloat);
    if only_reads { assert_eq!(stores, 0) } else { assert!(stores > count / 5, "{stores} of {count} cases wrote anything") }
    assert!(results.len() > 1 || returns(function) == Returns::Nothing, "always the same result");
    if function == Function::SpeakerPan {
        assert!(w.calls > 0);
    }
    println!("{function:?}: {count} cases, no difference; {stores} of them write, {} calls", w.calls);
    w.finish();
}

macro_rules! fuzz {
    ($($name:ident: $function:ident, $weight:literal, $make:ident;)*) => {
        /// All of them, with what makes their cases.
        const ALL: [(Function, fn(&mut World) -> Case); 45] = [$((Function::$function, World::$make)),*];
        $(
            #[test]
            #[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
            fn $name() {
                fuzz(Function::$function, $weight, World::$make);
            }
        )*
    };
}
fuzz! {
    fuzz_dry_matrix_diagonal: DryMatrixDiagonal, 500, matrix;
    fuzz_wet_vector_fill: WetVectorFill, 500, matrix;
    fuzz_speaker_pan: SpeakerPan, 4000, pan;
    fuzz_curve_evaluate: CurveEvaluate, 5000, curve_case;
    fuzz_blend_paths: BlendPaths, 1000, blend;
    fuzz_nearest_portal: NearestPortal, 3000, nearest;
    fuzz_portal_distances: PortalDistances, 2500, portals;
    fuzz_find_listener_environment: FindListenerEnvironment, 500, environment;
    fuzz_cue_audible_gain: CueAudibleGain, 1200, audible;
    fuzz_stream_gain: StreamGain, 5000, gain_case;
    fuzz_category_volume: CategoryVolume, 1200, category_case;
    fuzz_cue_doppler: CueDoppler, 2500, doppler;
    fuzz_cue_velocity: CueVelocity, 2500, velocity;
    fuzz_cue_set_velocity: CueSetVelocity, 2500, set_velocity;
    fuzz_cue_pitch_sum: CuePitchSum, 1200, pitch_sum;
    fuzz_cue_volume_product: CueVolumeProduct, 1500, volume_product;
    fuzz_envelope_evaluate: EnvelopeEvaluate, 3000, envelope_case;
    fuzz_envelope_pitch_step: EnvelopePitchStep, 1500, pitch_step;
    fuzz_envelope_volume_step: EnvelopeVolumeStep, 1500, volume_step;
    fuzz_cue_fade: CueFade, 2500, fade;
    fuzz_stream_pitch: StreamPitch, 4000, pitch_case;
    fuzz_category_pitch: CategoryPitch, 1200, category_case;
    fuzz_cue_get_variable: CueGetVariable, 800, get_variable;
    fuzz_cue_set_variable: CueSetVariable, 2000, set_variable;
    fuzz_find_cue: FindCue, 800, find;
    fuzz_set_all_volume: SetAllVolume, 1000, all_volume;
    fuzz_set_category_volume: SetCategoryVolume, 1200, category_volume_command;
    fuzz_set_cue_volume: SetCueVolume, 1000, cue_command;
    fuzz_set_cue_pitch: SetCuePitch, 1000, cue_command;
    fuzz_push_volume_pitch: PushVolumePitch, 1500, push;
    fuzz_stream_set_98: StreamSet98, 500, setter;
    fuzz_stream_set_9c: StreamSet9C, 500, setter;
    fuzz_stream_set_a0: StreamSetA0, 500, setter;
    fuzz_stream_set_b4: StreamSetB4, 500, setter;
    fuzz_stream_set_b8: StreamSetB8, 500, setter;
    fuzz_stream_set_bc: StreamSetBC, 500, setter;
    fuzz_select_region: SelectRegion, 600, region;
    fuzz_play_position_delta: PlayPositionDelta, 1000, delta;
    fuzz_next_sync_point: NextSyncPoint, 2500, sync;
    fuzz_streams_in_step: StreamsInStep, 2500, group;
    fuzz_voice_priority: VoicePriority, 3000, voices;
    fuzz_route_clear: RouteClear, 500, route;
    fuzz_route_set: RouteSet, 500, route;
    fuzz_spu_image_layout: SpuImageLayout, 1200, image;
    fuzz_clamp_float: ClampFloat, 1000, clamp;
}

/// The comparison itself: any one thing that is wrong is seen, for each function.
#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn a_wrong_result_is_caught() {
    let mut w = World::new(1);
    for (function, make) in ALL {
        for harm in [Harm::Result, Harm::Kept, Harm::Memory, Harm::Stack, Harm::Store, Harm::Call] {
            w.reset();
            w.new_(16);
            let case = make(&mut w);
            let result = w.try_compare(function, &case, harm);
            assert_eq!(result.is_ok(), harm == Harm::Result && returns(function) == Returns::Nothing, "{function:?}, {harm:?}");
        }
    }
    let functions: std::collections::BTreeSet<u32> = ALL.iter().map(|f| f.0 as u32).collect();
    assert_eq!(functions.len(), 45);
}

// ==== the examples of the document ============================================

impl World {
    /// Runs a function and returns r3, f1 as a single, and these words.
    #[track_caller]
    fn sees<const N: usize>(&mut self, function: Function, words: &[(usize, u32)], singles: &[f64], at: [u32; N]) -> (u32, u32, [u32; N]) {
        let c = self.compare(function, &case(words, singles));
        (c.gpr[3] as u32, (c.fpr[1] as f32).to_bits(), at.map(|at| self.g32(at)))
    }
}

#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn speaker_pan_as_documented() {
    const Q: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const ONE: u32 = 0x3F80_0000;
    let mut w = World::new(2);
    let speakers = [[-Q, 0.0, Q], [Q, 0.0, Q], [0.0, 0.0, 1.0], [-Q, 0.0, -Q], [Q, 0.0, -Q], [-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    for (channels, position, expected) in [
        (2, [0.0, 0.0, 5.0], [ONE, ONE, 0, 0, 0, 0, 0]),
        (2, [0.0, 9.0, 0.0], [ONE, ONE, 0, 0, 0, 0, 0]),
        (2, [5.0, 0.0, 0.0], [0, ONE, 0, 0, 0, 0, 0]),
        (2, [3.0, 0.0, 4.0], [0x3F0C_02D3, ONE, 0, 0, 0, 0, 0]),
        (5, [0.0, 0.0, 5.0], [0x3F35_04F3, 0x3F35_04F3, ONE, 0, 0, 0, 0]),
        (5, [3.0, 0.0, 4.0], [0x3E12_4923, 0x3F7F_FFFF, 0x3F4E_E115, 0, 0, 0, 0]),
        (7, [3.0, 0.0, 4.0], [0x3E12_4923, 0x3F7F_FFFF, 0x3F4E_E115, 0, 0, 0, 0x3F1B_28D0]),
        (7, [0.01, 5.0, 0.01], [ONE; 7]),
        (7, [0.011, 5.0, 0.0], [0, 0x3F35_04F3, 0, 0, 0x3F35_04F3, 0, ONE]),
        (7, [0.0, 5.0, -0.02], [0, 0, 0, ONE, ONE, 0, 0]),
    ] {
        w.reset();
        for (i, speaker) in (0..).zip(speakers) {
            w.pf(MANAGER + 0x330 + 12 * i, &speaker);
        }
        let (at, gains) = (w.zeros(12), w.zeros(0x20));
        w.pf(at, &position);
        let out = std::array::from_fn(|i| gains + 4 * i as u32);
        let (.., seen) = w.sees(Function::SpeakerPan, &[(3, MANAGER), (4, gains), (5, at), (6, 0), (7, channels)], &[], out);
        assert_eq!(seen, expected, "{channels} channels, {position:?}");
    }
    w.finish();
}

#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn curves_and_envelopes_as_documented() {
    let mut w = World::new(3);
    let (three, four) = ((&[0.0, 1.0, 3.0][..], &[0.0, 10.0, -6.0][..]), (&[0.0, 1.0, 1.0, 3.0][..], &[0.0, 10.0, 20.0, 30.0][..]));
    for ((xs, ys), flags, cursor, x, value, after) in [
        (three, 0, 0, -1.0, 0, 0),
        (three, 0, 0, 0.25, 0x4020_0000, 0),
        (three, 0, 2, 0.25, 0x4020_0000, 0),
        (three, 0, 0, 2.0, 0x4000_0000, 1),
        (three, 0, 2, 2.0, 0x4000_0000, 1),
        (three, 0, 1, 1.0, 0x4120_0000, 1),
        (three, 0, 0, 9.0, 0xC0C0_0000, 2),
        (three, 0, 1, f64::NAN, 0, 0),
        (three, 0x1000_0000, 0, 2.5, 0xC2C0_0000, 0),
        (four, 0, 0, 1.0, 0x4120_0000, 0),
        (four, 0, 1, 1.0, 0x7FC0_0000, 1),
        (four, 0, 2, 1.0, 0x41A0_0000, 2),
    ] {
        w.reset();
        let (curve, at, to, here) = (w.zeros(0x24), w.zeros(16), w.zeros(16), w.zeros(4));
        w.pf(at, xs);
        w.pf(to, ys);
        w.ps(curve, &[flags, xs.len() as u32]);
        w.ps(curve + 0x18, &[2.5f32.to_bits(), at, to]);
        w.p32(here, cursor);
        let (_, f1, seen) = w.sees(Function::CurveEvaluate, &[(4, curve), (5, here)], &[x], [here]);
        assert_eq!((f1, seen), (value, [after]), "{x} from {cursor}");
    }
    for (time, value, after) in [
        (0.0, 0x3F80_0000, 0), (0.5, 0x3F20_0000, 1), (1.0, 0x3F00_0000, 1), (1.5, 0x3EC0_0000, 2), (2.0, 0x3E80_0000, 2), (2.5, 0, 3), (3.0, 0, 3),
    ] {
        w.reset();
        let (cue, envelope, at, to) = (w.zeros(0x1E4), w.zeros(0x20), w.zeros(20), w.zeros(20));
        w.pf(at, &[0.0, 1.0, 2.0, 3.0]);
        w.pf(to, &[1.0, 0.5, 0.25, 0.0]);
        w.pf(cue + 0x150, &[time]);
        w.ps(envelope + 0x18, &[at, to]);
        let (_, f1, seen) = w.sees(Function::EnvelopeEvaluate, &[(3, cue), (4, envelope)], &[], [envelope + 0x14]);
        assert_eq!((f1, seen), (value, [after]), "{time} s");
    }
    w.finish();
}

/// The envelopes do not ramp: before its end one jumps to its last value.
#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn envelopes_jump_to_their_end() {
    let mut w = World::new(4);
    for (function, envelope, revision, value) in
        [(Function::EnvelopeVolumeStep, 0x158, 0x90, 0xA0), (Function::EnvelopePitchStep, 0x178, 0xB0, 0xBC)]
    {
        // Seconds into two; the value then, its revision, and whether it is still on.
        for (time, expected, count, active) in [(0.0, 0.25, 8, 0), (1.0, 0.25, 8, 0), (1.999, 0.25, 8, 0)] {
            w.reset();
            let (cue, stream, at, to) = (w.zeros(0x1E4), w.zeros(0xC0), w.zeros(16), w.zeros(16));
            w.pf(at, &[0.0, 1.0, 2.0]);
            w.pf(to, &[1.0, 0.5, 0.25]);
            w.pf(cue + 0x150, &[time]);
            w.p8(cue + envelope, 1);
            w.ps(cue + envelope + 4, &[stream, 0, 2f32.to_bits(), 3, 0, at, to]);
            w.p16(stream + revision, 7);
            w.pf(stream + value, &[1.0]);
            w.compare(function, &case(&[(3, cue)], &[]));
            assert_eq!((w.gf(stream + value), w.g16(stream + revision), w.get(cue + envelope)), (expected, count, [active]), "{time} s");
        }
    }
    w.finish();
}

#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn stream_gain_as_documented() {
    let mut w = World::new(5);
    for (what, volume, dry, wet) in [(0, 1.0, 0x3F80_0000, 0x3E80_0000), (MANAGER + 0xC, 0.5, 0x3F00_0000, 0x3E00_0000), (0x90, 3.0, 0x3F80_0000, 0x3F40_0000)] {
        w.reset();
        let (stream, cue) = (w.zeros(0xF0), w.zeros(0x1E4));
        w.pf(MANAGER + 0xC, &[1.0; 3]);
        w.pf(cue + 0x90, &[1.0; 7]);
        w.pf(cue + 0xE0, &[0.25]);
        w.pf(stream + 0x94, &[1.0; 5]);
        w.p32(stream + 0x40, cue);
        w.p16(stream + 0x1E, 0xFFFF);
        match what {
            0 => {}
            0x90 => w.pf(cue + what, &[volume]),
            _ => w.pf(what, &[volume]),
        }
        let arguments = [(3, stream)];
        let (r3, _, seen) = w.sees(Function::StreamGain, &arguments, &[], [stream + 0x34, stream + 0x38]);
        assert_eq!((r3, seen), (1, [dry, wet]));
        assert_eq!(w.sees(Function::StreamGain, &arguments, &[], []).0, 0, "nothing has changed");
        // Another revision and the same values: said to be new, as the stored wet gain is a product.
        w.p16(cue + 0x8C, 1);
        assert_eq!(w.sees(Function::StreamGain, &arguments, &[], []).0, u32::from(wet != 0x3E80_0000));
    }
    w.finish();
}

#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn doppler_as_documented() {
    let mut w = World::new(6);
    for (position, velocity, doppler, revision) in [
        ([0.0, 0.0, 10.0], [0.0, 0.0, 33.0], 0xBDCC_CCCC, 1), ([0.0, 0.0, 10.0], [0.0, 0.0, -33.0], 0x3DCC_CCCC, 1),
        ([3.0, 0.0, 4.0], [10.0, 0.0, 0.0], 0xBC94_F209, 1), ([0.0; 3], [1.0, 0.0, 0.0], 0, 0),
    ] {
        w.reset();
        let (cue, settings) = (w.zeros(0x1E4), w.zeros(0x40));
        w.p32(cue + 0x11C, settings);
        w.pf(settings + 0x34, &[1.0]);
        w.pf(cue + 0x38, &position);
        w.pf(cue + 0x74, &velocity);
        let (.., seen) = w.sees(Function::CueDoppler, &[(3, cue)], &[], [cue + 0xF8]);
        assert_eq!((seen, w.g16(cue + 0xE8)), ([doppler], revision), "{position:?}, {velocity:?}");
    }
    w.finish();
}

#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn fades_as_documented() {
    const ONE: u32 = 0x3F80_0000;
    let mut w = World::new(7);
    for (kind, gains) in [
        (0, [0, 0x3BB5_04F3, 0x3D00_0000, 0x3E35_04F3, ONE]), (1, [0, 0x3E80_0000, 0x3F00_0000, 0x3F40_0000, ONE]),
        (2, [0, 0x3EC3_EF16, 0x3F35_04F3, 0x3F6C_835F, ONE]),
    ] {
        for (state, i) in [4, 8].into_iter().flat_map(|state| (0..5).map(move |i| (state, i))) {
            w.reset();
            let (cue, gain) = (w.zeros(0x1E4), w.zeros(4));
            w.p32(cue + 4, state);
            w.p32(cue + 0xFC, kind);
            w.pf(cue + 0x100, &[0.0, 2.0]);
            w.pf(cue + 0x150, &[i as f32 * 0.5]);
            let (r3, _, seen) = w.sees(Function::CueFade, &[(3, cue), (4, gain)], &[], [gain]);
            assert_eq!((r3, seen), (u32::from(i == 4), [gains[if state == 4 { i } else { 4 - i }]]), "kind {kind}, state {state}, {i} / 2 s");
        }
    }
    w.finish();
}

#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn volumes_and_pitches_as_documented() {
    let mut w = World::new(8);
    for (volumes, product) in [
        (&[0.0][..], 0x3F80_0000), (&[-10.0], 0x3F00_0000), (&[10.0], 0x4000_0000), (&[-100.0], 0), (&[-99.9], 0x3A80_E3E7), (&[-6.0, -6.0], 0x3EDE_DC65),
    ] {
        w.reset();
        let cue = w.zeros(0x1E4);
        let mut left = volumes.iter();
        let first = w.list(volumes.len() as u32, 0x1C, 0x18, |w, variable| w.pf(variable + 8, &[*left.next().unwrap()]));
        w.p32(cue, 0x80);
        w.p32(cue + 0x1B8, first);
        assert_eq!(w.sees(Function::CueVolumeProduct, &[(3, cue)], &[], [cue + 0x94, cue]).2, [product, 0], "{volumes:?}");
    }
    for (octaves, rate, doppler, frequency) in [
        (0.0, 48000, 0.0, 0x473B_8000), (1.0, 48000, 0.0, 0x47BB_8000), (3.0, 48000, 0.0, 0x47BB_8000), (-1.0, 44100, 0.0, 0x46AC_4400),
        (-20.0, 48000, 0.0, 0x413B_8000), (1.0 / 12.0, 48000, 0.0, 0x4746_A63B), (0.0, 48000, 0.1, 0x474E_4000),
    ] {
        w.reset();
        let (stream, cue) = (w.zeros(0xF0), w.zeros(0x1E4));
        w.p32(stream + 0x40, cue);
        w.p16(stream + 0x28, 0xFFFF);
        w.pf(cue + 0xEC, &[octaves]);
        w.pf(cue + 0xF8, &[doppler]);
        let (r3, _, seen) = w.sees(Function::StreamPitch, &[(3, stream), (4, rate)], &[], [stream + 0x3C]);
        assert_eq!((r3, seen), (1, [frequency]), "{octaves} octaves, {rate} Hz, {doppler}");
    }
    w.finish();
}

#[test]
#[cfg_attr(not(have_eboot_image), ignore = "needs the recompiled code and the EBOOT")]
fn positions_and_layout_as_documented() {
    let mut w = World::new(9);
    for (gains, position, gain) in [
        ([1.0, 1.0], [0x4000_0000, 0x4080_0000, 0xC000_0000], 0x3F80_0000),
        ([1.0, 0.25], [0x3F4C_CCCD, 0x3FCC_CCCD, 0xBF4C_CCCD], 0x3F59_999A),
        ([0.0, 0.0], [0x7FC0_0000; 3], 0x7FC0_0000),
    ] {
        w.reset();
        let (a, b, to, at) = (w.zeros(12), w.zeros(12), w.zeros(12), w.zeros(4));
        w.pf(b, &[4.0, 8.0, -4.0]);
        let (.., [x, y, z, seen]) = w.sees(Function::BlendPaths, &[(3, a), (5, b), (7, to), (8, at)], &gains, [to, to + 4, to + 8, at]);
        assert_eq!(([x, y, z], seen), (position, gain), "{gains:?}");
    }
    for (end, position, next) in [(1000, 0, 100), (1000, 250, 300), (1000, 400, 100), (300, 250, 100), (1000, 100, 100)] {
        w.reset();
        let (stream, a, b, points) = (w.zeros(0x84), w.zeros(0x10), w.zeros(0x14), w.zeros(20));
        w.ps(points, &[100, 200, 300, 400]);
        w.p32(stream + 0x80, a);
        w.p32(a + 0xC, b);
        w.p32(b + 0x10, points);
        assert_eq!(w.sees(Function::NextSyncPoint, &[(3, stream), (4, 4), (6, end), (7, position)], &[], []).0, next, "{position} to {end}");
    }
    for (old, new, bytes) in [(0, 0x800, 0x800), (0x3F00, 0x100, 0x200), (0x100, 0x100, 0)] {
        w.reset();
        let stream = w.zeros(0xD0);
        w.p32(stream + 0xC0, old);
        assert_eq!(w.sees(Function::PlayPositionDelta, &[(3, stream), (5, 7), (6, new), (7, 0x4000)], &[], []).0, bytes);
    }
    // One of the game's own programs for the SPU.
    w.reset();
    let layout = w.zeros(0x20);
    let out = std::array::from_fn(|i| layout + 4 * i as u32);
    let (r3, _, seen) = w.sees(Function::SpuImageLayout, &[(3, 0x0065_0100), (4, layout)], &[], out);
    assert_eq!((r3, seen), (0, [0x0065_0100, 0x0065_0180, 0x80, 0x27C0, 0x98, 0, 0]));
    w.finish();
}
