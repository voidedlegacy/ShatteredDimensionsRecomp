//! `memset`, `memcpy` and `memcmp`.
//!
//! In what order bytes are read and written is part of what these do: `memcpy`
//! is given overlapping blocks by some callers, and what comes out of that
//! follows from the order. It is the original's throughout.

use crate::guest::{GuestMemory, PpuContext};
use std::cmp::Ordering;

/// The low half of a register: where a guest address is.
const ADDRESS: u64 = 0xFFFF_FFFF;

// ---- memset -----------------------------------------------------------------

/// `memset(r3, r4, r5)`, guest `0x4DECCC`. r3 is left alone, and so is the result.
///
/// From 8 bytes up: single stores up to an 8-byte boundary, which may overlap,
/// then blocks of 64 bytes, then words, then the last bytes. Pointer and length
/// have to be 32-bit values in clean registers, as compiled callers pass them.
pub fn memset(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (start, length) = (c.gpr[3], c.gpr[5]);
    let end = start.wrapping_add(length);
    let byte = c.gpr[4] & 0xFF;
    let mut at = start;
    if length as u32 > 7 {
        let half = start.wrapping_add(1) as u32 & !1;
        let word = half.wrapping_add(2) & !3;
        let last = end as u32 & !7;
        let last_block = u64::from(last).wrapping_sub(64);
        let filler = byte * 0x0101_0101_0101_0101;
        memory.write_u8(start as u32, byte as u8);
        memory.write_u16(half, filler as u16);
        memory.write_u32(word, filler as u32);
        c.gpr[0] = filler & ADDRESS;
        c.gpr[8] = half.into();
        c.gpr[9] = filler;
        c.gpr[11] = filler & 0xFFFF;

        at = (word.wrapping_add(4) & !7).into();
        while at as u32 <= last_block as u32 {
            for offset in (0..64).step_by(8).rev() {
                memory.write_u64((at as u32).wrapping_add(offset), filler);
            }
            c.gpr[8] = at;
            at += 64;
        }
        while (at as u32) < last {
            memory.write_u64(at as u32, filler);
            at += 8;
            c.gpr[0] = at;
        }
        c.gpr[6] = at;
        c.gpr[7] = last_block;
        c.gpr[12] = last.into();
    }
    c.gpr[4] = byte;
    c.gpr[5] = end;
    c.gpr[10] = at;
    c.set_cr_field(7, (end as u32).cmp(&(at as u32)));
    if end as u32 > at as u32 {
        let rest = end.wrapping_sub(at);
        for i in 0..rest {
            memory.write_u8(at.wrapping_add(i) as u32, byte as u8);
        }
        c.gpr[9] = end.wrapping_sub(1);
        c.gpr[11] = rest;
        c.ctr = 0;
    }
}

// ---- memcpy -----------------------------------------------------------------

/// How far a copy has got. Going up, the pointers are at the next byte; going
/// down, just past it.
struct Copy {
    source: u64, // r4
    target: u64, // r11
    left: u64,   // r5
}

impl Copy {
    fn up(&mut self, bytes: u64) {
        self.source = self.source.wrapping_add(bytes);
        self.target = self.target.wrapping_add(bytes);
        self.left -= bytes;
    }
    fn down(&mut self, bytes: u64) {
        self.source = self.source.wrapping_sub(bytes);
        self.target = self.target.wrapping_sub(bytes);
        self.left -= bytes;
    }
    fn read(&self, memory: &impl GuestMemory, offset: u32) -> u64 {
        memory.read_u64((self.source as u32).wrapping_add(offset))
    }
    /// The address `offset` bytes from the target pointer.
    fn to(&self, offset: u32) -> u32 {
        (self.target as u32).wrapping_add(offset)
    }
}

