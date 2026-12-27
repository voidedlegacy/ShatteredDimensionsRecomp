//! The jobs without a mesh: random ones of the first six, and both sides that run all
//! of them. Random ones of the other five are in `five.rs`.
//!
//! A case is a piece of guest memory with a descriptor in it. It is set up in a
//! local store here, apart from the library's own way, as the port's runner does.

use super::oracle::{Image, Mode, Others, call_shared, image};
use super::{LOG_LIMIT, Logged, Random, STALL, Store, first_difference, five, last, store};
use crate::imp::host::{Descriptor, Host, Line, Mailboxes};
use crate::imp::local_store::{LocalStore, SIZE};
use crate::imp::transfer::{Backend, Entry, Error, Refused, Transfer};
use crate::imp::{
    job_106d6dd6, job_16900ed7, job_1744c81f, job_1ed5b24d, job_2fed1caa, job_491c48d0, job_52340253, job_659a236b, job_8ba47f48, job_9811847f,
    job_989f9a66, job_9fde3ad8, job_4928f3bb, job_be9f0b01, job_f65b77dd, job_fd5b897d,
};

pub const SIX: [Image; 6] = [Image::Store, Image::Count, Image::Guard, Image::Copy, Image::Program, Image::Visibility];
pub const FIVE: [Image; 5] = [Image::Inflate, Image::Commands, Image::Particles, Image::Sprites, Image::Trail];

pub const LAST: [Image; 5] = [Image::Draws, Image::Ribbon, Image::Blend, Image::Clip, Image::Contacts];

/// Where descriptor and program are in every case.
pub const DESCRIPTOR_EA: u32 = 0x4000;
pub const PROGRAM_EA: u32 = 0x5000;
/// The rest is for the job.
pub const FREE: u32 = 0x8000;

/// More marks in a log.
pub const MAILBOX: u32 = 0xF02;

pub struct Case {
    pub image: Image,
    pub memory: Vec<u8>,
    pub spu_number: u32,
    pub spurs: u32,
    pub others: Others,
    /// The output buffer is smaller than what the job takes from it.
    pub output_too_small: bool,
    pub text: String,
}

pub fn word(bytes: &[u8], at: u32) -> u32 {
    u32::from_be_bytes(bytes[at as usize..][..4].try_into().unwrap())
}
pub fn put_words(bytes: &mut [u8], at: u32, words: &[u32]) {
    for (i, word) in words.iter().enumerate() {
        bytes[at as usize + 4 * i..][..4].copy_from_slice(&word.to_be_bytes());
    }
}
pub fn fill(random: &mut Random, bytes: &mut [u8]) {
    bytes.chunks_mut(4).for_each(|bytes| bytes.copy_from_slice(&random.word().to_ne_bytes()[..bytes.len()]));
}
pub fn pick<T: Copy>(random: &mut Random, from: &[T]) -> T {
    from[random.below(from.len() as u32) as usize]
}

/// The programs of the jobs, read once.
fn programs() -> &'static [Vec<u8>; 17] {
    use Image::*;
    static PROGRAMS: std::sync::OnceLock<[Vec<u8>; 17]> = std::sync::OnceLock::new();
    PROGRAMS.get_or_init(|| {
        [Mesh, Store, Count, Guard, Copy, Program, Visibility, Inflate, Commands, Particles, Sprites, Trail, Draws, Ribbon, Blend, Clip, Contacts]
            .map(image)
    })
}

/// A list of inputs: address and size.
type List<'a> = &'a [(u32, u32)];

impl Case {
    pub fn new(image: Image, size: u32) -> Self {
        Self {
            image, memory: vec![0; size as usize], spu_number: 0, spurs: 0, others: Others::default(), output_too_small: false,
            text: String::new(),
        }
    }
    /// Writes the head of the descriptor, and the program.
    pub fn head(&mut self, inputs: List, caches: List, output: u32, scratch: u32) {
        const SIZES: [usize; 17] = [
            24960, 640, 768, 1808, 2960, 9728, 7056, 29792, 38576, 28432, 3088, 8064, 41904, 17632, 17936, 16272, 69504,
        ];
        let program = &programs()[self.image as usize];
        let size = SIZES[self.image as usize];
        self.memory[PROGRAM_EA as usize..][..program.len()].copy_from_slice(program);
        let d = &mut self.memory[DESCRIPTOR_EA as usize..][..256];
        put_words(d, 4, &[PROGRAM_EA | 1, ((size as u32 / 16) << 16) | (8 * inputs.len() as u32)]);
        let input_size = inputs.iter().map(|(_, size)| size.next_multiple_of(16)).sum();
        put_words(d, 0x14, &[input_size, output, (0x200 << 16) | (scratch / 16)]);
        put_words(d, 0x24, &[8 * caches.len() as u32]);
        for (i, (address, size)) in inputs.iter().chain(caches).enumerate() {
            put_words(d, 0x30 + 8 * i as u32, &[*size, *address]);
        }
    }
    pub fn descriptor(&mut self, at: u32, words: &[u32]) {
        put_words(&mut self.memory, DESCRIPTOR_EA + at, words);
    }

    /// Whether the job runner puts words for the SPURS runtime at 0x1C0. Other images
    /// have code there.
    fn has_runtime_words(&self) -> bool {
        // The mesh job is among those that do.
        !matches!(self.image, Image::Inflate | Image::Particles | Image::Sprites | Image::Ribbon | Image::Blend | Image::Clip)
    }
    /// The line of the ring that this job takes room from.
    pub fn ring_line(&self) -> Option<u32> {
        match self.image {
            Image::Program => Some(FREE + 128 * self.spu_number),
            Image::Trail => Some(five::TRAIL_RING + 128 * self.spu_number),
            _ => None,
        }
    }

