//! RSX fragment programs: puts constants into the microcode, and folds what the
//! constants decide.
//!
//! An instruction has 16 bytes. If one of its operands is a constant, the 16
//! bytes after it are that constant. The RSX wants the halfwords of every word
//! swapped, so a word here is as the original sees it: low half first.
//!
//! A program can move a constant into a condition code and branch on it. [`fold`]
//! follows that: it leaves out the branch, and the side that is not taken.
//! Everything behind moves forward, so the targets of the branches that stay
//! change as well.

use crate::fault::{Fault, on};
use crate::local_store::LocalStore;
use crate::transfer::Error;

/// Four words.
type Words = [u32; 4];

/// Stores a constant into the microcode at `at`: with its halfwords swapped.
pub fn put_constant(ls: &mut LocalStore, value: u32, at: u32) {
    let words = ls.words4(value & !15);
    let swapped = words.map(|word| if on(Fault::ConstantNotSwapped) { word } else { word.rotate_left(16) });
    set_words(ls, at, swapped);
}

fn set_words(ls: &mut LocalStore, at: u32, words: Words) {
    let mut quad = [0; 16];
    for (bytes, word) in quad.chunks_exact_mut(4).zip(words) {
        bytes.copy_from_slice(&word.to_be_bytes());
    }
    ls.set_quad(at, quad);
}

// Words 1 to 3 hold an operand each, whose kind is in these bits: 0 is a
// register, 1 an input, 2 a constant.
const OPERAND_KIND: u32 = 0x3_0000;
const CONSTANT: u32 = 0x2_0000;
/// In word 0.
const LAST: u32 = 0x1_0000;
const SETS_CONDITION: u32 = 0x100_0000;
/// In word 1: which condition register is set, and which is tested.
const SETS_SECOND: u32 = 0x8000;
const TESTS_SECOND: u32 = 0x4000;
/// In word 2: the opcode is one of the flow instructions.
const FLOW: u32 = 0x8000;
/// The count of a branch target in words 2 and 3.
const TARGET: u32 = 0xFFFC_0007;

/// Opcodes, with [`FLOW`] as bit 6.
const MOV: u32 = 0x01;
const FENCE: u32 = 0x3E;
const IF: u32 = 0x42;
/// What stands for an instruction that is left out. It does nothing.
const NOTHING: Words = [0x1E7E_7E00, 0xC800_1C9D, 0xC800_0001, 0xC800_0001];

/// What folding does with an instruction.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    /// May set a condition code.
    Plain,
    /// Never sets one that counts.
    Other,
    /// Jumps over a block whatever the condition: a loop, or a call.
    Block,
    /// Cannot be handled. The program stays as it is.
    Unsupported,
}

/// The original has these in a table, which the opcodes from 0x50 on run past. The
/// table behind it decides then. No program has them.
fn class(opcode: u32) -> Class {
    let entry = match opcode {
        0x00 | 0x30 | 0x32 | 0x3D..=0x40 | 0x45 => 3,
        0x12 => 1,
        0x41 => 5,
        0x42 => 2,
        0x43 | 0x44 => 4,
        0x60..=0x63 => opcode - 0x5C,
        0x70..=0x73 => opcode - 0x68,
        0x50.. => opcode & 3,
        _ => 0,
    };
    match entry {
        0 => Class::Plain,
        4 => Class::Block,
        5 => Class::Unsupported,
        _ => Class::Other,
    }
}

/// What is known of a condition code.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Known {
    Nothing,
    NotZero,
    Zero,
}

/// Which side of an IF runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Else,
    Then,
    Either,
}

/// A test is a sum of 1 for less, 2 for equal and 4 for greater than zero. The
/// original does not look at the sign of a constant: any that is not zero passes
/// for less as well as for greater.
fn side(known: Known, test: u32) -> Side {
    let then = match known {
        Known::NotZero => 0b1111_1010,
        Known::Zero => 0b1100_1100,
        Known::Nothing => match test {
            0 => 0,
            7 => !0,
            _ => return Side::Either,
        },
    };
    if then >> test & 1 != 0 { Side::Then } else { Side::Else }
}

/// Something to do when the program reaches an instruction.
#[derive(Clone, Copy, Default)]
struct Pending {
    /// The number of that instruction.
    at: u32,
    action: Action,
}
#[derive(Clone, Copy, Default)]
enum Action {
    #[default]
    None,
    /// The branch at this offset gets the count so far as its first target.
    First(u32),
    /// The same for its second.
    Second(u32),
    /// The rest up to this instruction is left out.
    Skip(u32),
}

/// The original has room for this many bytes, 16 for each entry.
const MOST_PENDING: u32 = 1535;

/// Left as it is, though its first part may already be rewritten.
struct Unfoldable;

