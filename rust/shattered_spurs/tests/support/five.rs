//! Random jobs of the last five kinds. The two sides that run them are in `six.rs`.

use super::oracle::{Image, Ppu};
use super::last;
use super::six::{Case, Run, fill, pick, put_words, word};
use super::{Random, first_difference};

/// The programs of these jobs end before this.
pub const DATA: u32 = 0x1_0000;
const ONE: u32 = 0x3F80_0000;
const SIGN: u32 = 0x8000_0000;

/// A number up to `scale`, and one time in `rarity` something at an edge.
fn any(random: &mut Random, scale: f32, rarity: u32) -> u32 {
    match random.below(rarity) {
        0 => 0,
        1 => random.word(),
        2 => SIGN,
        3 => 0x7FFF_FFFF,
        // Numbers to an SPU, and none to another processor.
        4 => 0x7F80_0000 | random.word(),
        _ => random.real(scale),
    }
}
/// A number from `low` to `high`.
fn between(random: &mut Random, low: f32, high: f32) -> u32 {
    (low + (high - low) * (random.word() >> 8) as f32 / 16_777_216.0).to_bits()
}

// ---- 106D6DD6 ----

const LENGTHS: [(u32, u32); 29] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2),
    (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0),
];
/// First distance and extra bits of a distance code.
fn distance_code(code: u32) -> (u32, u32) {
    if code < 4 { (code + 1, 0) } else { let extra = code / 2 - 1; (((2 + code % 2) << extra) + 1, extra) }
}

/// Writes a zlib stream bit by bit.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    held: u64,
    count: u32,
}
impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        self.held |= u64::from(value) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.bytes.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }
    /// Codes start with their highest bit.
    fn code(&mut self, codes: &[(u32, u8)], symbol: usize) {
        let (code, length) = codes[symbol];
        self.put(code.reverse_bits() >> (32 - u32::from(length)), length.into());
    }
    fn align(&mut self) {
        if self.count > 0 {
            self.bytes.push(self.held as u8);
            (self.held, self.count) = (0, 0);
        }
    }
}
/// The codes that go with these lengths.
fn codes(lengths: &[u8]) -> Vec<(u32, u8)> {
    let mut codes: Vec<_> = lengths.iter().map(|&length| (0, length)).collect();
    let mut code = 0;
    for length in 1..16 {
        for entry in codes.iter_mut().filter(|entry| entry.1 == length) {
            entry.0 = code;
            code += 1;
        }
        code <<= 1;
    }
    codes
}
/// A complete code for some random symbols and those of `must`, or a single one of one bit.
fn lengths(random: &mut Random, symbols: usize, used: usize, must: &[usize]) -> Vec<u8> {
    let mut chosen = must.to_vec();
    while chosen.len() < used {
        chosen.push(random.below(symbols as u32) as usize);
    }
    chosen.sort_unstable();
    chosen.dedup();
    let mut leaves = vec![0u8];
    while leaves.len() < chosen.len() {
        let i = if random.percent(33) { leaves.len() - 1 } else { random.below(leaves.len() as u32) as usize };
        if leaves[i] < 15 {
            leaves[i] += 1;
            leaves.push(leaves[i]);
        }
    }
    if leaves.len() == 1 {
        leaves[0] = 1;
    }
    let mut lengths = vec![0; symbols];
    chosen.iter().zip(leaves).for_each(|(&symbol, length)| lengths[symbol] = length);
    lengths
}
/// The two lists of lengths of a dynamic block, all written out in any way there is.
fn put_lengths(random: &mut Random, bits: &mut Bits, all: &[u8]) {
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let own: Vec<u8> = (0..19).map(|i| if i < 13 { 4 } else { 5 }).collect();
    for (value, count) in [(29, 5), (29, 5), (15, 4)].into_iter().chain(ORDER.map(|i| (own[i].into(), 3))) {
        bits.put(value, count);
    }
    let own = codes(&own);
    let mut i = 0;
    while i < all.len() {
        let run = all[i..].iter().take_while(|&&length| length == all[i]).count();
        let packs = random.percent(75);
        let (symbol, least, most, count) = match all[i] {
            0 if packs && run >= 11 => (18, 11, 138, 7),
            0 if packs && run >= 3 => (17, 3, 10, 3),
            length if packs && run >= 3 && i > 0 && all[i - 1] == length => (16, 3, 6, 2),
            length => {
                bits.code(&own, length.into());
                i += 1;
                continue;
            }
        };
        let run = run.min(most);
        bits.code(&own, symbol);
        bits.put((run - least) as u32, count);
        i += run;
    }
}

