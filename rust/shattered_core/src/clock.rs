//! How long the last frame took: the time step the whole engine runs on.

use crate::float::{mul, mul_add, narrow, select, single, sub};
use crate::gamelogic::widen_single;
use crate::guest::{GuestMemory, PpuContext, System};

// Fields of the application object, as offsets from it.

/// 32 bits; the lowest one says that the clock runs.
const RUNNING: u32 = 0x2A8;
/// 64 bits: ticks counted so far that no frame has been given yet.
const PENDING: u32 = 0x2B0;
/// 64 bits: the timebase when it was last read.
const LAST_TICKS: u32 = 0x2B8;
/// A byte: not 0 to run on a fixed step.
const FIXED: u32 = 0x2CB;
/// A single: that step in seconds.
const FIXED_STEP: u32 = 0x2CC;
/// A single: what was measured, before it is limited.
const MEASURED: u32 = 0x2D0;

/// A single: the length of a timebase tick in seconds.
const TICK_SECONDS: u32 = 0x0078_D10C;
/// Four singles: zero (a time below it is a clock that ran backwards, and becomes
/// the shortest step), the shortest step, milliseconds in a second, and the
/// longest step.
const LIMITS: u32 = 0x0047_4FE0;
/// The shortest step. The port's frame rate setting writes this one while the
/// game runs (`port/frame_rate.cpp`), so it has to come from memory every time.
pub const SHORTEST_STEP: u32 = LIMITS + 4;

/// The lv2 system call that sleeps for r3 microseconds.
const SLEEP: u64 = 141;

/// Guest `0x474FF0`: f1 = the step for the next frame, in seconds. r3 is the
/// application object, r1 the stack.
///
/// Turns the ticks since the last call into seconds. If that is shorter than the
/// shortest step, sleeps for the difference in whole milliseconds and counts the
/// time that took as well. The sum is kept at [`MEASURED`]; the step is that sum
/// between the shortest step and the longest.
pub fn measure_frame_time(c: &mut PpuContext, memory: &impl GuestMemory, system: &impl System) {
    let load = |address: u32| f64::from_bits(widen_single(memory.read_u32(address)));

    // The frame. The guest can see it while it sleeps, so it is laid out in full.
    let (caller_r30, caller_r31) = (c.gpr[30], c.gpr[31]);
    let caller_stack = c.gpr[1];
    let stack = caller_stack.wrapping_sub(0xA0);
    let slot = |offset: u32| (stack as u32).wrapping_add(offset);
    memory.write_u64(slot(0), caller_stack);
    memory.write_u64(slot(0xB0), c.lr);
    memory.write_u64(slot(0x90), c.fpr[30].to_bits());
    memory.write_u64(slot(0x98), c.fpr[31].to_bits());
    memory.write_u64(slot(0x88), caller_r31);
    let app = c.gpr[3];
    let field = |offset: u32| (app as u32).wrapping_add(offset);
    let fixed = memory.read_u8(field(FIXED));
    memory.write_u64(slot(0x80), caller_r30);
    c.gpr[0] = c.lr;
    c.gpr[1] = stack;
    c.gpr[3] = fixed.into();
    c.gpr[31] = app;
    c.set_cr0(fixed.cmp(&0));

    if fixed != 0 {
        c.fpr[1] = load(field(FIXED_STEP));
    } else {
        let ticks = take_ticks(c, memory, system, app as u32);
        memory.write_u64(slot(0x70), ticks);
        memory.write_u64(field(PENDING), 0);
        c.gpr[4] = LIMITS.into();
        c.gpr[30] = 0;
        let tick_seconds = load(TICK_SECONDS);
        let threshold = load(LIMITS);
        let shortest = load(SHORTEST_STEP);
        let ticks = memory.read_u64(slot(0x70));
        let milliseconds = load(LIMITS + 8);

        c.fpr[2] = threshold;
        c.fpr[3] = single(ticks as i64 as f64);
        c.fpr[4] = milliseconds;
        c.fpr[31] = shortest;
        let mut seconds = single(mul(c.fpr[3], tick_seconds));
        seconds = select(sub(seconds, threshold), seconds, shortest);
        c.fpr[30] = seconds;
        let missing = single(mul(single(sub(shortest, seconds)), milliseconds));
        // Cut to a whole number; out of range is the nearest there is, NaN the lowest.
        let missing = if missing.is_nan() { i32::MIN } else { missing as i32 };
        c.fpr[1] = f64::from_bits(i64::from(missing) as u64);
        memory.write_u64(slot(0x70), c.fpr[1].to_bits());
        let missing = memory.read_u32(slot(0x74));
        c.gpr[3] = missing.into();
        c.set_cr0((missing as i32).cmp(&0));

        if missing as i32 > 0 {
            c.gpr[3] = missing.wrapping_mul(1000).into();
            c.gpr[11] = SLEEP;
            system.syscall(c);
            // Whatever happened meanwhile, r1, r30, r31 and f30, f31 are kept.
            let ticks = take_ticks(c, memory, system, app as u32);
            memory.write_u64(slot(0x70), ticks);
            memory.write_u64(field(PENDING), 0);
            let tick_seconds = load(TICK_SECONDS);
            c.fpr[2] = single(memory.read_u64(slot(0x70)) as i64 as f64);
            seconds = single(mul_add(c.fpr[2], tick_seconds, seconds));
            c.fpr[30] = seconds;
        }

        memory.write_u32(field(MEASURED), narrow(seconds));
        let longest = load(LIMITS + 12);
        let step = select(sub(seconds, shortest), seconds, shortest);
        c.gpr[3] = LIMITS.into();
        c.fpr[2] = longest;
        c.fpr[3] = sub(longest, step);
        c.fpr[1] = select(c.fpr[3], step, longest);
    }

    c.lr = memory.read_u64(slot(0xB0));
    c.gpr[0] = c.lr;
    c.fpr[30] = f64::from_bits(memory.read_u64(slot(0x90)));
    c.fpr[31] = f64::from_bits(memory.read_u64(slot(0x98)));
    c.gpr[30] = caller_r30;
    c.gpr[31] = caller_r31;
    c.gpr[1] = caller_stack;
}

