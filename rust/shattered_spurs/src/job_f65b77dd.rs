//! Job F65B77DD2E07DE88: one fragment program with its constants, and the RSX
//! commands that select it.
//!
//! Inputs: the parameters, the microcode, a table of 64 bytes for each constant
//! with its count of uses and their offsets, and the constants. The job writes
//! every constant to where the microcode uses it, folds the branches that are
//! decided by them, and puts the result into the ring of its SPU number. There are
//! two holes: one selects the program, the other releases the ring.

use crate::fault::{Fault, on};
use crate::fragment_program::{fold, put_constant};
use crate::local_store::{LocalStore, SIZE, a16};
use crate::ring::{Hole, Output, Ring, Room};
use crate::rsx_words::{RELEASE_LEN, Words};
use crate::transfer::{Entry, Error, Transfer, Transfers, command, fits, inputs};

/// Where the job image keeps its copy of the ring line.
const RING_LINE: u32 = 0x2580;
/// Bytes in a ring.
const RING: u32 = 0x30_0000;
/// Ring space behind the program, before rounding up to 64.
const BEHIND: u32 = 400;
/// The part of the stack that the original uses.
const FRAME: u32 = 0xA00;
/// Bytes of the table for each constant.
const USES: u32 = 64;

/// The first input.
struct Parameters {
    constants: u32,
    size: u32,
    select: Hole,
    release: Hole,
    ring_table: u32,
}

/// Runs the job that is set up in `ls`. Returns the size of the folded program.
///
/// With `overflow_like_original` it goes on when the output buffer is too small,
/// and empties it to address 0. For tests.
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T, overflow_like_original: bool) -> Result<u32, Error> {
    let Entry { context, descriptor, stack } = entry;
    let tag = ls.word(context + 0x24) & 31;
    let mut output = Output::new(ls.word(descriptor + 0x18), ls.word(context + 0x1C));

    let (inputs, count) = inputs::<4>(ls, entry)?;
    if count < 4 {
        return Err(Error::MissingInput);
    }
    let [(at, parameter_size), (program, program_size), (uses, uses_size), (values, values_size)] = inputs;
    let [constants, size, select, select_size, release, release_size, ring_table] =
        [0, 4, 8, 0xC, 0x10, 0x14, 0x18].map(|k| ls.word(at + k));
    let p = Parameters {
        constants,
        size,
        select: Hole { address: select, size: select_size },
        release: Hole { address: release, size: release_size },
        ring_table,
    };
    let enough = u64::from(p.constants) * 16 <= values_size.into() && u64::from(p.constants) * u64::from(USES) <= uses_size.into();
    if parameter_size < 0x1C || !enough || p.size > program_size || p.size < 16 || program % 16 != 0 || values % 16 != 0 {
        return Err(Error::BadMesh);
    }
    for hole in [p.select, p.release] {
        if hole.size < 4 * RELEASE_LEN {
            return Err(Error::HoleTooSmall);
        }
        if hole.address % 16 != 0 {
            return Err(Error::BadMesh);
        }
        if hole.size as usize > SIZE {
            return Err(Error::OutputTooSmall);
        }
    }
    let needed = 16 + Output::hole_size(p.select.size) + Output::hole_size(p.release.size);
    if needed > output.size.into() && !overflow_like_original {
        return Err(Error::OutputTooSmall);
    }
    fits(output.base, output.size)?;
    fits(stack, 0)?;
    if stack < FRAME {
        return Err(Error::LocalStoreFull);
    }

    patch(ls, &p, program..program + program_size, uses..uses + uses_size, values)?;
    let folded = fold(ls, program, p.size)?;

    // From here on others see it. The room is for the program as it was.
    let room = p.size.wrapping_add(BEHIND + 63) & !63;
    let ring = Ring { table: p.ring_table, size: RING, line: RING_LINE, poll: (stack - 593) & !127, tag };
    let room = ring.reserve(ls, t, room.next_multiple_of(128))?;
    let size = if on(Fault::PutsWholeProgram) { p.size } else { folded };
    t.transfer(ls, Transfer { command: command::PUT, local: program, address: room.address, size, tag })?;
    let local = output.take(ls, t, 4)?;
    room.read_back(ls, t, local, tag)?;

    let start = output.take_hole(ls, t, p.select)?;
    let mut words = Words::new(ls, start);
    words.fragment_program(room.offset);
    words.fill(p.select.end(start));
    if on(Fault::ReleasedBeforeSelected) {
        put_release(ls, t, &mut output, p.release, &room, tag)?;
        p.select.publish(ls, t, start, tag)?;
        return Ok(folded);
    }
    p.select.publish(ls, t, start, tag)?;
    put_release(ls, t, &mut output, p.release, &room, tag)?;
    Ok(folded)
}

/// The second hole.
fn put_release<T: Transfers>(
    ls: &mut LocalStore, t: &mut T, output: &mut Output, hole: Hole, room: &Room, tag: u32,
) -> Result<(), Error> {
    let start = output.take_hole(ls, t, hole)?;
    let mut words = Words::new(ls, start);
    room.release(&mut words);
    words.fill(hole.end(start));
    hole.publish(ls, t, start, tag)
}

/// Writes the constants into the microcode.
fn patch(
    ls: &mut LocalStore, p: &Parameters, program: std::ops::Range<u32>, table: std::ops::Range<u32>, values: u32,
) -> Result<(), Error> {
    for i in 0..p.constants {
        let entry = table.start + USES * i;
        let uses = ls.word(entry);
        if u64::from(entry) + 4 + 2 * u64::from(uses) > table.end.into() {
            return Err(Error::BadMesh);
        }
        let uses = if on(Fault::ConstantOneUse) { uses.min(1) } else { uses };
        for k in 0..uses {
            let at = program.start + u32::from(ls.half(entry + 4 + 2 * k));
            if at & !15 >= a16(program.end) {
                return Err(Error::BadMesh);
            }
            put_constant(ls, values + 16 * i, at);
        }
    }
    Ok(())
}
