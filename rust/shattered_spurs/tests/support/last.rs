//! Random jobs of the last five: draws, ribbons, blends of poses, clips and contacts.
//!
//! As in the game, an input without a byte stays in the list.

use super::Random;
use super::contacts::{Kind, contacts_case};
use super::oracle::{Image, Ppu};
use super::six::{Case, DESCRIPTOR_EA, fill, pick, put_words, word};

const ONE: u32 = 0x3F80_0000;
/// Behind the largest program.
pub const DATA: u32 = 0x2_0000;

pub fn a16(size: u32) -> u32 {
    size.next_multiple_of(16)
}
pub fn put_half(bytes: &mut [u8], at: u32, half: u32) {
    bytes[at as usize..][..2].copy_from_slice(&(half as u16).to_be_bytes());
}
/// A number from `low` to `high`.
pub fn between(random: &mut Random, low: f32, high: f32) -> f32 {
    low + (high - low) * ((random.word() >> 8) as f32 / 16_777_216.0)
}
/// One in so many.
pub fn once_in(random: &mut Random, n: u32) -> bool {
    random.below(n) == 0
}
/// Mostly an ordinary number, sometimes a special one.
fn some_number(random: &mut Random, scale: f32) -> u32 {
    match random.below(80) {
        0 => 0,
        1 => 0x8000_0000,
        2 => random.word() & 0x807F_FFFF,
        3 if once_in(random, 6) => random.word(),
        _ => random.real(scale),
    }
}
fn quaternion(random: &mut Random) -> [f32; 4] {
    let q = [(); 4].map(|()| between(random, -1.0, 1.0));
    normal(q)
}
fn normal(q: [f32; 4]) -> [f32; 4] {
    let length = q.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-3);
    q.map(|x| x / length)
}

pub fn case(random: &mut Random, image: Image) -> Case {
    match image {
        Image::Draws => draws_case(random),
        Image::Ribbon => ribbon_case(random, None),
        Image::Blend => blend_case(random, None),
        Image::Clip => clip_case(random, None),
        Image::Contacts => {
            use Kind::*;
            const KINDS: [Kind; 12] =
                [Mixed, Spheres, Capsules, Boxes, Hulls, Ridge, Outline, GridRound, GridHull, Aligned, Parallel, Mixed];
            let kind = if once_in(random, 200) { Many } else { pick(random, &KINDS) };
            contacts_case(random, kind)
        }
        _ => unreachable!("not one of the last five"),
    }
}

// ---- BE9F0B01 ----

/// A float that nobody has set.
const UNSET: u32 = 0xC47A_0000;

