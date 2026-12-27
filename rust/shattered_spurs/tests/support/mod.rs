//! Inputs, and the two sides that get them: the recompiled job and Rust.
//!
//! Every test crate that uses this names the implementation under test `imp`: the
//! library, or in `faults.rs` a second copy of its modules with errors in it.
#![allow(dead_code)]

pub mod five;
pub mod generate;
pub mod contacts;
pub mod last;
pub mod oracle;
pub mod real;
pub mod six;

use crate::imp::job_84ab28ab::{Backend, Frame, Job, Refused, Slot, Transfer, Transfers};
use crate::imp::local_store::{LocalStore, SIZE};
use crate::imp::math::{Arith, Scalar};
use crate::imp::{cull, skinning, transform, vertex};

/// A whole local store.
pub type Store = Box<[u8; SIZE]>;
/// An empty local store.
pub fn store() -> Store {
    vec![0; SIZE].into_boxed_slice().try_into().unwrap()
}

/// A small, seeded generator (xorshift64*), so every failure can be repeated.
pub struct Random(u64);
impl Random {
    pub fn new(seed: u64) -> Self {
        let mut random = Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..4 {
            random.word();
        }
        random
    }
    pub fn word(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }
    /// A number below `limit`.
    pub fn below(&mut self, limit: u32) -> u32 {
        self.word() % limit
    }
    /// True in this many of 100 cases.
    pub fn percent(&mut self, p: u32) -> bool {
        self.below(100) < p
    }
    /// A number between −scale and scale.
    pub fn real(&mut self, scale: f32) -> u32 {
        (((self.word() >> 8) as f32 / 8_388_608.0 - 1.0) * scale).to_bits()
    }
    /// The bits of a number: ordinary (0), of many sizes (1), any (2), or often
    /// at an edge (3).
    pub fn number(&mut self, class: u32) -> u32 {
        const EDGES: [u32; 14] = [
            0, 0x8000_0000, 0x3F80_0000, 0xBF80_0000, 0x7FFF_FFFF, 0xFFFF_FFFF, 0x7F80_0000, 1, 0x8000_0001, 0x0080_0000,
            0x007F_FFFF, 0x3F7F_FFFF, 0x7F7F_FFFF, 0xFF7F_FFFF,
        ];
        match class {
            0 => self.real(2.0),
            1 => {
                let scale = 2f32.powi(self.below(12) as i32 - 4);
                self.real(scale)
            }
            2 => self.word(),
            _ => match self.below(8) {
                0 => EDGES[self.below(EDGES.len() as u32) as usize],
                1 => self.word(),
                2 => self.word() & 0x807F_FFFF | 0x7F00_0000 | self.below(2) << 23,
                3 => self.word() & 0x80FF_FFFF,
                _ => self.real(4.0),
            },
        }
    }
}

/// How many cases to run: fewer without optimization, and `SPURS_CASES` times as
/// many if that is set.
pub fn cases(release: u64) -> u64 {
    let times: f64 = std::env::var("SPURS_CASES").map_or(1.0, |v| v.parse().expect("SPURS_CASES is a number"));
    ((release as f64 * times) as u64 / if cfg!(debug_assertions) { 20 } else { 1 }).max(20)
}

/// Runs `f` for every case number, on several threads, and adds up what they return.
pub fn parallel<const N: usize>(cases: u64, f: impl Fn(u64) -> [u64; N] + Sync) -> [u64; N] {
    // `SPURS_THREADS` leaves room for other work.
    let threads = std::env::var("SPURS_THREADS").ok().and_then(|v| v.parse().ok());
    let threads = threads.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get() as u64).min(6));
    let f = &f;
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    let mut sum = [0; N];
                    for case in (t..cases).step_by(threads as usize) {
                        for (sum, n) in sum.iter_mut().zip(f(case)) {
                            *sum += n;
                        }
                    }
                    sum
                })
            })
            .collect();
        workers.into_iter().fold([0; N], |mut total, worker| {
            for (total, n) in total.iter_mut().zip(worker.join().expect("a worker failed")) {
                *total += n;
            }
            total
        })
    })
}