/// `memcpy(r3, r4, r5)`, guest `0x4BA4AC`. r3 comes back as a clean address.
///
/// Blocks of 8 bytes and more are copied from the end down if the source is
/// lower in its 4 KB page than the target is in its own, and everything else from
/// the start up. That goes right for such blocks if they overlap within a page
/// and wrong for some others; both are kept.
pub fn memcpy(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] &= ADDRESS;
    let mut copy = Copy { source: c.gpr[4] & ADDRESS, target: c.gpr[3], left: c.gpr[5] };
    c.set_cr_field(7, copy.left.cmp(&7));
    if copy.left < 8 {
        c.set_cr_field(0, copy.left.cmp(&0));
        if copy.left != 0 {
            words_up(c, memory, &mut copy);
        }
    } else {
        c.gpr[6] = copy.source & 0xFFF;
        c.gpr[9] = copy.target & 0xFFF;
        c.set_cr_field(1, c.gpr[6].cmp(&c.gpr[9]));
        if c.gpr[6] < c.gpr[9] {
            copy_down(c, memory, &mut copy);
        } else {
            copy_up(c, memory, &mut copy);
        }
    }
    (c.gpr[4], c.gpr[11], c.gpr[5]) = (copy.source, copy.target, copy.left);
}

/// The whole block, from the start up.
fn copy_up(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy) {
    c.gpr[10] = copy.source + 128; // the next line to prefetch
    let misaligned = copy.source % 8;
    c.gpr[7] = misaligned;
    c.set_cr_field(1, misaligned.cmp(&0));
    if misaligned != 0 {
        c.gpr[7] = 8 - misaligned;
        for _ in 0..8 - misaligned {
            let byte = memory.read_u8(copy.source as u32);
            memory.write_u8(copy.target as u32, byte);
            copy.up(1);
            c.gpr[6] = byte.into();
        }
        c.ctr = 0;
    }
    // The source is aligned now; how to store depends on the target.
    c.set_cr_field(0, copy.left.cmp(&0));
    let misaligned = copy.target % 4;
    c.gpr[0] = misaligned;
    c.set_cr_field(1, misaligned.cmp(&1));
    if misaligned == 1 {
        return split_up(c, memory, copy, &UP_1);
    }
    c.set_cr_field(0, misaligned.cmp(&2));
    if misaligned == 2 {
        return split_up(c, memory, copy, &UP_2);
    }
    c.set_cr_field(7, misaligned.cmp(&3));
    if misaligned == 3 {
        return split_up(c, memory, copy, &UP_3);
    }
    let misaligned = copy.target % 8;
    c.gpr[6] = misaligned;
    c.set_cr_field(6, misaligned.cmp(&0));
    if misaligned != 0 {
        return halves_up(c, memory, copy);
    }
    c.set_cr_field(7, copy.left.cmp(&256));
    if copy.left > 256 {
        blocks_up(c, memory, copy);
    }
    words_up(c, memory, copy);
}

/// The whole block, from the end down.
fn copy_down(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy) {
    copy.source = copy.source.wrapping_add(copy.left);
    copy.target = copy.target.wrapping_add(copy.left);
    c.gpr[10] = copy.source.wrapping_sub(128);
    let misaligned = copy.source % 8;
    c.gpr[7] = misaligned;
    c.set_cr_field(6, misaligned.cmp(&0));
    if misaligned != 0 {
        for _ in 0..misaligned {
            copy.down(1);
            let byte = memory.read_u8(copy.source as u32);
            memory.write_u8(copy.target as u32, byte);
            c.gpr[8] = byte.into();
        }
        c.ctr = 0;
    }
    c.set_cr_field(1, copy.left.cmp(&0));
    let misaligned = copy.target % 4;
    c.gpr[0] = misaligned;
    c.set_cr_field(6, misaligned.cmp(&1));
    if misaligned == 1 {
        return split_down(c, memory, copy, &DOWN_1);
    }
    c.set_cr_field(1, misaligned.cmp(&2));
    if misaligned == 2 {
        return split_down(c, memory, copy, &DOWN_2);
    }
    c.set_cr_field(0, misaligned.cmp(&3));
    if misaligned == 3 {
        return split_down(c, memory, copy, &DOWN_3);
    }
    let misaligned = copy.target % 8;
    c.gpr[12] = misaligned;
    c.set_cr_field(7, misaligned.cmp(&0));
    if misaligned != 0 {
        return halves_down(c, memory, copy);
    }
    c.set_cr_field(0, copy.left.cmp(&47));
    if copy.left > 47 {
        blocks_down(c, memory, copy);
    }
    words_down(c, memory, copy);
}