/// `joints` leaves out everything special, for benchmarks.
pub fn blend_case(random: &mut Random, joints: Option<u32>) -> Case {
    const NODE: u32 = DATA;
    const RESULT: u32 = DATA + 0xE000;
    let header = |k: u32| DATA + 0x100 + 0x40 * k;
    let parts = |k: u32| [DATA + 0x1000 + 0x400 * k, DATA + 0x4000 + 0x3000 * k, DATA + 0x2000 + 0x400 * k];
    let targets = |k: u32| [0, 0x8000, 0x4000].map(|at| DATA + 0x1_0000 * (k + 1) + at);
    let is_plain = joints.is_some();
    let mut case = Case::new(Image::Blend, DATA + 0x4_0000);

    let few = if once_in(random, 6) { 220 } else { 40 };
    let n = joints.unwrap_or_else(|| if once_in(random, 8) { 1 } else { 1 + random.below(few) });
    let m = if once_in(random, 5) { 0 } else { 1 + random.below(30) };
    let mode = if is_plain {
        4
    } else if once_in(random, 40) {
        random.word() & 0xFFF
    } else {
        1 << random.below(7) | if once_in(random, 6) { 128 << random.below(4) } else { 0 }
    };
    let has_second = is_plain || mode & 0x7E != 0 || random.percent(50);
    let in_place = once_in(random, 3);
    let weight = |random: &mut Random, is_header: bool| match random.below(12) {
        0 => 0,
        1 => ONE,
        2 => 0x3A83_126E,
        3 => 0x3F7F_BE76,
        4 => 0x3F7F_FFFF,
        5 if is_header => some_number(random, 2.0),
        6 => 0x3A00_0000,
        _ => between(random, 0.0, 1.0).to_bits(),
    };
    let is_close = once_in(random, 6);
    // Neither pose is valid: only some of the modes look at that.
    let has_no_pose = !is_plain && once_in(random, 12);
    fill(random, &mut case.memory[NODE as usize..header(3) as usize]);
    for k in 0..3 {
        let (first, last) = match random.below(6) {
            0 => (n, 0),
            1 => {
                let first = random.below(n);
                (first, first + random.below(n - first))
            }
            _ => (0, n - 1),
        };
        let (first, last) = if is_plain { (0, n - 1) } else { (first, last) };
        let flags = if !is_plain && once_in(random, 9) { random.below(4) } else { 2 | u32::from(once_in(random, 3)) };
        let flags = if has_no_pose { flags & !2 } else { flags };
        let flags = flags | if once_in(random, 12) { random.word() & 0xFFFC } else { 0 };
        let at = header(k);
        put_words(&mut case.memory, at + 4, &[n, m, first, last, flags << 16 | random.below(0x1_0000)]);
        let weight = weight(random, true);
        put_words(&mut case.memory, at + 0x18, &[weight]);
        put_words(&mut case.memory, at + 0x1C, &targets(k));

        let [flags, transforms, floats] = parts(k);
        let density = if is_plain { 0 } else { random.below(4) };
        for i in 0..n {
            let is_there = (density == 0 || !once_in(random, 5)) && density != 3 || once_in(random, 20);
            let others = if once_in(random, 20) { random.below(128) * 2 } else { 0 };
            case.memory[(flags + i) as usize] = u8::from(is_there) | others as u8;
            let at = transforms + 40 * i;
            for q in 0..3 {
                let position = some_number(random, 5.0);
                let scale = if once_in(random, 3) { ONE } else { some_number(random, 2.0) };
                put_words(&mut case.memory, at + 4 * q, &[position]);
                put_words(&mut case.memory, at + 28 + 4 * q, &[scale]);
            }
            let mut turn = quaternion(random);
            if is_close && k > 0 {
                let sign = if random.percent(50) { 1.0 } else { -1.0 };
                let first = parts(0)[1] + 40 * i + 12;
                let near = [0, 1, 2, 3].map(|c| f32::from_bits(word(&case.memory, first + 4 * c)));
                turn = normal(near.map(|x| x * sign + between(random, -0.01, 0.01)));
            }
            if once_in(random, 12) {
                turn = [between(random, -0.001, 0.001), 0.0, 0.0, 1.0];
            }
            if once_in(random, 20) {
                turn = [0.0, 0.0, 0.0, if random.percent(50) { 1.0 } else { -1.0 }];
            }
            let turn = turn.map(|x| if once_in(random, 500) { some_number(random, 2.0) } else { x.to_bits() });
            put_words(&mut case.memory, at + 12, &turn);
        }
        for i in 0..m {
            let float = if once_in(random, 4) { UNSET } else { some_number(random, 3.0) };
            put_words(&mut case.memory, floats + 4 * i, &[float]);
        }
    }
    let node_weight = weight(random, false);
    let second = if has_second { RESULT + 0x100 } else { 0 };
    let result = if in_place { RESULT } else { RESULT + 0x200 };
    put_words(&mut case.memory, NODE + 8, &[mode, node_weight, RESULT, second]);
    put_words(&mut case.memory, NODE + 0x20, &[result]);

    let mut inputs = vec![(NODE, 0x30)];
    for &k in if has_second { &[1, 0][..] } else { &[0] } {
        let [flags, transforms, floats] = parts(k);
        inputs.extend([(header(k), 0x30), (flags, a16(n)), (transforms, a16(40 * n)), (floats, a16(4 * m))]);
    }
    inputs.push((header(if in_place { 0 } else { 2 }), 0x30));
    let needed = a16(n) + a16(40 * n) + a16(4 * m);
    case.output_too_small = !is_plain && once_in(random, 100);
    case.head(&inputs, &[], if case.output_too_small { needed - 16 } else { needed }, 0);
    let odd = if !is_plain && once_in(random, 400) { 4 } else { 0 };
    case.descriptor(0x30 + 8 * inputs.len() as u32, &[0, RESULT + 0x400 + odd]);
    case.text = format!("mode {mode:X}, {n} joints, {m} floats, second {has_second}, in place {in_place}, weight {node_weight:X}");
    case
}

// ---- 9FDE3AD8 ----

