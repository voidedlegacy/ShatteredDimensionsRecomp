//! Guest memory: 4 GB or less of the port's address space that other threads, and
//! the RSX, use at the same time. So there is never a reference into it, only
//! copies in and out.
#![allow(unsafe_code)]

use crate::fault::{Fault, on};
use crate::host::{Host, Line, Mailboxes};
use crate::local_store::{LocalStore, SIZE};
use crate::transfer::{Refused, Transfer, Transfers, command};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};

/// Guest memory.
#[derive(Clone, Copy)]
pub struct Guest {
    base: *mut u8,
    size: u64,
}

impl Guest {
    /// # Safety
    /// `base` must be valid for reads and writes of `size` bytes as long as the
    /// value is used, and aligned to 128. Other threads must keep to the ring
    /// protocol: they do not touch what a job reads or writes meanwhile, except
    /// for the read position and the first 8 bytes of a hole, and those only
    /// with atomic instructions.
    pub unsafe fn new(base: *mut u8, size: u64) -> Self {
        Self { base, size }
    }

    /// Bytes of guest memory.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// A pointer to `size` bytes, if they are inside.
    fn at(&self, address: u32, size: u32) -> Option<*mut u8> {
        // SAFETY: inside the memory that `new` was promised.
        (u64::from(address) + u64::from(size) <= self.size).then(|| unsafe { self.base.add(address as usize) })
    }

    /// Copies out of guest memory.
    pub fn read(&self, address: u32, to: &mut [u8]) -> Option<()> {
        let from = self.at(address, to.len().try_into().ok()?)?;
        if to.len() == 4 && address % 4 == 0 {
            // SAFETY: valid and aligned. A read position is written by the RSX.
            let word = unsafe { AtomicU32::from_ptr(from.cast()) }.load(Ordering::Acquire);
            to.copy_from_slice(&word.to_ne_bytes());
        } else {
            // SAFETY: `at` checked the range; `to` is memory of Rust's own.
            unsafe { from.copy_to_nonoverlapping(to.as_mut_ptr(), to.len()) };
        }
        Some(())
    }
    /// The word at `address`.
    pub fn word(&self, address: u32) -> Option<u32> {
        let mut word = [0; 4];
        self.read(address, &mut word)?;
        Some(u32::from_be_bytes(word))
    }
    /// Copies into guest memory. An aligned word is stored in one piece, after
    /// everything before it.
    pub fn write(&self, address: u32, from: &[u8]) -> Option<()> {
        let to = self.at(address, from.len().try_into().ok()?)?;
        if let (Ok(word), 0) = (<[u8; 4]>::try_from(from), address % 4) {
            // SAFETY: as in `read`. The RSX may wait for this word.
            unsafe { AtomicU32::from_ptr(to.cast()) }.store(u32::from_ne_bytes(word), Ordering::Release);
        } else {
            // SAFETY: as in `read`.
            unsafe { to.copy_from_nonoverlapping(from.as_ptr(), from.len()) };
        }
        Some(())
    }

    /// Copies into guest memory so that a thread that waits on the first 8 bytes
    /// sees everything once it sees them: they are stored last, in one piece,
    /// with release order.
    pub fn publish(&self, address: u32, from: &[u8]) -> Option<()> {
        let to = self.at(address, from.len().try_into().ok()?)?;
        let Some((head, rest)) = from.split_first_chunk::<8>().filter(|_| address % 8 == 0) else {
            return None; // nobody could wait on it
        };
        if !on(Fault::PublishedHeadFirst) {
            self.write(address + 8, rest)?;
        }
        // SAFETY: valid, and aligned to 8.
        unsafe { AtomicU64::from_ptr(to.cast()) }.store(u64::from_ne_bytes(*head), Ordering::Release);
        if on(Fault::PublishedHeadFirst) {
            self.write(address + 8, rest)?;
        }
        Some(())
    }
}

