//! Inflate, with the rules of zlib 1.2.3 for what is wrong with a stream and how
//! much comes out before that. Later versions refuse a dynamic block without an end
//! symbol; this one does not.
//!
//! The output is the window: a match copies from what was written before.

use crate::fault::{Fault, on};

/// Why no more output came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// There was room for more, and none left.
    Full,
    /// The input ended first.
    Starved,
    /// The stream came to its end. Its checksum is not compared: the job does the same
    /// whether that is right or not, as the original does.
    Finished,
    /// The stream is wrong here.
    Broken,
    /// The stream wants a dictionary.
    Dictionary,
}

/// The most bytes that one byte of input can become: a match of 258 in two bits.
const EXPANSION: usize = 1032;
/// The longest match.
const LONGEST: usize = 258;
/// What the fast loop may write past a match.
const SLACK: usize = 16;

/// More than `input` can ever become.
pub fn most_output(input: usize) -> usize {
    input * EXPANSION + LONGEST
}

/// Writes what `input` becomes into `out`. Returns how many bytes, and why there are
/// no more. The bytes behind those are undefined.
pub fn inflate(input: &[u8], out: &mut [u8]) -> (usize, End) {
    let mut decoder = Decoder { bits: Bits { input, at: 0, held: 0, count: 0 }, out, made: 0 };
    let end = decoder.stream();
    (decoder.made, end)
}

/// The input as bits, the lowest of each byte first.
#[derive(Clone, Copy)]
struct Bits<'a> {
    input: &'a [u8],
    at: usize,
    /// At least `count` bits. Those above are the next of the input, or 0.
    held: u64,
    count: u32,
}
impl Bits<'_> {
    /// At least 56 bits, as long as the input has them.
    #[inline(always)]
    fn fill(&mut self) {
        if let Some(next) = self.input.get(self.at..self.at + 8) {
            self.held |= u64::from_le_bytes(next.try_into().unwrap()) << self.count;
            self.at += (63 - self.count as usize) / 8;
            self.count |= 56;
        } else {
            while self.count < 56 && self.at < self.input.len() {
                self.held |= u64::from(self.input[self.at]) << self.count;
                self.at += 1;
                self.count += 8;
            }
        }
    }
    #[inline(always)]
    fn skip(&mut self, count: u32) {
        self.held >>= count;
        self.count -= count;
    }
    #[inline(always)]
    fn take(&mut self, count: u32) -> Result<u32, End> {
        if self.count < count {
            self.fill();
            if self.count < count {
                return Err(End::Starved);
            }
        }
        let value = self.held & ((1 << count) - 1);
        self.skip(count);
        Ok(value as u32)
    }
    fn skip_to_byte(&mut self) {
        self.skip(self.count & 7);
    }
    /// Gives whole bytes back to the input.
    fn unread(&mut self) {
        self.at -= self.count as usize / 8;
        (self.held, self.count) = (0, 0);
    }
}

/// What a code stands for: its length in bits 0 to 3, how many bits follow in 4 to 7,
/// the [`kind`] in 8 and 9, and a number in 16 to 31. 0 is no code, or a long one.
#[derive(Clone, Copy, Default)]
struct Entry(u32);
mod kind {
    /// A byte, or a length of a code.
    pub const LITERAL: u32 = 0;
    /// A length or a distance.
    pub const BASE: u32 = 1;
    pub const END: u32 = 2;
    pub const INVALID: u32 = 3;
}
impl Entry {
    const fn new(kind: u32, extra: u32, value: u32) -> Self {
        Self(value << 16 | kind << 8 | extra << 4)
    }
    #[inline(always)]
    fn length(self) -> u32 {
        self.0 & 15
    }
    #[inline(always)]
    fn extra(self) -> u32 {
        self.0 >> 4 & 15
    }
    #[inline(always)]
    fn kind(self) -> u32 {
        self.0 >> 8 & 3
    }
    #[inline(always)]
    fn value(self) -> u32 {
        self.0 >> 16
    }
}

