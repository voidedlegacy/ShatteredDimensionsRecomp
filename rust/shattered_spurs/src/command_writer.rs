//! A growing command buffer: words are collected in the local store and sent to a
//! block in main memory. Jobs that build whole command buffers share this.
//!
//! **When a block is full, the job asks the PPU for the next one.** Each SPU has a
//! control block of 128 bytes for that:
//!
//! | Offset | Contents |
//! |---|---|
//! | +0x00 | Bytes used. Not 0 in a request; **the PPU sets it to 0 last**, once the rest is ready |
//! | +0x04, +0x08, +0x0C | Address, size and RSX offset of the block |
//! | +0x10 | The event port of the PPU thread `CB Async Alloc` |
//!
//! The request is an event through the mailboxes. The answer in the inbound mailbox
//! only says that the event was sent, so the job then reads +0x00 until it is 0. The
//! PPU also writes the jump from the old block to the new one.

use crate::fault::{Fault, on};
use crate::host::{Host, Line};
use crate::local_store::LocalStore;
use crate::transfer::{Error, Transfer, command};

/// Bytes of the buffer in the local store. No single request is larger.
pub(crate) const BUFFER: u32 = 0x4000;
/// A block is full when less than this would be left in it.
const MARGIN: u32 = 512;
/// Bytes of a control block.
const CONTROL: u32 = 128;
const TAG: u32 = 8;
/// The last event port.
const LAST_PORT: u32 = 63;

const RETURN: u32 = 0x0002_0000;
const JUMP: u32 = 0x2000_0000;
const CALL: u32 = 2;
const VERTEX_FORMAT: u32 = 0x1740;
const VERTEX_CONSTANTS: u32 = 0x1EFC;
/// Slots of the vertex attributes.
const POSITION: u32 = 0;
const NORMAL_SLOT: u32 = 2;
const COLOR_SLOT: u32 = 3;
const UV_SLOT: u32 = 8;
const TANGENTS: [u32; 2] = [14, 15];
/// The most sets of texture coordinates.
pub(crate) const UV_SETS: u32 = 6;

/// Bits of an attribute mask.
pub(crate) mod attribute {
    pub const COLOR: u32 = 2;
    pub const NORMAL: u32 = 4;
    pub const TANGENT: u32 = 8;
    pub const UV: u32 = 0x20;
    /// The bit of the first set of texture coordinates.
    pub const FIRST_UV: u32 = 1 << 21;
}

/// A method with `count` arguments.
pub(crate) const fn method(count: u32, method: u32) -> u32 {
    count << 18 | method
}

/// Local store addresses that a [`Writer`] uses.
#[derive(Clone, Copy)]
pub(crate) struct Places {
    /// [`BUFFER`] bytes.
    pub buffer: u32,
    /// The copy of the control block.
    pub control: u32,
    /// Where the first word of the control block is read to, again and again.
    pub poll: u32,
    /// Where the word with the CALL is sent from.
    pub call: u32,
}

/// Writes commands. The local store and the way out are here, too.
pub(crate) struct Writer<'a, 'b, T> {
    pub ls: &'a mut LocalStore<'b>,
    pub t: &'a mut T,
    places: Places,
    /// Address of the control block.
    control: u32,
    /// Where the next word goes, and the end of the room for it.
    at: u32,
    end: u32,
    /// Main memory for the words from `used` on.
    block: Block,
    used: u32,
    /// For the RSX: where the commands of this job start.
    start: u32,
    /// The mask and the stride that the RSX has now.
    attributes: Option<(u32, u32)>,
}
#[derive(Clone, Copy)]
struct Block {
    address: u32,
    size: u32,
    /// For the RSX.
    offset: u32,
}

impl Block {
    /// What is left of a block, by the first five words of a control block.
    fn rest([used, address, size, offset, port]: [u32; 5]) -> Option<Self> {
        let is_sound = used <= size && (used | address | size) % 16 == 0 && port <= LAST_PORT;
        address.checked_add(size).filter(|_| is_sound && address != 0)?;
        Some(Self { address: address + used, size: size - used, offset: offset.wrapping_add(used) })
    }
}