/// Lines that other threads change, one atomic word at a time.
impl Guest {
    /// The words of the line around `address`.
    fn line_words(&self, address: u32) -> Option<&[AtomicU32; 32]> {
        let line = self.at(address & !127, 128)?;
        // SAFETY: valid and aligned, by the promise to `new`. Whoever else uses
        // these words while a job does has to use atomic instructions.
        Some(unsafe { &*line.cast() })
    }
    /// Loads the line around `address`.
    pub fn get_line(&self, address: u32) -> Option<Line> {
        let words = self.line_words(address)?;
        let mut line = Line([0; 128]);
        for (bytes, word) in line.0.chunks_exact_mut(4).zip(words) {
            bytes.copy_from_slice(&word.load(Ordering::Acquire).to_ne_bytes());
        }
        Some(line)
    }
    /// Stores the words that are different in `after`, each only if it is still as
    /// in `before`. False if one was not: then the change has to be made again, on
    /// a line in which words before it may already be changed. That is right for
    /// one word, and for setting bits in several.
    pub fn put_line(&self, address: u32, before: &Line, after: &Line) -> Option<bool> {
        let words = self.line_words(address)?;
        for ((before, after), word) in before.0.chunks_exact(4).zip(after.0.chunks_exact(4)).zip(words) {
            let [before, after] = [before, after].map(|bytes| u32::from_ne_bytes(bytes.try_into().unwrap()));
            if before != after && word.compare_exchange(before, after, Ordering::AcqRel, Ordering::Relaxed).is_err() {
                return Some(false);
            }
        }
        Some(true)
    }
    /// Copies within guest memory, as if through a buffer in between.
    pub fn copy(&self, from: u32, to: u32, size: u32) -> Option<()> {
        let (from, to) = (self.at(from, size)?, self.at(to, size)?);
        // SAFETY: `at` checked both ranges; they may overlap.
        unsafe { from.copy_to(to, size as usize) };
        Some(())
    }
}

/// Transfers straight to guest memory, without the port's MFC.
///
/// Lines are changed with the processor's own atomic instructions. That is only
/// right if everybody else who changes them does so too. The port's runtime does
/// not: it compares and stores under a lock. Beside it, use its functions.
pub struct Direct(pub Guest);

impl Transfers for Direct {
    fn transfer(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), Refused> {
        let range = t.local as usize..t.local as usize + t.size as usize;
        let local = ls.0.get_mut(range).ok_or(Refused)?;
        if matches!(t.command, command::PUTF | command::PUTB) {
            // Who sees this one has to see everything before it.
            fence(Ordering::Release);
        }
        if t.is_get() { self.0.read(t.address, local) } else { self.0.write(t.address, local) }.ok_or(Refused)
    }
    fn publish(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), Refused> {
        // 16 bytes are the positions in the ring of contacts, or no more than a small rest.
        if t.command != command::PUTF && t.size != 16 {
            return self.transfer(ls, t); // nobody waits on the rest of the hole
        }
        let local = ls.0.get(t.local as usize..t.local as usize + t.size as usize).ok_or(Refused)?;
        self.0.publish(t.address, local).ok_or(Refused)
    }
    fn wait(&mut self, _: u32) {}
    fn acknowledge_stall(&mut self, _: u32) {}
    fn ring_is_full(&mut self, reads: u32) {
        if reads < 64 { std::hint::spin_loop() } else { std::thread::yield_now() }
    }
}

impl Host for Direct {
    fn peek(&self, address: u32, to: &mut [u8]) -> Option<()> {
        self.0.read(address, to)
    }
    fn get_line(&mut self, address: u32) -> Result<Line, Refused> {
        self.0.get_line(address).ok_or(Refused)
    }
    fn put_line(&mut self, address: u32, before: &Line, after: &Line) -> Result<bool, Refused> {
        self.0.put_line(address, before, after).ok_or(Refused)
    }
    fn mailboxes(&mut self) -> Option<&mut dyn Mailboxes> {
        None
    }
}

/// Sets a job up in a local store the way the port's job runner does.
pub(crate) mod stage {
    use super::*;
    use crate::local_store::a16;
    use crate::ring::SPU_NUMBER;
    use crate::transfer::{Entry, Error};

    /// Every region starts at a multiple of this.
    const REGION: u32 = 1024;
    const DESCRIPTOR: u32 = SIZE as u32 - 0x400;
    const CONTEXT: u32 = DESCRIPTOR - 0x40;
    /// The tag for the output.
    const TAG: u32 = 20;
    const DEFAULT_STACK: u32 = 8192;

    /// What an input without a size, or without an address, means.
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Empty {
        /// The job cannot run.
        Refused,
        /// The job knows that there is nothing, as it reads the count somewhere else.
        Skipped,
    }