/// A stream of about `target` bytes in any mix of blocks, and what is in it.
pub fn deflate(random: &mut Random, target: usize) -> (Vec<u8>, Vec<u8>) {
    let (mut bits, mut out) = (Bits::default(), vec![]);
    let style = random.below(5);
    let window = if random.percent(25) { random.below(8) } else { 7 };
    let (first, level) = (8 | window << 4, random.below(4) << 6);
    let second = level + (31 - (first * 256 + level) % 31) % 31;
    bits.put(first | second << 8, 16);
    loop {
        let is_last = out.len() >= target || bits.bytes.len() > 32_000;
        let kind = if style < 3 { style } else { random.below(3) };
        bits.put(u32::from(is_last) | kind << 1, 3);
        if kind == 0 {
            bits.align();
            let most = 32_000u32.saturating_sub(bits.bytes.len() as u32);
            let usual = if random.percent(25) { 30_000 } else { 400 };
            let size = random.below(usual).min(most);
            bits.put(size | !size << 16, 32);
            for _ in 0..size {
                let byte = random.word() as u8;
                out.push(byte);
                bits.bytes.push(byte);
            }
        } else {
            let (mut literals, mut distances) = (vec![8; 288], vec![5; 30]);
            if kind == 1 {
                literals[144..256].fill(9);
                literals[256..280].fill(7);
            } else {
                let used = 2 + random.below(60) as usize;
                let one = 257 + random.below(29) as usize;
                literals = lengths(random, 286, used, &[256, one]);
                let (used, one) = (1 + random.below(30) as usize, random.below(30) as usize);
                distances = lengths(random, 30, used, &[one]);
                put_lengths(random, &mut bits, &[&literals[..], &distances].concat());
            }
            let symbols = |from: std::ops::Range<usize>, lengths: &[u8]| from.filter(|&i| lengths[i] != 0).collect::<Vec<_>>();
            let (bytes, runs) = (symbols(0..256, &literals), symbols(257..286, &literals));
            let (literals, distance_codes) = (codes(&literals), codes(&distances));
            for _ in 0..random.below(3000) {
                if out.len() > target + 80_000 || bits.bytes.len() > 32_400 {
                    break;
                }
                let near: Vec<_> = (0..30).filter(|&d| distances[d as usize] != 0 && distance_code(d).0 as usize <= out.len()).collect();
                if !bytes.is_empty() && (random.percent(33) || near.is_empty()) {
                    let byte = pick(random, &bytes);
                    bits.code(&literals, byte);
                    out.push(byte as u8);
                } else if !near.is_empty() {
                    let (run, distance) = (pick(random, &runs), pick(random, &near));
                    let ((length, more), (start, extra)) = (LENGTHS[run - 257], distance_code(distance));
                    let further = random.below((out.len() as u32 - start + 1).min(1 << extra));
                    let longer = random.below(1 << more);
                    bits.code(&literals, run);
                    bits.put(longer, more);
                    bits.code(&distance_codes, distance as usize);
                    bits.put(further, extra);
                    for _ in 0..length + longer {
                        out.push(out[out.len() - (start + further) as usize]);
                    }
                }
            }
            bits.code(&literals, 256);
        }
        if is_last {
            break;
        }
    }
    bits.align();
    let (a, b) = out.iter().fold((1u32, 0u32), |(a, b), &byte| ((a + u32::from(byte)) % 65521, (b + a + u32::from(byte)) % 65521));
    bits.bytes.extend((b << 16 | a).to_be_bytes());
    (bits.bytes, out)
}