    /// What the port's runner makes of it.
    pub fn stage(&self) -> (Store, Staged) {
        self.stage_from(&self.memory, DESCRIPTOR_EA).unwrap_or_else(|| panic!("too large: {}", self.text))
    }
    /// The same with the descriptor and all of its inputs in other memory. `None` if they
    /// are not all there, or do not fit.
    pub fn stage_from(&self, memory: &[u8], descriptor_ea: u32) -> Option<(Store, Staged)> {
        const REGION: u32 = 1024;
        let mut ls = store();
        let d = memory.get(descriptor_ea as usize..)?.get(..256)?;
        let half = |at: usize| u32::from(u16::from_be_bytes([d[at], d[at + 1]]));
        let image = &programs()[self.image as usize];
        ls[..image.len()].copy_from_slice(image);
        let (input_size, output_size) = (word(d, 0x14), word(d, 0x18));
        let (inputs, caches) = (half(0xA) / 8, word(d, 0x24) / 8);
        if input_size.max(output_size) as usize > SIZE || 0x30 + 8 * (inputs + caches.min(4)) > 256 {
            return None;
        }
        let stack = if half(0x1C) == 0 { 512 } else { half(0x1C) };
        let input = (16 * half(8)).next_multiple_of(REGION);
        let output = input + input_size.next_multiple_of(REGION);
        let scratch = output + output_size.next_multiple_of(REGION);
        let top = scratch + (16 * half(0x1E) + 16 * stack).next_multiple_of(REGION);
        let (mut at, mut cache_at) = (input, top);
        let (descriptor, context) = (0x3_FC00, 0x3_FBC0);
        for i in 0..inputs + caches.min(4) {
            let (size, address) = (word(d, 0x30 + 8 * i), word(d, 0x34 + 8 * i));
            let to = if i < inputs { &mut at } else { &mut cache_at };
            if *to + size.min(SIZE as u32) > context || address == 0 {
                return None;
            }
            ls[*to as usize..][..size as usize].copy_from_slice(memory.get(address as usize..)?.get(..size as usize)?);
            if i >= inputs {
                put_words(&mut ls[..], context + 4 + 4 * (i - inputs), &[*to]);
            }
            *to += size.next_multiple_of(if i < inputs { 16 } else { REGION });
        }
        if cache_at > context || at > output {
            return None;
        }
        ls[descriptor as usize..][..256].copy_from_slice(d);
        put_words(&mut ls[..], context, &[input]);
        put_words(&mut ls[..], context + 0x1C, &[output, scratch, 20]);
        put_words(&mut ls[..], context + 0x2C, &[descriptor_ea]);
        if self.has_runtime_words() {
            put_words(&mut ls[..], 0x1C0, &[0, self.spurs, self.spu_number, 20]);
        }
        Some((ls, Staged { entry: Entry { context, descriptor, stack: top - 32 }, input, scratch, top }))
    }
}

#[derive(Clone, Copy)]
pub struct Staged {
    pub entry: Entry,
    pub input: u32,
    pub scratch: u32,
    pub top: u32,
}

/// What is left of a job.
pub struct Run {
    pub memory: Vec<u8>,
    pub ls: Store,
    pub log: Vec<Transfer>,
    /// r3, where the job has a result.
    pub result: u32,
}

/// Jobs that change a line, and use the local store only for that.
fn is_atomic(image: Image) -> bool {
    matches!(image, Image::Store | Image::Count | Image::Guard)
}

/// Forgets local addresses that are only a place in the original's stack: that of a
/// line, and that of the word which says that a new block is ready.
pub fn forget_stack(image: Image, log: &mut [Transfer]) {
    let is_ready_word = |t: &Transfer| matches!(image, Image::Commands | Image::Draws) && (t.command, t.size) == (0x40, 4);
    // The read position of the ring of contacts, too.
    let is_ready_word = |t: &Transfer| is_ready_word(t) || image == Image::Contacts && (t.command, t.size) == (0x40, 4);
    log.iter_mut().filter(|t| is_atomic(image) || is_ready_word(t)).for_each(|t| t.local = 0);
}

/// `Err` with the reason if it stopped.
pub fn original(mode: &Mode, case: &Case, seed: u32, ns: Option<&mut u64>) -> Result<Run, i32> {
    let (mut ls, staged) = case.stage();
    let mut memory = case.memory.clone();
    let Entry { context, descriptor, stack } = staged.entry;
    let arguments = [context, descriptor, 0, 0, 0, 0];
    // SAFETY: the memory is this function's alone.
    let (outcome, result) = unsafe {
        call_shared(case.image, mode, &mut ls, memory.as_mut_ptr(), memory.len(), case.others, 0, arguments, stack, seed, ns)
    };
    let mut log = outcome.log;
    forget_stack(case.image, &mut log);
    if outcome.why != 0 {
        return Err(outcome.why);
    }
    assert!(outcome.kept, "{}: a register is not as before", case.text);
    Ok(Run { memory, ls, log, result })
}