    /// Gathers descriptor and inputs, clears the rest, and returns the
    /// registers to start with.
    pub fn stage(
        ls: &mut LocalStore, guest: &Guest, job: u32, job_size: u32, spu_number: u32, empty: Empty,
    ) -> Result<Entry, Error> {
        let size = if job_size == 0 { 256 } else { job_size.min(0x400) };
        if size < 0x30 {
            return Err(Error::BadDescriptor);
        }
        ls.0[CONTEXT as usize..].fill(0);
        let descriptor = &mut ls.0[DESCRIPTOR as usize..][..size as usize];
        guest.read(job, descriptor).ok_or(Error::BadDescriptor)?;
        let quads = |at: u32| 16 * u32::from(ls.half(DESCRIPTOR + at));
        let (program, scratch, stack) = (quads(0x08), quads(0x1E), quads(0x1C));
        let (input_size, output_size) = (ls.word(DESCRIPTOR + 0x14), ls.word(DESCRIPTOR + 0x18));
        let entries = u32::from(ls.half(DESCRIPTOR + 0x0A)) / 8;
        if program == 0 || input_size as usize > SIZE || output_size as usize > SIZE || 0x30 + 8 * entries > size {
            return Err(Error::BadDescriptor);
        }
        let stack = if stack == 0 { DEFAULT_STACK } else { stack };
        let input = program.next_multiple_of(REGION);
        let output = input + input_size.next_multiple_of(REGION);
        let scratch_at = output + output_size.next_multiple_of(REGION);
        let top = scratch_at + (scratch + stack).next_multiple_of(REGION);
        if top > CONTEXT {
            return Err(Error::LocalStoreFull);
        }
        // Above the stack: up to four buffers that only this list fills.
        let caches = (ls.word(DESCRIPTOR + 0x24) / 8).min(4);
        if 0x30 + 8 * (entries + caches) > size {
            return Err(Error::BadDescriptor);
        }
        let mut cache_at = top;
        for i in 0..caches {
            let entry = DESCRIPTOR + 0x30 + 8 * (entries + i);
            let (size, address) = (ls.word(entry), ls.word(entry + 4));
            if size == 0 || address == 0 {
                continue; // the job sees address 0
            }
            if size > CONTEXT - cache_at {
                return Err(Error::LocalStoreFull);
            }
            let end = cache_at + size;
            guest.read(address, &mut ls.0[cache_at as usize..end as usize]).ok_or(Error::BadDescriptor)?;
            ls.0[end as usize..end.next_multiple_of(REGION).min(CONTEXT) as usize].fill(0);
            ls.set_word(CONTEXT + 4 + 4 * i, cache_at);
            cache_at = end.next_multiple_of(REGION).min(CONTEXT);
        }

        // Only a mesh with a binormal but no tangent needs the program: the original
        // reads the handedness from address 0 then.
        let program_ea = ls.word(DESCRIPTOR + 4) & !1;
        guest.read(program_ea, &mut ls.0[..program as usize]).ok_or(Error::BadDescriptor)?;
        ls.0[program as usize..input as usize].fill(0);
        let mut at = input;
        for i in 0..entries {
            let entry = DESCRIPTOR + 0x30 + 8 * i;
            let (size, address) = (ls.word(entry) & 0x7FFF, ls.word(entry + 4));
            if size == 0 && empty == Empty::Skipped {
                continue;
            }
            if size == 0 || address == 0 {
                return Err(Error::MissingInput);
            }
            if address % 16 != 0 {
                // The runner packs inputs without a gap; the job looks for one.
                return Err(Error::BadDescriptor);
            }
            if at + size > output {
                return Err(Error::LocalStoreFull);
            }
            guest.read(address, &mut ls.0[at as usize..(at + size) as usize]).ok_or(Error::BadDescriptor)?;
            // Bytes behind an input are sent along in units of 16.
            ls.0[(at + size) as usize..(at + a16(size)) as usize].fill(0);
            at += a16(size);
        }
        // Like the runner. What the job leaves out between attributes goes to memory
        // as it is, and attributes that are not there are read from behind the inputs.
        ls.0[at as usize..top as usize].fill(0);
        ls.set_word(SPU_NUMBER, spu_number);
        ls.set_word(CONTEXT, input);
        ls.set_word(CONTEXT + 0x1C, output);
        ls.set_word(CONTEXT + 0x20, scratch_at);
        ls.set_word(CONTEXT + 0x24, TAG);
        Ok(Entry { context: CONTEXT, descriptor: DESCRIPTOR, stack: top - 32 })
    }
}