/// 48 bytes at a time, both sides aligned.
fn blocks_up(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy) {
    // The original's loop has two blocks in it, each with its own registers. Only
    // the last of each counts, and there are more than two.
    let mut second = false;
    let block = loop {
        let block: [u64; 6] = std::array::from_fn(|i| copy.read(memory, 8 * i as u32));
        for (i, &word) in block.iter().enumerate() {
            memory.write_u64(copy.to(8 * i as u32), word);
        }
        copy.up(48);
        if copy.left <= 47 {
            break block;
        }
        second = !second;
    };
    let registers = if second { [0, 9, 6, 10, 8, 7] } else { [7, 0, 9, 6, 10, 8] };
    for (register, word) in registers.into_iter().zip(block) {
        c.gpr[register] = word;
    }
    c.gpr[12] = copy.source + if second { 256 } else { 256 - 48 };
    let (last, before) = if second { (7, 0) } else { (0, 7) };
    c.set_cr_field(before, Ordering::Greater);
    c.set_cr_field(last, copy.left.cmp(&47));
}

fn blocks_down(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy) {
    let mut blocks = 0u64;
    let block = loop {
        copy.down(48);
        let block: [u64; 6] = std::array::from_fn(|i| copy.read(memory, 40 - 8 * i as u32));
        for (i, &word) in block.iter().enumerate() {
            memory.write_u64(copy.to(40 - 8 * i as u32), word);
        }
        blocks += 1;
        if copy.left <= 47 {
            break block;
        }
    };
    [c.gpr[0], c.gpr[9], c.gpr[12], c.gpr[10], c.gpr[8], c.gpr[7]] = block;
    // Again two blocks to a loop, but there may be only one.
    let second = blocks % 2 == 0;
    let (last, before) = if second { (0, 1) } else { (1, 0) };
    if blocks > 1 {
        c.gpr[6] = copy.source.wrapping_sub(if second { 256 } else { 256 - 48 });
        c.set_cr_field(before, Ordering::Greater);
    }
    c.set_cr_field(last, copy.left.cmp(&47));
}

/// Words while there are two or more, then bytes.
fn words_up(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy) {
    c.set_cr_field(1, copy.left.cmp(&15));
    if copy.left > 15 {
        c.gpr[12] = copy.left / 8;
        let mut word = 0;
        while copy.left >= 8 {
            word = copy.read(memory, 0);
            memory.write_u64(copy.to(0), word);
            copy.up(8);
        }
        c.gpr[7] = word;
        c.ctr = 0;
    }
    bytes_up(c, memory, copy);
}

fn words_down(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy) {
    c.set_cr_field(6, copy.left.cmp(&7));
    if copy.left > 7 {
        c.gpr[6] = copy.left / 8;
        let mut word = 0;
        while copy.left >= 8 {
            copy.down(8);
            word = copy.read(memory, 0);
            memory.write_u64(copy.to(0), word);
        }
        c.gpr[7] = word;
    }
    bytes_down(c, memory, copy);
}

/// What is left, byte by byte. The count stays in r5.
fn bytes_up(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy) {
    let count = copy.left;
    c.set_cr_field(0, count.cmp(&0));
    if count == 0 {
        return;
    }
    while copy.left != 0 {
        let byte = memory.read_u8(copy.source as u32);
        memory.write_u8(copy.target as u32, byte);
        copy.up(1);
        c.gpr[0] = byte.into();
    }
    copy.left = count;
    c.ctr = 0;
}

fn bytes_down(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy) {
    let count = copy.left;
    c.set_cr_field(7, count.cmp(&0));
    c.ctr = 0;
    while copy.left != 0 {
        copy.down(1);
        let byte = memory.read_u8(copy.source as u32);
        memory.write_u8(copy.target as u32, byte);
        c.gpr[6] = byte.into();
    }
    copy.left = count;
}

/// 24 bytes at a time to a target that is 4 bytes off: every word in two halves.
fn halves_up(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy) {
    c.set_cr_field(7, copy.left.cmp(&23));
    while copy.left > 23 {
        let [first, second, third] = [0, 8, 16].map(|offset| copy.read(memory, offset));
        memory.write_u32(copy.to(4), first as u32);
        memory.write_u32(copy.to(0), (first >> 32) as u32);
        memory.write_u32(copy.to(8), (second >> 32) as u32);
        memory.write_u32(copy.to(12), second as u32);
        memory.write_u32(copy.to(16), (third >> 32) as u32);
        memory.write_u32(copy.to(20), third as u32);
        copy.up(24);
        [c.gpr[10], c.gpr[8], c.gpr[12]] = [first, second, third];
        [c.gpr[0], c.gpr[9], c.gpr[6]] = [first >> 32, second >> 32, third >> 32];
        c.set_cr_field(7, copy.left.cmp(&23));
    }
    bytes_up(c, memory, copy);
}