/// Half of the original's scratch buffer beyond its state is its output buffer.
const INFLATE_STATE: u32 = 0xA530;
/// Scratch in the game's descriptors.
const INFLATE_SCRATCH: u32 = 114_272;

/// A job with this stream that wants `size` bytes.
pub fn package_case(stream: &[u8], size: u32, scratch: u32, misaligned: u32) -> Case {
    let output = DATA + 0x8000 + 0x80;
    let mut case = Case::new(Image::Inflate, output + size + 0x100);
    case.head(&[(DATA, 0x4000), (DATA + 0x4000, 0x4000)], &[], 0, scratch);
    case.memory[DATA as usize..].fill(0xEE);
    case.memory[DATA as usize..][..0x8000].fill(0xC5);
    case.memory[DATA as usize..][..stream.len()].copy_from_slice(stream);
    case.descriptor(0x40, &[0, stream.len() as u32, 0, output + misaligned, 0, size]);
    case
}
pub fn inflate_case(random: &mut Random) -> Case {
    let target = match random.below(8) {
        0 | 1 => random.below(300),
        2 => 60_000 + random.below(30_000),
        3 => random.below(200_000),
        _ => random.below(20_000),
    };
    let (mut stream, out) = deflate(random, target as usize);
    let mut what = "whole";
    match random.below(10) {
        0 => {
            stream.truncate(random.below(stream.len() as u32) as usize);
            what = "cut";
        }
        1 | 2 => {
            for _ in 0..=random.below(3) {
                let near = if random.percent(50) { 60 } else { 0x8000 };
                let at = random.below(near.min(stream.len() as u32)) as usize;
                stream[at] ^= 1 << random.below(8);
            }
            what = "flipped";
        }
        3 => {
            *stream.last_mut().unwrap() ^= 1;
            what = "with a wrong checksum";
        }
        4 => {
            // Two header bytes that are sound, but say something else.
            let first = random.below(256);
            let second = random.below(256) & 0xE0;
            stream[..2].copy_from_slice(&[first as u8, (second + (31 - (first * 256 + second) % 31) % 31) as u8]);
            what = "with another header";
        }
        _ => {}
    }
    stream.truncate(0x8000);
    let made = out.len() as u32;
    let size = match random.below(6) {
        0 => made + random.below(5000),
        1 => made.saturating_sub(random.below(300)),
        2 => random.below(made + 1),
        3 => made / 14848 * 14848,
        _ => made,
    };
    // At most a few hundred pieces: the log has no room for more.
    let least = 16 * (1 + size / 0x2000);
    let scratch = if random.percent(25) { 2 * (INFLATE_STATE + least) + 32 * random.below(0xC00) } else { INFLATE_SCRATCH };
    let misaligned = if random.percent(2) { 1 + random.below(15) } else { 0 };
    let mut case = package_case(&stream, size, scratch, misaligned);
    case.text = format!("{} bytes {what} for {made}, wanted {size}, scratch {scratch:X}, off by {misaligned}", stream.len());
    case
}

// ---- 16900ED7 ----

