//! Job 491C48D07270C793: copies memory, one piece after the other.
//!
//! Descriptor: +0x34 from, +0x3C to, +0x44 bytes. If both addresses lie at the same
//! place within 16 bytes, a piece has 32 KB and goes through one buffer; else it
//! has 16 KB and is moved from one buffer to a second.
//!
//! The ranges may overlap: what a piece writes, the next one reads.

use crate::fault::{Fault, on};
use crate::guest::Guest;
use crate::host::Descriptor;
use crate::local_store::LocalStore;
use crate::transfer::{Entry, Error, Transfer, Transfers, command};

const DIRECT_PIECE: u32 = 0x8000;
const SHIFTED_PIECE: u32 = 0x4000;
/// From the first buffer to the second.
const SECOND_BUFFER: u32 = 0x4010;
/// The stack that the original uses.
const FRAME: u32 = 0x200;

/// What to copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Copy {
    from: u32,
    to: u32,
    size: u32,
}

impl Copy {
    /// Whether one buffer is enough.
    fn is_direct(&self) -> bool {
        (self.from ^ self.to) & 15 == 0
    }
    /// The pieces, in order.
    fn pieces(self) -> impl Iterator<Item = Copy> {
        let most = if self.is_direct() { DIRECT_PIECE } else { SHIFTED_PIECE };
        let most = if on(Fault::CopyInOnePiece) { self.size.max(1) } else { most };
        let mut rest = self;
        std::iter::from_fn(move || {
            let piece = Copy { size: rest.size.min(most), ..rest };
            rest.from = rest.from.wrapping_add(piece.size);
            rest.to = rest.to.wrapping_add(piece.size);
            rest.size -= piece.size;
            (piece.size != 0).then_some(piece)
        })
    }
}

/// Runs the job that is set up in `ls`, with the transfers of the original.
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T) -> Result<(), Error> {
    let Entry { context, descriptor, stack } = entry;
    let [from, to, size] = [0x34, 0x3C, 0x44].map(|at| ls.word(descriptor + at));
    let (scratch, tag) = (ls.word(context + 0x20), ls.word(context + 0x24));
    let copy = Copy { from, to, size };
    if size == 0 {
        return Ok(());
    }
    if tag > 31 || scratch % 16 != 0 {
        return Err(Error::Halts);
    }
    let (first, second, end) = if copy.is_direct() {
        let buffer = scratch + (to & 15);
        (buffer, buffer, buffer + size.min(DIRECT_PIECE))
    } else {
        let second = scratch + SECOND_BUFFER + (to & 15);
        (scratch + (from & 15), second, second + size.min(SHIFTED_PIECE))
    };
    if stack < FRAME || end > stack - FRAME {
        return Err(Error::LocalStoreFull);
    }

    for piece in copy.pieces() {
        let size = piece.size;
        transfer(ls, t, Transfer { command: command::GET, local: first, address: piece.from, size, tag })?;
        let command = if copy.is_direct() {
            // No wait: the barrier keeps the PUT behind the GET.
            if on(Fault::CopyWithoutBarrier) { command::PUT } else { command::PUTB }
        } else {
            t.wait(1 << tag);
            let size = if on(Fault::CopyWholeQuads) { size & !15 } else { size };
            ls.copy(first, second, size).ok_or(Error::LocalStoreFull)?;
            command::PUT
        };
        transfer(ls, t, Transfer { command, local: second, address: piece.to, size, tag })?;
        t.wait(1 << tag);
    }
    Ok(())
}

/// One transfer in commands that an MFC takes: 1, 2, 4 or 8 bytes up to a multiple
/// of 16, then multiples of 16 up to 16 KB, then the rest in 8, 4, 2 and 1.
fn transfer<T: Transfers>(ls: &mut LocalStore, t: &mut T, whole: Transfer) -> Result<(), Error> {
    let Transfer { mut local, mut address, size: mut left, .. } = whole;
    while left != 0 {
        let unaligned = [1, 2, 4, 8].into_iter().find(|&size| local & size != 0 && left >= size);
        let size = unaligned.unwrap_or(match left {
            0x4000.. => 0x4000,
            16.. => left & !15,
            _ => 1 << left.ilog2(),
        });
        t.transfer(ls, Transfer { local, address, size, ..whole })?;
        local += size;
        address = address.wrapping_add(size);
        left -= size;
    }
    Ok(())
}

/// Does the job without a local store.
pub fn copy_directly(descriptor: &Descriptor, guest: &Guest) -> Result<(), Error> {
    let [from, to, size] = [0x34, 0x3C, 0x44].map(|at| descriptor.word(at));
    // All or nothing: the ranges are checked before the first byte moves.
    let inside = |address: u32| u64::from(address) + u64::from(size) <= guest.size();
    if !inside(from) || !inside(to) {
        return Err(Error::BadDescriptor);
    }
    for piece in (Copy { from, to, size }).pieces() {
        guest.copy(piece.from, piece.to, piece.size).ok_or(Error::TransferRefused)?;
    }
    Ok(())
}
