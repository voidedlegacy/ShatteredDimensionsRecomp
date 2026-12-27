//! Job 8BA47F484E132159: stores one word where others wait for it.
//!
//! Descriptor: +0x34 the address, +0x3C the value.

use crate::fault::{Fault, on};
use crate::host::{Descriptor, Host};
use crate::transfer::Error;

/// Runs the job. Returns the word that was there, like the original in r3.
pub fn run<H: Host>(descriptor: &Descriptor, host: &mut H) -> Result<u32, Error> {
    let (address, value) = (descriptor.word(0x34), descriptor.word(0x3C));
    if address % 4 != 0 {
        return Err(Error::Halts);
    }
    let value = |old: u32| if on(Fault::StoreAddsToWord) { old.wrapping_add(value) } else { value };
    let address = if on(Fault::StoreAtLineStart) { address & !127 } else { address };
    Ok(host.update_word(address, value)?)
}