/// Where a case has the system with its modules.
pub const PARTICLE_SYSTEM: u32 = DATA + 0x4400;
/// `like` says the type of all modules, and the number of particles. Here and below, a
/// case that is like the game's has no numbers at an edge.
pub fn particles_case(random: &mut Random, like: Option<(u32, u32)>) -> Case {
    let any = |random: &mut Random, scale, rarity| if like.is_some() { random.real(scale) } else { any(random, scale, rarity) };
    let count = like.map_or_else(|| if random.percent(10) { 170 } else { 1 + random.below(40) }, |like| like.1);
    let [particles, emitter_at, pictures, bounds, out, box_out] = [0, 0x4000, 0x4100, 0x4800, 0x5000, 0x9000].map(|at| DATA + at);
    let system_at = PARTICLE_SYSTEM;
    let frames = if random.percent(50) { 0 } else { 1 + random.below(16) };
    let mut case = Case::new(Image::Particles, DATA + 0x9100);
    fill(random, &mut case.memory[out as usize..]);

    let mut emitter: Vec<u32> = (0..60).map(|_| any(random, 4.0, 60)).collect();
    emitter[0] = random.word();
    emitter[17] = between(random, 0.5, 4.0);
    emitter[47] = frames;
    if random.percent(33) {
        emitter[55] = 0;
    }
    if random.percent(75) {
        emitter[48] = between(random, 0.0, 30.0);
        emitter[49] = between(random, 0.0, 4.0);
    }
    let mut system: Vec<u32> = (0..172).map(|_| any(random, 3.0, 60)).collect();
    system[0] = random.word();
    system[1] = between(random, 0.005, 0.5);
    (system[19], system[20]) = (random.below(16), 0);
    let slot = random.below(8);
    if random.percent(50) {
        for k in 0..16 {
            system[3 + k] = if k % 5 == 0 { ONE } else { 0 };
        }
        for k in 12..15 {
            system[3 + k] = any(random, 5.0, 60);
        }
    }
    let collides = like.is_none() && random.percent(2);
    for j in 0..4 {
        let module = 21 + 27 * j;
        let kind = like.map_or_else(|| if collides && j == 1 { 6 } else { 1 + random.below(5) }, |like| like.0);
        system[module] = kind;
        system[module + 1] = random.word() | u32::from(like.is_some()) << slot;
        system[module + 2] = pick(random, &[1, 2, 4, 3, 0, 8]);
        for k in 6..9 {
            system[module + k] = between(random, 0.5, 9.0);
        }
        system[module + 12] = between(random, 1.0, 9.0);
        system[module + 13] = random.below(3);
        if system[module + 2] == 4 && random.percent(50) {
            for k in 0..6 {
                system[module + 17 + k] = if k == 0 || k == 4 { ONE } else { 0 };
            }
        }
        if random.percent(33) {
            system[module + 25] = between(random, 0.0, 1.0);
            system[module + 26] = between(random, 2.0, 9.0);
        }
    }
    for j in 0..8 {
        system[132 + 5 * j] = pick(random, &[0, 2, 4, 16, 1]) | random.below(2) << 6;
    }
    if like.is_some() {
        system[19] = 1;
    }
    let all: Vec<u32> = (0..count * 24)
        .map(|k| match k % 24 {
            0 if random.percent(16) => any(random, 3.0, 60),
            0 => between(random, 0.0, 3.0),
            1 => between(random, 0.5, 4.0),
            2..=4 => any(random, 3.0, 60),
            _ => any(random, 6.0, 60),
        })
        .collect();
    let picture_words: Vec<u32> = (0..9 * frames).map(|_| random.real(1.0)).collect();
    for (at, words) in [(particles, &all), (emitter_at, &emitter), (pictures, &picture_words), (system_at, &system)] {
        put_words(&mut case.memory, at, words);
    }
    let mut inputs = vec![(particles, 96 * count), (emitter_at, 0xF0)];
    if frames != 0 {
        inputs.push((pictures, (36 * frames).next_multiple_of(16)));
    }
    inputs.push((bounds, 0x20));
    let places = 0x30 + 8 * (inputs.len() as u32 + 1);
    case.head(&inputs, &[(system_at, 0x2B0)], 0, 0);
    case.descriptor(places, &[0, slot, 0, count, 0, out, 0, box_out]);
    let modules: Vec<_> = (0..4).filter(|j| system[19] >> j & 1 != 0).map(|j| (system[21 + 27 * j], system[23 + 27 * j])).collect();
    case.text = format!("{count} particles, flags {:X}, {frames} pictures, modules {modules:X?}", system[132 + 5 * slot as usize]);
    case
}

// ---- 989F9A66 ----