fn halves_down(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy) {
    c.set_cr_field(7, copy.left.cmp(&23));
    while copy.left > 23 {
        copy.down(24);
        let [third, second, first] = [16, 8, 0].map(|offset| copy.read(memory, offset));
        memory.write_u32(copy.to(20), third as u32);
        memory.write_u32(copy.to(16), (third >> 32) as u32);
        memory.write_u32(copy.to(8), (second >> 32) as u32);
        memory.write_u32(copy.to(0), (first >> 32) as u32);
        memory.write_u32(copy.to(12), second as u32);
        memory.write_u32(copy.to(4), first as u32);
        [c.gpr[10], c.gpr[8], c.gpr[6]] = [third, second, first];
        [c.gpr[0], c.gpr[9], c.gpr[12]] = [third >> 32, second >> 32, first >> 32];
        c.set_cr_field(7, copy.left.cmp(&23));
    }
    bytes_down(c, memory, copy);
}

/// How 16 aligned source bytes go to a target 1, 2 or 3 bytes past a multiple of
/// 4: in pieces that are aligned there, in the original's order.
struct Split {
    /// The condition field that says whether there are 16 bytes at all.
    condition: u32,
    /// The registers the two source words are read into, and whether the one at
    /// the lower address is read first.
    words: [usize; 2],
    low_address_first: bool,
    /// Offset and size of each piece, and the register it is stored from. There
    /// are five or six; a size of 0 is none.
    pieces: [(u32, u32, usize); 6],
    /// The register that is left with half of the piece in the middle.
    half: Option<usize>,
}

const UP_1: Split = Split {
    condition: 6, words: [12, 10], low_address_first: true,
    pieces: [(15, 1, 10), (0, 1, 7), (7, 4, 9), (1, 2, 8), (3, 4, 0), (11, 4, 6)], half: None,
};
const UP_2: Split = Split {
    condition: 1, words: [12, 6], low_address_first: true,
    pieces: [(14, 2, 6), (0, 2, 8), (6, 4, 9), (2, 4, 0), (10, 4, 7), (0, 0, 0)], half: Some(10),
};
const UP_3: Split = Split {
    condition: 0, words: [7, 12], low_address_first: true,
    pieces: [(15, 1, 12), (0, 1, 8), (5, 4, 9), (1, 4, 0), (9, 4, 10), (13, 2, 6)], half: None,
};
const DOWN_1: Split = Split {
    condition: 7, words: [6, 8], low_address_first: true,
    pieces: [(15, 1, 8), (0, 1, 7), (7, 4, 9), (11, 4, 10), (3, 4, 12), (1, 2, 0)], half: None,
};
const DOWN_2: Split = Split {
    condition: 6, words: [8, 12], low_address_first: false,
    pieces: [(14, 2, 12), (0, 2, 7), (6, 4, 9), (10, 4, 10), (2, 4, 0), (0, 0, 0)], half: Some(6),
};
const DOWN_3: Split = Split {
    condition: 1, words: [12, 10], low_address_first: false,
    pieces: [(15, 1, 10), (0, 1, 7), (5, 4, 6), (13, 2, 8), (9, 4, 9), (1, 4, 0)], half: None,
};

/// The bytes at `offset..offset + size` of a pair of words, in the low end of a
/// register, with the rest of the word they came from above them.
#[inline(always)]
fn piece([high, low]: [u64; 2], offset: u32, size: u32) -> u64 {
    let after = 8 * (16 - offset - size);
    if offset + size <= 8 {
        high >> (after - 64)
    } else if offset >= 8 {
        low >> after
    } else {
        high << (64 - after) | low >> after
    }
}

/// Copies the 16 bytes at the pointers and returns them.
#[inline(always)]
fn copy_split(memory: &impl GuestMemory, copy: &Copy, split: &Split) -> [u64; 2] {
    let pair = if split.low_address_first {
        let high = copy.read(memory, 0);
        [high, copy.read(memory, 8)]
    } else {
        let low = copy.read(memory, 8);
        [copy.read(memory, 0), low]
    };
    // Not a loop: the compiler then works the table into the code.
    store_piece(memory, copy, pair, split.pieces[0]);
    store_piece(memory, copy, pair, split.pieces[1]);
    store_piece(memory, copy, pair, split.pieces[2]);
    store_piece(memory, copy, pair, split.pieces[3]);
    store_piece(memory, copy, pair, split.pieces[4]);
    store_piece(memory, copy, pair, split.pieces[5]);
    pair
}

