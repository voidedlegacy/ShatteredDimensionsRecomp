//! C string functions the game links statically.

use crate::guest::{GuestMemory, PpuContext};
use std::cmp::Ordering;

/// What [`strlen`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scan {
    /// Bytes before the terminator.
    pub len: u32,
    /// The aligned word the terminator was in, or `None` if it came before the
    /// first aligned word.
    pub last_word: Option<u64>,
}

/// Every bit but the top one of each byte.
pub(crate) const LOW_BITS: u64 = 0x7F7F_7F7F_7F7F_7F7F;

/// Sets the top bit of every byte of `word` that is zero, and no other bit.
#[inline]
pub const fn zero_bytes(word: u64) -> u64 {
    // No carry can leave a byte: 0x7F + 0x7F fits in it.
    !(((word & LOW_BITS) + LOW_BITS) | word | LOW_BITS)
}

/// [`LOW_BITS`] of a 32-bit word.
const LOW_BITS_32: u64 = LOW_BITS >> 32;

/// [`zero_bytes`] of a 32-bit word in a 64-bit register: the original's
/// arithmetic leaves the upper half all ones.
#[inline]
const fn zero_bytes_32(word: u32) -> u64 {
    let word = word as u64;
    !(((word & LOW_BITS_32) + LOW_BITS_32) | word | LOW_BITS_32)
}

/// How a register compares with 0 as a signed 64-bit, and as a signed 32-bit number.
fn sign(register: u64) -> Ordering {
    (register as i64).cmp(&0)
}
fn sign_32(register: u64) -> Ordering {
    (register as i32).cmp(&0)
}

/// Length of the C string at `start`.
///
/// Reads single bytes up to an 8-byte boundary and then whole aligned words, so
/// it never touches a page the string is not on.
pub fn strlen(memory: &impl GuestMemory, start: u32) -> Scan {
    let head = start.wrapping_neg() % 8;
    for len in 0..head {
        if memory.read_u8(start.wrapping_add(len)) == 0 {
            return Scan { len, last_word: None };
        }
    }
    let mut len = head;
    loop {
        let word = memory.read_u64(start.wrapping_add(len));
        let zeros = zero_bytes(word);
        if zeros != 0 {
            // Big-endian: the first byte in memory is the highest one.
            return Scan { len: len + zeros.leading_zeros() / 8, last_word: Some(word) };
        }
        len = len.wrapping_add(8);
    }
}

// The rest work on the registers. `at` is the address in a register.

fn at(register: u64) -> u32 {
    register as u32
}

/// `wcslen(r3)`, guest `0x4BF8EC`, for the PS3's 16-bit `wchar_t`.
pub fn wcslen(c: &mut PpuContext, memory: &impl GuestMemory) {
    let start = c.gpr[3];
    let mut end = start;
    while memory.read_u16(at(end)) != 0 {
        end = end.wrapping_add(2);
    }
    let bytes = end.wrapping_sub(start);
    let length = (bytes as i32 >> 1) as i64 as u64;
    if bytes != 0 {
        c.set_carry(false); // the shift that halves the difference loses no bits
    }
    c.gpr[0] = bytes;
    c.gpr[3] = length as u32 as u64;
    c.gpr[9] = start;
    c.gpr[11] = length;
    c.set_cr_field(7, Ordering::Equal);
}