impl<'a, 'b, T: Host> Writer<'a, 'b, T> {
    /// Loads the control block at `control`, and goes on where it says. Changes nothing
    /// outside.
    pub fn new(ls: &'a mut LocalStore<'b>, t: &'a mut T, places: Places, control: u32) -> Result<Self, Error> {
        let mut line = Line([0; 128]);
        t.peek(control, &mut line.0).ok_or(Error::BadDescriptor)?;
        let words = [0, 4, 8, 12, 16].map(|at| line.word(at));
        let block = Block::rest(words).ok_or(Error::BadMesh)?;
        t.peek(block.address + block.size.max(16) - 16, &mut [0; 16]).ok_or(Error::BadDescriptor)?;
        let mut writer =
            Self { ls, t, places, control, at: places.buffer, end: 0, block, used: 0, start: block.offset, attributes: None };
        writer.get_control()?;
        if [0, 4, 8, 12, 16].map(|at| writer.ls.word(places.control + at)) != words {
            return Err(Error::BadLateInput);
        }
        writer.restart();
        Ok(writer)
    }
    fn port(&self) -> u32 {
        self.ls.word(self.places.control + 0x10)
    }
    /// Empties the buffer.
    fn restart(&mut self) {
        let left = self.block.size - self.used;
        self.at = self.places.buffer;
        self.end = self.at + if on(Fault::BufferLimitIgnored) { left } else { left.min(BUFFER) };
    }
    fn get_control(&mut self) -> Result<(), Error> {
        let get = Transfer { command: command::GET, local: self.places.control, address: self.control, size: CONTROL, tag: TAG };
        self.t.transfer(self.ls, get)?;
        self.t.wait(1 << TAG);
        Ok(())
    }
    fn put_control(&mut self) -> Result<(), Error> {
        let put = Transfer { command: command::PUT, local: self.places.control, address: self.control, size: CONTROL, tag: TAG };
        self.t.transfer(self.ls, put)?;
        self.t.wait(1 << TAG);
        Ok(())
    }
    /// Sends what is in the buffer, and counts it in the copy of the control block.
    fn send(&mut self) -> Result<u32, Error> {
        let (local, size) = (self.places.buffer, self.at - self.places.buffer);
        let address = self.block.address.wrapping_add(self.used);
        if size > 0 {
            self.t.transfer(self.ls, Transfer { command: command::PUT, local, address, size, tag: TAG })?;
        }
        let used = self.ls.word(self.places.control);
        self.ls.set_word(self.places.control, used.wrapping_add(size));
        Ok(size)
    }
    /// Zeros, which the RSX skips, until the commands are a multiple of `size` bytes.
    fn pad(&mut self, size: u32) {
        while (self.at - self.places.buffer) % size != 0 {
            self.put(&[0]);
        }
    }

    /// Asks for the next block, and waits for it.
    fn next_block(&mut self, needed: u32) -> Result<(), Error> {
        self.pad(16);
        self.send()?;
        self.put_control()?;
        let port = self.port();
        // The PPU reads the control block once it gets the event.
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        let mailboxes = self.t.mailboxes().ok_or(Error::BadLateInput)?;
        // The original does not send then, and waits forever.
        if port > LAST_PORT || mailboxes.waiting() != 0 {
            return Err(Error::BadLateInput);
        }
        mailboxes.send(1);
        mailboxes.interrupt(port << 24);
        mailboxes.receive();
        let mut reads = 0;
        loop {
            let (local, address) = (self.places.poll, self.control);
            self.t.transfer(self.ls, Transfer { command: command::GET, local, address, size: 4, tag: TAG })?;
            self.t.wait(1 << TAG);
            reads += 1;
            if self.ls.word(local) == 0 || on(Fault::BlockTakenAtOnce) {
                break;
            }
            self.t.ring_is_full(reads);
        }
        self.get_control()?;
        let [_, address, size, offset] = self.ls.words4(self.places.control);
        if (address | size) % 16 != 0 || size < needed || address.checked_add(size).is_none() {
            return Err(Error::BadLateInput);
        }
        self.block = Block { address, size, offset };
        self.used = 0;
        self.restart();
        Ok(())
    }
    /// The buffer has no room for so many words.
    #[cold]
    fn full(&mut self, words: u32) -> Result<(), Error> {
        let margin = if on(Fault::NoBlockMargin) { 0 } else { MARGIN };
        let needed = margin + 4 * words;
        if self.used + (self.at - self.places.buffer) + needed > self.block.size {
            return self.next_block(needed);
        }
        self.pad(128);
        self.used += self.send()?;
        self.t.wait(1 << TAG);
        self.restart();
        Ok(())
    }
    /// Makes room for so many words in one piece.
    pub fn room(&mut self, words: u32) -> Result<(), Error> {
        if self.at + 4 * words > self.end { self.full(words) } else { Ok(()) }
    }
    /// Writes words into room that is there.
    pub fn put(&mut self, words: &[u32]) {
        self.ls.set_words(self.at, words);
        self.at += 4 * words.len() as u32;
    }
    /// Writes words in one piece.
    pub fn emit(&mut self, words: &[u32]) -> Result<(), Error> {
        self.room(words.len() as u32)?;
        self.put(words);
        Ok(())
    }