/// `like` says how many, and whether the axes follow the velocity.
pub fn sprites_case(random: &mut Random, like: Option<(u32, bool)>) -> Case {
    let any = |random: &mut Random, scale, rarity| if like.is_some() { random.real(scale) } else { any(random, scale, rarity) };
    let count = like.map_or_else(|| random.below(160) / pick(random, &[1, 4, 4, 4]) + 1, |like| like.0);
    let send = if like.is_none() && random.percent(20) { random.below(count + 1) } else { count };
    let [particles, parameters_at, places, corners] = [0, 0x4000, 0x4100, 0x8000].map(|at| DATA + at);
    let mut case = Case::new(Image::Sprites, DATA + 0xC000);
    fill(random, &mut case.memory[places as usize..]);
    let along = like.map_or_else(|| random.percent(50), |like| like.1);
    let flags = if like.is_some() { 0 } else { random.below(4) | random.below(2) << 5 } | u32::from(along) << 10;
    let mode = random.below(2) << 6 | random.below(64);
    let parameters: Vec<u32> = (0..40)
        .map(|k| match k {
            36 => flags,
            37 => mode,
            38 => between(random, 0.0, 8.0),
            39 => between(random, 2.0, 20.0),
            0..=15 => any(random, 2.0, 40),
            _ => any(random, 10.0, 40),
        })
        .collect();
    let all: Vec<u32> = (0..count * 24)
        .map(|k| match k % 24 {
            0 if like.is_none() && random.percent(16) => any(random, 3.0, 40),
            0 => between(random, 0.0, 2.0),
            1 => between(random, 0.5, 3.0),
            2..=4 if random.percent(12) => 0,
            2..=4 => any(random, 3.0, 40),
            _ => any(random, 10.0, 40),
        })
        .collect();
    put_words(&mut case.memory, particles, &all);
    put_words(&mut case.memory, parameters_at, &parameters);
    case.head(&[(particles, 96 * count)], &[(parameters_at, 0xA0)], (48 * send + 64 * count).next_multiple_of(16), 0);
    case.descriptor(0x40, &[0, send, 0, count, 0, places, 0, corners]);
    case.text = format!("{count} particles, {send} to send, flags {flags:X}, mode {mode:X}");
    case
}

// ---- 9811847F ----

/// The lines of the trail's rings.
pub const TRAIL_RING: u32 = DATA + 0x800;

