//! Random inputs for kernels and for whole jobs.

use super::{Kernel, Random, Store, slot_from, store};
use crate::imp::job_84ab28ab::{Entry, Frame, Slot};
use crate::imp::local_store::{LocalStore, a16, a128};

/// Clip matrix of a plain camera: w is z.
const CAMERA: [f32; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 1., 0., 0., -0.1, 1.];

// Where a kernel case has what. Everything is apart, up to 512 vertices.
pub const P: u32 = 0x8000;
pub const G: u32 = 0x8100;
pub const S: u32 = 0x8200;
pub const VERTICES: u32 = 0x9000;
const DELTAS: u32 = 0x1_2000;
const UVS: u32 = 0x1_3800;
const MORPH: u32 = 0x1_4000;
const PALETTE: u32 = 0x1_8800;
pub const SCRATCH: u32 = 0x1_C800;
pub const INDICES: u32 = 0x2_3800;
pub const OUT_VERTICES: u32 = 0x2_5800;
pub const OUT_INDICES: u32 = 0x2_F000;
pub const STACK: u32 = 0x3_F000;
/// Local store that a kernel case compares.
pub const COMPARED: usize = 0x3_E000;

pub fn put(ls: &mut Store, at: u32, words: &[u32]) {
    for (i, word) in words.iter().enumerate() {
        LocalStore(ls).set_word(at + 4 * i as u32, *word);
    }
}
fn fill(random: &mut Random, bytes: &mut [u8]) {
    for chunk in bytes.chunks_mut(4) {
        let word = random.word().to_le_bytes();
        chunk.copy_from_slice(&word[..chunk.len()]);
    }
}

/// Output features, source attributes and stride that go together.
fn layout(random: &mut Random, most_uv: u32) -> (u32, u32, u32) {
    let uv = random.below(most_uv + 1);
    let attributes = random.word() & 0x16 | uv << 5;
    let mut f = random.word() & 0xFFEE_C02E;
    if random.percent(80) {
        // Only what the source has.
        if attributes & 2 == 0 { f &= !4 }
        if attributes & 4 == 0 { f &= !0x4_0008 }
        if f & 4 == 0 { f &= !0x4_0008 }
        if f & 8 == 0 { f &= !0x4_0000 }
    }
    if uv == 0 { f &= !0x20 }
    if random.percent(8) { f &= !0x2E }
    if attributes & 4 == 0 && f & 0xC == 8 { f &= !8 }
    let sets = if f & 0x20 != 0 { (0..uv).filter(|i| f >> (21 + i) & 1 != 0).count() as u32 } else { 0 };
    let on = |bit: u32, size: u32| if f & bit != 0 { size } else { 0 };
    let mut stride = 12 + on(4, 4) + on(8, 8) + on(2, 4) + 4 * sets;
    if f & 0x4_0000 != 0 { stride = stride.max(24) }
    if random.percent(30) { stride += 4 * random.below(4) }
    (f, attributes, stride)
}
/// Bytes of `n` vertices in the source.
fn source_size(attributes: u32, n: u32) -> u32 {
    let has = |bit: u32| attributes >> bit & 1;
    12 * n + 4 * n * (has(1) + has(2) + has(4) + (attributes >> 5 & 15)) + a16(n * has(2)) + 8 * n
}

/// Input of one kernel.
pub struct KernelCase {
    pub ls: Store,
    pub frame: Frame,
    pub slot: Slot,
    /// Where the original has the slot.
    pub slot_at: u32,
    pub text: String,
}