/// `strcpy(r3, r4)`, guest `0x4D522C`. r3 comes back as a clean address.
///
/// Copies whole words up to the one with the terminator if both strings are
/// aligned to 8 or to 4 bytes, and single bytes from there on.
pub fn strcpy(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (start, both) = (c.gpr[3], c.gpr[3] | c.gpr[4]);
    let (mut to, mut from) = (start, c.gpr[4]);
    c.gpr[6] = start;
    c.gpr[11] = both;
    if both % 8 == 0 {
        let (word, zeros) = loop {
            let word = memory.read_u64(at(from));
            let zeros = zero_bytes(word);
            if zeros != 0 {
                break (word, zeros);
            }
            memory.write_u64(at(to), word);
            (to, from) = (to.wrapping_add(8), from.wrapping_add(8));
        };
        [c.gpr[8], c.gpr[9], c.gpr[10], c.gpr[11]] = [zeros, word | LOW_BITS, LOW_BITS, word];
        c.set_cr0(sign(zeros));
    } else if both % 4 == 0 {
        let (word, zeros) = loop {
            let word = memory.read_u32(at(from));
            let zeros = zero_bytes_32(word);
            if zeros as u32 != 0 {
                break (word, zeros);
            }
            memory.write_u32(at(to), word);
            (to, from) = (to.wrapping_add(4), from.wrapping_add(4));
        };
        [c.gpr[9], c.gpr[10], c.gpr[11]] = [zeros, LOW_BITS_32, word.into()];
    }
    loop {
        let byte = memory.read_u8(at(from));
        memory.write_u8(at(to), byte);
        (to, from) = (to.wrapping_add(1), from.wrapping_add(1));
        if byte == 0 {
            break;
        }
    }
    c.gpr[0] = 0;
    c.gpr[3] = at(start).into();
    c.gpr[4] = from;
    c.set_cr_field(7, Ordering::Equal);
}

/// `strncpy(r3, r4, r5)`, guest `0x4D5640`: pads with zeros up to r5 bytes. r3
/// comes back as a clean address.
pub fn strncpy(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (start, both) = (c.gpr[3], c.gpr[3] | c.gpr[4]);
    let limit = c.gpr[5] as u32;
    c.gpr[6] = start;
    c.gpr[7] = c.gpr[4];
    c.gpr[9] = both;
    let terminated = if both % 8 == 0 {
        c.gpr[0] = 0;
        c.gpr[5] = (limit % 8).into();
        c.gpr[8] = (limit / 8).into();
        limit >= 8 && copy_words(c, memory)
    } else {
        c.gpr[0] = both % 4;
        if both % 4 == 0 {
            c.gpr[5] = (limit % 4).into();
            c.gpr[8] = (limit / 4).into();
            limit >= 4 && copy_words_32(c, memory)
        } else {
            false
        }
    };
    if !terminated {
        copy_bytes(c, memory);
    }
    c.gpr[3] = at(start).into();
}

/// Copies up to r8 words of 8 bytes from r4 to r3. If one has a terminator in
/// it, fills the rest of the r8 words and r5 bytes with zeros and returns true.
fn copy_words(c: &mut PpuContext, memory: &impl GuestMemory) -> bool {
    let mut word = memory.read_u64(at(c.gpr[4]));
    c.gpr[9] = LOW_BITS;
    loop {
        let zeros = zero_bytes(word);
        c.set_cr0(sign(zeros));
        if zeros != 0 {
            let (to, words) = (c.gpr[3], c.gpr[8]);
            let before = zeros.leading_zeros(); // bits in front of the terminator
            let kept = word & !(u64::MAX >> before);
            memory.write_u64(at(to), kept);
            c.gpr[0] = before.into();
            c.gpr[9] = kept;
            c.gpr[11] = words - 1;
            c.ctr = words;
            for i in 1..words {
                memory.write_u64(at(to.wrapping_add(8 * i)), 0);
            }
            let end = to.wrapping_add(8 * words);
            c.gpr[10] = end;
            if words > 1 {
                c.gpr[0] = 0;
                c.gpr[9] = end.wrapping_add(8);
                c.gpr[11] = end;
                c.ctr = 0;
            }
            pad_bytes(c, memory);
            return true;
        }
        memory.write_u64(at(c.gpr[3]), word);
        c.gpr[4] = c.gpr[4].wrapping_add(8);
        c.gpr[3] = c.gpr[3].wrapping_add(8);
        c.gpr[8] -= 1;
        if c.gpr[8] == 0 {
            [c.gpr[0], c.gpr[10], c.gpr[11]] = [0, word, LOW_BITS];
            c.ctr = 0;
            return false;
        }
        word = memory.read_u64(at(c.gpr[4]));
        c.gpr[9] = word | LOW_BITS;
    }
}

