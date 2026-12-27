//! What the game itself had: blocks of its packages, and jobs from dumps of its memory.
//!
//! All of it is from the game, so it is only on the computer of somebody who has it.
//! Without it the tests say so, and pass.

use super::generate::state_ranges;
use super::oracle::{Image, Mode, Ppu, call_shared};
use super::six::{Case, LAST, contact_garbage, Staged, forget_stack, put_words, run_staged, word};
use super::{LOG_LIMIT, Logged, STALL, Store};
use crate::imp::job_84ab28ab::{Options, run};
use crate::imp::local_store::LocalStore;
use crate::imp::transfer::{Backend, Entry, Transfer};

use std::path::PathBuf;
use std::time::Instant;

/// A directory with the user's own data: that of `variable`, or one of the repository.
fn directory(variable: &str, default: &str) -> PathBuf {
    std::env::var_os(variable).map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(default), PathBuf::from)
}

/// Every compressed block of the game's packages, with the number of bytes that the
/// game wants of it. `SPURS_PACKAGES_DIR` says where the packages are.
pub fn packages() -> Vec<(Vec<u8>, u32)> {
    const BLOCK: usize = 0x8000;
    let Ok(entries) = std::fs::read_dir(directory("SPURS_PACKAGES_DIR", "run/vfs/cache")) else { return vec![] };
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|e| e == "pkz")).collect();
    paths.sort();
    let mut blocks = vec![];
    for path in paths {
        let file = std::fs::read(path).unwrap();
        if file.len() < BLOCK {
            continue;
        }
        // The head has the end of each block in the whole output.
        let mut before = 0;
        for i in 0..word(&file, 0x10).min(0x1FF0) {
            let end = word(&file, 0x1C + 4 * i);
            let Some(block) = file.get(BLOCK * (i as usize + 1)..).and_then(|rest| rest.get(..BLOCK)) else { break };
            if block[0] == 0x78 {
                blocks.push((block.to_vec(), end - before));
            }
            before = end;
        }
    }
    blocks
}

/// A dump of the game's memory, and a copy to run jobs in.
pub struct Dump {
    original: Vec<u8>,
    work: Vec<u8>,
    /// The part of it that inputs can be in.
    heap: std::ops::Range<usize>,
}
/// A job that the game was about to run, with all the memory that it reads.
pub struct Recorded {
    pub image: Image,
    descriptor: u32,
    spu_number: u32,
    pieces: Vec<(u32, Vec<u8>)>,
}
/// The recorded jobs of `name`.bin: for each a head of seven words, then its pieces of
/// memory with address and size. `SPURS_CAPTURE_DIR` says where the files are.
pub fn recorded(name: &str) -> Vec<Recorded> {
    let Ok(file) = std::fs::read(directory("SPURS_CAPTURE_DIR", "run/spurs_captures").join(format!("{name}.bin"))) else { return vec![] };
    let (mut jobs, mut at) = (vec![], 0);
    // The game may have ended in the middle of the last one.
    'all: while at + 28 <= file.len() {
        let [mark, hash, descriptor, _, spu_number, _, count] = [0, 1, 2, 3, 4, 5, 6].map(|i| word(&file, at as u32 + 4 * i));
        assert_eq!(mark, 0x4341_5054);
        at += 28;
        let mut pieces = vec![];
        for _ in 0..count {
            if at + 8 > file.len() {
                break 'all;
            }
            let [address, size] = [0, 4].map(|i| word(&file, at as u32 + i));
            let Some(bytes) = file.get(at + 8..).and_then(|rest| rest.get(..size as usize)) else { break 'all };
            pieces.push((address, bytes.to_vec()));
            at += 8 + size as usize;
        }
        let image = LAST.into_iter().find(|image| (image.hash() >> 32) as u32 == hash).expect("one of the last five");
        jobs.push(Recorded { image, descriptor, spu_number, pieces });
    }
    jobs
}
/// A job in a dump.
pub struct Captured {
    descriptor: u32,
    case: Case,
}
impl Captured {
    pub fn name(&self) -> &str {
        &self.case.text
    }
}
/// What a job did.
pub struct Seen {
    pub log: Vec<Transfer>,
    /// The bytes of all PUTs, one after the other.
    pub written: Vec<u8>,
    pub ls: Store,
    pub staged: Staged,
    pub ns: u64,
}