/// `like` says how many nodes, and how many points each has.
pub fn trail_case(random: &mut Random, like: Option<(u32, u32)>) -> Case {
    const RING: u32 = 0x80_0000;
    let any = |random: &mut Random, scale, rarity| if like.is_some() { random.real(scale) } else { any(random, scale, rarity) };
    let (nodes, width) = like.unwrap_or_else(|| (1 + random.below(40), 1 + random.below(4)));
    let count = nodes * width.max(2);
    let [head, label, look_at, colors_at, nodes_at, points_at] = [0, 0x100, 0x200, 0x300, 0x1000, 0x2000].map(|at| DATA + at);
    let (hole, vertices) = (DATA + 0x8000 + 16 * random.below(8), DATA + 0x1_0000);
    let mut case = Case::new(Image::Trail, vertices + 0x4000);
    fill(random, &mut case.memory[hole as usize..]);
    case.spu_number = random.below(5);

    let gaps = if like.is_some() { 0 } else { pick(random, &[0, 17, 40]) };
    let node_words: Vec<u32> = (0..nodes * 6)
        .map(|k| match k % 6 {
            0 => between(random, 0.0, 1.0),
            2 => if random.percent(gaps) { 3 } else { 1 },
            _ => any(random, 9.0, 60),
        })
        .collect();
    let mut points: Vec<u32> = (0..nodes * width * 3).map(|_| any(random, 9.0, 60)).collect();
    if random.percent(30) {
        // Two points in one place have no direction.
        let from = 3 * random.below(nodes * width) as usize;
        let to = 3 * random.below(nodes * width) as usize;
        points.copy_within(from..from + 3, to);
        if from >= 3 {
            points.copy_within(from - 3..from, from);
        }
    }
    let mut colors: Vec<u32> = (0..116).map(|_| any(random, 1.0, 60)).collect();
    colors[112] = ONE;
    let mut keys = [0; 3].map(|_| between(random, 0.0, 1.0));
    keys.sort_unstable();
    if random.percent(25) {
        keys[1] = keys[0];
    }
    colors[113..].copy_from_slice(&keys);
    let mut look: Vec<u32> = (0..28).map(|_| any(random, 5.0, 60)).collect();
    look[0] = TRAIL_RING;
    look[3] = 0x0343_0000 + 2 * random.below(64);
    look[4] = width << 16 | random.below(2);
    look[5] = random.below(2) << 16 | 2;

    let needed = (36 * count).next_multiple_of(128);
    let (write, read) = match random.below(5) {
        0 => (RING - 128 * random.below(20), 128 * random.below(80)),
        1 => {
            let write = 128 * random.below(1000);
            (write, write + 128 * (1 + random.below(needed / 128 + 3)))
        }
        2 => {
            let write = 128 * random.below(1000);
            (write, write)
        }
        _ => {
            let write = 0x10_0000 + 128 * random.below(1000);
            (write, write - 128 * random.below(500))
        }
    };
    // Only the part of the ring that is used is in memory.
    let at = if write + needed > RING { 0 } else { write };
    for i in 0..32 {
        put_words(&mut case.memory, TRAIL_RING + 128 * case.spu_number + 4 * i, &[0x5A5A_0000 + i]);
    }
    let line = [0x0545_0080, vertices.wrapping_sub(at), write, read, label, 0x48 + random.below(64)];
    put_words(&mut case.memory, TRAIL_RING + 128 * case.spu_number, &line);
    put_words(&mut case.memory, label, &[read]);
    case.others.watch = (label, random.below(3), write);

    // Now and then the hole is just too small for the commands.
    let spare = if like.is_none() && random.percent(5) { random.below(nodes * 0x60) } else { 0x100 + nodes * 0x60 };
    let hole_size = 0x100 + spare.next_multiple_of(16) + 16 * random.below(32);
    put_words(&mut case.memory, head, &[hole, hole_size, count, 0x1_0000 | nodes]);
    for (at, words) in [(look_at, &look), (colors_at, &colors), (nodes_at, &node_words), (points_at, &points)] {
        put_words(&mut case.memory, at, words);
    }
    let inputs = [
        (head, 0x10), (look_at, 0x70), (colors_at, 0x1D0), (nodes_at, (24 * nodes).next_multiple_of(16)),
        (points_at, (12 * nodes * width).next_multiple_of(16)),
    ];
    case.head(&inputs, &[], (36 * count).next_multiple_of(16) + hole_size + 0x300, 0);
    case.text = format!("{nodes} nodes x {width}, ring at {write:X}, read {read:X}, needs {needed:X}, hole {hole_size:X}, {:X?}", case.others.watch);
    case
}

// ---- 52340253 ----

/// Where the new jobs go, and their parameters.
const NEW_JOBS: u32 = DATA + 0x2_8000;
const NEW_PARAMETERS: u32 = DATA + 0x3_0000;