/// [`copy_words`] with words of 4 bytes.
fn copy_words_32(c: &mut PpuContext, memory: &impl GuestMemory) -> bool {
    c.gpr[10] = c.gpr[8];
    loop {
        let word = memory.read_u32(at(c.gpr[4]));
        let zeros = zero_bytes_32(word) as u32;
        c.gpr[11] = word.into();
        if zeros != 0 {
            let (to, words) = (c.gpr[3], c.gpr[8]);
            let before = zeros.leading_zeros();
            let kept = word & !(u32::MAX >> before);
            memory.write_u32(at(to), kept);
            c.gpr[0] = before.into();
            c.gpr[7] = words - 1;
            c.gpr[9] = kept.into();
            c.ctr = words;
            for i in 1..words {
                memory.write_u32(at(to.wrapping_add(4 * i)), 0);
            }
            let end = to.wrapping_add(4 * words);
            c.gpr[10] = end;
            if words > 1 {
                c.gpr[0] = 0;
                c.gpr[9] = end.wrapping_add(4);
                c.gpr[11] = end;
                c.ctr = 0;
            }
            pad_bytes(c, memory);
            return true;
        }
        memory.write_u32(at(c.gpr[3]), word);
        c.gpr[4] = c.gpr[4].wrapping_add(4);
        c.gpr[3] = c.gpr[3].wrapping_add(4);
        c.gpr[8] -= 1;
        if c.gpr[8] == 0 {
            c.gpr[0] = LOW_BITS_32;
            c.gpr[9] = (u64::from(word) & LOW_BITS_32) + LOW_BITS_32;
            c.ctr = 0;
            return false;
        }
    }
}

/// Writes r5 zero bytes at r10.
fn pad_bytes(c: &mut PpuContext, memory: &impl GuestMemory) {
    let count = c.gpr[5];
    c.set_cr_field(7, sign_32(count));
    if count == 0 {
        return;
    }
    for i in 0..count {
        memory.write_u8(at(c.gpr[10].wrapping_add(i)), 0);
    }
    c.gpr[0] = 0;
    c.gpr[11] = c.gpr[10].wrapping_add(count);
    c.gpr[9] = at(c.gpr[11].wrapping_sub(1)).into();
    c.ctr = 0;
}

/// Copies up to r5 bytes from r4 to r3, with zeros after the terminator.
fn copy_bytes(c: &mut PpuContext, memory: &impl GuestMemory) {
    let count = c.gpr[5] as u32;
    c.set_cr_field(7, sign_32(count.into()));
    if count == 0 {
        return;
    }
    for i in 0..count {
        if i != 0 {
            c.gpr[4] = c.gpr[4].wrapping_add(1);
        }
        let byte = memory.read_u8(at(c.gpr[4]));
        c.set_cr_field(7, byte.cmp(&0));
        if byte == 0 {
            c.gpr[5] = (count - i).into();
            for _ in i..count {
                memory.write_u8(at(c.gpr[3]), 0);
                c.gpr[3] = c.gpr[3].wrapping_add(1);
            }
            c.gpr[0] = 0;
            break;
        }
        if i == 0 {
            c.gpr[9] = count.into();
        }
        memory.write_u8(at(c.gpr[3]), byte);
        c.gpr[3] = c.gpr[3].wrapping_add(1);
        c.gpr[5] = c.gpr[5].wrapping_sub(1);
        c.gpr[0] = byte.into();
    }
    c.ctr = 0;
}

/// -1, 0 or 1 in a register.
fn verdict(order: Ordering) -> u64 {
    order as i64 as u64
}