/// Where the game has the programs.
fn program_address(image: Image) -> (u32, u32) {
    match image {
        Image::Mesh => (0x60_BE80, 24960),
        Image::Inflate => (0x5F_9600, 29792),
        Image::Commands => (0x63_2900, 38576),
        Image::Particles => (0x60_3300, 28432),
        Image::Sprites => (0x5F_3D00, 3088),
        Image::Trail => (0x5F_1D80, 8064),
        Image::Draws => (0x62_8500, 41904),
        Image::Ribbon => (0x5F_5100, 17632),
        Image::Blend => (0x62_3B80, 17936),
        Image::Clip => (0x63_C000, 16272),
        Image::Contacts => (0x61_2000, 69504),
        _ => unreachable!("nobody looks for these"),
    }
}

const HEAP: usize = 0x1000_0000;
const HEAP_END: usize = 0x1800_0000;
/// The words that the RSX writes when it is done with something.
const LABELS: usize = 0x2000_0000;
/// Nothing is here in the game.
const NOWHERE: u32 = 0x0200_0000;

impl Dump {
    /// `name` is g or b. `SPURS_DUMP_DIR` says where the dumps are.
    pub fn load(name: &str) -> Option<Self> {
        let directory = directory("SPURS_DUMP_DIR", "run/crash1");
        let low = std::fs::read(directory.join("g00.bin")).ok()?;
        let heap = std::fs::read(directory.join(format!("{name}10.bin"))).ok()?;
        let labels = std::fs::read(directory.join(format!("{name}20.bin"))).ok()?;
        let copy = || {
            // Nobody touches the parts between, so they take no room.
            let mut memory = vec![0; LABELS + labels.len()];
            memory[LABELS..].copy_from_slice(&labels);
            memory[0x1_0000..][..low.len()].copy_from_slice(&low);
            memory[HEAP..][..heap.len()].copy_from_slice(&heap);
            memory
        };
        Some(Self { original: copy(), work: copy(), heap: HEAP..HEAP_END })
    }
    /// Memory with nothing in it, for recorded jobs.
    pub fn empty() -> Self {
        const SIZE: usize = 0x4000_0000;
        Self { original: vec![0; SIZE], work: vec![0; SIZE], heap: 0x1_0000..SIZE }
    }
    /// Puts in what a recorded job reads.
    pub fn put_in(&mut self, job: &Recorded) -> Captured {
        for memory in [&mut self.original, &mut self.work] {
            for (address, bytes) in &job.pieces {
                memory[*address as usize..][..bytes.len()].copy_from_slice(bytes);
            }
        }
        let mut captured = self.captured(job.image, job.descriptor);
        captured.case.spu_number = job.spu_number;
        if job.image == Image::Draws {
            let control = self.word(self.word(job.descriptor + 0x34) + 0x94) + 128 * job.spu_number.saturating_sub(2);
            captured.case.others.ppu = Ppu::new(control, 1, NOWHERE, job.descriptor);
        }
        if job.image == Image::Contacts {
            // Its ring was not recorded. One that is free, laid out as in the dump:
            // the result does not depend on what is in it.
            let lines = self.word(self.word(job.descriptor + 0x34) + 4);
            let line = lines + 32 * job.spu_number;
            for (at, word) in [(0, 0), (4, lines + 0x100), (16, 0), (20, lines + 0x180), (24, NOWHERE)] {
                self.set_word(line + at, word);
            }
        }
        captured
    }
    /// Makes the memory empty again.
    pub fn take_out(&mut self, job: &Recorded) {
        for memory in [&mut self.original, &mut self.work] {
            for (address, bytes) in &job.pieces {
                memory[*address as usize..][..bytes.len()].fill(0);
            }
        }
    }
    /// Every descriptor of a job, by its first ten bytes: also of jobs that are long over,
    /// whose inputs may be something else by now.
    pub fn jobs(&mut self, image: Image) -> Vec<Captured> {
        let (address, size) = program_address(image);
        let mut head = [0; 10];
        head[4..8].copy_from_slice(&address.to_be_bytes());
        head[8..].copy_from_slice(&((size / 16) as u16).to_be_bytes());
        let found: Vec<_> = (HEAP..HEAP_END - 256).step_by(16).filter(|&at| self.original[at..at + 10] == head).collect();
        found.into_iter().map(|at| self.captured(image, at as u32)).collect()
    }
    /// Whether all inputs of a job are in the dump. The heap goes on behind it.
    fn has_inputs(&self, descriptor: u32) -> bool {
        let lists = (self.word(descriptor + 8) & 0xFFFF) + self.word(descriptor + 0x24);
        (0..lists.min(0xD0) / 8).all(|i| {
            let [size, address] = [0x30, 0x34].map(|at| self.word(descriptor + at + 8 * i) as usize);
            size == 0 || self.heap.contains(&address) && size <= self.heap.end - address
        })
    }
    fn captured(&mut self, image: Image, descriptor: u32) -> Captured {
        let mut case = Case::new(image, 0);
        case.text = format!("{image:?} at {descriptor:X}");
        // Which SPU ran it is not known. The first can run all but these two.
        case.spu_number = if matches!(image, Image::Commands | Image::Contacts) { 2 } else { 0 };
        let inputs = [0, 1].map(|i| self.word(descriptor + 0x34 + 8 * i));
        match image {
            // Whoever waits for the RSX finds that it is done.
            Image::Mesh | Image::Trail => {
                let line = self.word(inputs[usize::from(image == Image::Trail)]);
                let line = line.wrapping_add(128 * case.spu_number);
                // The ring is in the RSX's own memory, which is not in the dump.
                if self.word(line.wrapping_add(4)) as usize >= HEAP_END {
                    self.set_word(line + 4, NOWHERE);
                }
                case.others.watch = (self.word(line.wrapping_add(16)), 0, self.word(line.wrapping_add(8)));
            }
            Image::Commands => {
                let control = self.word(inputs[0].wrapping_add(0x88));
                if (control as usize) < HEAP_END - 128 {
                    case.others.ppu = Ppu::new(control, 1, NOWHERE, descriptor);
                }
            }
            // The sprites went into the RSX's own memory, which is not in the dump.
            Image::Sprites => {
                for (at, to) in [(0x54, NOWHERE), (0x5C, NOWHERE + 0x1_0000)] {
                    if self.word(descriptor + at) as usize >= HEAP_END {
                        self.set_word(descriptor + at, to);
                    }
                }
            }
            _ => {}
        }
        Captured { descriptor, case }
    }
    fn set_word(&mut self, at: u32, word: u32) {
        for memory in [&mut self.original, &mut self.work] {
            if (at as usize) < memory.len() - 4 {
                put_words(memory, at, &[word]);
            }
        }
    }
    /// The word at an address, or 0 outside of the dump.
    fn word(&self, at: u32) -> u32 {
        self.original.get(at as usize..).and_then(|rest| rest.first_chunk()).map_or(0, |bytes| u32::from_be_bytes(*bytes))
    }