/// Writes a clip.
struct ClipWriter<'a> {
    random: &'a mut Random,
    bytes: &'a mut [u8],
    at: u32,
}
impl ClipWriter<'_> {
    fn byte(&mut self, byte: u32) {
        self.bytes[self.at as usize] = byte as u8;
        self.at += 1;
    }
    fn bytes(&mut self, count: u32) {
        for _ in 0..count {
            let byte = self.random.word();
            self.byte(byte);
        }
    }
    fn half(&mut self, half: u32) {
        self.at = self.at.next_multiple_of(2);
        put_half(self.bytes, self.at, half);
        self.at += 2;
    }
    fn halfs(&mut self, count: u32) {
        for _ in 0..count {
            let edge = pick(self.random, &[0, 0x7FFF, 0x8000, 0xFFFF]);
            let half = if once_in(self.random, 30) { edge } else { self.random.word() };
            self.half(half);
        }
    }
    fn word(&mut self, word: u32) {
        self.at = self.at.next_multiple_of(4);
        put_words(self.bytes, self.at, &[word]);
        self.at += 4;
    }
    fn vector(&mut self, scale: f32) {
        for _ in 0..3 {
            let number = some_number(self.random, scale);
            self.word(number);
        }
    }
    /// A rotation as halfs, often near `before`.
    fn rotation(&mut self, before: Option<[f32; 4]>) -> [f32; 4] {
        let turn = match before {
            Some(before) if !once_in(self.random, 3) => {
                let by = if once_in(self.random, 8) { 0.0 } else { 0.05 };
                normal(before.map(|x| x + between(self.random, -by, by)))
            }
            _ => quaternion(self.random),
        };
        turn.iter().for_each(|x| self.half((x * 32767.0) as i32 as u32));
        turn
    }
    fn key(&mut self, track: u32) {
        let kind = self.random.below(4);
        let head = if once_in(self.random, 60) {
            4 * self.random.below(64)
        } else if kind == 0 {
            0
        } else {
            (self.random.below(64) << 2 | kind) & if once_in(self.random, 6) { 255 } else { 127 }
        };
        self.byte(head);
        self.byte(track);
        let mask = if head == 0 {
            let mask = self.random.below(0x1_0000);
            self.half(mask);
            mask
        } else {
            let bits: &[u32] = match head & 3 {
                1 => &[0x10, 0x20, 0x40, 0x80, 0x100],
                2 => &[0x200, 0x400, 0x800],
                3 => &[1, 2, 4, 8, 0x2000],
                _ => &[],
            };
            bits.iter().enumerate().filter(|(k, _)| head >> (k + 2) & 1 != 0).map(|(_, bit)| bit).sum()
        };
        if mask & 0x30 != 0 {
            for bit in [0x10, 0x20] {
                if mask & bit != 0 && !(bit == 0x10 && mask & 0x100 != 0) {
                    if mask & 0x80 != 0 { self.halfs(3) } else { self.vector(2.0) }
                }
            }
            self.bytes(mask >> 6 & 1);
        }
        if mask & 3 != 0 {
            for bit in [1, 2] {
                if mask & bit != 0 {
                    if mask & 0x2000 != 0 { self.bytes(3) } else if mask & 8 != 0 { self.halfs(3) } else { self.vector(5.0) }
                }
            }
            self.bytes(mask >> 2 & 1);
        }
        if mask & 0x600 != 0 {
            let mut before = None;
            for bit in [0x200, 0x400] {
                if mask & bit != 0 {
                    before = Some(self.rotation(before));
                }
            }
            self.bytes(mask >> 11 & 1);
        }
    }
}