/// The kernels, and where the original has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    Unpack, Delta, Skin, World, NormalOnly, Morph, Clip, CullBack, CullFrustum, PackPos, WriteXyz, Passthrough, Binormal,
    Process,
}
impl Kernel {
    /// The 13 kernels, and the sequence of them.
    pub const ALL: [Kernel; 14] = {
        use Kernel::*;
        [Unpack, Delta, Skin, World, NormalOnly, Morph, Clip, CullBack, CullFrustum, PackPos, WriteXyz, Passthrough,
         Binormal, Process]
    };
    pub fn entry(self) -> u32 {
        [0x1830, 0x13A8, 0x4900, 0x4040, 0x3EA8, 0x1430, 0x24A8, 0x0C10, 0x1658, 0x1318, 0x1C28, 0x0758, 0x1A38, 0x4A60]
            [self as usize]
    }
    pub fn run(self, backend: Backend, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
        #[cfg(all(target_arch = "aarch64", feature = "neon"))]
        if backend == Backend::Neon {
            use crate::imp::simd_aarch64 as neon;
            return match self {
                Kernel::Unpack => neon::unpack(ls, frame, slot),
                Kernel::Delta => neon::delta(ls, frame, slot),
                Kernel::Skin => neon::skin(ls, frame, slot),
                Kernel::World => neon::world(ls, frame, slot),
                Kernel::NormalOnly => neon::normal_only(ls, frame, slot),
                Kernel::Morph => neon::morph(ls, frame, slot),
                Kernel::Clip => neon::clip(ls, frame, slot),
                Kernel::CullBack => neon::cull_back(ls, frame, slot),
                Kernel::WriteXyz => neon::write_xyz(ls, frame, slot),
                Kernel::Binormal => neon::binormal(ls, frame, slot),
                Kernel::Process => neon::process(ls, frame, slot),
                Kernel::CullFrustum | Kernel::PackPos | Kernel::Passthrough => self.run(Backend::Scalar, ls, frame, slot),
            };
        }
        let _ = backend;
        self.run_with(&mut Scalar::new(), ls, frame, slot);
    }
    pub fn run_with<A: Arith>(self, a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
        match self {
            Kernel::Unpack => vertex::unpack(a, ls, frame, slot),
            Kernel::Delta => transform::delta(a, ls, frame, slot),
            Kernel::Skin => skinning::skin(a, ls, frame, slot),
            Kernel::World => transform::world(a, ls, frame, slot),
            Kernel::NormalOnly => transform::normal_only(a, ls, frame, slot),
            Kernel::Morph => transform::morph(a, ls, frame, slot),
            Kernel::Clip => transform::clip(a, ls, frame, slot),
            Kernel::CullBack => cull::cull_back(a, ls, frame, slot),
            Kernel::CullFrustum => cull::cull_frustum(ls, frame, slot),
            Kernel::PackPos => vertex::pack_pos(ls, frame, slot),
            Kernel::WriteXyz => vertex::write_xyz(a, ls, frame, slot),
            Kernel::Passthrough => vertex::passthrough(ls, frame, slot),
            Kernel::Binormal => vertex::binormal(a, ls, frame, slot),
            Kernel::Process => crate::imp::job_84ab28ab::process(a, ls, frame, slot),
        }
    }
}

/// The backends of this machine.
pub fn backends() -> &'static [Backend] {
    if cfg!(all(target_arch = "aarch64", feature = "neon")) { &[Backend::Scalar, Backend::Neon] } else { &[Backend::Scalar] }
}