/// `background` is a local store with the program, and any bytes in the rest.
pub fn kernel_case(random: &mut Random, background: &Store, kernel: Kernel) -> KernelCase {
    let mut ls = background.clone();
    let class = random.below(4);
    let n = 4 * if random.percent(5) { 1 + random.below(128) } else { 1 + random.below(16) };
    let most_uv = if random.percent(20) { 8 } else { 4 };
    let (features, attributes, stride) = layout(random, most_uv);
    let most = (n + 4 * random.below(3)).min(512);
    let slot_at = S + if random.percent(50) { 0x58 } else { 0x98 };
    let cull = random.below(64);
    let base = if random.percent(50) { 0 } else { random.word() & 0xFFFF };
    let used = 4 * random.below(4);
    let triangles = if random.percent(10) { 1 } else { 1 + random.below(if n > 64 { 1000 } else { 100 }) };
    let count = match random.below(100) {
        // The original never comes to its end without a triangle in `cull_frustum`.
        0..3 if kernel == Kernel::CullBack => random.below(3),
        3..80 => 3 * triangles,
        _ => 3 * triangles + random.below(3),
    };

    // Parameters: matrices first, then the fields over them.
    let few = if class == 3 { 3 } else { class.min(1) };
    let mut parameters: [u32; 64] = std::array::from_fn(|_| random.number(few));
    if random.percent(50) {
        parameters[12..28].copy_from_slice(&CAMERA.map(f32::to_bits));
    }
    let factor = if random.percent(70) { random.real(1.0) } else { random.number(3) };
    for (at, word) in [(3, features), (4, stride), (5, cull), (7, 1), (8, random.below(6)), (9, 1), (10, factor), (60, G)] {
        parameters[at] = word;
    }
    put(&mut ls, P, &parameters);
    put(&mut ls, G, &[attributes]);
    let (clip_buffer, directions) = (SCRATCH + 12 * most, SCRATCH + 28 * most);
    let (has_uv, has_morph) = (random.below(2), random.below(2));
    for (at, word) in [(0x08, P), (0x28, clip_buffer), (0x2C, directions), (0x48, PALETTE), (0x50, has_uv), (0x54, has_morph)] {
        put(&mut ls, S + at, &[word]);
    }
    let words = [
        INDICES, count, base, random.word(), VERTICES, n, DELTAS, UVS, MORPH, VERTICES, VERTICES + 20 * n, random.word(),
        OUT_VERTICES, used, OUT_INDICES, 2 * random.below(8),
    ];
    put(&mut ls, slot_at, &words);

    fill(random, &mut ls[VERTICES as usize..][..source_size(attributes, n) as usize]);
    for (at, count) in [(VERTICES, 3 * n), (DELTAS, 3 * n), (MORPH, 9 * n), (PALETTE, 0x1000)] {
        for i in 0..count {
            if at == PALETTE && class == 2 && i % 7 != 0 {
                continue;
            }
            let word = random.number(class);
            put(&mut ls, at + 4 * i, &[word]);
        }
    }
    if random.percent(50) {
        // As in real meshes: most vertices have few influences.
        let from = VERTICES + source_size(attributes, n) - 8 * n;
        for i in 0..n / 4 {
            for k in 1..4 {
                if random.percent(30 * k) {
                    put(&mut ls, from + 32 * i + 16 + 4 * k, &[0]);
                }
            }
        }
    }
    if kernel != Kernel::Unpack {
        for i in 0..6 * n {
            let word = random.number(class);
            put(&mut ls, directions + 4 * i, &[word]);
        }
    }
    let visibility = random.below(4);
    for i in 0..n {
        let flags = match visibility {
            0 => 0,
            1 => if random.percent(15) { random.word() & 0x8000_003F } else { 0 },
            2 => 1 | random.word() & 0x3F,
            _ => random.word(),
        };
        let vertex = [random.number(class), random.number(class), flags];
        put(&mut ls, clip_buffer + 16 * i, &vertex);
    }
    let thin = random.percent(30);
    let mut before = 0;
    for i in 0..count + 3 {
        let index = if thin && i % 3 == 2 { before } else { base.wrapping_add(random.below(n)) as u16 };
        LocalStore(&mut ls).set_half(INDICES + 2 * i, index);
        before = index;
    }

    let frame = Frame {
        clip_buffer, directions, palette: PALETTE, has_replacement_uv: has_uv != 0, has_morph: has_morph != 0,
        ..Frame::read(&LocalStore(&mut ls), P, attributes)
    };
    let text = format!("F={features:X} g={attributes:X} stride={stride} C={cull:X} n={n} indices={count} base={base:X} class={class}");
    KernelCase { ls, frame, slot: slot_from(words), slot_at, text }
}

/// Local stores with the program, and any bytes in the rest.
pub fn backgrounds(program: &Store) -> [Store; 4] {
    [1, 2, 3, 4].map(|seed| {
        let mut ls = program.clone();
        fill(&mut Random::new(seed), &mut ls[P as usize..0x3_F000]);
        ls
    })
}