pub fn commands_case(random: &mut Random) -> Case {
    let count = match random.below(8) {
        0 => 1,
        1 => 20 + random.below(30),
        _ => 1 + random.below(8),
    };
    commands_case_like(random, count, None)
}
/// `like` leaves out what the game was not seen to use, and says whether draws have a
/// state of their own.
pub fn commands_case_like(random: &mut Random, count: u32, like: Option<bool>) -> Case {
    let small = like.is_none() && random.percent(40);
    let [p, k, control, call, constants, list] = [0, 0x400, 0x800, 0xB00, 0x1000, 0x2000].map(|at| DATA + at);
    let call = call + 16 * random.below(8);
    let [block, blocks] = [0x4_0000, 0x8_0000].map(|at| DATA + at);
    let program = |i: u32| DATA + 0x4000 + 0x1000 * i;
    let record = |i: u32| DATA + 0x1_0000 + 0x700 * i;
    let mut case = Case::new(Image::Commands, blocks + if small { Ppu::BLOCKS * 0x8000 } else { 0 });
    let any = |random: &mut Random, scale| if like.is_some() { random.real(scale) } else { any(random, scale, 50) };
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
    put!(p, random.word(), if random.percent(50) { rare } else { random.word() });
    let kinds = if like.is_some() { [1; 2] } else { [0; 2].map(|_| pick(random, &[0, 1, 1, 1, 2])) };
    let sizes = kinds.map(|kind| 64 << kind);
    put!(p + 0x88, control);
    put!(p + 0x90, 0, 0x60_BE80, 0x618 << 16 | random.below(65536), 0x1409_D500, kinds[0], sizes[0]);
    put!(p + 0xA8, 0, 0x60_0A80, 0x260 << 16 | random.below(65536), 0x6F_E780, kinds[1], sizes[1]);
    let programs = 1 + random.below(4);
    let mut ids: Vec<u8> = (0..10).collect();
    for i in 0..10 {
        ids.swap(i, random.below(10) as usize);
    }
    let choose = random.percent(50);
    if choose {
        ids[..programs as usize].sort_unstable();
        ids[0] = 0;
        let turn = random.below(programs) as usize;
        ids[..programs as usize].rotate_left(turn);
    }
    ids.truncate(programs as usize);
    case.memory[p as usize + 0xC0..][..3].copy_from_slice(&[programs as u8, pick(random, &ids), choose.into()]);
    case.memory[p as usize + 0xC3..][..ids.len()].copy_from_slice(&ids);
    let defaults = p + 0xD0;
    let some = if random.percent(50) { 0x400_0000 } else { random.word() };
    let alpha = random.below(2) * random.below(256);
    put!(defaults, some, random.below(5), alpha, random.below(16), random.word());
    numbers!(constants, 0x234, 2.0);

    // Counts and places.
    let first = random.below(5);
    let start = 128 * random.below(20);
    // Large draws have holes of up to 10 KB.
    let block_size = if small { start + 0x1400 + 16 * random.below(0x700) } else { 0x3_FFF0 };
    let rooms = [count * (sizes[0] + sizes[1]), count * 0x200];
    let tight = like.is_none() && random.percent(3);
    let jobs_size = if tight { 64 } else { rooms[0] };
    put!(k, first + count, first, NEW_JOBS, jobs_size, NEW_PARAMETERS, rooms[1], call, random.below(2));
    let mode = random.word();
    put!(k + 0x20, pick(random, &[0x405, mode]), random.below(2) << 24, 0, 0);
    for i in 0..first + count {
        put!(list + 4 * i, if i >= first { record(i - first) } else { random.word() });
    }

    // Draws.
    let far = |random: &mut Random| 0x1000_0000 + 16 * random.below(0x10_0000);
    for i in 0..count {
        let r = record(i);
        numbers!(r, 0x184, 4.0);
        let unknown = if random.percent(50) { random.word() & 0xFFFF_FF00 } else { 0 };
        let flags = match like {
            None => bits(random, &[1, 2, 4, 8, 16, 32]) | unknown,
            Some(has_state) => 2 | u32::from(has_state) << 2,
        };
        put!(r, flags);
        let (vertices, indices) = (random.below(900), random.below(3000));
        let most = if !small && like.is_none() && random.percent(2) { random.below(0x9_0000) } else { random.below(20_000) };
        let source = if random.percent(16) { pick(random, &[0, 1, 2, 4, 8]) } else { 16 * random.below(400) };
        put!(r + 4, random.below(7) << 5 | random.below(32), most, vertices, indices, vertices, source);
        put!(r + 0x1C, 1 + random.below(3), far(random), far(random), far(random));
        if random.percent(33) {
            put!(r + 0x70, 0);
        }
        let extra = far(random);
        put!(r + 0x98, if random.percent(25) { 0 } else { extra });
        for word in 0..6 {
            put!(r + 0x80 + 4 * word, random.word());
        }
        let state = r + 0xB0;
        put!(state, bits(random, &[1, 1, 2, 8, 16, 32, 64, 128, 256]) | (random.word() & 0xFFFF_FE00), random.below(8));
        put!(state + 0x1E8, random.word());
        let (reference, small_one) = (random.word(), random.below(256));
        put!(state + 0x1D8, pick(random, &[0, reference, small_one, small_one]));
        if random.percent(50) {
            for word in 0..16 {
                put!(state + 8 + 4 * word, between(random, 0.0, 1.0));
            }
        }
        put!(r + 0x320, pick(random, &ids).into(), random.below(5));
        for entry in 0..random.below(5) {
            put!(r + 0x328 + 20 * entry, random.below(141));
        }
        let own = word(&case.memory, r + 0x324);
        for entry in 0..own {
            put!(r + 0x328 + 20 * entry, random.below(141));
        }
    }

    // Programs.
    let mut inputs = vec![(p, 0x250), (constants, 0x8D0), (k, 0x30), (list, (4 * (first + count)).next_multiple_of(16)), (record(0), 0x610)];
    if count != 1 {
        inputs.push((record(1), 0x610));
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
                let id = match random.below(3) {
                    0 => 9 + random.below(9),
                    1 => 54 + random.below(9),
                    _ => random.below(141),
                };
                put!(patches + 64 * patch + 0x3C, id);
            }
            inputs.push((patches, 64 * taken));
        }
    }

    // The control block of each SPU that runs this job.
    case.spu_number = 2 + random.below(5);
    let words: Vec<u32> = (0..5 * 32).map(|_| random.word()).collect();
    put_words(&mut case.memory, control, &words);
    let own = control + 128 * (case.spu_number - 2);
    put!(own, start, block, block_size, random.word() & 0xFFF_FF80, random.below(64));
    case.others.ppu = Ppu::new(own, random.below(4), blocks, random.word());

    // Something that no draw of the game has.
    let wrong = if like.is_none() && random.percent(3) { 1 + random.below(8) } else { 0 };
    let last = record(count - 1);
    match wrong {
        1 => put!(last + 0x18, 20),
        2 => put!(last + 0x1C, 0x400),
        3 => put!(last + 0x24, 0x1000_0004),
        4 => put!(own + 0x10, 64),
        5 => put!(last + 8, 0x20_0000),
        6 => put!(list + 4 * first, record(0) + 4),
        7 => put!(p + 0xA0, 3),
        8 => put!(own + 4, 0x7FFF_FFF0),
        _ => {}
    }
    case.head(&inputs, &[], 0, 0x1_0000);
    case.text = format!(
        "{count} draws, jobs of {sizes:?} bytes, programs {ids:?} (chosen: {choose}), block {start:X} of {block_size:X}, wrong {wrong}, {:?}",
        case.others.ppu);
    case
}