/// `tracks` leaves out everything special, for benchmarks.
pub fn clip_case(random: &mut Random, tracks: Option<u32>) -> Case {
    const SETTINGS: u32 = DATA;
    const PLAYER: u32 = DATA + 0x100;
    const EVENT: u32 = DATA + 0x200;
    const HEADER: u32 = DATA + 0x300;
    const BODY: u32 = DATA + 0x400;
    const TRACKS: u32 = DATA + 0x1000;
    const JOINTS: u32 = DATA + 0x5000;
    const CURVES: u32 = DATA + 0x5400;
    const FLOATS: u32 = DATA + 0x5800;
    const FLAGS: u32 = DATA + 0x5C00;
    const TRANSFORMS: u32 = DATA + 0x6000;
    const VALUES: u32 = DATA + 0x8000;
    const CLIP: u32 = DATA + 0x9000;
    const TARGETS: u32 = DATA + 0x1_0000;
    let is_plain = tracks.is_some();
    let mut case = Case::new(Image::Clip, TARGETS + 0x1_0000);
    let has_clip = is_plain || !once_in(random, 6);
    let few = if once_in(random, 5) { 130 } else { 24 };
    let track_count = tracks.unwrap_or_else(|| if once_in(random, 8) { 0 } else { 1 + random.below(few) });
    let curve_count = if once_in(random, 3) { 0 } else { 1 + random.below(20) };
    let n = (track_count + random.below(6)).max(1);
    let m = if curve_count == 0 { random.below(8) } else { curve_count + random.below(5) };
    let has_body = random.percent(50);
    let start = between(random, 0.0, 4.0);
    let frame = pick(random, &[1.0 / 30.0, 1.0 / 60.0, 0.013, 0.09]);
    let now = start + between(random, 0.0, 14.0) * frame;
    fill(random, &mut case.memory[SETTINGS as usize..TRACKS as usize]);
    let settings = random.below(16) & !2 | if has_clip { 0 } else { 2 } | if once_in(random, 20) { random.word() << 4 } else { 0 };
    put_words(&mut case.memory, SETTINGS, &[now.to_bits(), frame.to_bits(), settings]);

    // The clip.
    let clip = CLIP + if random.percent(50) { 4 * random.below(4) } else { 0 };
    let mut writer = ClipWriter { random: &mut *random, bytes: &mut case.memory, at: clip };
    let mut time = start;
    for record in 0..writer.random.below(16) + 1 {
        if writer.at - CLIP > 0x3000 {
            break;
        }
        let random = &mut *writer.random;
        let events = if once_in(random, 4) { random.below(4) } else { 0 } | if once_in(random, 9) { random.word() & 0xFC } else { 0 };
        let keys = match track_count {
            0 => random.below(2),
            count if record == 0 && !once_in(random, 5) => count.min(120),
            count => random.below(count.min(40) + 1),
        };
        let curves = if curve_count == 0 { random.below(3) } else { random.below(curve_count + 2) };
        let is_last = !is_plain && record > 3 && once_in(random, 12);
        let next = random.word();
        writer.word(time.to_bits());
        writer.half(keys);
        writer.byte(events);
        writer.byte(if is_last { 255 } else { curves });
        writer.word(next);
        if events & 1 != 0 {
            (0..3).for_each(|_| writer.vector(9.0));
        }
        if events & 2 != 0 {
            let mask = writer.random.word() & if once_in(writer.random, 9) { !0 } else { 127 };
            writer.word(mask);
            (0..(mask & 127).count_ones()).for_each(|_| writer.vector(5.0));
        }
        for i in 0..keys {
            let random = &mut *writer.random;
            let track = if record == 0 {
                i
            } else if once_in(random, 40) {
                random.below(256)
            } else {
                random.below(track_count.max(1))
            };
            writer.key(track);
        }
        writer.at = writer.at.next_multiple_of(4);
        for _ in 0..curves {
            let random = &mut *writer.random;
            let curve = if once_in(random, 20) { random.below(256) } else { random.below(curve_count.max(1)) };
            let frames = if once_in(random, 4) { 0 } else { random.below(20) };
            writer.byte(curve);
            writer.byte(frames);
            writer.bytes(2);
        }
        time += frame * writer.random.below(4) as f32;
    }
    let end = writer.at;
    let loaded = if !is_plain && once_in(random, 3) { random.below(end - clip + 1) } else { end - clip };
    put_words(&mut case.memory, SETTINGS + 12, &[loaded]);
    let clip_size = a16(end - CLIP).max(16) + 64;

    // The player, and what it has.
    let seen = random.word() & if once_in(random, 9) { !0 } else { 0x7F };
    put_words(&mut case.memory, PLAYER, &[now.to_bits(), seen]);
    case.memory[PLAYER as usize + 8..][..2].copy_from_slice(&[track_count as u8, curve_count as u8]);
    let targets = [(0x7C, true), (0x80, track_count > 0), (0x84, curve_count > 0), (0x88, track_count > 0), (0x8C, curve_count > 0),
        (0x90, true), (0xA0, has_body)];
    let offsets = [0, 0x1000, 0x8000, 0x9000, 0xA000, 0xB000, 0xC000];
    for ((at, is_there), offset) in targets.into_iter().zip(offsets) {
        put_words(&mut case.memory, PLAYER + at, &[if is_there { TARGETS + offset } else { 0 }]);
    }
    let times = |random: &mut Random| {
        let from = now + between(random, -0.3, 0.02);
        let to = if once_in(random, 6) { from } else { from + between(random, -0.02, 0.5) };
        [from.to_bits(), to.to_bits()]
    };
    for i in 0..track_count {
        let track = TRACKS + 108 * i;
        for (at, scale) in [(0, 5.0), (12, 5.0), (72, 2.0), (84, 2.0)] {
            let vector = [(); 3].map(|()| some_number(random, scale));
            put_words(&mut case.memory, track + at, &vector);
        }
        let from = quaternion(random);
        let sign = if once_in(random, 4) { -1.0 } else { 1.0 };
        let by = pick(random, &[0.0, 0.01, 0.4]);
        let to = normal(from.map(|x| x * sign + between(random, -by, by)));
        for (at, turn) in [(32, from), (48, to)] {
            let turn = turn.map(|x| if once_in(random, 300) { some_number(random, 2.0) } else { x.to_bits() });
            put_words(&mut case.memory, track + at, &turn);
        }
        for at in [24, 64, 96] {
            let times = times(random);
            put_words(&mut case.memory, track + at, &times);
        }
        let flags = if once_in(random, 10) { random.below(16) } else { (random.below(8) * 2) | 1 };
        let flags = flags | if once_in(random, 30) { random.word() & !15 } else { 0 };
        put_words(&mut case.memory, track + 104, &[flags]);
    }
    let turned = random.below(n);
    for i in 0..track_count {
        let joint = if once_in(random, 9) { 255 } else { (i + turned) % n };
        case.memory[(JOINTS + i) as usize] = joint as u8;
    }
    for i in 0..curve_count {
        let curve = CURVES + 20 * i;
        let values = [(); 2].map(|()| some_number(random, 2.0));
        let flags = random.below(4) | if once_in(random, 20) { random.word() & !3 } else { 0 };
        let times = times(random);
        put_words(&mut case.memory, curve, &[values[0], values[1], times[0], times[1], flags]);
        let float = if once_in(random, 9) { 255 } else { random.below(m.max(1)) };
        case.memory[(FLOATS + i) as usize] = float as u8;
    }

    // The pose, and the body.
    put_words(&mut case.memory, HEADER + 4, &[n, m]);
    put_words(&mut case.memory, HEADER + 0x1C, &[TARGETS + 0xD000, TARGETS + 0x5000, TARGETS + 0xE000]);
    for i in 0..a16(n) {
        let limit = if once_in(random, 3) { 256 } else { 2 };
        case.memory[(FLAGS + i) as usize] = random.below(limit) as u8;
    }
    for (at, size) in [(TRANSFORMS, a16(40 * n)), (VALUES, a16(4 * m))] {
        for i in 0..size / 4 {
            let number = some_number(random, 2.0);
            put_words(&mut case.memory, at + 4 * i, &[number]);
        }
    }
    for i in 0..28 {
        let number = some_number(random, 3.0);
        put_words(&mut case.memory, BODY + 4 * i, &[number]);
    }
    let factor = if once_in(random, 4) { 1.0 } else { between(random, 0.0, 1.0) };
    put_words(&mut case.memory, BODY + 8, &[f32::to_bits(factor)]);
    case.memory[BODY as usize + 12] = if once_in(random, 4) { 0 } else { 1 + random.below(255) as u8 };
    put_words(&mut case.memory, BODY + 16, &[random.below(n)]);
    if !once_in(random, 6) {
        put_words(&mut case.memory, BODY + 60, &quaternion(random).map(f32::to_bits));
    }

    let mut inputs = vec![(SETTINGS, 0x20)];
    if has_clip {
        inputs.push((CLIP, clip_size));
    }
    inputs.extend([(PLAYER, 0xB0), (EVENT, 0x30)]);
    if track_count > 0 {
        inputs.extend([(TRACKS, a16(108 * track_count)), (JOINTS, a16(track_count))]);
    }
    if curve_count > 0 {
        inputs.extend([(CURVES, a16(20 * curve_count)), (FLOATS, a16(curve_count))]);
    }
    inputs.extend([(HEADER, 0x30), (FLAGS, a16(n)), (TRANSFORMS, a16(40 * n)), (VALUES, a16(4 * m))]);
    if has_body {
        inputs.push((BODY, 0x70));
    }
    let is_stale = !is_plain && once_in(random, 50);
    if is_stale {
        // Of a job that is over: the counts are of another player.
        let at = random.below(2) as usize + PLAYER as usize + 8;
        case.memory[at] = case.memory[at].wrapping_add(1 + random.below(40) as u8);
    }
    case.head(&inputs, &[], 0, 0);
    let mut user = 0x34 + 8 * inputs.len() as u32;
    if has_clip {
        case.descriptor(user, &[clip]);
        user += 8;
    }
    let odd = if !is_plain && once_in(random, 400) { 8 } else { 0 };
    case.descriptor(user, &[TARGETS + 0xF000 + odd]);
    case.text = format!(
        "clip {has_clip} of {:X} bytes, {loaded:X} loaded, {track_count} tracks, {curve_count} curves, {n} joints, {m} floats, body \
         {has_body}, stale {is_stale}", end - clip);
    case
}