/// The ticks no frame has been given yet, up to now. Leaves them in r3.
fn take_ticks(c: &mut PpuContext, memory: &impl GuestMemory, system: &impl System, app: u32) -> u64 {
    let running = memory.read_u32(app.wrapping_add(RUNNING)) & 1;
    c.gpr[3] = memory.read_u64(app.wrapping_add(PENDING));
    c.gpr[5] = running.into();
    c.set_cr0(running.cmp(&0));
    if running != 0 {
        // Reading the timebase while its lower half wraps can go wrong on a PPU,
        // and gives a lower half of 0. The game asks again when it sees one.
        let now = loop {
            let now = system.timebase();
            if now as u32 != 0 {
                break now;
            }
        };
        c.set_cr0((now as i32).cmp(&0));
        let last = memory.read_u64(app.wrapping_add(LAST_TICKS));
        memory.write_u64(app.wrapping_add(LAST_TICKS), now);
        c.gpr[5] = last;
        c.gpr[4] = now.wrapping_sub(last);
        c.gpr[3] = c.add_carrying(c.gpr[3], c.gpr[4]);
    }
    c.gpr[3]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::Ram;
    use std::cell::RefCell;

    const APP: u32 = 0x1000;
    const STACK: u64 = 0x3000;

    /// A clock that moves by `per_read` at every look and sleeps exactly.
    struct Clock { now: RefCell<u64>, slept: RefCell<Vec<u64>> }
    impl System for Clock {
        fn timebase(&self) -> u64 { *self.now.borrow() }
        fn syscall(&self, c: &mut PpuContext) {
            assert_eq!((c.gpr[11], c.gpr[1]), (SLEEP, STACK - 0xA0));
            self.slept.borrow_mut().push(c.gpr[3]);
            *self.now.borrow_mut() += c.gpr[3] * 798 / 10;
            c.gpr[3] = 0;
        }
    }

    /// The step after `ticks`, what was slept (microseconds), and what was measured.
    fn step(ticks: u64, shortest: f32) -> (f32, Vec<u64>, f32) {
        let memory = Ram::new(vec![0; 0x79_0000]);
        let set = |address: u32, value: f32| memory.write_u32(address, value.to_bits());
        set(TICK_SECONDS, 1.0 / 79_800_000.0);
        set(LIMITS, 0.0);
        set(SHORTEST_STEP, shortest);
        set(LIMITS + 8, 1000.0);
        set(LIMITS + 12, 0.1);
        memory.write_u32(APP + RUNNING, 1);
        memory.write_u64(APP + LAST_TICKS, 5_000);
        let clock = Clock { now: RefCell::new(5_000 + ticks), slept: RefCell::default() };
        let mut c = PpuContext::default();
        (c.gpr[1], c.gpr[3]) = (STACK, APP.into());
        measure_frame_time(&mut c, &memory, &clock);
        assert_eq!(c.gpr[1], STACK);
        assert_eq!(memory.read_u64(APP + LAST_TICKS), *clock.now.borrow());
        (c.fpr[1] as f32, clock.slept.take(), f32::from_bits(memory.read_u32(APP + MEASURED)))
    }

    #[test]
    fn a_frame_in_range_is_what_was_measured() {
        let (seconds, slept, measured) = step(79_800_000 / 30, 1.0 / 120.0);
        assert!((seconds - 1.0 / 30.0).abs() < 1e-6 && slept.is_empty());
        assert_eq!(seconds, measured);
    }

    #[test]
    fn a_long_frame_is_cut_and_the_measurement_is_not() {
        let (seconds, _, measured) = step(79_800_000, 1.0 / 120.0);
        assert_eq!((seconds, measured), (0.1, 1.0));
    }

    #[test]
    fn a_short_frame_sleeps_and_the_floor_comes_from_memory() {
        let ticks = 79_800_000 / 400; // 2.5 ms
        let (seconds, slept, measured) = step(ticks, 1.0 / 120.0);
        assert_eq!(slept, [5_000]); // 5.83 ms are missing
        assert!((measured - 0.0075).abs() < 1e-6);
        assert_eq!(seconds, 1.0 / 120.0);
        // The uncapped setting lowers the floor to 1 ms: the same frame passes as it is.
        let (seconds, slept, _) = step(ticks, 1.0 / 1000.0);
        assert!(slept.is_empty() && (seconds - 0.0025).abs() < 1e-6);
    }
}