const LENGTHS: [u16; 29] =
    [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LENGTH_BITS: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DISTANCES: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289,
    16385, 24577,
];
/// The order in which a stream has the lengths of the codes for lengths.
const ORDER: [u8; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Alphabet {
    CodeLengths,
    Literals,
    Distances,
}
impl Alphabet {
    fn entry(self, symbol: u32) -> Entry {
        let s = symbol as usize;
        match (self, symbol) {
            (Self::CodeLengths, _) | (Self::Literals, 0..256) => Entry::new(kind::LITERAL, 0, symbol),
            (Self::Literals, 256) => Entry::new(kind::END, 0, 0),
            (Self::Literals, 257..=285) => Entry::new(kind::BASE, LENGTH_BITS[s - 257].into(), LENGTHS[s - 257].into()),
            (Self::Distances, 0..30) => Entry::new(kind::BASE, (symbol / 2).saturating_sub(1), DISTANCES[s].into()),
            _ => Entry::new(kind::INVALID, 0, 0),
        }
    }
}

/// Bits that one look decides.
const FAST: u32 = 10;
/// A set of codes.
struct Codes {
    fast: [Entry; 1 << FAST],
    /// How many codes of each length, and what they stand for in order.
    count: [u16; 16],
    symbols: [Entry; 288],
    /// No code at all, or one of a single bit: any other bit is an error.
    lonely: bool,
    empty: bool,
}
impl Codes {
    fn new(lengths: &[u8], alphabet: Alphabet) -> Result<Self, End> {
        let mut count = [0u16; 16];
        lengths.iter().for_each(|&length| count[usize::from(length)] += 1);
        count[0] = 0;
        let longest = (1..16).rev().find(|&length| count[length] != 0).unwrap_or(0);
        let mut left = 1i32;
        for &count in &count[1..] {
            left = 2 * left - i32::from(count);
            if left < 0 {
                return Err(End::Broken);
            }
        }
        if longest > 0 && left > 0 && (alphabet == Alphabet::CodeLengths || longest != 1) && !on(Fault::IncompleteCodeAccepted) {
            return Err(End::Broken);
        }
        let mut next = [0u16; 17];
        for length in 1..16 {
            next[length + 1] = next[length] + count[length];
        }
        let mut symbols = [Entry::default(); 288];
        for (symbol, &length) in lengths.iter().enumerate().filter(|(_, length)| **length != 0) {
            let next = &mut next[usize::from(length)];
            symbols[usize::from(*next)] = alphabet.entry(symbol as u32);
            *next += 1;
        }
        let mut fast = [Entry::default(); 1 << FAST];
        let mut sorted = symbols.iter();
        let mut code = 0u32;
        for length in 1..=FAST {
            for symbol in sorted.by_ref().take(count[length as usize].into()) {
                let first = code.reverse_bits() >> (32 - length);
                for at in (first as usize..1 << FAST).step_by(1 << length) {
                    fast[at] = Entry(symbol.0 | length);
                }
                code += 1;
            }
            code <<= 1;
        }
        let empty = longest == 0;
        Ok(Self { fast, count, symbols, lonely: empty || longest == 1 && left > 0, empty })
    }
    #[inline(always)]
    fn peek(&self, held: u64) -> Entry {
        self.fast[held as usize & ((1 << FAST) - 1)]
    }
    #[inline(always)]
    fn take(&self, bits: &mut Bits) -> Result<Entry, End> {
        if bits.count < 15 {
            bits.fill();
        }
        let entry = self.peek(bits.held);
        if entry.length() == 0 || entry.length() > bits.count {
            return self.take_long(bits);
        }
        bits.skip(entry.length());
        Ok(entry)
    }
    /// Bit by bit.
    #[cold]
    fn take_long(&self, bits: &mut Bits) -> Result<Entry, End> {
        if self.lonely {
            return Err(if bits.count == 0 { End::Starved } else { End::Broken });
        }
        let (mut code, mut first, mut index) = (0, 0, 0);
        for length in 1..16u32 {
            if length > bits.count {
                return Err(End::Starved);
            }
            code |= (bits.held >> (length - 1) & 1) as i32;
            let count = i32::from(self.count[length as usize]);
            if code - count < first {
                bits.skip(length);
                return Ok(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(End::Broken)
    }
}

struct Decoder<'a, 'b> {
    bits: Bits<'a>,
    out: &'b mut [u8],
    made: usize,
}
impl Decoder<'_, '_> {
    fn stream(&mut self) -> End {
        match self.blocks() {
            Ok(()) => End::Finished,
            Err(end) => end,
        }
    }
    fn blocks(&mut self) -> Result<(), End> {
        let header = self.bits.take(16)?;
        let (method, flags) = (header & 255, header >> 8);
        if ((method << 8 | flags) % 31 != 0 || method & 15 != 8 || method >> 4 > 7) && !on(Fault::BadHeaderAccepted) {
            return Err(End::Broken);
        }
        if flags & 0x20 != 0 && !on(Fault::DictionaryIgnored) {
            self.bits.take(32)?;
            return Err(End::Dictionary);
        }
        loop {
            let last = self.bits.take(1)? == 1;
            match self.bits.take(2)? {
                0 => self.stored()?,
                1 => {
                    let mut lengths = [8; 288];
                    lengths[144..256].fill(9);
                    lengths[256..280].fill(7);
                    self.coded(&Codes::new(&lengths, Alphabet::Literals)?, &Codes::new(&[5; 32], Alphabet::Distances)?)?;
                }
                2 => {
                    let (literals, distances) = self.code_lengths()?;
                    self.coded(&literals, &distances)?;
                }
                _ => return Err(End::Broken),
            }
            if last {
                self.bits.skip_to_byte();
                self.bits.take(32)?; // the checksum
                return Ok(());
            }
        }
    }

    fn stored(&mut self) -> Result<(), End> {
        self.bits.skip_to_byte();
        let sizes = self.bits.take(32)?;
        if sizes & 0xFFFF != !sizes >> 16 && !on(Fault::StoredSizeUnchecked) {
            return Err(End::Broken);
        }
        self.bits.unread();
        let size = sizes as usize & 0xFFFF;
        let input = &self.bits.input[self.bits.at..];
        let copied = size.min(input.len()).min(self.out.len() - self.made);
        self.out[self.made..][..copied].copy_from_slice(&input[..copied]);
        self.bits.at += copied;
        self.made += copied;
        match size {
            _ if copied == size => Ok(()),
            _ if copied == input.len() => Err(End::Starved),
            _ => Err(End::Full),
        }
    }

    /// The codes at the start of a dynamic block.
    fn code_lengths(&mut self) -> Result<(Codes, Codes), End> {
        let bits = &mut self.bits;
        let counts = bits.take(14)?;
        let [literals, distances, given] = [(counts & 31) + 257, (counts >> 5 & 31) + 1, (counts >> 10) + 4].map(|n| n as usize);
        if literals > 286 || distances > 30 {
            return Err(End::Broken);
        }
        let mut lengths = [0; 320];
        for &symbol in &ORDER[..given] {
            lengths[usize::from(symbol)] = bits.take(3)? as u8;
        }
        let codes = Codes::new(&lengths[..19], Alphabet::CodeLengths)?;
        lengths = [0; 320];
        let mut at = 0;
        while at < literals + distances {
            // Without any code every bit is the length 0.
            let symbol = if codes.empty {
                bits.take(1)?;
                0
            } else {
                codes.take(bits)?.value()
            };
            let (length, times) = match symbol {
                0..16 => (symbol as u8, 1),
                16 => {
                    let times = 3 + bits.take(2)?;
                    if at == 0 {
                        return Err(End::Broken);
                    }
                    (lengths[at - 1], times)
                }
                17 => (0, 3 + bits.take(3)?),
                _ => (0, 11 + bits.take(7)?),
            };
            let end = at + times as usize;
            if end > literals + distances {
                return Err(End::Broken);
            }
            lengths[at..end].fill(length);
            at = end;
        }
        let (literals, distances) = lengths[..at].split_at(literals);
        Ok((Codes::new(literals, Alphabet::Literals)?, Codes::new(distances, Alphabet::Distances)?))
    }

    /// The bytes and matches of a block.
    fn coded(&mut self, literals: &Codes, distances: &Codes) -> Result<(), End> {
        loop {
            self.fast(literals, distances);
            // One symbol with every check.
            let symbol = literals.take(&mut self.bits)?;
            match symbol.kind() {
                kind::LITERAL => {
                    *self.out.get_mut(self.made).ok_or(End::Full)? = symbol.value() as u8;
                    self.made += 1;
                    continue;
                }
                kind::BASE => {}
                kind::END => return Ok(()),
                _ => return Err(End::Broken),
            }
            let length = (symbol.value() + self.bits.take(symbol.extra())?) as usize;
            let symbol = distances.take(&mut self.bits)?;
            if symbol.kind() != kind::BASE {
                return Err(End::Broken);
            }
            let distance = (symbol.value() + self.bits.take(symbol.extra())?) as usize;
            if distance > self.made {
                if !on(Fault::FarDistanceAccepted) {
                    return Err(End::Broken);
                }
                continue;
            }
            let fits = length.min(self.out.len() - self.made);
            for at in self.made..self.made + fits {
                self.out[at] = self.out[at - distance];
            }
            self.made += fits;
            if fits < length {
                return Err(End::Full);
            }
        }
    }

    /// Most of a block: as long as there is input for a whole match and room for the
    /// longest. Stops in front of everything that needs a closer look.
    #[inline(always)]
    fn fast(&mut self, literals: &Codes, distances: &Codes) {
        let (mut bits, mut made) = (self.bits, self.made);
        let out = &mut *self.out;
        while bits.at + 16 <= bits.input.len() && made + LONGEST + SLACK + 2 <= out.len() {
            bits.fill();
            let mut symbol = literals.peek(bits.held);
            // Up to three bytes, 30 bits.
            for _ in 0..2 {
                if symbol.length() != 0 && symbol.kind() == kind::LITERAL {
                    out[made] = symbol.value() as u8;
                    made += 1;
                    bits.skip(symbol.length());
                    symbol = literals.peek(bits.held);
                }
            }
            if symbol.length() == 0 {
                break;
            }
            if symbol.kind() == kind::LITERAL {
                out[made] = symbol.value() as u8;
                made += 1;
                bits.skip(symbol.length());
                continue;
            }
            // The match is only taken if all of it is right.
            let mut after = bits;
            after.skip(symbol.length());
            let length = (symbol.value() + (after.held as u32 & ((1 << symbol.extra()) - 1))) as usize;
            after.skip(symbol.extra());
            after.fill();
            let far = distances.peek(after.held);
            if symbol.kind() != kind::BASE || far.length() == 0 || far.kind() != kind::BASE {
                break;
            }
            after.skip(far.length());
            let distance = (far.value() + (after.held as u32 & ((1 << far.extra()) - 1))) as usize;
            after.skip(far.extra());
            if distance > made {
                break;
            }
            bits = after;
            copy(out, made, distance, length);
            made += length;
        }
        (self.bits, self.made) = (bits, made);
    }
}

/// Repeats `length` bytes from `distance` before `made`. There is room for
/// [`SLACK`] more.
#[inline(always)]
fn copy(out: &mut [u8], made: usize, distance: usize, length: usize) {
    let window = &mut out[made - distance..made + length + SLACK];
    if distance >= SLACK {
        let mut at = 0;
        while at < length {
            let piece: [u8; SLACK] = window[at..at + SLACK].try_into().unwrap();
            window[at + distance..at + distance + SLACK].copy_from_slice(&piece);
            at += SLACK;
        }
    } else if distance == 1 {
        let byte = window[0];
        window[1..=length].fill(byte);
    } else {
        for at in 0..length {
            window[at + distance] = window[at];
        }
    }
}