/// [`Logged`] with lines and mailboxes, like the oracle.
pub struct Six<'a> {
    pub logged: Logged<'a>,
    pub others: Others,
}
impl Six<'_> {
    fn mark(&mut self, command: u32, tag: u32) {
        self.logged.log.push(Transfer { command, tag, ..Transfer::default() });
    }
    fn line(&mut self, command: u32, address: u32) -> Result<&mut [u8], Refused> {
        let address = address & !127;
        if self.logged.log.len() >= LOG_LIMIT {
            return Err(Refused);
        }
        self.logged.log.push(Transfer { command, local: 0, address, size: 128, tag: 0 });
        self.logged.memory.get_mut(address as usize..address as usize + 128).ok_or(Refused)
    }
}
impl crate::imp::transfer::Transfers for Six<'_> {
    fn transfer(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), Refused> {
        if t.command == 0x40 {
            self.others.ppu.read(self.logged.memory, t.address);
        }
        self.logged.transfer(ls, t)
    }
    fn publish(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), Refused> { self.logged.publish(ls, t) }
    fn wait(&mut self, tags: u32) { self.logged.wait(tags) }
    fn acknowledge_stall(&mut self, tag: u32) { self.logged.acknowledge_stall(tag) }
    fn ring_is_full(&mut self, reads: u32) { self.logged.ring_is_full(reads) }
}
impl Host for Six<'_> {
    fn peek(&self, address: u32, to: &mut [u8]) -> Option<()> {
        to.copy_from_slice(self.logged.memory.get(address as usize..)?.get(..to.len())?);
        Some(())
    }
    fn get_line(&mut self, address: u32) -> Result<Line, Refused> {
        self.line(0xD0, address).map(|line| Line((&*line).try_into().unwrap()))
    }
    fn put_line(&mut self, address: u32, before: &Line, after: &Line) -> Result<bool, Refused> {
        let (losses, other, add) = self.others.losses;
        if losses != 0 {
            let value = word(self.logged.memory, other).wrapping_add(add);
            put_words(self.logged.memory, other, &[value]);
            self.others.losses.0 -= 1;
        }
        let line = self.line(0xB4, address)?;
        let same = line == before.0;
        if same {
            line.copy_from_slice(&after.0);
        }
        Ok(same)
    }
    fn mailboxes(&mut self) -> Option<&mut dyn Mailboxes> { Some(self) }
}
impl Mailboxes for Six<'_> {
    fn waiting(&mut self) -> u32 { self.mark(MAILBOX, 0); self.others.mailbox }
    fn send(&mut self, value: u32) { self.mark(MAILBOX + 1, value) }
    fn interrupt(&mut self, value: u32) {
        self.mark(MAILBOX + 2, value);
        self.others.ppu.event(self.logged.memory);
    }
    fn receive(&mut self) -> u32 { self.mark(MAILBOX + 3, 0); 0 }
}

/// Runs a case that is staged in `ls`, in `memory`.
pub fn run_staged(
    case: &Case, entry: Entry, backend: Backend, rz: bool, ls: &mut Store, memory: &mut [u8], log: &mut Vec<Transfer>,
) -> Result<u32, Error> {
    let descriptor = Descriptor(memory[DESCRIPTOR_EA as usize..][..128].try_into().unwrap());
    let mut host = Six { logged: Logged::new(memory), others: case.others };
    (host.logged.watch, host.logged.reads, host.logged.value) = case.others.watch;
    host.logged.log = std::mem::take(log);
    let ls = &mut LocalStore(ls);
    let result = match case.image {
        Image::Store => job_8ba47f48::run(&descriptor, &mut host),
        Image::Count => job_1744c81f::run(&descriptor, &mut host),
        Image::Guard => job_659a236b::run(&descriptor, case.spurs, &mut host),
        Image::Copy => job_491c48d0::run(ls, entry, &mut host).map(|()| 0),
        Image::Program => job_f65b77dd::run(ls, entry, &mut host, true).map(|_| 0),
        Image::Visibility => job_2fed1caa::run(ls, entry, &mut host, backend, rz).map(|()| 0),
        Image::Inflate => job_106d6dd6::run(ls, entry, &mut host),
        Image::Commands => job_52340253::run(ls, entry, &mut host, backend, rz).map(|()| 0),
        Image::Particles => job_16900ed7::run(ls, entry, &mut host, backend, rz).map(|()| 0),
        Image::Sprites => job_989f9a66::run(ls, entry, &mut host, backend, rz).map(|_| 0),
        Image::Trail => job_9811847f::run(ls, entry, &mut host, backend, rz).map(|_| 0),
        Image::Blend => job_be9f0b01::run(ls, entry, &mut host, backend, rz).map(|()| 0),
        Image::Clip => job_9fde3ad8::run(ls, entry, &mut host, backend, rz).map(|()| 0),
        Image::Draws => job_fd5b897d::run(ls, entry, &mut host, backend, rz).map(|()| 0),
        Image::Ribbon => job_4928f3bb::run(ls, entry, &mut host, backend, rz).map(|()| 0),
        Image::Contacts => job_1ed5b24d::run(ls, entry, &mut host, backend, rz).map(|()| 0),
        Image::Mesh => unreachable!("it has tests of its own"),
    };
    *log = host.logged.log;
    result
}
pub fn ours(case: &Case, backend: Backend, rz: bool) -> (Result<u32, Error>, Run) {
    let (mut ls, staged) = case.stage();
    let mut memory = case.memory.clone();
    let mut log = vec![];
    let result = run_staged(case, staged.entry, backend, rz, &mut ls, &mut memory, &mut log);
    forget_stack(case.image, &mut log);
    (result, Run { memory, ls, log, result: result.unwrap_or(0) })
}

/// Bytes of stack the originals use.
const FRAME: u32 = 0xA00;