// Guest memory of a job case.
pub const MEMORY: usize = 0xB0_0000;
const RINGS: u32 = 0x2_1000;
pub const READ_POSITION: u32 = 0x2_2000;
pub const DESCRIPTOR_EA: u32 = 0x2_3000;
const PROGRAM_EA: u32 = 0x2_4000;
pub const HOLES: u32 = 0x3_0000;
const MESH: u32 = 0x4_0000;
const STREAMS: [u32; 3] = [0x12_0000, 0x13_0000, 0x14_0000];
const INPUTS: u32 = 0x18_0000;
/// The ring, 8 MB.
pub const RING_EA: u32 = 0x20_0000;
const RING: u32 = 0x80_0000;

/// What a job case should look like. The default is anything.
#[derive(Clone, Default)]
pub struct Wanted {
    pub segments: Option<u32>,
    /// Vertices of every segment, and triangles.
    pub size: Option<(u32, u32)>,
    pub features: Option<(u32, u32, u32)>,
    pub cull: Option<u32>,
    pub hole: Option<(u32, u32)>,
    pub write_position: Option<fn(u32) -> u32>,
    pub read_position: Option<fn(u32, u32) -> u32>,
    pub reads_until_free: Option<u32>,
    pub job_type: Option<u32>,
    pub spu_number: Option<u32>,
    /// Segments whose triangles are all outside.
    pub hidden: Option<fn(u32) -> bool>,
    /// Positions as in a real mesh: this share of triangles, in percent, is culled by
    /// cull flags 3.
    pub realistic: Option<u32>,
    pub no_streams: bool,
    pub enough_output: bool,
}

/// A job, set up in a local store like the port's runner does, and in memory.
pub struct JobCase {
    pub ls: Store,
    pub memory: Vec<(u32, Vec<u8>)>,
    pub entry: Entry,
    pub watch: (u32, u32, u32),
    pub segments: u32,
    pub stride: u32,
    pub cull: u32,
    pub vertices: u32,
    pub indices: u32,
    pub hole: (u32, u32),
    pub write_position: u32,
    pub ring_size: u32,
    pub label: u32,
    pub spu_number: u32,
    pub output_too_small: bool,
    /// The local store up to the stack.
    pub below_stack: usize,
    pub above_stack: usize,
    pub text: String,
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_be_bytes()).collect()
}
fn padded(mut bytes: Vec<u8>, size: u32) -> Vec<u8> {
    bytes.resize(a16(size.max(bytes.len() as u32)) as usize, 0);
    bytes
}