/// `strcmp(r3, r4)`, guest `0x4D50D8`: r3 = -1, 0 or 1, by unsigned bytes.
///
/// Compares words if both strings are aligned to 8 or to 4 bytes, up to the
/// first two that differ, and bytes from there on.
pub fn strcmp(c: &mut PpuContext, memory: &impl GuestMemory) {
    let both = c.gpr[3] | c.gpr[4];
    c.gpr[11] = both;
    c.gpr[0] = both % 4;
    let ended = if both % 8 == 0 {
        same_words(c, memory)
    } else if both % 4 == 0 {
        same_words_32(c, memory)
    } else {
        false
    };
    c.gpr[3] = verdict(if ended { Ordering::Equal } else { compare_bytes(c, memory, None) });
}

/// Goes through the strings while their words are equal. Returns true if they
/// end in one, false if the words at r3 and r4 differ.
fn same_words(c: &mut PpuContext, memory: &impl GuestMemory) -> bool {
    let a = memory.read_u64(at(c.gpr[3]));
    let mut b = memory.read_u64(at(c.gpr[4]));
    c.set_cr_field(7, (b as i64).cmp(&(a as i64)));
    if a != b {
        return false;
    }
    [c.gpr[0], c.gpr[9], c.gpr[10], c.gpr[11]] = [(b & LOW_BITS) + LOW_BITS, b | LOW_BITS, zero_bytes(b), LOW_BITS];
    loop {
        c.set_cr0(sign(zero_bytes(b)));
        if zero_bytes(b) != 0 {
            return true;
        }
        c.gpr[4] = c.gpr[4].wrapping_add(8);
        c.gpr[3] = c.gpr[3].wrapping_add(8);
        b = memory.read_u64(at(c.gpr[4]));
        let a = memory.read_u64(at(c.gpr[3]));
        [c.gpr[8], c.gpr[11]] = [LOW_BITS, a];
        [c.gpr[0], c.gpr[9], c.gpr[10]] = [zero_bytes(b), (b & LOW_BITS) + LOW_BITS, b | LOW_BITS];
        c.set_cr_field(7, (b as i64).cmp(&(a as i64)));
        if a != b {
            c.set_cr0(sign(zero_bytes(b)));
            return false;
        }
    }
}

/// [`same_words`] with words of 4 bytes.
fn same_words_32(c: &mut PpuContext, memory: &impl GuestMemory) -> bool {
    let a = memory.read_u32(at(c.gpr[3]));
    let b = memory.read_u32(at(c.gpr[4]));
    c.set_cr_field(7, (b as i32).cmp(&(a as i32)));
    if a != b {
        return false;
    }
    let mut zeros = zero_bytes_32(b);
    [c.gpr[0], c.gpr[8], c.gpr[9], c.gpr[11]] = [LOW_BITS_32, LOW_BITS_32, zeros, u64::from(b) | LOW_BITS_32];
    c.set_cr_field(7, sign_32(zeros));
    while zeros as u32 == 0 {
        c.gpr[4] = c.gpr[4].wrapping_add(4);
        c.gpr[3] = c.gpr[3].wrapping_add(4);
        let b = memory.read_u32(at(c.gpr[4]));
        let a = memory.read_u32(at(c.gpr[3]));
        zeros = zero_bytes_32(b);
        [c.gpr[0], c.gpr[9]] = [zeros, (u64::from(b) & LOW_BITS_32) + LOW_BITS_32];
        [c.gpr[10], c.gpr[11]] = [a.into(), b.into()];
        c.set_cr_field(7, (b as i32).cmp(&(a as i32)));
        c.set_cr_field(6, sign_32(zeros));
        if a != b {
            return false;
        }
    }
    true
}