/// What differs, if anything: the transfers in order, all of memory, the result,
/// and the local store but for the stack.
/// Where job 1ED5B24D leaves bytes undefined, in the bytes of all its PUTs: two in the head
/// of the result, what is behind the contacts, and the last word of the new positions.
pub fn contact_garbage(bytes: &[u8]) -> [std::ops::Range<usize>; 3] {
    let end = bytes.len().saturating_sub(16);
    let count = bytes.first_chunk().map_or(0, |count| usize::from(u16::from_be_bytes(*count)));
    [2..4, (16 + 36 * count).min(end)..end, end + 12..end + 16]
}
/// What differs in memory after job 1ED5B24D, but for those bytes.
pub fn contacts_difference(right: &Run, ours: &[u8]) -> Option<String> {
    let addresses: Vec<_> = right.log.iter().filter(|t| t.command == 0x20).flat_map(|t| t.address..t.address + t.size).collect();
    let bytes: Vec<_> = addresses.iter().map(|&address| right.memory[address as usize]).collect();
    let mut ours = ours.to_vec();
    for i in contact_garbage(&bytes).into_iter().flatten() {
        ours[addresses[i] as usize] = bytes[i];
    }
    first_difference(&right.memory, &ours)
}
pub fn difference(case: &Case, right: &Run, ours: &Run) -> Option<String> {
    if let Some(i) = (0..ours.log.len().max(right.log.len())).find(|&i| ours.log.get(i) != right.log.get(i)) {
        return Some(format!("transfer {i}: {:X?}, not {:X?}", ours.log.get(i), right.log.get(i)));
    }
    if matches!(case.image, Image::Commands | Image::Draws) {
        return five::commands_difference(case, right, ours);
    }
    if case.image == Image::Contacts {
        return contacts_difference(right, &ours.memory).map(|text| format!("memory: {text}"));
    }
    if right.memory != ours.memory {
        return first_difference(&right.memory, &ours.memory).map(|text| format!("memory: {text}"));
    }
    if LAST.contains(&case.image) {
        // What they leave behind here, nobody can see.
        return None;
    }
    if is_atomic(case.image) || case.image == Image::Inflate {
        return (right.result != ours.result).then(|| format!("result {:X}, not {:X}", ours.result, right.result));
    }
    let (_, staged) = case.stage();
    // Without a mark for it, a piece of the program would hide what is wrong.
    let used = if FIVE.contains(&case.image) { staged.scratch } else { staged.top - 32 - FRAME };
    let parts = [0..used, staged.top..0x3_FF00];
    parts.into_iter().find_map(|part| {
        let part = part.start as usize..part.end as usize;
        first_difference(&right.ls[part.clone()], &ours.ls[part]).map(|text| format!("local store: {text}"))
    })
}

// ---- random jobs ----

pub fn case(random: &mut Random, image: Image) -> Case {
    match image {
        Image::Store => store_case(random),
        Image::Count => count_case(random),
        Image::Guard => guard_case(random),
        Image::Copy => copy_case(random, None),
        Image::Program => program_case(random, false),
        Image::Visibility => visibility_case(random, None),
        Image::Inflate => five::inflate_case(random),
        Image::Commands => five::commands_case(random),
        Image::Particles => five::particles_case(random, None),
        Image::Sprites => five::sprites_case(random, None),
        Image::Trail => five::trail_case(random, None),
        Image::Draws | Image::Ribbon | Image::Blend | Image::Clip | Image::Contacts => last::case(random, image),
        Image::Mesh => unreachable!("it has tests of its own"),
    }
}

/// Memory for the small jobs: a few lines of random words.
fn small(random: &mut Random, image: Image) -> Case {
    let mut case = Case::new(image, FREE + 0x400);
    case.head(&[], &[], 0, 0);
    fill(random, &mut case.memory[FREE as usize..]);
    case
}
/// Somebody else changes a word of the line at `line`, or of one after it.
fn losses(random: &mut Random, line: u32, words: u32) -> (u32, u32, u32) {
    let add = pick(random, &[1, !0, 0, 0x100]).max(random.below(2));
    (pick(random, &[0, 0, 1, 2, 3]), line + 4 * random.below(words), add)
}

fn store_case(random: &mut Random) -> Case {
    let mut case = small(random, Image::Store);
    let at = FREE + 4 * random.below(0x100) + if random.percent(3) { 1 + random.below(3) } else { 0 };
    let value = pick(random, &[0, 1, !0, 0x8000_0000, at]) ^ if random.percent(50) { random.word() } else { 0 };
    let high = if random.percent(50) { random.word() } else { 0 };
    case.descriptor(0x30, &[high, at, random.word(), value]);
    case.others.losses = losses(random, at & !127, 32);
    case.text = format!("store {value:X} at {at:X}, {:X?}", case.others);
    case
}

fn count_case(random: &mut Random) -> Case {
    let mut case = small(random, Image::Count);
    let at = FREE + 4 * random.below(0x100);
    if random.percent(50) {
        put_words(&mut case.memory, at, &[pick(random, &[0, 1, !0, !1, 0x7FFF_FFFF])]);
    }
    let port = pick(random, &[0, 1, 62, 63, 64, 65, 127, 128, 254, 255, 255]);
    let port = if random.percent(30) { random.below(64) } else { port };
    case.descriptor(0x30, &[0, at, random.word(), random.word() & !0xFF | port]);
    case.others.losses = losses(random, at & !127, 32);
    case.others.mailbox = pick(random, &[0, 0, 0, 1, 2, 4]);
    case.text = format!("count at {at:X}, port {port}, {:X?}", case.others);
    case
}

