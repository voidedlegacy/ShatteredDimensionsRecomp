//! Job 106D6DD68BC02B5F: inflates one block of a package.
//!
//! Descriptor: the input in up to 32 KB of input list, +0x44 its size, +0x4C the
//! address of the output, +0x54 how many bytes are wanted.
//!
//! **A block of a package is the start of a longer stream.** It never comes to its
//! end; the job is done when there are enough bytes. The job tells nobody if there
//! were too few: what there was is in memory, and nothing else is written.

use crate::fault::{Fault, on};
use crate::guest::Guest;
use crate::host::Descriptor;
use crate::inflate::{End, inflate, most_output};
use crate::local_store::LocalStore;
use crate::transfer::{Entry, Error, Transfer, Transfers, command, fits};

/// Scratch before the output buffer: the state of zlib and its window.
const STATE: u32 = 0xA530;
/// The largest transfer.
const MOST: u32 = 0x4000;
/// A buffer up to this size is kept for the next job.
const KEPT: usize = 0x10_0000;

thread_local! {
    static BUFFER: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(vec![]) };
}

/// Inflates `input` to at most `size` bytes, and gives them to `f`.
fn inflated<R>(input: &[u8], size: usize, f: impl FnOnce(&[u8], End) -> R) -> R {
    // Never full because of that: it is more than there can be.
    let size = size.min(most_output(input.len()));
    BUFFER.with_borrow_mut(|buffer| {
        if buffer.len() < size {
            // Not `resize`: that would copy what nobody needs, and write zeros that the
            // system has for nothing.
            *buffer = vec![0; size];
        }
        let (made, end) = inflate(input, &mut buffer[..size]);
        let result = f(&buffer[..made], end);
        if buffer.len() > KEPT {
            *buffer = vec![];
        }
        result
    })
}

/// What the original sends, one after the other: where in the output, and how many
/// bytes. Then its result. `None` if it stops the SPU, on a piece that does not start
/// at a multiple of 16.
fn pieces(made: u32, end: End, chunk: u32, wanted: u32, has_input: bool, misaligned: u32) -> Option<(Vec<(u32, u32)>, u32)> {
    let mut pieces = vec![];
    let mut done = 0;
    loop {
        let size = (made - done).min(chunk);
        if (misaligned ^ done) % 16 != 0 {
            return None;
        }
        // Behind the wanted bytes is only what the buffer had room for.
        let cut = if on(Fault::NotCutAtWanted) { size } else { size.min(wanted - done) };
        let first = pieces.is_empty();
        pieces.push((done, cut));
        done += size;
        let last = done == made && end != End::Full;
        // zlib only says that the input is at its end if it could do nothing at all.
        let fine = !last || end == End::Starved && (size > 0 || first && has_input);
        if done >= wanted || !fine {
            return Some((pieces, fine.into()));
        }
    }
}

/// Runs the job that is set up in `ls`. Returns 1 if there were enough bytes, like
/// the original in r3, else 0.
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T) -> Result<u32, Error> {
    let Entry { context, descriptor, .. } = entry;
    let [available, address, wanted] = [0x44, 0x4C, 0x54].map(|at| ls.word(descriptor + at));
    let (input, tag) = (ls.word(context), ls.word(context + 0x24) & 31);
    let chunk = chunk(ls.half(descriptor + 0x1E))?;
    let buffer = ls.word(context + 0x20) + STATE;
    fits(buffer, chunk)?;
    fits(input, available)?;
    if available > ls.word(descriptor + 0x14) {
        return Err(Error::MissingInput);
    }
    if wanted == 0 {
        return Ok(1);
    }
    // All of it before the first transfer. What is behind the wanted bytes only
    // decides the result, but there the original goes on to the end of its buffer.
    let input = ls.0[input as usize..][..available as usize].to_vec();
    let room = u64::from(wanted.div_ceil(chunk)) * u64::from(chunk);
    inflated(&input, room as usize, |out, end| {
        let plan = pieces(out.len() as u32, end, chunk, wanted, available != 0, address ^ buffer);
        let (pieces, result) = plan.ok_or(Error::Halts)?;
        for (from, size) in pieces {
            let piece = &out[from as usize..][..size as usize];
            ls.0[buffer as usize..][..piece.len()].copy_from_slice(piece);
            put(ls, t, buffer, address.wrapping_add(from), size, tag)?;
            if !on(Fault::PieceNotAwaited) {
                t.wait(1 << tag);
            }
        }
        Ok(result)
    })
}

/// Bytes of the original's output buffer. It takes the size of its scratch buffer for
/// half of what it is.
fn chunk(scratch: u16) -> Result<u32, Error> {
    let scratch = if on(Fault::WholeScratchUsed) { 16 } else { 8 } * u32::from(scratch);
    scratch.checked_sub(STATE).filter(|&chunk| chunk != 0).ok_or(Error::OutputTooSmall)
}

/// Sends `size` bytes the way the original's library does: single small powers of two
/// up to a multiple of 16, then whole quads, then the rest the same way.
fn put<T: Transfers>(ls: &mut LocalStore, t: &mut T, mut local: u32, mut address: u32, mut size: u32, tag: u32) -> Result<(), Error> {
    while size > 0 {
        let start = 1 << local.trailing_zeros().min(4);
        let end = 1 << size.ilog2().min(4);
        let piece = if start.min(end) < 16 { start.min(end) } else { (size & !15).min(MOST) };
        t.transfer(ls, Transfer { command: command::PUT, local, address, size: piece, tag })?;
        (local, address, size) = (local + piece, address.wrapping_add(piece), size - piece);
    }
    Ok(())
}

/// The same without a local store: from guest memory to guest memory.
pub fn run_directly(descriptor: &Descriptor, guest: &Guest) -> Result<(), Error> {
    let [available, address, wanted] = [0x44, 0x4C, 0x54].map(|at| descriptor.word(at));
    let chunk = chunk((descriptor.word(0x1C) & 0xFFFF) as u16)?;
    let inputs = (descriptor.word(0x08) & 0xFFFF) / 8;
    if inputs > 2 {
        return Err(Error::BadDescriptor); // the other words begin there
    }
    let mut input = vec![];
    for i in 0..inputs {
        let (size, address) = (descriptor.word(0x30 + 8 * i) & 0x7FFF, descriptor.word(0x34 + 8 * i));
        if size == 0 || address == 0 {
            return Err(Error::MissingInput);
        }
        if address % 16 != 0 {
            return Err(Error::BadDescriptor);
        }
        let at = input.len();
        input.resize(at + (size as usize).next_multiple_of(16), 0);
        guest.read(address, &mut input[at..][..size as usize]).ok_or(Error::BadDescriptor)?;
    }
    let input = input.get(..available as usize).ok_or(Error::MissingInput)?;
    if wanted == 0 {
        return Ok(());
    }
    inflated(input, wanted as usize, |out, end| {
        // With enough bytes, the pieces do not depend on what would come next.
        pieces(out.len() as u32, end, chunk, wanted, available != 0, address).ok_or(Error::Halts)?;
        guest.write(address, out).ok_or(Error::BadDescriptor)
    })
}
