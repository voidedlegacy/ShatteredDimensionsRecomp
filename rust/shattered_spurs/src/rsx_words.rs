//! RSX command words: a method and its number of arguments in one word, then the
//! arguments.

use crate::fault::{Fault, on};
use crate::local_store::{LocalStore, a128};

/// A method with `count` arguments.
const fn method(count: u32, method: u32) -> u32 {
    count << 18 | method
}
/// The same, with all arguments for the one method.
const fn repeat(count: u32, method: u32) -> u32 {
    1 << 30 | self::method(count, method)
}
const INVALIDATE_VERTEX_CACHE: u32 = method(1, 0x1710);
const INVALIDATE_VERTEX_FILE: u32 = method(1, 0x1714);
const VERTEX_OFFSET: u32 = 0x1680;
const BEGIN_END: u32 = method(1, 0x1808);
const INDEX_ARRAY: u32 = method(2, 0x181C);
const DRAW_INDICES: u32 = 0x1824;
const FRAGMENT_PROGRAM: u32 = method(1, 0x08E4);
/// Makes the RSX forget the fragment programs it has cached.
const INVALIDATE_L2: u32 = method(1, 0x1FD8);
const LABEL_INDEX: u32 = method(1, 0x1D6C);
const LABEL_VALUE: u32 = method(1, 0x1D74);
const TRIANGLES: u32 = 5;
const TRIANGLE_STRIP: u32 = 6;
/// 16-bit indices in main memory's place of the ring.
const INDEX_FORMAT: u32 = 0x10;
/// One word draws up to this many indices.
const GROUP: u32 = 256;
/// One method takes up to 2,047 words.
const SPLIT: u32 = 2047 * GROUP;

/// Writes words into the local store one after the other.
pub struct Words<'a, 'b> {
    ls: &'a mut LocalStore<'b>,
    /// Where the next word goes.
    pub at: u32,
}

impl<'a, 'b> Words<'a, 'b> {
    /// Starts at `at`.
    pub fn new(ls: &'a mut LocalStore<'b>, at: u32) -> Self {
        Self { ls, at }
    }
    fn put(&mut self, word: u32) {
        self.ls.set_word(self.at, word);
        self.at += 4;
    }
    /// Caches off the old vertices.
    pub fn invalidate_caches(&mut self) {
        for word in [INVALIDATE_VERTEX_CACHE, INVALIDATE_VERTEX_FILE, INVALIDATE_VERTEX_FILE, INVALIDATE_VERTEX_FILE] {
            self.put(word);
            self.put(0);
        }
    }
    /// Where a vertex array starts.
    pub fn vertex_array(&mut self, slot: u32, offset: u32) {
        self.put(method(1, VERTEX_OFFSET + 4 * slot));
        self.put(offset);
    }
    /// The same, but never across a line of 128 bytes: a zero goes before it.
    pub fn vertex_array_in_line(&mut self, slot: u32, offset: u32) {
        if self.at % 128 == 124 && !on(Fault::ArrayAcrossLine) {
            self.put(0);
        }
        self.vertex_array(slot, offset);
    }
    /// Draws `count` indices from `offset` on as triangles.
    pub fn draw(&mut self, count: u32, offset: u32) {
        self.draw_as(TRIANGLES, count, offset);
    }
    /// The same as one strip of triangles.
    pub fn draw_strip(&mut self, count: u32, offset: u32) {
        self.draw_as(TRIANGLE_STRIP, count, offset);
    }
    fn draw_as(&mut self, primitive: u32, count: u32, offset: u32) {
        let offset = offset & 0x1FFF_FFFF;
        for word in [INVALIDATE_VERTEX_FILE, 0, INDEX_ARRAY, offset, INDEX_FORMAT, BEGIN_END, primitive] {
            self.put(word);
        }
        let (mut first, mut left) = (0, count);
        let unaligned = up_to_line(offset);
        if unaligned != 0 && left > unaligned && !on(Fault::DrawNoAlignment) {
            self.put(method(1, DRAW_INDICES));
            self.put((unaligned - 1) << 24);
            first = unaligned;
            left -= unaligned;
        }
        while left > if on(Fault::DrawSplitLimit) { 0x7_FFFF } else { SPLIT } {
            self.put(repeat(2047, DRAW_INDICES));
            for _ in 0..2047 {
                self.put(first | (GROUP - 1) << 24);
                first += GROUP;
            }
            left -= SPLIT;
        }
        self.put(repeat(left.div_ceil(GROUP), DRAW_INDICES));
        while left > 0 {
            let group = left.min(GROUP);
            self.put(first | (group - 1) << 24);
            first += group;
            left -= group;
        }
        self.put(BEGIN_END);
        self.put(0);
    }
    /// Selects the fragment program at `offset`, in main memory's place of the ring.
    pub fn fragment_program(&mut self, offset: u32) {
        let place = if on(Fault::ProgramInLocalMemory) { 0 } else { 1 };
        for word in [INVALIDATE_L2, 1, FRAGMENT_PROGRAM, offset | place] {
            self.put(word);
        }
    }
    /// Tells the job's side that the ring is free up to `value`.
    pub fn release(&mut self, label: u32, value: u32) {
        for word in [LABEL_INDEX, (label & 0xFF) << 4, LABEL_VALUE, value] {
            self.put(word);
        }
    }
    /// Zeros, which the RSX skips, up to `end`.
    pub fn fill(&mut self, end: u32) {
        while self.at < end {
            self.put(0);
        }
    }
}

/// Indices from `offset` to the next 128 bytes.
fn up_to_line(offset: u32) -> u32 {
    (a128(offset) - offset) / 2
}

/// Words that [`Words::draw`] writes.
pub fn draw_len(count: u32, offset: u32) -> u32 {
    let unaligned = up_to_line(offset & 0x1FFF_FFFF);
    let (mut left, mut words) = (count, 7 + 1 + 2);
    if unaligned != 0 && left > unaligned {
        left -= unaligned;
        words += 2;
    }
    if left > SPLIT {
        let splits = (left - 1) / SPLIT;
        left -= splits * SPLIT;
        words += splits * 2048;
    }
    words + left.div_ceil(GROUP)
}
/// Words that [`Words::release`] writes.
pub const RELEASE_LEN: u32 = 4;
/// Words that [`Words::invalidate_caches`] writes.
pub const INVALIDATE_LEN: u32 = 8;