#[inline(always)]
fn store_piece(memory: &impl GuestMemory, copy: &Copy, pair: [u64; 2], (offset, size, _): (u32, u32, usize)) {
    if size == 0 {
        return;
    }
    let (at, bytes) = (copy.to(offset), piece(pair, offset, size));
    match size {
        1 => memory.write_u8(at, bytes as u8),
        2 => memory.write_u16(at, bytes as u16),
        _ => memory.write_u32(at, bytes as u32),
    }
}

/// The registers after the last 16 bytes.
fn leave_split(c: &mut PpuContext, pair: [u64; 2], split: &Split) {
    [c.gpr[split.words[0]], c.gpr[split.words[1]]] = pair;
    for (offset, size, register) in split.pieces {
        if size != 0 {
            c.gpr[register] = piece(pair, offset, size);
        }
    }
    if let Some(register) = split.half {
        c.gpr[register] = pair[0] << 16;
    }
    c.ctr = 0;
}

#[inline(always)]
fn split_up(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy, split: &Split) {
    c.set_cr_field(split.condition, copy.left.cmp(&15));
    if copy.left > 15 {
        let mut pair = [0; 2];
        while copy.left > 15 {
            pair = copy_split(memory, copy, split);
            copy.up(16);
        }
        leave_split(c, pair, split);
    }
    bytes_up(c, memory, copy);
}

#[inline(always)]
fn split_down(c: &mut PpuContext, memory: &impl GuestMemory, copy: &mut Copy, split: &Split) {
    c.set_cr_field(split.condition, copy.left.cmp(&15));
    if copy.left > 15 {
        let mut pair = [0; 2];
        while copy.left > 15 {
            copy.down(16);
            pair = copy_split(memory, copy, split);
        }
        leave_split(c, pair, split);
    }
    bytes_down(c, memory, copy);
}

// ---- memcmp -----------------------------------------------------------------

/// `memcmp(r3, r4, r5)`, guest `0x4DEDA0`: r3 = -1, 0 or 1.
///
/// Compares words if both blocks are aligned to 8 or to 4 bytes, then bytes.
pub fn memcmp(c: &mut PpuContext, memory: &impl GuestMemory) {
    let order = compare_blocks(c, memory);
    c.gpr[3] = order as i64 as u64;
}