    /// Keeps `size` bytes for a job that comes later, from a multiple of 128 on.
    /// Returns their address. Until that job has filled them, the RSX waits in the
    /// first of their lines: each starts with a jump to itself.
    pub fn hole(&mut self, size: u32) -> Result<u32, Error> {
        if self.at + size + 124 > self.end {
            self.full(size / 4 + 31)?;
        }
        let address = self.block.address.wrapping_add(self.used).wrapping_sub(self.places.buffer);
        while address.wrapping_add(self.at) % 128 != 0 {
            self.put(&[0]);
        }
        let start = self.at;
        let offset = self.block.offset.wrapping_add(self.used).wrapping_sub(self.places.buffer);
        for line in (start..start + size).step_by(128) {
            self.ls.set_word(line, JUMP | offset.wrapping_add(line));
            if on(Fault::OneJumpInHole) {
                break;
            }
        }
        self.at += size;
        Ok(address.wrapping_add(start))
    }

    /// Ends the commands, and lets the RSX in: it waits at `call` in the buffer that
    /// calls this one.
    pub fn finish(&mut self, call: u32) -> Result<(), Error> {
        self.emit(&[RETURN])?;
        self.pad(16);
        self.send()?;
        let local = self.places.call;
        self.ls.set_word(local, self.start | CALL);
        self.t.publish(self.ls, Transfer { command: command::PUT, local, address: call, size: 4, tag: TAG })?;
        self.put_control()
    }

    /// Vectors for the vertex program, from number `first` on.
    pub fn vertex_constants(&mut self, first: u32, words: &[u32]) -> Result<(), Error> {
        let packets = words.chunks(32);
        self.room((words.len() + 2 * packets.len()) as u32)?;
        for (i, words) in packets.enumerate() {
            self.put(&[method(words.len() as u32 + 1, VERTEX_CONSTANTS), first + 8 * i as u32]);
            self.put(words);
        }
        Ok(())
    }

    fn vertex_format(&mut self, slot: u32, stride: u32, size: u32, kind: u32) -> Result<(), Error> {
        self.emit(&[method(1, VERTEX_FORMAT + 4 * slot), (stride & 255) << 8 | size << 4 | kind])
    }
    /// Says what a vertex consists of, as far as the RSX does not know it.
    pub fn vertex_attributes(&mut self, mask: u32, stride: u32, uv_sets: u32) -> Result<(), Error> {
        use attribute::*;
        // Without anything but a position, that is all of the vertex.
        let stride = if mask & (COLOR | NORMAL | TANGENT | UV) == 0 { 12 } else { stride };
        let known = self.attributes.replace((mask, stride));
        let (old, all) = known.map_or((!mask, true), |(old, old_stride)| (old, old_stride != stride));
        if all {
            self.vertex_format(POSITION, stride, 3, 2)?;
        }
        let mut set = |slots: &[u32], bit: u32, is_on: bool, size: u32, kind: u32, off: u32| {
            for &slot in slots {
                if is_on && (all || old & bit == 0) {
                    self.vertex_format(slot, stride, size, kind)?;
                } else if !is_on && old & bit != 0 {
                    self.vertex_format(slot, 0, 0, off)?;
                }
            }
            Ok::<_, Error>(())
        };
        set(&[NORMAL_SLOT], NORMAL, mask & NORMAL != 0, 1, 6, 2)?;
        set(&[COLOR_SLOT], COLOR, mask & COLOR != 0, 4, 4, 2)?;
        let uv_sets = if mask & UV != 0 { uv_sets } else { 0 };
        for i in 0..UV_SETS {
            let bit = FIRST_UV << i;
            // Its type stays when it is off, unlike the others'.
            let off = if on(Fault::UvOffLikeOthers) { 2 } else { 5 };
            set(&[UV_SLOT + i], bit, i < uv_sets && mask & bit != 0, 2, 5, off)?;
        }
        set(&TANGENTS, TANGENT, mask & TANGENT != 0, 1, 6, 2)
    }
}