fn guard_case(random: &mut Random) -> Case {
    let mut case = small(random, Image::Guard);
    let [mut guard, mut chain, spurs] = [FREE, FREE + 0x80, FREE + 0x180];
    case.spurs = spurs;
    let count = pick(random, &[0, 1, 1, 1, 1, 2, 3, 0x8000_0000, !0]);
    if random.percent(4) {
        guard = pick(random, &[0, guard + 4, guard + 64, guard + 1]);
    }
    if random.percent(6) {
        chain = pick(random, &[0, chain + 8, chain + 127]);
    }
    put_words(&mut case.memory, FREE, &[count]);
    put_words(&mut case.memory, FREE + 8, &[0, chain]);
    if random.percent(50) {
        put_words(&mut case.memory, FREE + 0x30, &[random.below(2)]);
    }
    let version = pick(random, &[0, 1, 2, 2, 3, 3, 0x80, 0xFF]);
    let fixed = pick(random, &[0, 0, 1, 0xFF]);
    let workload = if random.percent(8) { pick(random, &[32, 33, 0x8000_0000, !0]) } else { random.below(32) };
    case.memory[FREE as usize + 0x80 + 0x2D] = version;
    case.memory[FREE as usize + 0x80 + 0x24] = fixed;
    put_words(&mut case.memory, FREE + 0x80 + 0x74, &[workload]);
    if random.percent(50) {
        // Nothing ready, nothing signalled: so that what is set shows.
        case.memory[spurs as usize..][..0x80].fill(0);
    }
    case.descriptor(0x30, &[0, guard]);
    // Of the guard, of the chain, or of the SPURS object.
    let line = FREE + 0x80 * pick(random, &[0, 3]);
    case.others.losses = losses(random, line, 32);
    case.text = format!("guard {guard:X} at {count:X}, chain {chain:X} version {version}/{fixed}, workload {workload}, {:X?}", case.others);
    case
}

/// `like` gives size, and both addresses within 128 bytes.
pub fn copy_case(random: &mut Random, like: Option<(u32, u32, u32)>) -> Case {
    const EDGES: [u32; 16] =
        [0, 1, 2, 3, 7, 8, 15, 16, 17, 0x3FFF, 0x4000, 0x4001, 0x7FFF, 0x8000, 0x8001, 0x1_0000];
    let mut size = match random.below(4) {
        0 => pick(random, &EDGES),
        1 => random.below(300),
        2 => random.below(0x5000),
        _ => random.below(0x1_8000),
    };
    let [mut from, mut to] = [0, 0].map(|_| FREE + 0x100 + random.below(128));
    if random.percent(50) {
        to = to & !15 | from & 15;
    }
    match random.below(4) {
        0 => from += random.below(0x2_0000) & !15, // they overlap
        1 => to += random.below(0x2_0000) & !15,
        2 => to += 0x4_0000,
        _ => from += 0x4_0000,
    }
    if let Some((wanted, a, b)) = like {
        (size, from, to) = (wanted, FREE + 0x100 + a, FREE + 0x4_0000 + b);
    }
    let mut case = Case::new(Image::Copy, FREE + 0x100 + from.max(to) - FREE + size + 0x100);
    fill(random, &mut case.memory[FREE as usize..]);
    case.head(&[], &[], 0, 65_600);
    case.descriptor(0x30, &[0, from, 0, to, 0, size]);
    case.text = format!("copy {size:X} bytes from {from:X} to {to:X}");
    case
}

// ---- fragment programs ----

/// Makes microcode, with the halfwords swapped as a job gets it.
struct Microcode<'a> {
    random: &'a mut Random,
    words: Vec<[u32; 4]>,
    /// Which of them are constants.
    constants: Vec<u32>,
}
impl Microcode<'_> {
    /// One instruction, and its constant.
    fn plain(&mut self, opcode: u32, constant: bool, condition: Option<(u32, bool)>) {
        let r = &mut *self.random;
        let kinds = |r: &mut Random| if r.percent(50) { 0 } else { 0x1_0000 };
        let mut w = [0, 1, 2, 3].map(|_| r.word());
        w[0] = w[0] & 0xFEFE_00FF & !(0x3F << 8) | (opcode & 0x3F) << 8;
        for word in &mut w[1..] {
            *word = *word & !0x3_0000 | kinds(r);
        }
        w[2] = w[2] & !0x8000 | if opcode & 0x40 != 0 { 0x8000 } else { 0 };
        if constant {
            let operand = 1 + r.below(3) as usize;
            w[operand] = w[operand] & !0x3_0000 | 0x2_0000;
        }
        if let Some((lane, second)) = condition {
            w[0] = w[0] & !(15 << 25) | 1 << (25 + lane) | 0x100_0000;
            w[1] = w[1] & !0x8000 | if second { 0x8000 } else { 0 };
        } else if r.percent(15) {
            w[0] |= 0x100_0000;
        }
        self.words.push(w);
        if constant {
            self.constants.push(self.words.len() as u32 - 1);
            let value = [0, 1, 2, 3].map(|_| if self.random.percent(40) { 0 } else { self.random.word() });
            self.words.push(value);
        }
    }
    fn some(&mut self) {
        let opcode = match self.random.below(40) {
            0..=9 => 1,
            10 => 0x3E,
            11 => 0,
            12 => 0x12,
            13 => pick(self.random, &[0x30, 0x32, 0x3D, 0x3F, 0x40, 0x45, 0x46]),
            _ => 2 + self.random.below(0x10),
        };
        let constant = self.random.percent(45);
        let lane = self.random.below(4);
        let second = self.random.percent(30);
        let condition = self.random.percent(35).then_some((lane, second));
        self.plain(opcode, constant, condition);
    }
    fn block(&mut self, depth: u32, most: u32) {
        for _ in 0..self.random.below(most + 1) {
            if depth > 0 && self.random.percent(35) {
                self.branch(depth);
            } else {
                self.some();
            }
        }
    }
    /// IF with two sides, or a loop.
    fn branch(&mut self, depth: u32) {
        let (lane, second) = (self.random.below(4), self.random.percent(25));
        if self.random.percent(80) {
            let from_constant = self.random.percent(85);
            self.plain(1, from_constant, Some((lane, second)));
        }
        let at = self.words.len();
        let opcode = if self.random.percent(80) { 0x42 } else { pick(self.random, &[0x43, 0x44]) };
        let constant = self.random.percent(3);
        self.plain(opcode, constant, None);
        // Which lane of which register, and the test.
        let test = self.random.below(8);
        let [w1, tests_second] = [self.words[at][1], if second { 0x4000 } else { 0 }];
        self.words[at][1] = w1 & !(0x4000 | 3 << 5 | 7 << 2) | tests_second | lane << 5 | test << 2;
        if self.random.percent(30) {
            self.plain(0x3E, false, None);
        }
        self.block(depth - 1, 3);
        let otherwise = self.words.len() as u32;
        if self.random.percent(60) {
            if self.random.percent(20) {
                self.plain(0x3E, false, None);
            }
            self.block(depth - 1, 3);
        }
        let end = self.words.len() as u32;
        for (i, target) in [(2, otherwise), (3, end)] {
            let kept = self.words[at][i] & 0x0003_FFF8;
            self.words[at][i] = kept & !0x4 | (target << 2).rotate_left(16) & 0xFFFC_0007;
        }
    }
}