/// What differs in memory. Behind the inputs of each new job the original leaves
/// bytes of its stack: they have to be zero here.
pub fn commands_difference(case: &Case, right: &Run, ours: &Run) -> Option<String> {
    let mut expected = right.memory.clone();
    let mesh_image = 0x60_BE80;
    // Where the sizes of the new jobs are, and where those go.
    let (size, new_jobs, new_parameters) = match case.image {
        Image::Draws => (last::DRAW_PARAMETERS + 0xAC, last::NEW_JOBS, last::NEW_PARAMETERS),
        _ => (DATA + 0xA4, NEW_JOBS, NEW_PARAMETERS),
    };
    let size_at = |image: u32| word(&case.memory, if image == mesh_image { size } else { size + 0x18 });
    let sent = right.log.iter().filter(|t| t.command == 0x20 && t.tag == 7 && (new_jobs..new_parameters).contains(&t.address));
    let end = new_jobs + sent.map(|t| t.size).sum::<u32>();
    let mut at = new_jobs;
    while at < end {
        let size = size_at(word(&expected, at + 4));
        let inputs = (word(&expected, at + 8) & 0xFFFF) / 8;
        let garbage = (0x30 + 8 * inputs).min(size)..size;
        expected[(at + garbage.start) as usize..(at + garbage.end) as usize].fill(0);
        at += size;
    }
    first_difference(&expected, &ours.memory).map(|text| format!("memory: {text}"))
}