/// Compares the strings at r3 and r4 byte by byte, at most `limit` (not 0) of
/// them. A limit is counted down in CTR.
fn compare_bytes(c: &mut PpuContext, memory: &impl GuestMemory, limit: Option<u32>) -> Ordering {
    let mut first = true;
    loop {
        let a = memory.read_u8(at(c.gpr[3]));
        let b = memory.read_u8(at(c.gpr[4]));
        (c.gpr[0], c.gpr[9]) = (a.into(), b.into());
        c.set_cr_field(7, a.cmp(&b));
        if !first {
            c.set_cr_field(6, a.cmp(&0));
        }
        if a != b {
            return a.cmp(&b);
        }
        if let (true, Some(limit)) = (first, limit) {
            c.set_cr_field(7, a.cmp(&0));
            c.gpr[5] = limit.into();
            c.ctr = limit.into();
        }
        if a == 0 {
            return Ordering::Equal;
        }
        if limit.is_some() {
            c.ctr -= 1;
            if c.ctr == 0 {
                return Ordering::Equal;
            }
        } else if first {
            c.set_cr_field(7, Ordering::Greater);
        }
        first = false;
        c.gpr[3] = c.gpr[3].wrapping_add(1);
        c.gpr[4] = c.gpr[4].wrapping_add(1);
    }
}

/// `strncmp(r3, r4, r5)`, guest `0x4D547C`: r3 = -1, 0 or 1, by unsigned bytes.
///
/// From 8 bytes up it compares words where both strings are aligned. It reads
/// the word after the last whole one too, which may lie outside both.
pub fn strncmp(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (a, b, limit) = (c.gpr[3], c.gpr[4], c.gpr[5] as u32);
    c.set_cr_field(7, limit.cmp(&7));
    [c.gpr[11], c.gpr[10], c.gpr[7]] = [a, b, b];
    let mut ended = false;
    if limit > 7 {
        let both = a | b;
        c.gpr[8] = both;
        c.gpr[0] = both % 4;
        if both % 8 == 0 {
            ended = same_words_within(c, memory);
        } else if both % 4 == 0 {
            ended = same_words_within_32(c, memory);
        }
    }
    let order = if ended {
        Ordering::Equal
    } else {
        let left = c.gpr[5] as u32; // or how many bytes the different words have
        c.set_cr_field(7, sign_32(left.into()));
        if left == 0 { Ordering::Equal } else { compare_bytes(c, memory, Some(left)) }
    };
    c.gpr[3] = verdict(order);
}

/// Goes through the strings while their words are equal and r5 has a whole one
/// left. Returns true if they end in one; otherwise r5 is how many bytes at r3
/// and r4 remain to be compared.
fn same_words_within(c: &mut PpuContext, memory: &impl GuestMemory) -> bool {
    let limit = c.gpr[5] as u32;
    let a = memory.read_u64(at(c.gpr[3]));
    let b = memory.read_u64(at(c.gpr[4]));
    c.gpr[6] = (limit / 8).into();
    c.gpr[5] = 8;
    if a != b {
        return false;
    }
    [c.gpr[0], c.gpr[9], c.gpr[10], c.gpr[11]] = [(a & LOW_BITS) + LOW_BITS, a | LOW_BITS, zero_bytes(a), LOW_BITS];
    c.set_cr_field(7, Ordering::Equal);
    c.set_cr0(sign(zero_bytes(a)));
    if zero_bytes(a) != 0 {
        c.gpr[5] = (limit % 8).into();
        return true;
    }
    c.gpr[8] = LOW_BITS;
    c.ctr = c.gpr[6];
    loop {
        c.gpr[4] = c.gpr[4].wrapping_add(8);
        c.gpr[3] = c.gpr[3].wrapping_add(8);
        let b = memory.read_u64(at(c.gpr[4]));
        let a = memory.read_u64(at(c.gpr[3]));
        let zeros = zero_bytes(b);
        [c.gpr[0], c.gpr[9], c.gpr[10], c.gpr[11]] = [zeros, (b & LOW_BITS) + LOW_BITS, b | LOW_BITS, a];
        c.set_cr_field(7, (a as i64).cmp(&(b as i64)));
        c.set_cr0(sign(zeros));
        c.ctr -= 1;
        if c.ctr != 0 && a != b {
            return false;
        }
        if c.ctr == 0 || zeros != 0 {
            c.gpr[5] = (limit % 8).into();
            return c.ctr != 0;
        }
    }
}