/// Memory of a fragment program job.
const RING_TABLE: u32 = FREE;
const READ_POSITION: u32 = FREE + 0x1000;
const HOLES: u32 = FREE + 0x2000;
const INPUTS: u32 = FREE + 0x4000;
const RING_START: u32 = FREE + 0x1_0000;
const RING: u32 = 0x30_0000;

/// `plain` leaves out everything special, for benchmarks.
pub fn program_case(random: &mut Random, plain: bool) -> Case {
    let mut microcode = Microcode { random, words: vec![], constants: vec![] };
    if plain {
        // 208 bytes, as in a capture: five instructions with a constant and three without.
        for i in 0..8 {
            microcode.plain(2 + i, i % 3 != 2, None);
        }
    } else {
        while microcode.words.is_empty() || microcode.random.percent(85) && microcode.words.len() < 90 {
            let depth = microcode.random.below(5);
            microcode.block(depth, 5);
        }
        if microcode.random.percent(4) {
            microcode.plain(0x41, false, None); // the original gives up
        }
        if microcode.random.percent(1) {
            let depth = 100; // more branches than it has room for
            for _ in 0..depth {
                let at = microcode.words.len();
                microcode.plain(0x43, false, None);
                microcode.words[at][3] = microcode.words[at][3] & 0x0003_FFF8 | (300u32 << 2).rotate_left(16);
            }
            (0..200).for_each(|_| microcode.plain(2, false, None));
        }
        microcode.plain(2, false, None);
    }
    let Microcode { random, mut words, constants } = microcode;
    let count = words.len() as u32;
    if random.percent(70) || plain {
        let last = words.len() - 1;
        words[last][0] |= 0x1_0000;
    }
    let ends_early = !plain && random.percent(3);
    if ends_early {
        let at = random.below(count);
        if !constants.contains(&at) {
            words[at as usize][0] |= 0x1_0000;
        }
    }

    let mut case = Case::new(Image::Program, RING_START + RING);
    let odd = if !plain && random.percent(5) { 4 * random.below(4) } else { 0 };
    let size = 16 * count + odd;
    let program_size = size.next_multiple_of(16);
    let program = INPUTS + 0x100;
    for (i, words) in words.iter().enumerate() {
        put_words(&mut case.memory, program + 16 * i as u32, words);
    }

    // Each constant to a few places: mostly those that are constants.
    let values = if plain { constants.len() as u32 } else { random.below(12) };
    let uses = program + program_size;
    let mut places: Vec<_> = constants.iter().map(|i| 16 * i).collect();
    for i in 0..values {
        let entry = uses + 64 * i;
        let n = if plain { 1 } else if places.is_empty() { 0 } else { pick(random, &[0, 1, 1, 2, 3, 30]) };
        put_words(&mut case.memory, entry, &[n]);
        for k in 0..n {
            // Over the last instruction: the end of the program may be gone then.
            let any = !plain && random.below(400) == 0;
            let mut place = if any { 16 * (count - 1) } else { places[random.below(places.len() as u32) as usize] };
            if plain {
                place = places.remove(0);
            } else if random.percent(5) {
                place += random.below(16); // the lowest bits do not count
            }
            case.memory[(entry + 4 + 2 * k) as usize..][..2].copy_from_slice(&(place as u16).to_be_bytes());
        }
    }
    let values_at = uses + 64 * values.max(1);
    for i in 0..4 * values {
        let value = if random.percent(40) { 0 } else { random.word() };
        put_words(&mut case.memory, values_at + 4 * i, &[value]);
    }

    let hole = |random: &mut Random, at: u32| {
        let size = if plain { 0x80 } else { pick(random, &[16, 17, 20, 32, 64, 127, 128, 129, 132, 144, 256, 0x1F0]) };
        (at + if plain { 0 } else { 16 * random.below(16) }, size)
    };
    let (select, release) = (hole(random, HOLES), hole(random, HOLES + 0x800));
    fill(random, &mut case.memory[HOLES as usize..HOLES as usize + 0x1000]);
    put_words(&mut case.memory, INPUTS, &[values, size, select.0, select.1, release.0, release.1, RING_TABLE]);

    // The ring: the sum it is about is at an edge often.
    let room = ((size + 463) & !63).next_multiple_of(128);
    case.spu_number = random.below(6);
    let write = if plain { 0 } else { match random.below(5) {
        0 => RING - room,
        1 => RING - room + 128,
        2 => 0,
        _ => 128 * random.below(RING / 128),
    } };
    let positions = [0, write, write + 128, write + room, write + room + 128, RING, room, room + 128, write.saturating_sub(128)];
    let read = if plain { 0 } else { pick(random, &positions) };
    let line = RING_TABLE + 128 * case.spu_number;
    put_words(&mut case.memory, line, &[random.word() & 0x0FFF_FF80, RING_START, write, read, READ_POSITION, random.word()]);
    let others = random.word();
    put_words(&mut case.memory, line + 0x18, &[others; 26]);
    // Later the RSX is up to where the job writes, so the whole ring is free.
    put_words(&mut case.memory, READ_POSITION, &[pick(random, &[read, write])]);
    case.others.watch = (READ_POSITION, random.below(4), write);

    let needed = 16 + [select, release].iter().map(|(_, size)| (size + 0x100).next_multiple_of(16)).sum::<u32>();
    case.output_too_small = !plain && random.percent(5);
    let output = if case.output_too_small { needed - 16 * (1 + random.below(needed / 16 - 34)) } else { needed + 16 * random.below(20) };
    let inputs = [(INPUTS, 0x20), (program, program_size), (uses, 64 * values.max(1)), (values_at, 16 * values.max(1))];
    case.head(&inputs, &[], output, 0);
    case.text = format!(
        "program of {size} bytes, {values} constants, SPU {}, ring {write:X}+{room:X} read {read:X}, holes {select:X?} {release:X?}, output {output:X}",
        case.spu_number);
    case
}