/// `None` if the mesh does not fit into a local store. `dirty` leaves any bytes in
/// the buffers that the runner clears.
pub fn job_case(random: &mut Random, program: &Store, wanted: &Wanted, dirty: bool) -> Option<JobCase> {
    let mut ls = program.clone();
    let (features, attributes, stride) = wanted.features.unwrap_or_else(|| layout(random, 4));
    let features = features & !0x10;
    let class = if wanted.realistic.is_some() { 0 } else { random.below(4) };
    let segments = wanted.segments.unwrap_or_else(|| [1, 1, 2, 3, 4, 5][random.below(6) as usize]);
    let spu_number = wanted.spu_number.unwrap_or_else(|| random.below(6));
    let mut cull = if random.percent(80) { 1 | random.word() & 0x3E } else { random.word() & 0x3E };
    if random.percent(30) { cull &= !6 }
    let cull = wanted.cull.unwrap_or(cull);

    let large = random.percent(4);
    let most = wanted.size.map_or_else(|| 4 * (1 + random.below(if large { 128 } else { 12 })), |size| size.0);
    let counts: Vec<u32> = (0..segments).map(|_| if wanted.size.is_some() { most } else { 4 * (1 + random.below(most / 4)) }).collect();
    let triangles: Vec<u32> = (0..segments)
        .map(|_| wanted.size.map_or_else(|| 1 + random.below(if large { 3500 } else { 80 }), |size| size.1)).collect();
    let most_indices = 3 * triangles.iter().max()?;
    let (vertex_total, index_total) = (counts.iter().sum::<u32>(), 3 * triangles.iter().sum::<u32>());
    let has_deltas = features & 0x2_0000 != 0;
    let (has_uv, has_morph) = (!wanted.no_streams && random.percent(30), !wanted.no_streams && random.percent(30));
    let morph_size = 12 * (1 + random.below(3));

    let (hole, hole_size) = wanted.hole.unwrap_or_else(|| {
        let more = if large { 128 * 4 } else { 0 };
        (HOLES + 16 * random.below(32), 128 * (3 + random.below(4)) + 16 * random.below(8) + more)
    });
    let ring_size = a128(a128(vertex_total * stride) + a128(2 * index_total + 12 * segments));
    if ring_size > RING / 2 { return None }
    let write = wanted.write_position.map_or_else(
        || match random.below(4) {
            0 => 0,
            1 => 128 * random.below(RING / 128),
            2 => RING - ring_size + 128 * random.below(3),
            _ => RING - 128 * random.below(100),
        }.min(RING),
        |f| f(ring_size),
    );
    let read = |random: &mut Random| wanted.read_position.map_or_else(
        || match random.below(5) {
            0 => write,
            1 => 0,
            2 => write + ring_size,
            3 => write + 128 * random.below(200),
            _ => 128 * random.below(RING / 128),
        },
        |f| f(write, ring_size),
    );
    let (read_known, read_now) = (read(random), read(random));
    let reads = wanted.reads_until_free.unwrap_or_else(|| random.below(4));

    // Parameters.
    let mut p: Vec<u32> = (0..64).map(|_| random.number(if class == 3 { 3 } else { 0 })).collect();
    if random.percent(70) || wanted.realistic.is_some() {
        p[12..28].copy_from_slice(&CAMERA.map(f32::to_bits));
    }
    if wanted.realistic.is_some() {
        // A rotation and a move, so that the mesh stays in front of the camera.
        let (s, c) = 0.3f32.sin_cos();
        p[28..44].copy_from_slice(&[c, s, 0., 0., -s, c, 0., 0., 0., 0., 1., 0., 0.05, -0.05, 3., 1.].map(f32::to_bits));
    }
    let stream = |on: bool, at: u32| if on { at } else { 0 };
    let head = [
        RINGS, hole, hole_size, features, stride, cull, stream(has_deltas, STREAMS[0]), stream(has_uv, STREAMS[1]),
        random.below(5), stream(has_morph, STREAMS[2]), random.real(1.0), morph_size,
    ];
    p[..12].copy_from_slice(&head);

    // Mesh header, and the segments.
    let most_data = counts.iter().map(|&n| source_size(attributes, n)).max()?;
    let mut g = vec![attributes, index_total, vertex_total, most_indices, most, most_data, segments, 0];
    let mut memory = vec![];
    let mut first = None;
    let mut at = MESH;
    for i in 0..segments as usize {
        let (n, triangles) = (counts[i], triangles[i]);
        let base = if random.percent(50) { 0 } else { random.below(0xF000) };
        let hidden = wanted.hidden.is_some_and(|f| f(i as u32));
        let mut data = vec![0; source_size(attributes, n) as usize];
        fill(random, &mut data);
        for (k, word) in data[..12 * n as usize].chunks_exact_mut(4).enumerate() {
            let value = if wanted.realistic.is_some() {
                // A strip: a grid of two rows, not flat.
                let (group, lane) = (k as u32 / 12, k as u32 % 4);
                let v = 4 * group + lane;
                let x = match k / 4 % 3 {
                    0 => (v / 2) as f32 / n as f32 - 0.25,
                    1 => (v % 2) as f32 * 0.4 + random.below(100) as f32 * 0.0005,
                    _ => random.below(100) as f32 * 0.001,
                };
                x.to_bits()
            } else if hidden && k / 4 % 3 == 0 {
                1e6f32.to_bits()
            } else {
                random.number(class)
            };
            word.copy_from_slice(&value.to_be_bytes());
        }
        if wanted.realistic.is_some() {
            // One or two influences that add up to 1.
            let skin = data.len() - 8 * n as usize;
            for group in data[skin..].chunks_exact_mut(32) {
                let (indices, weights) = group.split_at_mut(16);
                indices.iter_mut().for_each(|index| *index %= 40);
                weights.fill(0);
                for v in 0..4 {
                    let second = if random.percent(50) { random.below(128) as u8 } else { 0 };
                    (weights[v], weights[4 + v]) = (255 - second, second);
                }
            }
        }
        let mut indices: Vec<u16> = (0..3 * triangles).map(|_| (base + random.below(n)) as u16).collect();
        if let Some(culled) = wanted.realistic {
            for (t, triangle) in indices.chunks_exact_mut(3).enumerate() {
                let v = t as u32 % (n - 2);
                let even = v % 2 == 0;
                let turned = random.percent(culled);
                let [b, c] = if even != turned { [v + 1, v + 2] } else { [v + 2, v + 1] };
                triangle.copy_from_slice(&[v, b, c].map(|v| (base + v) as u16));
            }
        } else if random.percent(12) {
            indices.chunks_exact_mut(3).for_each(|t| t[1] = t[0]);
        }
        let indices = padded(indices.iter().flat_map(|i| i.to_be_bytes()).collect(), 0);
        let (vertices_at, indices_at) = (at, at + a128(data.len() as u32));
        at = indices_at + a128(indices.len() as u32);
        g.extend([vertices_at, n, data.len() as u32, indices_at, 3 * triangles, base, 0, 0]);
        first.get_or_insert_with(|| (data.clone(), indices.clone()));
        memory.push((vertices_at, data));
        memory.push((indices_at, indices));
    }
    assert!(at < STREAMS[0]);
    let first = first?;
    let mut inputs = vec![bytes(&p), bytes(&g), padded(first.1, 2 * most_indices), padded(first.0, most_data)];
    for (on, address, size, numbers) in
        [(has_deltas, STREAMS[0], 12, true), (has_uv, STREAMS[1], 4, false), (has_morph, STREAMS[2], morph_size, true)]
    {
        if on {
            let words: Vec<u32> =
                (0..vertex_total * size / 4).map(|_| if numbers { random.number(class) } else { random.word() }).collect();
            let whole = bytes(&words);
            inputs.push(padded(whole[..(counts[0] * size) as usize].to_vec(), most * size));
            memory.push((address, whole));
        }
    }
    if features & 0x8000 != 0 {
        // 40 matrices if the indices keep to them, else as many as fit.
        let matrices = if wanted.realistic.is_some() { 40 } else if large { 64 } else { 256 };
        let palette: Vec<u32> = (0..matrices).flat_map(|_| -> [u32; 16] {
            if wanted.realistic.is_some() {
                let (s, c) = (random.below(100) as f32 * 0.001).sin_cos();
                [c, s, 0., 0., -s, c, 0., 0., 0., 0., 1., 0., 0.01, 0.01, 0., 1.].map(f32::to_bits)
            } else {
                std::array::from_fn(|_| random.number(class.min(1)))
            }
        }).collect();
        inputs.push(bytes(&palette));
    }

    // The ring.
    let mut line: Vec<u32> = (0..32).map(|_| random.word()).collect();
    line[0] = if random.percent(70) { 128 * random.below(1000) } else { 2 * random.below(100_000) };
    line[1..5].copy_from_slice(&[RING_EA, write, read_known, READ_POSITION]);
    let label = line[5];
    memory.push((RINGS + 128 * spu_number, bytes(&line)));
    memory.push((READ_POSITION, bytes(&[read_now])));
    // What the job reads back if it wrote nothing there.
    let room = if write + ring_size > RING { 0 } else { write };
    memory.push((RING_EA + room, bytes(&[random.word()])));
    let mut holes = vec![0; 0x1000];
    fill(random, &mut holes);
    memory.push((HOLES, holes));

    // The runner's work: every region starts at a multiple of 1024.
    let region = |x: u32| x.next_multiple_of(1024);
    let input_at = region(24960);
    let mut descriptor = vec![0; 64];
    let mut at = input_at;
    let mut address = INPUTS;
    for (i, input) in inputs.iter().enumerate() {
        let size = input.len() as u32;
        if size > 0x7FFF || (at + size) as usize > ls.len() { return None }
        ls[at as usize..][..input.len()].copy_from_slice(input);
        (descriptor[12 + 2 * i], descriptor[13 + 2 * i]) = (size, address);
        memory.push((address, input.clone()));
        at += a16(size);
        address += a128(size);
    }
    assert!(address <= RING_EA);
    let slots = segments.min(2) * (a16(most * stride + 16) + a16(2 * most_indices + 16));
    let output_too_small = !wanted.enough_output && random.percent(10);
    let output_size = slots + if output_too_small { 0 } else { 16 + a16(hole_size + 0x100) };
    // The original writes past the end of a buffer that is too small. Room for it,
    // but where the layout has to be the runner's.
    let real_output = if dirty { slots + 16 + a16(hole_size + 0x100) + 0x100 } else { output_size };
    let mut scratch = 28 * most + 24 * most + 64;
    if segments > 1 {
        scratch += a16(most_data) + a16(2 * most_indices) + (12 + 4 + morph_size) * most;
    }
    let output_at = region(at);
    let scratch_at = output_at + region(real_output);
    let top = scratch_at + region(a16(scratch) + 8192);
    let (context, descriptor_at) = (0x3_FBC0, 0x3_FC00);
    if top > context { return None }
    descriptor[2] = (24960 / 16) << 16 | (8 * inputs.len() as u32);
    descriptor[5] = output_at - input_at;
    descriptor[6] = output_size;
    descriptor[7] = a16(scratch) / 16;
    descriptor[11] = wanted.job_type.unwrap_or_else(|| random.word());
    if !dirty {
        descriptor[1] = PROGRAM_EA;
        memory.push((PROGRAM_EA, program[..24960].to_vec()));
    }
    memory.push((DESCRIPTOR_EA, bytes(&descriptor)));
    put(&mut ls, descriptor_at, &descriptor);
    put(&mut ls, context, &[input_at]);
    let tag = if dirty { 1 + random.below(5) } else { 20 };
    put(&mut ls, context + 0x1C, &[output_at, scratch_at, tag]);
    put(&mut ls, 0x1C8, &[spu_number]);
    if dirty {
        fill(random, &mut ls[output_at as usize..top as usize - 32]);
    }
    // The runner leaves 32 bytes. Any other multiple of 16 has to do as well.
    let stack = top - 32 - if dirty { 16 * random.below(16) } else { 0 };
    let text = format!(
        "F={features:X} g={attributes:X} stride={stride} C={cull:X} vertices={counts:?} triangles={triangles:?} class={class} \
         write={write:X} hole={hole:X}+{hole_size:X}");
    Some(JobCase {
        ls, memory, entry: Entry { context, descriptor: descriptor_at, stack },
        watch: (READ_POSITION, reads, write), segments, stride, cull, vertices: vertex_total, indices: index_total,
        hole: (hole, hole_size), write_position: write, ring_size, label, spu_number, output_too_small,
        below_stack: (scratch_at + a16(scratch)) as usize, above_stack: top as usize, text,
    })
}

