//! Job 1744C81F428BDBC3: sends an event to the PPU, then counts one job as done.
//!
//! Descriptor: +0x34 the address of the counter, +0x3F the event port, or FF for
//! no event.

use crate::fault::{Fault, on};
use crate::host::{Descriptor, Host};
use crate::transfer::Error;

/// Descriptors without an event have this as the port.
pub const NO_PORT: u8 = 0xFF;
/// `sys_spu_thread_send_event` takes ports below this.
const PORTS: u8 = 64;

/// Runs the job. Returns the count before, like the original in r3.
pub fn run<H: Host>(descriptor: &Descriptor, host: &mut H) -> Result<u32, Error> {
    let (counter, port) = (descriptor.word(0x34), descriptor.byte(0x3F));
    if counter % 4 != 0 {
        // The original stops here too, but with the event sent.
        return Err(Error::Halts);
    }
    if on(Fault::CountedBeforeEvent) {
        let count = host.update_word(counter, |count| count.wrapping_add(1))?;
        send_event(port, host)?;
        return Ok(count);
    }
    send_event(port, host)?;
    Ok(host.update_word(counter, |count| {
        if on(Fault::CounterSaturates) { count.saturating_add(1) } else { count.wrapping_add(1) }
    })?)
}

/// `sys_spu_thread_send_event(port, 0, 0)`. The original ignores its result: a
/// port that is none, or a mailbox that is not empty, is no event.
fn send_event<H: Host>(port: u8, host: &mut H) -> Result<(), Error> {
    let ports = if on(Fault::EventOnAnyPort) { NO_PORT } else { PORTS };
    if port >= ports {
        return Ok(());
    }
    let mailboxes = host.mailboxes().ok_or(Error::NeedsHost)?;
    if mailboxes.waiting() == 0 || on(Fault::EventWithFullMailbox) {
        mailboxes.send(0);
        mailboxes.interrupt(u32::from(port) << 24);
        if !on(Fault::EventNotAcknowledged) {
            mailboxes.receive();
        }
    }
    Ok(())
}