// ---- visibility ----

/// What to make: the kind, how many bodies, views and occluders.
#[derive(Clone, Copy)]
pub struct Scene {
    pub kind: u32,
    pub bodies: u32,
    pub views: u32,
    pub occluders: u32,
}

/// The number class for most coordinates, then a few of another.
fn coordinate(random: &mut Random, class: u32, scale: f32) -> u32 {
    if class != 0 && random.percent(20) { random.number(class) } else { random.real(scale) }
}

/// Four to six planes, mostly with their inside around `center`.
fn planes(random: &mut Random, class: u32, count: u32, center: [f32; 3], size: f32) -> Vec<[u32; 4]> {
    (0..count).map(|i| {
        let mut normal = [0, 1, 2].map(|_| f32::from_bits(random.real(1.0)));
        normal[(i / 2 % 3) as usize] += if i % 2 == 0 { 1.5 } else { -1.5 };
        let length = normal.iter().map(|x| x * x).sum::<f32>().sqrt();
        let normal = normal.map(|x| x / length);
        let near = normal.iter().zip(center).map(|(n, c)| n * c).sum::<f32>();
        let d = -near - size * (0.6 + f32::from_bits(random.real(0.5)));
        let mut plane = [normal[0].to_bits(), normal[1].to_bits(), normal[2].to_bits(), d.to_bits()];
        if class != 0 && random.percent(10) {
            plane[random.below(4) as usize] = random.number(class);
        }
        if random.percent(5) {
            plane[random.below(3) as usize] = 0;
        }
        plane
    }).collect()
}

const BODIES: u32 = FREE + 0x100;
const VIEWS: u32 = FREE + 0x5000;
const RESULTS: u32 = FREE + 0x8000;
const TARGETS: [u32; 4] = [FREE + 0x1_0000, FREE + 0x1_4000, FREE + 0x1_8000, FREE + 0x1_C000];