/// A slot as the 16 words the original keeps.
pub fn slot_words(s: &Slot) -> [u32; 16] {
    [
        s.indices, s.index_count, s.index_base, s.visible, s.vertices, s.count, s.deltas, s.replacement_uv, s.morph,
        s.positions, s.handedness, s.skin, s.out_vertices, s.used_vertices, s.out_indices, s.used_indices,
    ]
}
/// The other way round.
pub fn slot_from(w: [u32; 16]) -> Slot {
    Slot {
        indices: w[0], index_count: w[1], index_base: w[2], visible: w[3], vertices: w[4], count: w[5], deltas: w[6],
        replacement_uv: w[7], morph: w[8], positions: w[9], handedness: w[10], skin: w[11], out_vertices: w[12],
        used_vertices: w[13], out_indices: w[14], used_indices: w[15],
    }
}
/// The state block of a whole job: offset and word.
pub fn state_words(job: &Job) -> Vec<(u32, u32)> {
    let [vertices, indices, deltas, uv, morph] = job.second_slot;
    let mut words = vec![
        (0x00, job.entry_context), (0x04, job.entry_descriptor), (0x08, job.parameters), (0x0C, job.scratch),
        (0x10, vertices), (0x14, indices), (0x18, deltas), (0x1C, uv), (0x20, morph), (0x24, job.scratch),
        (0x28, job.frame.clip_buffer), (0x2C, job.frame.directions), (0x30, job.output.size), (0x34, job.output.base),
        (0x38, job.output.used), (0x40, job.output.flush), (0x44, job.output.total), (0x4C, job.streams[0]),
        (0x50, job.streams[1]), (0x54, job.streams[2]), (0xD8, job.room.offset), (0xDC, job.room.address),
        (0xE0, job.room.label), (0xE4, job.room.value), (0xE8, job.vertex_address), (0xEC, job.index_address),
        (0xF0, job.visible), (0xF4, u32::from(job.sent) << 24),
    ];
    if job.frame.palette != 0 {
        words.push((0x48, job.frame.palette));
    }
    for (slot, at) in job.slots.iter().zip([0x58, 0x98]) {
        words.extend(slot_words(slot).into_iter().zip((at..).step_by(4)).map(|(word, at)| (at, word)));
    }
    words
}

/// Commands in a log that are not transfers.
pub const STALL: u32 = 0xF00;
pub const WAIT: u32 = 0xF01;
/// No job has this many commands. One that waits for something that never comes
/// would fill all of the computer's memory with its log.
pub const LOG_LIMIT: usize = 2048;

/// Main memory with a log, like the oracle's.
pub struct Logged<'a> {
    pub memory: &'a mut [u8],
    pub log: Vec<Transfer>,
    /// The word at `watch` becomes `value` with read number `reads`.
    pub watch: u32,
    pub reads: u32,
    pub value: u32,
    /// How many times the job found the ring full again.
    pub full: u32,
}
impl<'a> Logged<'a> {
    pub fn new(memory: &'a mut [u8]) -> Self {
        Self { memory, log: vec![], watch: !0, reads: 0, value: 0, full: 0 }
    }
}
impl Transfers for Logged<'_> {
    fn transfer(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), Refused> {
        if self.log.len() >= LOG_LIMIT {
            return Err(Refused);
        }
        self.log.push(t);
        let (address, local, size) = (t.address as usize, t.local as usize, t.size as usize);
        if t.command == 0x40 && t.address == self.watch && size == 4 {
            if self.reads == 0 {
                self.memory[address..address + 4].copy_from_slice(&self.value.to_be_bytes());
            }
            self.reads = self.reads.wrapping_sub(1);
        }
        let main = self.memory.get_mut(address..address + size).ok_or(Refused)?;
        let local = &mut ls.0[local..local + size];
        if t.is_get() { local.copy_from_slice(main) } else { main.copy_from_slice(local) }
        Ok(())
    }
    fn publish(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), Refused> {
        self.transfer(ls, t)
    }
    fn wait(&mut self, tags: u32) {
        self.log.push(Transfer { command: WAIT, tag: tags, ..Transfer::default() });
    }
    fn acknowledge_stall(&mut self, tag: u32) {
        self.log.push(Transfer { command: STALL, tag, ..Transfer::default() });
    }
    fn ring_is_full(&mut self, _: u32) {
        self.full += 1;
    }
}

/// Where two buffers differ first, for messages.
pub fn first_difference(a: &[u8], b: &[u8]) -> Option<String> {
    let at = a.chunks(4).zip(b.chunks(4)).position(|(a, b)| a != b)? * 4;
    let count = a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a != b).count();
    Some(format!("{count} words, first at {at:X}: {:02X?} {:02X?}", &a[at..a.len().min(at + 4)], &b[at..b.len().min(at + 4)]))
}