/// [`same_words_within`] with words of 4 bytes.
fn same_words_within_32(c: &mut PpuContext, memory: &impl GuestMemory) -> bool {
    let limit = c.gpr[5] as u32;
    let a = memory.read_u32(at(c.gpr[3]));
    let b = memory.read_u32(at(c.gpr[4]));
    c.gpr[10] = (limit / 4).into();
    c.gpr[5] = 4;
    if a != b {
        return false;
    }
    let zeros = zero_bytes_32(a);
    c.ctr = c.gpr[10];
    [c.gpr[0], c.gpr[8], c.gpr[9], c.gpr[11]] = [LOW_BITS_32, LOW_BITS_32, zeros, u64::from(a) | LOW_BITS_32];
    c.set_cr_field(7, sign_32(zeros));
    if zeros as u32 != 0 {
        c.gpr[5] = (limit % 4).into();
        return true;
    }
    loop {
        c.gpr[4] = c.gpr[4].wrapping_add(4);
        c.gpr[3] = c.gpr[3].wrapping_add(4);
        let b = memory.read_u32(at(c.gpr[4]));
        let a = memory.read_u32(at(c.gpr[3]));
        let zeros = zero_bytes_32(b);
        [c.gpr[0], c.gpr[9], c.gpr[10], c.gpr[11]] = [b.into(), zeros, a.into(), u64::from(b) | LOW_BITS_32];
        c.set_cr_field(6, (a as i32).cmp(&(b as i32)));
        c.ctr -= 1;
        if c.ctr != 0 {
            c.set_cr_field(7, sign_32(zeros));
            if a != b {
                return false;
            }
        }
        if c.ctr == 0 || zeros as u32 != 0 {
            c.gpr[5] = (limit % 4).into();
            return c.ctr != 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::Ram;

    /// Read-only memory starting at address 0; reading past it fails the test.
    struct Bytes(Vec<u8>);
    impl GuestMemory for Bytes {
        fn read_u8(&self, a: u32) -> u8 { self.0[a as usize] }
        fn read_u16(&self, _: u32) -> u16 { unreachable!() }
        fn read_u32(&self, _: u32) -> u32 { unreachable!() }
        fn read_u64(&self, a: u32) -> u64 {
            assert_eq!(a % 8, 0, "word reads must be aligned");
            u64::from_be_bytes(self.0[a as usize..][..8].try_into().unwrap())
        }
        fn write_u8(&self, _: u32, _: u8) { unreachable!() }
        fn write_u16(&self, _: u32, _: u16) { unreachable!() }
        fn write_u32(&self, _: u32, _: u32) { unreachable!() }
        fn write_u64(&self, _: u32, _: u64) { unreachable!() }
    }

    #[test]
    fn every_alignment_and_length() {
        for start in 0..8u32 {
            for len in 0..300u32 {
                let end = (start + len) as usize;
                let mut bytes = vec![0xFF; (end + 1).next_multiple_of(8)];
                bytes[end] = 0;
                assert_eq!(strlen(&Bytes(bytes), start).len, len, "start {start}");
            }
        }
    }

    #[test]
    fn stops_at_the_first_of_several_terminators() {
        assert_eq!(strlen(&Bytes(b"ab\0cd\0\0\0".to_vec()), 0).len, 2);
        assert_eq!(strlen(&Bytes(b"xab\0cd\0\0".to_vec()), 1), Scan { len: 2, last_word: None });
    }

    #[test]
    fn zero_bytes_marks_exactly_the_zero_bytes() {
        // Neighbours that fool the shorter `(x - 0x01..) & !x & 0x80..` test.
        for byte in [0x00u8, 0x01, 0x7F, 0x80, 0x81, 0xFF] {
            for other in [0x00u8, 0x01, 0x7F, 0x80, 0xFF] {
                for i in 0..8 {
                    let mut b = [other; 8];
                    b[i] = byte;
                    let want = b.map(|b| if b == 0 { 0x80 } else { 0 });
                    assert_eq!(zero_bytes(u64::from_be_bytes(b)).to_be_bytes(), want);
                }
            }
        }
    }

    fn call(function: fn(&mut PpuContext, &Ram), memory: &Ram, arguments: [u64; 3]) -> PpuContext {
        let mut c = PpuContext::default();
        c.gpr[3..6].copy_from_slice(&arguments);
        function(&mut c, memory);
        c
    }

    /// 512 bytes of 0xAA with `a` at 64 + the first offset, `b` at 256 + the second.
    fn two(a: &[u8], b: &[u8], offsets: (usize, usize)) -> Vec<u8> {
        let mut bytes = vec![0xAA; 512];
        bytes[64 + offsets.0..][..a.len()].copy_from_slice(a);
        bytes[256 + offsets.1..][..b.len()].copy_from_slice(b);
        bytes
    }

    #[test]
    fn copies_end_where_they_should() {
        for offsets in 0..64 {
            let (from, to) = (offsets % 8, offsets / 8);
            for length in 0..40usize {
                let mut text: Vec<u8> = (1..=length as u8).collect();
                text.push(0);
                let start = [256 + to as u64, 64 + from as u64];
                let mut want = two(&text, &text, (from, to));
                let memory = Ram::new(two(&text, &[], (from, to)));
                let c = call(strcpy, &memory, [start[0], start[1], 0]);
                assert!(*memory.0.borrow() == want, "strcpy, {length} bytes, {from} to {to}");
                assert_eq!(c.gpr[3], start[0]);

                for limit in 0..48usize {
                    want = two(&text, &text[..limit.min(length)], (from, to));
                    want[256 + to + limit.min(length)..256 + to + limit].fill(0);
                    let memory = Ram::new(two(&text, &[], (from, to)));
                    let c = call(strncpy, &memory, [start[0], start[1], limit as u64]);
                    assert!(*memory.0.borrow() == want, "strncpy, {length} bytes, {from} to {to}, limit {limit}");
                    assert_eq!(c.gpr[3], start[0]);
                }
            }
        }
    }

    #[test]
    fn comparisons_find_the_first_difference() {
        for offsets in 0..64 {
            for length in 0..24usize {
                for different in 0..=length {
                    let mut a: Vec<u8> = (0..length).map(|i| 0x7C + i as u8 % 8).collect(); // either side of 0x80
                    a.push(0);
                    let mut b = a.clone();
                    if different < length {
                        b[different] ^= 0x84;
                    }
                    let start = [64 + offsets % 8, 256 + offsets / 8];
                    let memory = Ram::new(two(&a, &b, (offsets as usize % 8, offsets as usize / 8)));
                    let c = call(strcmp, &memory, [start[0], start[1], 0]);
                    assert_eq!(c.gpr[3] as i64, a.cmp(&b) as i64, "strcmp {a:?} {b:?}");
                    for limit in 0..32 {
                        let c = call(strncmp, &memory, [start[0], start[1], limit]);
                        let cut = |x: &[u8]| x[..x.len().min(limit as usize)].to_vec();
                        assert_eq!(c.gpr[3] as i64, cut(&a).cmp(&cut(&b)) as i64, "strncmp {a:?} {b:?} {limit}");
                    }
                }
            }
        }
    }

    #[test]
    fn wcslen_counts_units() {
        for length in 0..50u16 {
            let mut bytes = vec![0xAA; 64];
            for unit in 0..length {
                bytes.extend((0x100 + unit).to_be_bytes()); // some have a zero byte in them
            }
            bytes.extend([0, 0, 1, 1]);
            assert_eq!(call(wcslen, &Ram::new(bytes), [64, 0, 0]).gpr[3], length.into());
        }
    }
}