pub fn visibility_case(random: &mut Random, scene: Option<Scene>) -> Case {
    let real = scene.is_some();
    let scene = scene.unwrap_or_else(|| {
        let kind = random.below(4);
        let views = if kind < 2 { 1 } else { pick(random, &[1, 2, 2, 3, 4, 6]) };
        Scene { kind, bodies: random.below(if kind < 2 { 60 } else { 40 }), views, occluders: pick(random, &[0, 0, 1, 2, 3, 5]) }
    });
    let class = if real { 0 } else { pick(random, &[0, 0, 0, 1, 2, 3]) };
    let kind = if !real && random.percent(1) { 4 + random.below(3) } else { scene.kind };
    let mut case = Case::new(Image::Visibility, FREE + 0x2_0000);

    // The views, then their occluders.
    let mut centers = vec![];
    let occluders_at = |view: u32| VIEW * scene.views + 88 * scene.occluders * view;
    const VIEW: u32 = 256;
    for k in 0..scene.views {
        let at = VIEWS + VIEW * k;
        let center = [0, 1, 2].map(|_| f32::from_bits(random.real(if scene.occluders > 0 { 3.0 } else { 8.0 })));
        let n = if real { 6 } else { pick(random, &[0, 1, 4, 5, 6, 6, 6, 7, 8, 11, 12]) };
        for (i, plane) in planes(random, class, n, center, 14.0).iter().enumerate() {
            put_words(&mut case.memory, at + 16 * i as u32, plane);
        }
        let eye = center.map(|c| (c + f32::from_bits(random.real(6.0))).to_bits());
        put_words(&mut case.memory, at + 0xC0, &[n, eye[0], eye[1], eye[2]]);
        if class != 0 && random.percent(30) {
            let number = random.number(class);
            put_words(&mut case.memory, at + 0xC4 + 4 * random.below(3), &[number]);
        }
        let scale = if real || random.percent(60) { 1f32.to_bits() } else { coordinate(random, class, 2.0) };
        let mask = if real { !0 } else { pick(random, &[!0, !0, 1, 6]) };
        put_words(&mut case.memory, at + 0xDC, &[scale, mask]);
        // Occluders of the view before: the first few, by a table.
        let known = if scene.kind < 2 || k == 0 { 0 } else { random.below(scene.occluders + 1) };
        let slots = [if k == 0 { 0 } else { k - 1 }, k];
        let bytes = [known, scene.occluders, slots[0], slots[1]].map(|b| b as u8);
        case.memory[at as usize + 0xE4..][..4].copy_from_slice(&bytes);
        let table = 0xF4;
        let flags = random.word() & !1 | u32::from(random.percent(50));
        put_words(&mut case.memory, at + 0xE8, &[occluders_at(k) - VIEW * k, table, flags]);
        for i in 0..known {
            // Rarely one that the view does not have, but the memory behind it.
            let most = scene.occluders + u32::from(!real && random.percent(3));
            let same = if random.percent(20) { 0xFF } else { random.below(most) as u8 };
            case.memory[(at + table + i) as usize] = same;
        }
        for i in 0..scene.occluders {
            let at = VIEWS + occluders_at(k) + 88 * i;
            let n = if real { 5 } else { random.below(6) };
            let middle = [0, 1, 2].map(|_| f32::from_bits(random.real(8.0)));
            let size = f32::from_bits(random.real(2.0)).abs() * 2.0 + 3.0;
            put_words(&mut case.memory, at, &[n]);
            for (i, plane) in planes(random, class, n, middle, size).iter().enumerate() {
                put_words(&mut case.memory, at + 4 + 16 * i as u32, plane);
            }
            case.memory[at as usize + 84..][..4].copy_from_slice(&random.word().to_ne_bytes());
        }
        centers.push(center);
    }
    let views_size = VIEW * scene.views + 88 * scene.occluders * scene.views;

    // The bodies.
    let sphere = scene.kind == 3;
    let extra = if scene.kind < 2 { 0 } else { (scene.views.next_multiple_of(4)) + 4 * random.below(2) };
    let stride = match scene.kind { 0 | 1 => 28, 2 => 44 + extra, _ => 36 + extra };
    for i in 0..scene.bodies {
        let at = BODIES + stride * i;
        let center = centers[random.below(scene.views) as usize].map(|c| {
            if class != 0 && random.percent(4) { random.number(class) } else { (c + f32::from_bits(random.real(20.0))).to_bits() }
        });
        let extent = [0, 1, 2].map(|_| {
            let size = coordinate(random, class, 2.5);
            if random.percent(95) { size & 0x7FFF_FFFF } else { size }
        });
        let number = if !real && random.percent(4) { 0 } else { random.word() | 1 };
        if scene.kind < 2 {
            put_words(&mut case.memory, at, &[center, extent].concat());
            put_words(&mut case.memory, at + 24, &[number]);
            continue;
        }
        let mask = if real { !0 } else { pick(random, &[!0, !0, 1, 2, 0]) };
        let junk = [random.word(), random.word(), random.word()];
        put_words(&mut case.memory, at, &[number, mask, junk[0], junk[1], junk[2]]);
        put_words(&mut case.memory, at + 0x14, &center);
        put_words(&mut case.memory, at + 0x20, if sphere { &extent[..1] } else { &extent });
        for k in 0..extra {
            let byte = if random.percent(60) { 0xFF } else { random.below(scene.occluders + 1) as u8 };
            case.memory[(at + stride - extra + k) as usize] = byte;
        }
    }
    let bodies_size = (stride * scene.bodies).max(16);

    // The results: a head for each view, its counts, then its list.
    let results_size = if scene.kind < 2 {
        fill(random, &mut case.memory[RESULTS as usize..][..0x80]);
        4 * scene.occluders
    } else {
        let head = 16 * scene.views + 16;
        let one = 4 * scene.occluders + 8 * scene.bodies;
        for k in 0..scene.views {
            let counts = head + one * k;
            let relative = counts - 16 * k - 4;
            put_words(&mut case.memory, RESULTS + 16 * k + 4, &[relative + 4 * scene.occluders, 0, relative, random.below(3)]);
        }
        let size = head + one * scene.views;
        put_words(&mut case.memory, RESULTS, &[size]);
        size
    }.next_multiple_of(16);
    let output = if scene.kind < 2 { (8 + 4 * scene.bodies).next_multiple_of(16) } else { 0 };

    let phase = random.word();
    put_words(&mut case.memory, FREE, &[kind, scene.bodies, scene.views, extra, phase]);
    let inputs = [(FREE, 0x20), (BODIES, bodies_size), (RESULTS, results_size)];
    let inputs = if scene.kind < 2 && scene.occluders == 0 { &inputs[..2] } else { &inputs };
    case.head(inputs, &[(VIEWS, views_size)], output, 0);
    let first = TARGETS[0];
    // +0x48 for kinds 0 and 1 without occluders is the third input's place, or the cache's.
    for (at, target) in [(0x50, TARGETS[1]), (0x58, TARGETS[2])] {
        case.descriptor(at, &[0, target]);
    }
    if inputs.len() == 2 {
        case.descriptor(0x48, &[0, first]);
    }
    case.text = format!(
        "kind {kind}, {} bodies, {} views, {} occluders, numbers {class}, phase {}", scene.bodies, scene.views, scene.occluders,
        phase & 7);
    case
}

/// Entries of a log that only the oracle's marks have.
pub fn is_mark(t: &Transfer) -> bool {
    t.command >= STALL
}
pub const STORE_SIZE: usize = SIZE;