/// An empty main memory.
pub fn memory() -> Vec<u8> {
    vec![0; MEMORY]
}
/// Puts a case into main memory.
pub fn load(memory: &mut [u8], case: &JobCase) {
    for (at, bytes) in &case.memory {
        memory[*at as usize..][..bytes.len()].copy_from_slice(bytes);
    }
}

/// An empty kernel state, for inputs written by hand.
pub fn plain_kernel(program: &Store) -> (Store, Frame, Slot) {
    let mut ls = program.clone();
    let slot = Slot {
        indices: INDICES, vertices: VERTICES, count: 4, positions: VERTICES, out_vertices: OUT_VERTICES,
        out_indices: OUT_INDICES, ..Slot::default()
    };
    put(&mut ls, P + 0xF0, &[G]);
    for (at, word) in [(0x08, P), (0x28, SCRATCH), (0x2C, SCRATCH + 0x1000)] {
        put(&mut ls, S + at, &[word]);
    }
    let _ = store; // the same type, made elsewhere
    (ls, Frame { clip_buffer: SCRATCH, directions: SCRATCH + 0x1000, ..Frame::default() }, slot)
}

/// The end of the part of the local store that a captured job has to leave as the
/// original does: what follows is scratch or stack of either's own.
pub fn state_ranges(image: super::oracle::Image, staged: &super::six::Staged) -> usize {
    use super::oracle::Image;
    match image {
        // Its scratch holds the vertices between the steps.
        Image::Mesh => staged.top as usize - 32 - 0xA00,
        // Both keep other things in theirs.
        Image::Inflate | Image::Commands | Image::Draws | Image::Ribbon | Image::Blend | Image::Clip | Image::Contacts => 0,
        _ => staged.scratch as usize,
    }
}
