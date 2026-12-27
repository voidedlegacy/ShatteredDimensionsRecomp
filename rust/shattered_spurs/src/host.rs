//! What the small jobs need besides transfers: lines of memory that others change
//! at the same time, the mailboxes to the PPU, and the job descriptor.

use crate::fault::{Fault, on};
use crate::guest::Guest;
use crate::local_store::SIZE;
use crate::transfer::{Error, Refused, Transfers};

/// The 128 bytes that a reservation covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C, align(128))]
pub struct Line(pub [u8; 128]);

impl Line {
    /// The byte at `at`.
    pub fn byte(&self, at: u32) -> u8 {
        self.0[at as usize & 127]
    }
    /// The halfword at `at`.
    pub fn half(&self, at: u32) -> u16 {
        u16::from_be_bytes([self.byte(at & !1), self.byte(at | 1)])
    }
    /// Stores the halfword at `at`.
    pub fn set_half(&mut self, at: u32, value: u16) {
        self.0[at as usize & 126..][..2].copy_from_slice(&value.to_be_bytes());
    }
    /// The word at `at`.
    pub fn word(&self, at: u32) -> u32 {
        let at = at as usize & 124;
        u32::from_be_bytes([self.0[at], self.0[at + 1], self.0[at + 2], self.0[at + 3]])
    }
    /// Stores the word at `at`.
    pub fn set_word(&mut self, at: u32, value: u32) {
        self.0[at as usize & 124..][..4].copy_from_slice(&value.to_be_bytes());
    }
}

/// The SPU's mailboxes, as the port has them.
pub trait Mailboxes {
    /// Entries in the inbound mailbox (`rchcnt SPU_RdInMbox`).
    fn waiting(&mut self) -> u32;
    /// Writes to the outbound mailbox.
    fn send(&mut self, value: u32);
    /// Writes to the outbound interrupt mailbox. This is what sends an event.
    fn interrupt(&mut self, value: u32);
    /// Reads the inbound mailbox. Waits for an entry.
    fn receive(&mut self) -> u32;
}

/// Everything outside the local store.
pub trait Host: Transfers {
    /// Looks at main memory before the job starts. This is no transfer of the job's.
    fn peek(&self, address: u32, to: &mut [u8]) -> Option<()>;
    /// Loads the line around `address`, with a reservation.
    fn get_line(&mut self, address: u32) -> Result<Line, Refused>;
    /// Stores the line around `address` if nobody has written to it since it was
    /// loaded as `before`. Says whether it was stored.
    fn put_line(&mut self, address: u32, before: &Line, after: &Line) -> Result<bool, Refused>;
    /// The mailboxes, if there are any.
    fn mailboxes(&mut self) -> Option<&mut dyn Mailboxes>;

    /// Changes the line around `address` in one step. `change` runs again each
    /// time somebody else was faster; it returns false to leave the line alone.
    /// Returns the line as `change` last got it.
    fn update_line(&mut self, address: u32, mut change: impl FnMut(&mut Line) -> bool) -> Result<Line, Refused> {
        loop {
            let before = self.get_line(address)?;
            let mut after = before;
            if !change(&mut after) || self.put_line(address, &before, &after)? || on(Fault::LostReservationAccepted) {
                return Ok(before);
            }
        }
    }
    /// The same for one word. Returns the word before.
    fn update_word(&mut self, address: u32, change: impl Fn(u32) -> u32) -> Result<u32, Refused> {
        let before = self.update_line(address, |line| {
            line.set_word(address, change(line.word(address)));
            true
        })?;
        Ok(before.word(address))
    }
}

/// The first 128 bytes of a job descriptor. Nothing here needs more.
#[derive(Clone, Copy, Debug)]
pub struct Descriptor(pub [u8; 128]);

impl Descriptor {
    /// Reads a descriptor of `size` bytes, or of 256 if that is 0. What it does not
    /// have is zero, as in the port's job runner.
    pub fn read(guest: &Guest, address: u32, size: u32) -> Result<Self, Error> {
        let mut bytes = [0; 128];
        let size = if size == 0 { 128 } else { size.min(128) };
        guest.read(address, &mut bytes[..size as usize]).ok_or(Error::BadDescriptor)?;
        let descriptor = Self(bytes);
        // The runner does not start a job without a program.
        let program = descriptor.word(0x08) >> 16;
        if address == 0 || program == 0 || 16 * program as usize > SIZE { Err(Error::BadDescriptor) } else { Ok(descriptor) }
    }
    /// The byte at `at`.
    pub fn byte(&self, at: u32) -> u8 {
        self.0[at as usize & 127]
    }
    /// The word at `at`.
    pub fn word(&self, at: u32) -> u32 {
        let at = at as usize & 124;
        u32::from_be_bytes([self.0[at], self.0[at + 1], self.0[at + 2], self.0[at + 3]])
    }
}
