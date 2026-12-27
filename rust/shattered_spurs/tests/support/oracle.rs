//! The recompiled jobs.
#![cfg_attr(not(have_recompiled), allow(unused))]

use super::{Store, store};
use crate::imp::transfer::Transfer;
use std::sync::{Mutex, MutexGuard, PoisonError};

#[repr(C)]
struct Memory {
    memory: *mut u8,
    size: u32,
    watch: u32,
    reads: u32,
    value: u32,
    log: *mut Transfer,
    capacity: u32,
    count: u32,
    losses: u32,
    other: u32,
    add: u32,
    mailbox: u32,
    hook: Option<unsafe extern "C" fn(*mut Ppu, *mut u8, u32, u32)>,
    user: *mut Ppu,
}

/// The jobs, in the order of `EACH_JOB` in oracle.h.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Image {
    Mesh, Store, Count, Guard, Copy, Program, Visibility, Inflate, Commands, Particles, Sprites, Trail,
    Draws, Ribbon, Blend, Clip, Contacts,
}
impl Image {
    pub const HASHES: [u64; 17] = [
        0x84AB_28AB_EF1E_4A21, 0x8BA4_7F48_4E13_2159, 0x1744_C81F_428B_DBC3, 0x659A_236B_CFC5_90AA, 0x491C_48D0_7270_C793,
        0xF65B_77DD_2E07_DE88, 0x2FED_1CAA_52E7_242F, 0x106D_6DD6_8BC0_2B5F, 0x5234_0253_49DF_0019, 0x1690_0ED7_1ADE_E8FB,
        0x989F_9A66_95EF_5333, 0x9811_847F_86E7_6455, 0xFD5B_897D_86EC_5628, 0x4928_F3BB_DBAC_320E, 0xBE9F_0B01_B96E_74CD,
        0x9FDE_3AD8_DBE5_FF8C, 0x1ED5_B24D_FAC0_08C2,
    ];
    pub fn hash(self) -> u64 {
        Self::HASHES[self as usize]
    }
}

/// An operation on arrays of a multiple of four words.
pub type Operation = unsafe extern "C" fn(*const u32, *const u32, *const u32, *mut u32, u32);

#[cfg(have_recompiled)]
unsafe extern "C" {
    fn oracle_mode(rz: i32);
    fn oracle_call(image: i32, ls: *mut u8, memory: *mut Memory, entry: u32, gpr: *mut u32, rz: i32, ns: *mut u64) -> i32;
    fn oracle_get_line(memory: *mut u8, line: *mut u8);
    fn oracle_put_line(memory: *mut u8, before: *const u8, line: *const u8) -> i32;
}

/// The whole-process mode of the recompiled code. Hold it while calling.
pub struct Mode {
    pub rz: bool,
    _lock: MutexGuard<'static, ()>,
}
impl Mode {
    /// Waits until no other test uses the recompiled code.
    pub fn enter(rz: bool) -> Self {
        static LOCK: Mutex<()> = Mutex::new(());
        let lock = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        #[cfg(have_recompiled)]
        // SAFETY: with the lock, no thread is in the recompiled code.
        unsafe {
            oracle_mode(rz.into())
        };
        Self { rz, _lock: lock }
    }
}

/// How a call ended.
pub struct Outcome {
    /// 0 if it came to its end.
    pub why: i32,
    /// Whether the registers a function has to keep are as before.
    pub kept: bool,
    pub log: Vec<Transfer>,
}

/// The read position that changes: address, number of the read, value.
pub type Watch = (u32, u32, u32);

/// What others do while a job runs.
#[derive(Clone, Copy, Debug)]
pub struct Others {
    pub watch: Watch,
    /// This many times somebody adds to a word before a conditional store: how
    /// often, address, what to add.
    pub losses: (u32, u32, u32),
    /// Entries in the inbound mailbox.
    pub mailbox: u32,
    pub ppu: Ppu,
}
/// The PPU thread that gives blocks for commands: `CB Async Alloc`.
#[derive(Clone, Copy, Debug)]
pub struct Ppu {
    /// The control block, or !0 if nobody answers.
    pub control: u32,
    /// How many reads after the event the answer comes.
    pub polls: u32,
    /// Where the blocks are: one every 0x8000 bytes.
    pub blocks: u32,
    pub random: u32,
    left: u32,
    /// How many blocks it gave.
    pub given: u32,
}
impl Ppu {
    pub const BLOCKS: u32 = 24;
    pub fn new(control: u32, polls: u32, blocks: u32, random: u32) -> Self {
        Self { control, polls, blocks, random, left: 0, given: 0 }
    }
    fn give(&mut self, memory: &mut [u8]) {
        self.random = self.random.wrapping_mul(0x915F_77F5).wrapping_add(0x3C6E_F35F);
        let address = self.blocks + self.given % Self::BLOCKS * 0x8000 + (self.random >> 8 & 0x70);
        let size = 0x1400 + (self.random >> 16) % 0x5FF * 16;
        self.given += 1;
        // The word that says so comes last.
        for (at, word) in [(4, address), (12, address.wrapping_add(0x30_0000)), (8, size), (0, 0)] {
            memory[(self.control + at) as usize..][..4].copy_from_slice(&u32::to_be_bytes(word));
        }
    }
    /// The job has sent an event.
    pub fn event(&mut self, memory: &mut [u8]) {
        if self.control != !0 {
            self.left = self.polls;
            if self.left == 0 {
                self.give(memory);
            }
        }
    }
    /// The job is about to read from `address`.
    pub fn read(&mut self, memory: &mut [u8], address: u32) {
        if address == self.control && self.left > 0 {
            self.left -= 1;
            if self.left == 0 {
                self.give(memory);
            }
        }
    }
}
/// # Safety
/// Both pointers are as `call_shared` got them. Nobody else uses that memory: there is
/// a PPU only in tests where the job is alone.
#[cfg(have_recompiled)]
unsafe extern "C" fn ppu(ppu: *mut Ppu, memory: *mut u8, kind: u32, value: u32) {
    // SAFETY: by the condition above. Everything the PPU touches is within 128 bytes.
    let ppu = unsafe { &mut *ppu };
    if ppu.control == !0 {
        return;
    }
    let memory = unsafe { std::slice::from_raw_parts_mut(memory, ppu.control as usize + 128) };
    if kind == 0xF04 { ppu.event(memory) } else { ppu.read(memory, value) }
}
impl Default for Others {
    fn default() -> Self {
        Self { watch: (!0, 0, 0), losses: (0, 0, 0), mailbox: 0, ppu: Ppu::new(!0, 0, 0, 0) }
    }
}