/// The descriptor's list of inputs: address and size.
pub fn inputs(case: &Case) -> Vec<(u32, u32)> {
    let d = &case.memory[DESCRIPTOR_EA as usize..];
    (0..(word(d, 8) & 0xFFFF) / 8).map(|i| (word(d, 0x34 + 8 * i), word(d, 0x30 + 8 * i))).collect()
}

// ---- FD5B897D ----

/// The parameters are at the start of the data.
pub const DRAW_PARAMETERS: u32 = DATA;
/// Where the new jobs go, and their parameters.
pub const NEW_JOBS: u32 = DATA + 0x5_8000;
pub const NEW_PARAMETERS: u32 = DATA + 0x6_0000;

pub fn draws_case(random: &mut Random) -> Case {
    let count = match random.below(8) {
        0 => 1,
        1 => 20 + random.below(30),
        _ => 1 + random.below(8),
    };
    draws_case_like(random, count, false)
}
/// `is_plain` leaves out what the game was not seen to use.
pub fn draws_case_like(random: &mut Random, count: u32, is_plain: bool) -> Case {
    let small = !is_plain && random.percent(40);
    let [p, k, control, call, constants, list] = [0, 0x400, 0x800, 0xB00, 0x1000, 0x2000].map(|at| DRAW_PARAMETERS + at);
    let call = call + 16 * random.below(8);
    let [block, blocks] = [0x7_0000, 0xB_0000].map(|at| DATA + at);
    let program = |i: u32| DATA + 0x4000 + 0x1000 * i;
    let record = |i: u32| DATA + 0x1_0000 + 0x1000 * i;
    let mut case = Case::new(Image::Draws, blocks + if small { Ppu::BLOCKS * 0x8000 } else { 0 });
    let any = |random: &mut Random, scale| if is_plain { random.real(scale) } else { some_number(random, scale) };
    let bits = |random: &mut Random, of: &[u32]| of.iter().filter(|_| random.percent(50)).fold(0, |all, bit| all | bit);
    macro_rules! put {
        ($at:expr, $($word:expr),+ $(,)?) => {{ let words = [$($word),+]; put_words(&mut case.memory, $at, &words) }};
    }
    macro_rules! numbers {
        ($at:expr, $count:expr, $scale:expr) => {{
            let words: Vec<u32> = (0..$count).map(|_| any(random, $scale)).collect();
            put_words(&mut case.memory, $at, &words);
        }};
    }

    // Parameters.
    numbers!(p, 148, 3.0);
    let rare = random.word() & random.word() & random.word();
    let mut flags = [random.word(), if random.percent(50) { rare } else { random.word() }];
    if random.percent(50) {
        flags[0] &= !0xB0;
    }
    if random.percent(33) {
        flags[1] &= !0x40_0000;
    }
    put!(p, flags[0], flags[1]);
    let kinds = if is_plain { [1; 2] } else { [0; 2].map(|_| pick(random, &[0, 1, 1, 1, 2])) };
    let sizes = kinds.map(|kind| 64 << kind);
    put!(p + 0x94, control);
    put!(p + 0x98, 0, 0x60_BE80, 0x618 << 16 | random.below(65536), 0x1409_D500, kinds[0], sizes[0]);
    put!(p + 0xB0, 0, 0x60_0A80, 0x260 << 16 | random.below(65536), 0x6F_E780, kinds[1], sizes[1]);
    let programs = 1 + random.below(4);
    let mut ids: Vec<u8> = (0..10).collect();
    for i in 0..10 {
        ids.swap(i, random.below(10) as usize);
    }
    let choose = random.percent(50);
    if choose || flags[1] & 0x40_0000 != 0 {
        // There has to be a program 0.
        let at = random.below(programs) as usize;
        let zero = ids.iter().position(|&id| id == 0).unwrap();
        ids.swap(at, zero);
    }
    ids.truncate(programs as usize);
    let default = pick(random, &ids);
    case.memory[p as usize + 0xC8..][..3].copy_from_slice(&[programs as u8, default, choose.into()]);
    case.memory[p as usize + 0xCB..][..ids.len()].copy_from_slice(&ids);
    let some = if random.percent(50) { 0x400_0000 } else { random.word() };
    let alpha = random.below(2) * random.below(256);
    put!(p + 0xD8, some, random.below(5), alpha, random.below(16), random.word());
    numbers!(constants, 0x234, 2.0);

    // Counts and places.
    let first = random.below(5);
    let start = 128 * random.below(20);
    let block_size = if small { start + 0x1400 + 16 * random.below(0x700) } else { 0x3_FFF0 };
    let rooms = [count * (sizes[0] + sizes[1]), count * 0x200];
    let tight = !is_plain && random.percent(3);
    put!(k, first + count, first, NEW_JOBS, if tight { 64 } else { rooms[0] }, NEW_PARAMETERS, rooms[1], call, random.below(2));
    let mode = random.word();
    put!(k + 0x20, pick(random, &[0x405, mode]), random.below(2) << 24, 0, 0);
    for i in 0..first + count {
        put!(list + 4 * i, if i >= first { record(i - first) } else { random.word() });
    }

    // Draws: the record, then A, B and the textures.
    let far = |random: &mut Random| 0x1000_0000 + 16 * random.below(0x10_0000);
    let sometimes = |random: &mut Random, word: u32| if random.percent(50) { word } else { 0 };
    for i in 0..count {
        let r = record(i);
        let [a, b, textures] = [0x300, 0x400, 0x800].map(|at| r + at);
        numbers!(r, 0xC0, 4.0);
        let unknown = if random.percent(50) { random.word() & 0xFFFF_FF00 } else { 0 };
        put!(r, bits(random, &[1, 2, 4, 8, 16, 32]) | unknown, a, b);
        let state = r + 0x50;
        put!(state, bits(random, &[1, 1, 2, 4, 8, 16, 32, 64, 128, 256]) | (random.word() & 0xFFFF_FE00), random.below(8));
        put!(state + 0x1E8, random.word());
        let (reference, small_one) = (random.word(), random.below(256));
        put!(state + 0x1D8, pick(random, &[0, reference, small_one, small_one]));
        if random.percent(50) {
            for word in 0..16 {
                put!(state + 8 + 4 * word, between(random, 0.0, 1.0).to_bits());
            }
        }
        let taken = random.below(5);
        let has_list = !once_in(random, 6) && (taken > 0 || random.percent(50));
        put!(r + 0x2B4, if has_list { taken } else { 0 }, if has_list { textures } else { 0 });
        fill(random, &mut case.memory[textures as usize..][..128]);
        for entry in 0..4 {
            let unit = if !is_plain && once_in(random, 2000) { 16 } else { random.below(16) };
            case.memory[(textures + 32 * entry) as usize] = unit as u8;
        }
        let bones = random.below(5) * random.below(20);
        let bone_address = far(random);
        put!(r + 0x2BC, bone_address, bones);
        let [deltas, morph] = [0; 2].map(|_| { let address = far(random); sometimes(random, address) });
        let kind = 1 << random.below(8);
        put!(r + 0x2C4, deltas, morph, kind, 4 * random.below(6), random.real(1.0));
        let (vertices, indices) = (random.below(900), random.below(3000));
        let most = if !small && !is_plain && once_in(random, 200) { random.below(0x9_0000) } else { random.below(20_000) };
        let source = if random.percent(16) { pick(random, &[0, 1, 2, 4, 8]) } else { 16 * random.below(400) };
        let mesh = r + 0x2D8;
        put!(mesh, random.below(7) << 5 | random.below(32), most, vertices, indices, vertices, source);
        put!(mesh + 0x18, 1 + random.below(3), far(random), far(random), far(random));

        put!(a, random.word(), random.real(1.0), random.word(), random.word());
        numbers!(b, 0xD0, 3.0);
        put!(b, if once_in(random, 12) { 37 } else { random.below(6) });
        for entry in 0..37 {
            put!(b + 20 * entry + 4, random.below(141));
        }
        let unknown = if once_in(random, 3) { random.word() & 0xFFFF_FF00 } else { 0 };
        put!(b + 0x2E8, u32::from(pick(random, &ids)) | unknown);
        if once_in(random, 6) {
            for k in 0..3 {
                let tiny = random.word() & 0x807F_FFFF;
                put!(b + 0x2EC + 4 * k, sometimes(random, tiny));
            }
        }
    }

    // The inputs: those of the first draw, then the programs, then its textures.
    let first_record = record(0);
    let mut inputs = vec![(p, 0x250), (constants, 0x8D0), (k, 0x30), (list, a16(4 * (first + count))), (first_record, 0x300),
        (first_record + 0x300, 0x10), (first_record + 0x400, 0x340)];
    if count != 1 {
        inputs.push((record(1), 0x300));
    }
    for i in 0..programs {
        let (header, fragment, code, patches) = (program(i), program(i) + 0x200, program(i) + 0x400, program(i) + 0x800);
        fill(random, &mut case.memory[header as usize..][..0x1000]);
        let instructions = 1 + random.below(40);
        put!(header, random.below(500) << 16 | instructions);
        case.memory[header as usize + 6] = 28 + random.below(10) as u8;
        let vectors = random.below(9);
        put!(header + 0xC, vectors, random.word(), 16 + random.below(40));
        for vector in 0..vectors {
            put!(header + 0x11C + 8 * vector, random.below(468) << 16);
        }
        let taken = if random.percent(33) { 0 } else { 1 + random.below(9) };
        let size = pick(random, &[0, 8, 16, 0x1230, 0x4000]);
        put!(fragment + 0x18, far(random), size, taken, far(random));
        inputs.extend([(header, 0x1A0), (fragment, 0x30), (code, 16 * instructions)]);
        if taken > 0 {
            for patch in 0..taken {
                let id = match random.below(4) {
                    0 => pick(random, &[13, 55, 63, 81, 82, 83, 84, 85, 86]),
                    1 => 9 + random.below(9),
                    2 => 54 + random.below(9),
                    _ => random.below(141),
                };
                put!(patches + 64 * patch + 0x3C, id);
            }
            inputs.push((patches, 64 * taken));
        }
    }
    let textures = 32 * word(&case.memory, first_record + 0x2B4);
    if textures > 0 {
        inputs.push((first_record + 0x800, textures));
    }

    // The control block of each SPU that runs this job.
    case.spu_number = 2 + random.below(5);
    let words: Vec<u32> = (0..5 * 32).map(|_| random.word()).collect();
    put_words(&mut case.memory, control, &words);
    let own = control + 128 * (case.spu_number - 2);
    put!(own, start, block, block_size, random.word() & 0xFFF_FF80, random.below(64));
    case.others.ppu = Ppu::new(own, random.below(4), blocks, random.word());

    // Something that no draw of the game has.
    let wrong = if !is_plain && random.percent(3) { 1 + random.below(8) } else { 0 };
    let last = record(count - 1);
    match wrong {
        1 => put!(last + 0x2D8 + 0x14, 20),
        2 => put!(last + 0x2D8 + 0x18, 0x400),
        3 => put!(last + 0x2D8 + 0x20, 0x1000_0004),
        4 => put!(own + 0x10, 64),
        5 => put!(last + 0x400, 38),
        6 => put!(list + 4 * first, record(0) + 4),
        7 => put!(p + 0xA8, 3),
        8 => put!(last + 0x2B4, 5, last + 0x800),
        _ => {}
    }
    case.head(&inputs, &[], 0, 0x1_0000);
    case.text = format!(
        "{count} draws, jobs of {sizes:?} bytes, programs {ids:?} (chosen: {choose}), flags {flags:X?}, block {start:X} of \
         {block_size:X}, wrong {wrong}, {:?}", case.others.ppu);
    case
}