    /// Takes what a job wrote, and puts the memory back as it was.
    fn undo(&mut self, job: &Captured, log: &[Transfer]) -> Vec<u8> {
        let mut written = vec![];
        for t in log.iter().filter(|t| t.command < STALL && !t.is_get()) {
            written.extend_from_slice(self.work.get(t.address as usize..).and_then(|rest| rest.get(..t.size as usize)).unwrap_or(&[]));
        }
        let puts = log.iter().filter(|t| t.command < STALL && !t.is_get()).map(|t| (t.address, t.size));
        for (address, size) in puts.chain([(job.case.others.watch.0, 4), (job.case.others.ppu.control, 128)]) {
            let range = address as usize..address as usize + size as usize;
            if let (Some(to), Some(from)) = (self.work.get_mut(range.clone()), self.original.get(range)) {
                to.copy_from_slice(from);
            }
        }
        written
    }
    /// Runs the recompiled job. `None` if its inputs are not all there, `Err` if it
    /// stopped.
    pub fn original(&mut self, mode: &Mode, job: &Captured) -> Option<Result<Seen, i32>> {
        if !self.has_inputs(job.descriptor) {
            return None;
        }
        let (mut ls, staged) = job.case.stage_from(&self.original, job.descriptor)?;
        let Entry { context, descriptor, stack } = staged.entry;
        let start = if job.case.image == Image::Mesh { 0x38 } else { 0 };
        let (memory, size) = (self.work.as_mut_ptr(), self.work.len());
        let mut ns = 0;
        // SAFETY: the memory is this dump's alone.
        let (outcome, _) = unsafe {
            call_shared(
                job.case.image, mode, &mut ls, memory, size, job.case.others, start, [context, descriptor, 0, 0, 0, 0], stack, 1,
                Some(&mut ns))
        };
        let mut log = outcome.log;
        let written = self.undo(job, &log);
        forget_stack(job.case.image, &mut log);
        Some(if outcome.why == 0 { Ok(Seen { log, written, ls, staged, ns }) } else { Err(outcome.why) })
    }
    /// Runs the job here. `Err` with its number if it is refused, or ended halfway.
    pub fn ours(&mut self, job: &Captured, backend: Backend, rz: bool) -> Option<Result<Seen, i32>> {
        if !self.has_inputs(job.descriptor) {
            return None;
        }
        let (mut ls, staged) = job.case.stage_from(&self.original, job.descriptor)?;
        let mut log = Vec::with_capacity(LOG_LIMIT);
        let start = Instant::now();
        let result = if job.case.image == Image::Mesh {
            let mut logged = Logged::new(&mut self.work);
            (logged.watch, logged.reads, logged.value) = job.case.others.watch;
            logged.log = log;
            let options = Options { backend, float_rz: rz, overflow_like_original: false };
            let result = run(&mut LocalStore(&mut ls), staged.entry, &mut logged, options).map(|_| ());
            log = logged.log;
            result
        } else {
            run_staged(&job.case, staged.entry, backend, rz, &mut ls, &mut self.work, &mut log).map(|_| ())
        };
        let ns = start.elapsed().as_nanos() as u64;
        let written = self.undo(job, &log);
        forget_stack(job.case.image, &mut log);
        Some(result.map(|()| Seen { log, written, ls, staged, ns }).map_err(|error| error as i32))
    }
}