fn compare_blocks(c: &mut PpuContext, memory: &impl GuestMemory) -> Ordering {
    let length = c.gpr[5] as u32;
    c.set_cr_field(7, length.cmp(&7));
    if length > 7 {
        let both = c.gpr[3] | c.gpr[4];
        c.gpr[9] = both;
        if both % 8 == 0 {
            let order = compare_words(c, memory, 8, |m, at| m.read_u64(at));
            if order != Ordering::Equal {
                return order;
            }
        } else {
            c.gpr[0] = both % 4;
            if both % 4 == 0 {
                let order = compare_words(c, memory, 4, |m, at| m.read_u32(at).into());
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
    // Fewer than a word, or no alignment to speak of.
    let left = c.gpr[5] as u32;
    c.set_cr_field(7, left.cmp(&0));
    if left == 0 {
        return Ordering::Equal;
    }
    c.gpr[9] = left.into();
    c.ctr = left.into();
    loop {
        let a = memory.read_u8(c.gpr[3] as u32);
        let b = memory.read_u8(c.gpr[4] as u32);
        (c.gpr[8], c.gpr[0]) = (a.into(), b.into());
        c.set_cr_field(7, a.cmp(&b));
        if a != b {
            return a.cmp(&b);
        }
        c.gpr[3] = c.gpr[3].wrapping_add(1);
        c.gpr[4] = c.gpr[4].wrapping_add(1);
        c.ctr -= 1;
        if c.ctr == 0 {
            return Ordering::Equal;
        }
    }
}

/// Compares whole words of `size` bytes while there are any, taking them off r5.
#[inline(always)]
fn compare_words<M: GuestMemory>(c: &mut PpuContext, memory: &M, size: u64, read: impl Fn(&M, u32) -> u64) -> Ordering {
    let mut first = true;
    loop {
        let (a, b) = (read(memory, c.gpr[3] as u32), read(memory, c.gpr[4] as u32));
        (c.gpr[0], c.gpr[10]) = (a, b);
        c.gpr[5] = c.gpr[5].wrapping_sub(size);
        // The pointers go on before the result is looked at, except the first time.
        if !first || a == b {
            c.gpr[3] = c.gpr[3].wrapping_add(size);
            c.gpr[4] = c.gpr[4].wrapping_add(size);
        }
        if a != b {
            // Big-endian: the order of the words is the order of the bytes.
            c.set_cr_field(7, a.cmp(&b));
            return a.cmp(&b);
        }
        if first {
            first = false;
            let words = u64::from(c.gpr[5] as u32) / size;
            (c.gpr[9], c.ctr) = (words, words);
        } else {
            c.ctr -= 1;
        }
        if c.ctr == 0 {
            return Ordering::Equal;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::Ram;

    fn call(function: fn(&mut PpuContext, &Ram), memory: &Ram, arguments: [u64; 3]) -> PpuContext {
        let mut c = PpuContext::default();
        c.gpr[3..6].copy_from_slice(&arguments);
        function(&mut c, memory);
        c
    }

    fn bytes(count: usize) -> Vec<u8> {
        (0..count).map(|i| (i * 7 + i / 256 + 1) as u8).collect()
    }

    #[test]
    fn memset_fills_exactly_the_block() {
        for start in 64..80 {
            for length in 0..200 {
                let mut want = bytes(400);
                let memory = Ram::new(want.clone());
                let c = call(memset, &memory, [start, 0xFFFF_FF5A, length]);
                want[start as usize..][..length as usize].fill(0x5A);
                assert_eq!(*memory.0.borrow(), want, "start {start}, length {length}");
                assert_eq!(c.gpr[3], start);
            }
        }
    }

    #[test]
    fn memcpy_copies_for_every_pair_of_alignments_in_both_directions() {
        for (source, target) in [(0x40, 0x1000), (0x840, 0x1000)] {
            for alignments in 0..64 {
                let (source, target) = (source + alignments % 8, target + alignments / 8);
                for length in (0..120).chain([255, 256, 257, 300, 600]) {
                    let mut want = bytes(0x1800);
                    let memory = Ram::new(want.clone());
                    let c = call(memcpy, &memory, [target, source, length]);
                    want.copy_within(source as usize..(source + length) as usize, target as usize);
                    assert!(*memory.0.borrow() == want, "{source:#x} to {target:#x}, {length} bytes");
                    assert_eq!(c.gpr[3], target);
                }
            }
        }
    }

    #[test]
    fn memcpy_handles_an_overlap_within_a_page_from_8_bytes() {
        for (source, target) in [(100u64, 108u64), (108, 100), (101, 103), (103, 101), (64, 68), (68, 64)] {
            for length in 8..400 {
                let mut want = bytes(600);
                let memory = Ram::new(want.clone());
                call(memcpy, &memory, [target, source, length]);
                want.copy_within(source as usize..(source + length) as usize, target as usize);
                assert!(*memory.0.borrow() == want, "{source} to {target}, {length} bytes");
            }
        }
    }

    #[test]
    fn a_shorter_memcpy_repeats_bytes_on_the_way_up() {
        let memory = Ram::new(vec![1, 2, 3, 4, 5, 6, 7, 8]);
        call(memcpy, &memory, [1, 0, 5]);
        assert_eq!(*memory.0.borrow(), [1, 1, 1, 1, 1, 1, 7, 8]);
    }

    #[test]
    fn memcmp_is_the_order_of_the_first_different_byte() {
        for alignments in 0..64usize {
            let (a, b) = (64 + alignments % 8, 256 + alignments / 8);
            for length in 0..40 {
                for different in 0..=length {
                    let mut block = bytes(512);
                    block.copy_within(a..a + 48, b);
                    block[b + different] ^= 0x80; // past the end when it is `length`
                    let want = block[a..a + length].cmp(&block[b..b + length]);
                    let c = call(memcmp, &Ram::new(block), [a as u64, b as u64, length as u64]);
                    assert_eq!(c.gpr[3] as i64, want as i64, "{a} and {b}, {length} bytes, {different}");
                }
            }
        }
    }
}