// ---- 4928F3BB ----

/// `plain` has the nodes and the points across of a trail with nothing special.
pub fn ribbon_case(random: &mut Random, plain: Option<(u32, u32)>) -> Case {
    let [settings, state, nodes, points, frame] = [0, 0x1000, 0x2000, 0x8000, 0x1_0000].map(|at| DATA + at);
    let is_plain = plain.is_some();
    let mut case = Case::new(Image::Ribbon, DATA + 0x3_0000);
    macro_rules! put {
        ($at:expr, $($word:expr),+ $(,)?) => {{ let words = [$($word),+]; put_words(&mut case.memory, $at, &words) }};
    }
    macro_rules! numbers {
        ($at:expr, $count:expr, $scale:expr) => {{
            let words: Vec<u32> = (0..$count).map(|_| some_number(random, $scale)).collect();
            put_words(&mut case.memory, $at, &words);
        }};
    }
    let rarely = |random: &mut Random, n: u32| !is_plain && once_in(random, n);

    let (most, across) = plain.unwrap_or_else(|| {
        let across = if once_in(random, 13) { 0 } else { 1 + random.below(4) };
        let most = if across == 0 { 12 + random.below(41) } else { (4 + random.below(61)).min(0x4000 / (12 * across)) };
        (most, across)
    });
    let between_nodes = if is_plain { 3 } else { random.below(5) * random.below(5).min(1) };
    let capacity = if rarely(random, 300) {
        0
    } else if rarely(random, 7) {
        1 + random.below(most)
    } else {
        most
    };
    let live = if is_plain { capacity } else { capacity.min(1 + random.below(capacity + 1)) };
    let head = random.below(capacity.max(1));
    let bones = 1 + random.below(5);

    // Settings.
    numbers!(settings, 128, 3.0);
    let life = between(random, 0.05, 3.0);
    let odd = some_number(random, 2.0);
    put!(settings + 0x1C0, if rarely(random, 30) { odd } else { life.to_bits() });
    let period = match random.below(5) {
        0 => 0,
        1 => some_number(random, 3.0),
        _ => between(random, 0.1, 4.0).to_bits(),
    };
    put!(settings + 0x1D8, between(random, 5.0, 120.0).to_bits(), between_nodes, most, period);

    // Nodes, from the head back.
    let base = 0x1234_5000 + 16 * random.below(500);
    let address = |i: u32| base + 24 * i;
    let mut alive = 0;
    for i in 0..most {
        let is_in_ring = i < capacity;
        let back = if is_in_ring { (head + capacity - i) % capacity } else { 0 };
        let is_alive = is_in_ring && back < live && (back == 0 || !rarely(random, 14));
        alive += u32::from(is_alive);
        let (time, odd) = (between(random, 0.0, life).to_bits(), some_number(random, 1.0));
        let time = if rarely(random, 20) { some_number(random, 0.2) } else if is_alive { time } else { odd };
        let is_between = if is_plain { back % 4 != 0 } else { once_in(random, 9) };
        let mut flags = u32::from(is_alive) | if is_between { 8 } else { 0 };
        flags |= if rarely(random, 12) { 2 } else { 0 } | if rarely(random, 40) { random.word() & 0xFFFF_FFF0 } else { 0 };
        let newer = if is_in_ring && back > 0 { address((i + 1) % capacity) } else { 0 };
        let older = if is_in_ring && back + 1 < live { address((i + capacity - 1) % capacity) } else { 0 };
        put!(nodes + 24 * i, time, some_number(random, 2.0), flags, some_number(random, 5.0), newer, older);
    }
    let mut place = [(); 3].map(|()| between(random, -9.0, 9.0));
    for i in 0..most {
        if is_plain || !once_in(random, 8) {
            place = place.map(|x| x + between(random, -0.5, 0.5));
        }
        for j in 0..across {
            let more = 0.3 * j as f32;
            let point = [place[0] + more, place[1] - more, place[2]];
            let point = point.map(|x| if rarely(random, 200) { some_number(random, 5.0) } else { x.to_bits() });
            put_words(&mut case.memory, points + 12 * (i * across + j), &point);
        }
    }

    // State.
    let nodes_address = 0x8000;
    numbers!(state, 92, 4.0);
    put!(state, base, head, capacity, if rarely(random, 25) { random.below(4) } else { alive });
    for k in 0..4 {
        case.memory[(state + 0x10 + k) as usize] = if rarely(random, 5) { random.word() as u8 } else { 0 };
    }
    let (since, offset) = (between(random, 0.0, 0.05).to_bits(), between(random, 0.0, 0.03).to_bits());
    let held = if rarely(random, 3) || capacity == 0 { 0 } else { random.below(capacity.min(8) + 1) };
    put!(state + 0x58, u32::from(is_plain || !once_in(random, 5)), since, if once_in(random, 4) { 0 } else { offset }, held);
    let nodes_address = DATA + 0x1_0000 + nodes_address;
    for k in 0..20 {
        put!(state + 0x68 + 4 * k, if k < held { nodes_address + 24 * random.below(capacity) } else { random.word() });
    }
    put!(state + 0xB8, random.below(3));
    put!(state + 0xC8, across);
    for k in 0..4 {
        put!(state + 0xCC + 4 * k, random.below(bones));
    }
    put!(state + 0x150, random.below(3));
    put!(state + 0x158, random.below(201));
    if once_in(random, 4) {
        put!(state + 0x15C, between(random, -0.5, 0.1).to_bits());
    }
    put!(state + 0x168, random.below(2) << 24);

    // The frame.
    numbers!(frame, 36 + 16 * bones, 1.5);
    let time = if rarely(random, 20) { some_number(random, 0.1) & 0x7FFF_FFFF } else { between(random, 0.001, 0.05).to_bits() };
    // A frame of an hour takes an hour here.
    put!(frame + 0x18, if time >> 23 > 126 { 0x3D00_0000 } else { time });
    let stops = rarely(random, 4);
    put!(frame + 0x1C, random.word() & if stops { 0xFF00_00FF } else { 0xFF_FFFF });
    for matrix in [frame + 0x50, state + 0x18].into_iter().chain((0..bones).map(|bone| frame + 0x90 + 64 * bone)) {
        if is_plain || !once_in(random, 6) {
            for row in 0..4 {
                put!(matrix + 16 * row + 12, if row == 3 { ONE } else { 0 });
            }
        }
    }
    let targets = [frame, nodes_address, state, points].map(|at| if at < frame { at + 0x2_0000 } else { at });
    for (k, &target) in targets.iter().enumerate() {
        let odd = if rarely(random, 1000) { 4 } else { 0 };
        put!(frame + 0x20 + 8 * k as u32, 0, target + odd);
    }

    let inputs = [(settings, 0x200), (state, 0x170), (nodes, a16(24 * most)), (points, a16(12 * across * most)),
        (frame, 0x90 + 64 * bones)];
    case.head(&inputs, &[], 0, 0);
    case.text = format!(
        "{alive} of {most} nodes alive, ring of {capacity}, head {head}, {across} across, {between_nodes} between, {held} held, stops {stops}");
    case
}