/// Runs the function at `entry` of the recompiled mesh job in place.
#[allow(clippy::too_many_arguments)] // it is the state of a processor
pub fn call(
    mode: &Mode, ls: &mut Store, memory: &mut [u8], watch: Watch, entry: u32, arguments: [u32; 6], stack: u32, seed: u32,
    ns: Option<&mut u64>,
) -> Outcome {
    let others = Others { watch, ..Others::default() };
    // SAFETY: the memory is this caller's alone.
    unsafe { call_shared(Image::Mesh, mode, ls, memory.as_mut_ptr(), memory.len(), others, entry, arguments, stack, seed, ns) }.0
}

/// Runs a function of a recompiled job in place. Also returns r3.
///
/// # Safety
/// `memory` is valid for `size` bytes. Others may use it at the same time only
/// through [`get_line`] and [`put_line`], and only if the job does as well.
#[cfg(have_recompiled)]
#[allow(clippy::too_many_arguments)]
pub unsafe fn call_shared(
    image: Image, mode: &Mode, ls: &mut Store, memory: *mut u8, size: usize, others: Others, entry: u32, arguments: [u32; 6],
    stack: u32, seed: u32, ns: Option<&mut u64>,
) -> (Outcome, u32) {
    let mut registers: [u32; 128] = std::array::from_fn(|i| seed.wrapping_mul(2 * i as u32 + 1));
    (registers[0], registers[1]) = (0x3_FF00, stack);
    registers[3..9].copy_from_slice(&arguments);
    let before = registers;
    let mut log = vec![Transfer::default(); super::LOG_LIMIT];
    let (watch, reads, value) = others.watch;
    let (losses, other, add) = others.losses;
    let mut thread = others.ppu;
    let mut memory = Memory {
        memory, size: size as u32, watch, reads, value, log: log.as_mut_ptr(), capacity: log.len() as u32, count: 0, losses, other,
        add, mailbox: others.mailbox, hook: (thread.control != !0).then_some(ppu), user: &mut thread,
    };
    let ns = ns.map_or(std::ptr::null_mut(), |ns| ns);
    // SAFETY: the buffers have the sizes that the C side takes them to have.
    let why = unsafe { oracle_call(image as i32, ls.as_mut_ptr(), &mut memory, entry, registers.as_mut_ptr(), mode.rz.into(), ns) };
    log.truncate(memory.count as usize);
    (Outcome { why, kept: before[1] == registers[1] && before[80..] == registers[80..], log }, registers[3])
}
/// # Safety
/// It never runs.
#[cfg(not(have_recompiled))]
#[allow(clippy::too_many_arguments)]
pub unsafe fn call_shared(
    _: Image, _: &Mode, _: &mut Store, _: *mut u8, _: usize, _: Others, _: u32, _: [u32; 6], _: u32, _: u32, _: Option<&mut u64>,
) -> (Outcome, u32) {
    unreachable!("tests that call it are ignored")
}

/// Loads a line under the lock that the recompiled jobs take.
///
/// # Safety
/// `memory` is valid for 128 bytes.
#[cfg(have_recompiled)]
pub unsafe fn get_line(memory: *mut u8) -> [u8; 128] {
    let mut line = [0; 128];
    // SAFETY: both have 128 bytes.
    unsafe { oracle_get_line(memory, line.as_mut_ptr()) };
    line
}
/// Stores a line if it is still as `before`, under the same lock.
///
/// # Safety
/// `memory` is valid for 128 bytes.
#[cfg(have_recompiled)]
pub unsafe fn put_line(memory: *mut u8, before: &[u8; 128], line: &[u8; 128]) -> bool {
    // SAFETY: all have 128 bytes.
    unsafe { oracle_put_line(memory, before.as_ptr(), line.as_ptr()) == 0 }
}

/// A local store with the mesh job's program, or an empty one without a local copy.
pub fn program() -> Store {
    let mut ls = store();
    let program = image(Image::Mesh);
    ls[..program.len()].copy_from_slice(&program);
    ls
}
/// A job's program. Without a local copy it is empty.
pub fn image(image: Image) -> Vec<u8> {
    #[cfg(have_recompiled)]
    {
        let path = format!("{}/job_{:016X}/image.elf", env!("RECOMPILED_JOBS"), image.hash());
        std::fs::read(path).expect("the image was there for build.rs").split_off(0x80)
    }
    #[cfg(not(have_recompiled))]
    vec![]
}