/// Folds the program at `at` in place. Returns its new size.
///
/// `Err` if the original would run past the end of the program.
pub fn fold(ls: &mut LocalStore, at: u32, size: u32) -> Result<u32, Error> {
    if at % 16 != 0 || on(Fault::NoFolding) {
        return Ok(size);
    }
    match fold_aligned(ls, at, size)? {
        Ok(folded) => Ok(folded),
        Err(Unfoldable) => Ok(size),
    }
}

fn fold_aligned(ls: &mut LocalStore, at: u32, size: u32) -> Result<Result<u32, Unfoldable>, Error> {
    let count = size >> 4;
    if count == 0 {
        return Err(Error::BadMesh);
    }
    let load = |ls: &LocalStore, i: u32| ls.words4(at.wrapping_add(16 * i));

    let (mut current, mut next) = (load(ls, 0), load(ls, 1));
    set_words(ls, at, [0; 4]);
    // The instruction to read next, and the offsets to write to: now, and after.
    let (mut read, mut write, mut write_next) = (1, 0, 16);
    let mut written = 0u32;
    let mut last = count == 1;
    let mut conditions = [[Known::Nothing; 4]; 2];
    let mut pending = [Pending::default(); MOST_PENDING as usize / 16 + 4];
    let mut top = 0;
    let mut replaced = false;
    // Every round reads one instruction, and none twice: branches go forward.
    for _ in 0..=count {
        let mut emit = current;
        let has_constant = (1..4).any(|i| current[i] & OPERAND_KIND == CONSTANT);
        let opcode = current[0] >> 8 & 0x3F | if current[2] & FLOW != 0 { 0x40 } else { 0 };
        let class = class(opcode);

        if current[0] & SETS_CONDITION != 0 && class == Class::Plain && !on(Fault::ConditionKept) {
            let mask = current[0] >> 25 & 15;
            let second = current[1] & SETS_SECOND != 0;
            let swizzle = current[1] >> 25 & 0x7F | (current[1] & 1) << 7;
            for lane in (0..4).filter(|lane| mask == 1 << lane) {
                // Of the second register the original only keeps the first lane.
                if second && lane != 0 {
                    continue;
                }
                conditions[usize::from(second)][lane] = if !has_constant || opcode != MOV {
                    Known::Nothing
                } else if next[(swizzle >> (2 * lane) & 3) as usize] == 0 {
                    Known::Zero
                } else {
                    Known::NotZero
                };
            }
        }
        let second = current[1] & TESTS_SECOND != 0;
        let known = conditions[usize::from(second)][(current[1] >> 5 & 3) as usize];

        if opcode == FENCE && replaced && !on(Fault::FenceKept) {
            // The fence belongs to the branch that was left out.
            write = write_next - 32;
            write_next -= 16;
            written -= 1;
        }
        replaced = false;
        last |= current[0] & LAST != 0;

        let mut bad = class == Class::Unsupported;
        if class == Class::Block || opcode == IF {
            let [otherwise, end] = [2, 3].map(|i| current[i].rotate_left(16) >> 2 & 0x1_FFFF);
            bad |= 16 * top > MOST_PENDING;
            if bad {
                return Ok(Err(Unfoldable));
            }
            let mut push = |at, action| {
                top += 1;
                pending[top as usize] = Pending { at, action };
            };
            let side = if class == Class::Block { Side::Either } else { side(known, current[1] >> 2 & 7) };
            match side {
                Side::Else => read = otherwise,
                Side::Then => push(otherwise, Action::Skip(end)),
                Side::Either => {
                    push(end, Action::Second(write));
                    if class != Class::Block {
                        push(otherwise, Action::First(write));
                    }
                }
            }
            if side != Side::Either {
                emit = NOTHING;
                replaced = true;
            }
        } else if bad {
            return Ok(Err(Unfoldable));
        }

        // Once for the instruction, and once more for the constant after it.
        let mut constant_follows = has_constant;
        loop {
            if last && !constant_follows {
                set_words(ls, at.wrapping_add(write), emit);
                return Ok(Ok(write_next));
            }
            written += 1;
            while pending[top as usize].at == read && top > 0 {
                let entry = pending[top as usize];
                top -= 1;
                let (word, branch) = match entry.action {
                    Action::First(branch) => (2, branch),
                    Action::Second(branch) => (3, branch),
                    Action::Skip(end) => {
                        read = end;
                        continue;
                    }
                    Action::None => continue,
                };
                let mut words = ls.words4(at.wrapping_add(branch));
                let count = if on(Fault::TargetOffByOne) { written - 1 } else { written };
                words[word] = words[word] & !TARGET | (count << 2).rotate_left(16) & TARGET;
                set_words(ls, at.wrapping_add(branch), words);
            }
            if read >= count {
                return Err(Error::BadMesh);
            }
            (current, next) = (load(ls, read), load(ls, read + 1));
            set_words(ls, at.wrapping_add(write), emit);
            read += 1;
            write = write_next;
            write_next += 16;
            last = read == count;
            emit = current;
            if !constant_follows {
                break;
            }
            constant_follows = false;
        }
    }
    Err(Error::BadMesh)
}
