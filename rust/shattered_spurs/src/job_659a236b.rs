//! Job 659A236BCFC590AA: `cellSpursJobGuardNotify`. Counts a guard down; the job
//! that brings it to zero lets the guarded job chain go on.
//!
//! Descriptor: +0x30 the address of the guard. A guard is one line: +0 the count,
//! +8 the address of the chain, +0x13 and +0x30 how to wake it. The address of the
//! SPURS object is not in the descriptor; the port's job runner knows it.

use crate::fault::{Fault, on};
use crate::host::{Descriptor, Host};
use crate::transfer::{Error, Refused};

/// `CELL_SPURS_JOB_ERROR_STAT`: the count is already zero.
pub const ERROR_STAT: u32 = 0x8041_0A0F;
/// `CELL_SPURS_JOB_ERROR_ALIGN`.
pub const ERROR_ALIGN: u32 = 0x8041_0A10;
/// `CELL_SPURS_JOB_ERROR_NULL_POINTER`.
pub const ERROR_NULL_POINTER: u32 = 0x8041_0A11;

/// In the SPURS object, a halfword each: which of the workloads 0 to 15, and 16 to
/// 31, are signalled.
const SIGNALS: u32 = 0x70;
const HIGH_SIGNALS: u32 = 0x78;

/// Runs the job. Returns what the original has in r3: 0, or an error of SPURS.
pub fn run<H: Host>(descriptor: &Descriptor, spurs: u32, host: &mut H) -> Result<u32, Error> {
    let guard = descriptor.word(0x34);
    if descriptor.word(0x30) | guard == 0 {
        return Ok(ERROR_NULL_POINTER);
    }
    if guard % 128 != 0 {
        return Ok(ERROR_ALIGN);
    }
    if spurs == 0 {
        return Err(Error::NeedsHost);
    }
    let before = host.update_line(guard, |line| {
        let count = line.word(0);
        line.set_word(0, count.wrapping_sub(1));
        count != 0 || on(Fault::GuardBelowZero)
    })?;
    match before.word(0) {
        0 if !on(Fault::GuardBelowZero) => return Ok(ERROR_STAT),
        1 => {}
        2 if on(Fault::GuardNotifiesEarly) => {}
        _ => return Ok(0),
    }

    let (chain_high, chain) = (before.word(0x08), before.word(0x0C));
    // In the chain: +0x24 whether the ready count is only ever 0 or 1, +0x2D the
    // version, +0x74 the workload.
    let version = host.get_line(chain)?.byte(0x2D);
    let by_signal = version > 1;
    if by_signal && before.word(0x30) == 0 || chain_high | chain == 0 || chain % 128 != 0 {
        return Ok(0);
    }
    let line = host.get_line(chain)?;
    let workload = line.word(0x74);
    if workload > 31 || (line.byte(0x2D) > 1) != by_signal {
        return Ok(0);
    }
    if by_signal && !on(Fault::GuardAlwaysStoresReady) {
        signal(host, spurs, workload)?;
    } else {
        let ready = (line.byte(0x24) == 0 || on(Fault::GuardIgnoresExisting)).then_some(before.byte(0x13));
        set_ready(host, spurs, workload, ready)?;
    }
    Ok(0)
}

/// `cellSpursSendWorkloadSignal`.
fn signal<H: Host>(host: &mut H, spurs: u32, workload: u32) -> Result<(), Refused> {
    host.update_line(spurs, |line| {
        // The original stores both, one of them as it was.
        let bit = if workload < 16 || on(Fault::SignalForAnyWorkload) { 0x8000 >> (workload & 15) } else { 0 };
        line.set_half(SIGNALS, line.half(SIGNALS) | bit);
        if !on(Fault::SignalLowWorkloadsOnly) {
            line.set_half(HIGH_SIGNALS, line.half(HIGH_SIGNALS) | (0x8000_0000u32 >> workload) as u16);
        }
        true
    })?;
    Ok(())
}

/// How many SPUs a workload can use, one byte each at the start of the SPURS
/// object: stores a count (`cellSpursReadyCountStore`), or 1 where there is 0
/// (`cellSpursReadyCountCompareAndSwap`).
fn set_ready<H: Host>(host: &mut H, spurs: u32, workload: u32, count: Option<u8>) -> Result<(), Refused> {
    host.update_line(spurs, |line| {
        let ready = &mut line.0[workload as usize];
        let store = count.is_some() || *ready == 0;
        *ready = count.unwrap_or(1);
        store
    })?;
    Ok(())
}
