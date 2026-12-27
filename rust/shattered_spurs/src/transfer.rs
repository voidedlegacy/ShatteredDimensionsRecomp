//! What all jobs share: transfers between local store and main memory, results,
//! and how a job starts.

use crate::local_store::{LocalStore, SIZE, a16};

/// MFC commands.
#[allow(missing_docs)]
pub mod command {
    pub const PUT: u32 = 0x20;
    /// PUT after every command before it, whatever its tag, and before every one after it.
    pub const PUTB: u32 = 0x21;
    /// PUT after everything before it with the same tag.
    pub const PUTF: u32 = 0x22;
    pub const GET: u32 = 0x40;
    /// GET after everything before it with the same tag.
    pub const GETF: u32 = 0x42;
    /// Stores a line of 128 bytes at once.
    pub const PUTLLUC: u32 = 0xB0;
    /// Stores a line at once, if nobody has written to it since [`GETLLAR`].
    pub const PUTLLC: u32 = 0xB4;
    /// Loads and reserves a line.
    pub const GETLLAR: u32 = 0xD0;
}

/// One transfer between local store and main memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
#[allow(missing_docs)]
pub struct Transfer {
    pub command: u32,
    pub local: u32,
    pub address: u32,
    pub size: u32,
    pub tag: u32,
}
impl Transfer {
    /// Whether it writes to the local store.
    pub fn is_get(&self) -> bool {
        matches!(self.command, command::GET | command::GETF | command::GETLLAR)
    }
}

/// A transfer that could not be done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

/// The way to main memory. A transfer is complete when its function returns.
pub trait Transfers {
    /// Does one transfer. Both ranges are what the job asked for; the local one
    /// is inside the store, the other has to be checked.
    fn transfer(&mut self, ls: &mut LocalStore, transfer: Transfer) -> Result<(), Refused>;
    /// Does one transfer into the command buffer. The RSX may be waiting on a
    /// jump at its start: everything else must be visible before those bytes are.
    fn publish(&mut self, ls: &mut LocalStore, transfer: Transfer) -> Result<(), Refused>;
    /// Waits for the transfers with these tags.
    fn wait(&mut self, tags: u32);
    /// Goes on with an input list that stopped.
    fn acknowledge_stall(&mut self, tag: u32);
    /// The job still waits after so many reads: for the read position of a full ring, or
    /// for the PPU.
    fn ring_is_full(&mut self, reads: u32);
}

/// Why a job did not run, or not to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Error {
    /// The descriptor, or what it points to, is not in guest memory.
    BadDescriptor = 1,
    /// An input is missing.
    MissingInput = 2,
    /// An input, or a table in it, does not fit the counts in its header.
    BadMesh = 3,
    /// Something does not fit into the local store.
    LocalStoreFull = 4,
    /// The output buffer is too small. The original goes on, and writes to
    /// address 0.
    OutputTooSmall = 5,
    /// The hole has no room for even the four words that release the ring.
    HoleTooSmall = 6,
    /// The job needs a mailbox, and the caller gave none.
    NeedsHost = 7,
    /// An address or a size on which the original stops the SPU.
    Halts = 8,
    /// The program is none of this library's.
    UnknownJob = 9,
    /// The job is sound, but uses a part of the original that is not written yet.
    NotSupported = 10,
    /// A transfer was refused.
    TransferRefused = 100,
    /// The commands do not fit into the hole. The mesh is not drawn, but the ring
    /// is released, so nothing waits for this job.
    CommandsTooLong = 101,
    /// What the job read after it had begun is of no use: the PPU's answer, or
    /// something that was in order before.
    BadLateInput = 102,
}
impl Error {
    /// Whether nothing outside the local store has changed, so that another
    /// implementation can still run the job.
    pub fn is_clean(self) -> bool {
        (self as i32) < Error::TransferRefused as i32
    }
}
impl From<Refused> for Error {
    fn from(_: Refused) -> Self {
        Error::TransferRefused
    }
}

/// Which arithmetic to use. Both give the same bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// One lane at a time.
    Scalar,
    /// NEON, where there is one, else [`Backend::Scalar`].
    Neon,
}

/// How to run a job.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Which arithmetic to use.
    pub backend: Backend,
    /// Whether the thread truncates and flushes to zero during the job, as the
    /// port's job threads do with `SPU_FLOAT_RZ=1`. It has no effect on the
    /// results. On, the NEON form need not switch for each segment.
    pub float_rz: bool,
    /// Go on when the output buffer is too small, like the original. For tests.
    pub overflow_like_original: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self { backend: Backend::Neon, float_rz: true, overflow_like_original: false }
    }
}

/// The registers a job starts with. All are local store addresses.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// r3
    pub context: u32,
    /// r4
    pub descriptor: u32,
    /// r1
    pub stack: u32,
}

/// One local range that a transfer or a kernel uses.
pub(crate) fn fits(at: u32, size: u32) -> Result<(), Error> {
    if u64::from(at) + u64::from(size) <= SIZE as u64 { Ok(()) } else { Err(Error::LocalStoreFull) }
}

/// The inputs of a job: address and size of each. They lie one after the other,
/// each from a multiple of 16 on.
pub(crate) fn inputs<const N: usize>(ls: &LocalStore, entry: Entry) -> Result<([(u32, u32); N], usize), Error> {
    let mut at = ls.word(entry.context);
    let mut inputs = [(0, 0); N];
    let count = usize::from(ls.half(entry.descriptor + 0x0A) / 8);
    for (i, input) in inputs.iter_mut().enumerate().take(count) {
        let list = entry.descriptor + 0x30 + 8 * i as u32;
        let size = ls.word(list) & 0x7FFF;
        *input = (at | ls.word(list + 4) & 15, size);
        fits(at, size)?;
        at += a16(size);
    }
    Ok((inputs, count))
}
