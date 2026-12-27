//! The output ring that the RSX reads from, the output buffer, and holes in the
//! command buffer. Every job that draws has this part.
//!
//! There is one ring per SPU number. Its line of 128 bytes holds the offset for
//! the RSX, the address, the write position, the read position that this side
//! knows, the address of the real one, and the label by which the RSX moves it.

use crate::fault::{Fault, on};
use crate::local_store::{LocalStore, a16, a128};
use crate::rsx_words::Words;
use crate::transfer::{Error, Transfer, Transfers, command, fits};

/// The word with the SPU number.
pub const SPU_NUMBER: u32 = 0x1C8;
/// The most an original moves with one command when it empties the output buffer.
pub(crate) const CHUNK: u32 = 0x4000;

/// The part of the output buffer that is given out.
#[derive(Clone, Copy, Debug, Default)]
#[allow(missing_docs)]
pub struct Output {
    pub size: u32,
    pub base: u32,
    pub used: u32,
    /// Where the original would empty the buffer to. Nothing ever sets it.
    pub flush: u32,
    pub total: u32,
}
/// The room of this job in the ring.
#[derive(Clone, Copy, Debug, Default)]
#[allow(missing_docs)]
pub struct Room {
    /// For the RSX.
    pub offset: u32,
    pub address: u32,
    pub label: u32,
    /// What the label has to become when the RSX is done.
    pub value: u32,
}

impl Output {
    /// The output buffer of a job.
    pub fn new(size: u32, base: u32) -> Self {
        Self { size, base, ..Self::default() }
    }
    /// A piece of the output buffer.
    pub fn take<T: Transfers>(&mut self, ls: &mut LocalStore, t: &mut T, size: u32) -> Result<u32, Error> {
        if self.used + size > self.size {
            // Only with `overflow_like_original`: the jobs check the sum first.
            for at in (0..self.used).step_by(CHUNK as usize) {
                let size = (self.used - at).min(CHUNK);
                let (local, address) = (self.base + at, self.flush + at);
                t.transfer(ls, Transfer { command: command::PUT, local, address, size, tag: 7 })?;
            }
            t.wait(1 << 7);
            self.flush += self.used;
            self.used = 0;
        }
        let at = self.base + self.used;
        self.used += a16(size);
        self.total += a16(size);
        fits(at, size)?;
        Ok(at)
    }
    /// What [`Output::take_hole`] will take for a hole of `size` bytes.
    pub fn hole_size(size: u32) -> u64 {
        (u64::from(size) + 0x100).next_multiple_of(16)
    }
    /// Room for a copy of a hole, with the place of the hole within 128 bytes.
    pub fn take_hole<T: Transfers>(&mut self, ls: &mut LocalStore, t: &mut T, hole: Hole) -> Result<u32, Error> {
        let start = a128(self.take(ls, t, hole.size + 0x100)?) + (hole.address & 127);
        fits(start, hole.size)?;
        Ok(start)
    }
}

/// How a job reaches the ring of its SPU number.
#[derive(Clone, Copy, Debug)]
pub struct Ring {
    /// The address of the first ring's line.
    pub table: u32,
    /// Bytes in a ring.
    pub size: u32,
    /// Where the job image keeps its copy of the line.
    pub line: u32,
    /// Where the read position is read to.
    pub poll: u32,
    /// The tag of that read.
    pub tag: u32,
}

impl Ring {
    /// Reserves `size` bytes, a multiple of 128. Waits while the ring is full.
    pub fn reserve<T: Transfers>(&self, ls: &mut LocalStore, t: &mut T, size: u32) -> Result<Room, Error> {
        let address = self.table.wrapping_add(ls.word(SPU_NUMBER) << 7);
        let line = Transfer { command: command::GETLLAR, local: self.line, address, size: 128, tag: 0 };
        t.transfer(ls, line)?;
        let [offset, start, write, _] = ls.words4(self.line);
        let end = write.wrapping_add(size);
        let mut reads = 0;
        loop {
            let read = ls.word(self.line + 0xC);
            let ahead = read > write && if on(Fault::RingReadBelowNew) { read < end } else { read <= end };
            if !(ahead || end > self.size && read <= size) {
                break;
            }
            if reads > 0 {
                t.ring_is_full(reads);
            }
            reads += 1;
            let (local, address) = (self.poll, ls.word(self.line + 0x10));
            t.transfer(ls, Transfer { command: command::GET, local, address, size: 4, tag: self.tag })?;
            t.wait(1 << self.tag);
            let read = ls.word(local);
            ls.set_word(self.line + 0xC, read);
        }
        let wraps = if on(Fault::RingWrapsAtEnd) { end >= self.size } else { end > self.size };
        let (at, end) = if wraps { (0, size) } else { (write, end) };
        ls.set_word(self.line + 8, end);
        t.transfer(ls, Transfer { command: command::PUTLLUC, ..line })?;
        Ok(Room {
            offset: at.wrapping_add(offset),
            address: at.wrapping_add(start),
            label: ls.word(self.line + 0x14),
            value: if on(Fault::LabelOldPosition) { at } else { end },
        })
    }
}

impl Room {
    /// Reads back the start of the output. With the fence, all of it is in memory
    /// before the RSX hears of it.
    pub fn read_back<T: Transfers>(&self, ls: &mut LocalStore, t: &mut T, local: u32, tag: u32) -> Result<(), Error> {
        let command = if on(Fault::ReadBackUnfenced) { command::GET } else { command::GETF };
        Ok(t.transfer(ls, Transfer { command, local, address: self.address, size: 4, tag })?)
    }
    /// The words that release the ring once the RSX is done.
    pub fn release(&self, words: &mut Words) {
        words.release(self.label, self.value);
    }
}

/// Room for commands in the command buffer. The RSX may wait at its start.
#[derive(Clone, Copy, Debug, Default)]
#[allow(missing_docs)]
pub struct Hole {
    pub address: u32,
    pub size: u32,
}
impl Hole {
    /// The end of its whole words in a copy at `start`.
    pub fn end(&self, start: u32) -> u32 {
        start + (self.size & !3)
    }
    /// Fills the hole from its copy at `start`. The first 128 bytes, where the RSX
    /// waits, go last.
    pub fn publish<T: Transfers>(&self, ls: &mut LocalStore, t: &mut T, start: u32, tag: u32) -> Result<(), Error> {
        let Self { address, size } = *self;
        let whole = Transfer { command: command::PUTF, local: start, address, size, tag };
        if on(Fault::HoleInOnePut) {
            return Ok(t.publish(ls, Transfer { command: command::PUT, ..whole })?);
        }
        if size > 128 {
            let (local, address) = (start + 128, address.wrapping_add(128));
            t.publish(ls, Transfer { command: command::PUT, local, address, size: size - 128, tag })?;
        }
        Ok(t.publish(ls, Transfer { size: size.min(128), ..whole })?)
    }
}