/// What differs between two runs of a captured job, if anything: transfers, the bytes
/// of all PUTs, and the local store below the stack.
pub fn difference(job: &Captured, right: &Seen, ours: &Seen) -> Option<String> {
    if let Some(i) = (0..ours.log.len().max(right.log.len())).find(|&i| ours.log.get(i) != right.log.get(i)) {
        return Some(format!("transfer {i}: {:X?}, not {:X?}", ours.log.get(i), right.log.get(i)));
    }
    let ignored = if matches!(job.case.image, Image::Commands | Image::Draws) {
        stack_garbage(right)
    } else if job.case.image == Image::Contacts {
        contact_garbage(&right.written).to_vec()
    } else {
        vec![]
    };
    let is_undefined = |i: usize| ignored.iter().any(|range| range.contains(&i));
    let is_equal = |(i, (a, b)): (usize, (&u8, &u8))| a == b || *b == 0 && is_undefined(i);
    if right.written.len() != ours.written.len() || !right.written.iter().zip(&ours.written).enumerate().all(is_equal) {
        return Some("other bytes".into());
    }
    if LAST.contains(&job.case.image) {
        return None;
    }
    let end = state_ranges(job.case.image, &right.staged);
    (right.ls[..end] != ours.ls[..end]).then(|| "another local store".into())
}
/// Where in the bytes of all PUTs the original has bytes of its stack: in the new jobs'
/// descriptors, behind their inputs.
fn stack_garbage(right: &Seen) -> Vec<std::ops::Range<usize>> {
    const NEW_JOB: usize = 128;
    let (mut ranges, mut at) = (vec![], 0);
    for t in right.log.iter().filter(|t| t.command < STALL && !t.is_get()) {
        let bytes = &right.written[at..at + t.size as usize];
        for (i, descriptor) in bytes.chunks_exact(NEW_JOB).enumerate().filter(|_| t.tag == 7) {
            // Parameters are no descriptor, and those bytes are equal anyway.
            if [0x60_BE80, 0x60_0A80].contains(&word(descriptor, 4)) {
                let inputs = usize::from(descriptor[11]) / 8;
                ranges.push(at + NEW_JOB * i + 0x30 + 8 * inputs..at + NEW_JOB * (i + 1));
            }
        }
        at += t.size as usize;
    }
    ranges
}
