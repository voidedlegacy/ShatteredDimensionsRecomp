//! The first GameLogic.sprx helpers and the vblank handler: Rust against the
//! recompiled originals. Each test counts its comparisons and checks the count,
//! so a loop that quietly shrinks is noticed.
#![cfg_attr(not(have_recompiled), allow(dead_code, unused_imports, unused_variables))]

use differential::{PpuContext, Random, compare, try_compare};
use std::sync::atomic::{AtomicU32, Ordering};

const DIRECT: u32 = 0x1_0000;
const ARENA: u32 = DIRECT + 0x1000; // the null page, then one page
const VBLANK_COUNT: u32 = 0x0070_71E4;
const VBLANK_ARENA: u32 = 0x0070_8000; // up to the end of the counter's page

/// The order of `kFunctions` in `src/harness.cpp`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Function {
    AddCapped,
    ReadScalar,
    ReadFlag,
    IncrementWord,
    CopyScalar,
    Vblank,
}
const FUNCTIONS: [Function; 6] = [
    Function::AddCapped, Function::ReadScalar, Function::ReadFlag,
    Function::IncrementWord, Function::CopyScalar, Function::Vblank,
];

#[cfg(have_recompiled)]
mod harness {
    use super::*;
    unsafe extern "C" {
        fn harness_set_memory(base: *mut u8, size: u32, direct: i32);
        fn harness_fail_stwcx(count: u32);
        fn harness_call(function: u32, context: *mut PpuContext, rust: i32, calls: *mut u64) -> u64;
    }
    /// The harness has one global memory; tests run on several threads.
    pub static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Runs one version; the first `failures` conditional stores fail. Returns
    /// the trace of its calls into the runtime, and how many there were.
    pub fn call(function: Function, c: &mut PpuContext, memory: &mut [u64], rust: bool, direct: bool, failures: u32) -> (u64, u64) {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut calls = 0;
        let trace = unsafe {
            harness_set_memory(memory.as_mut_ptr().cast(), size_of_val(memory) as u32, direct.into());
            harness_fail_stwcx(failures);
            harness_call(function as u32, c, rust.into(), &mut calls)
        };
        (trace, calls)
    }

    /// Points the harness at memory that several threads then use at once.
    ///
    /// # Safety
    /// `base` must stay valid for `size` bytes until the next call, and the
    /// caller must hold [`LOCK`] for as long.
    pub unsafe fn share_memory(base: *mut u8, size: u32) {
        unsafe { harness_set_memory(base, size, 1) }
    }

    /// Runs one version on the shared memory. Returns its calls into the runtime.
    pub fn call_shared(function: Function, c: &mut PpuContext, rust: bool) -> u64 {
        let mut calls = 0;
        unsafe { harness_call(function as u32, c, rust.into(), &mut calls) };
        calls
    }
}
#[cfg(not(have_recompiled))]
mod harness {
    use super::*;
    pub static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    pub fn call(_: Function, _: &mut PpuContext, _: &mut [u64], _: bool, _: bool, _: u32) -> (u64, u64) {
        unreachable!("the tests are ignored")
    }
    pub unsafe fn share_memory(_: *mut u8, _: u32) {}
    pub fn call_shared(_: Function, _: &mut PpuContext, _: bool) -> u64 {
        unreachable!("the tests are ignored")
    }
}

// ---- guest memory as the tests see it ---------------------------------------

fn put8(memory: &mut [u64], address: u32, byte: u8) {
    let Some(word) = memory.get_mut(address as usize / 8) else { return }; // past the end
    let mut bytes = word.to_ne_bytes();
    bytes[address as usize % 8] = byte;
    *word = u64::from_ne_bytes(bytes);
}
fn get8(memory: &[u64], address: u32) -> u8 {
    memory[address as usize / 8].to_ne_bytes()[address as usize % 8]
}
fn put(memory: &mut [u64], address: u32, bytes: &[u8]) {
    for (i, &byte) in bytes.iter().enumerate() {
        put8(memory, address.wrapping_add(i as u32), byte);
    }
}
fn put32(memory: &mut [u64], address: u32, value: u32) {
    put(memory, address, &value.to_be_bytes());
}
fn get32(memory: &[u64], address: u32) -> u32 {
    u32::from_be_bytes(std::array::from_fn(|i| get8(memory, address + i as u32)))
}

/// One page of garbage after the null page: every byte is a canary.
fn arena(random: &mut Random) -> Vec<u64> {
    let mut memory = vec![0; ARENA as usize / 8];
    memory.fill_with(|| random.next_u64());
    memory
}

/// Where a field goes: mostly in the page, sometimes across the edge of the
/// null page or the end of memory, where accesses go through the runtime, and
/// sometimes anywhere at all, any alignment.
fn field_address(random: &mut Random) -> u32 {
    match random.below(8) {
        0 => random.below(ARENA + 64),
        1 => DIRECT - 8 + random.below(16),
        2 => ARENA - 8 + random.below(16),
        _ => DIRECT + random.below(ARENA - DIRECT - 4),
    }
}

/// Whether all these 4-byte fields are in the page, so the test's own
/// expectations hold (elsewhere the two versions are only compared).
fn in_page(fields: &[u32]) -> bool {
    fields.iter().all(|&a| (DIRECT..=ARENA - 4).contains(&a))
}

/// A register file of garbage with r3 pointing at `object`. The guest is 64-bit:
/// r3 can have anything above the address. Floating-point registers get any
/// bits, NaNs included.
fn context(random: &mut Random, object: u32) -> PpuContext {
    let mut c = random.context();
    c.gpr[3] = c.gpr[3] << 32 | u64::from(object);
    c.fpr.fill_with(|| f64::from_bits(random.next_u64()));
    c
}

fn run(function: Function, what: &str, c: &PpuContext, memory: &mut [u64], direct: bool) -> PpuContext {
    compare(what, c, memory, |c, m, rust| harness::call(function, c, m, rust, direct, 0))
}

// ---- 0x3054AE14: capped add -------------------------------------------------

/// Compares one call and checks the documented result where the pool is in the page.
/// `[limit, current, amount]`.
fn check_add(random: &mut Random, memory: &mut [u64], object: u32, [limit, current, amount]: [u32; 3], summary_overflow: bool, direct: bool) {
    put32(memory, object.wrapping_add(4), limit);
    put32(memory, object.wrapping_add(0xC), current);
    let mut c = context(random, object);
    c.gpr[4] = c.gpr[4] << 32 | u64::from(amount);
    c.xer = c.xer & 0x7FFF_FFFF | u32::from(summary_overflow) << 31;
    let what = format!("add_capped({object:#x}: limit {limit:#x}, current {current:#x}; {amount:#x}), direct {direct}");
    let after = run(Function::AddCapped, &what, &c, memory, direct);

    let (limit_at, current_at) = (object.wrapping_add(4), object.wrapping_add(0xC));
    if in_page(&[limit_at, current_at]) {
        let room = limit.wrapping_sub(current);
        let (new, excess) = if amount > room { (limit, amount - room) } else { (current.wrapping_add(amount), 0) };
        assert_eq!(after.gpr[3], u64::from(excess), "{what}: excess");
        assert_eq!(get32(memory, current_at), new, "{what}: current");
        assert_eq!(get32(memory, limit_at), limit, "{what}: limit");
        let order = if room < amount { 8 } else if room > amount { 4 } else { 2 };
        assert_eq!(after.cr, c.cr & !0xF | order | u32::from(summary_overflow), "{what}: CR");
        assert_eq!((after.xer, after.lr, after.gpr[1], after.gpr[2], after.gpr[4]), (c.xer, c.lr, c.gpr[1], c.gpr[2], c.gpr[4]), "{what}");
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn add_capped() {
    let mut random = Random(0x3054_AE14);
    let mut memory = arena(&mut random);
    let mut compares = 0;

    // The documented case: limit 10, current 8, amount 5 -> current 10, excess 3.
    let object = DIRECT + 0x100;
    check_add(&mut random, &mut memory, object, [10, 8, 5], false, true);
    assert_eq!(get32(&memory, object + 0xC), 10);
    compares += 1;

    // Zero, exact fill, one over, the maximum, current above the limit: every
    // combination of the values around those, with and without summary overflow.
    const EDGES: [u32; 11] = [0, 1, 2, 5, 8, 10, 0x7FFF_FFFF, 0x8000_0000, 0x8000_0001, 0xFFFF_FFFE, 0xFFFF_FFFF];
    for limit in EDGES {
        for current in EDGES {
            for amount in EDGES {
                for (summary_overflow, direct) in [(false, true), (true, true), (false, false), (true, false)] {
                    let object = DIRECT + 8 * random.below(400);
                    check_add(&mut random, &mut memory, object, [limit, current, amount], summary_overflow, direct);
                    compares += 1;
                }
            }
        }
    }

    for round in 0..20_000 {
        let object = field_address(&mut random).wrapping_sub(0xC);
        let limit = random.next_u64() as u32 >> random.below(32);
        // Half the time close to the limit, on either side of it.
        let current = match random.below(4) {
            0 => limit.wrapping_sub(random.below(16)),
            1 => limit.wrapping_add(random.below(16)),
            _ => random.next_u64() as u32 >> random.below(32),
        };
        let amount = match random.below(4) {
            0 => limit.wrapping_sub(current).wrapping_add(random.below(5)).wrapping_sub(2),
            1 => random.below(32),
            _ => random.next_u64() as u32 >> random.below(32),
        };
        let summary_overflow = random.below(2) == 1;
        check_add(&mut random, &mut memory, object, [limit, current, amount], summary_overflow, round % 2 == 0);
        compares += 1;
    }
    assert_eq!(compares, 1 + 11 * 11 * 11 * 4 + 20_000);
    println!("add_capped: {compares} comparisons");
}

// ---- singles: 0x30861958 and 0x3087A820 -------------------------------------

/// Signed zeros, subnormals, the ends of the normal range, infinities, and NaNs
/// of both kinds and signs.
const SINGLES: [u32; 20] = [
    0x0000_0000, 0x8000_0000, 0x0000_0001, 0x8000_0001, 0x007F_FFFF, 0x807F_FFFF, 0x0080_0000,
    0x3F80_0000, 0xBF80_0000, 0x7F7F_FFFF, 0x7F80_0000, 0xFF80_0000, 0x7F80_0001, 0xFF80_0001,
    0x7FBF_FFFF, 0x7FC0_0000, 0xFFC0_0000, 0x7FFF_FFFF, 0xFFFF_FFFF, 0x7FA5_5555,
];

/// Any bits, with NaNs, infinities and subnormals far more often than chance.
fn single(random: &mut Random) -> u32 {
    let bits = random.next_u64() as u32;
    match random.below(4) {
        0 => bits | 0x7F80_0000,
        1 => bits & 0x807F_FFFF,
        _ => bits,
    }
}

/// What a single loaded into a register must look like.
fn assert_widened(register: f64, single: u32, what: &str) {
    let value = f32::from_bits(single);
    if value.is_nan() {
        let bits = register.to_bits();
        assert!(register.is_nan(), "{what}");
        assert_eq!((bits >> 63, bits >> 29 & 0x3F_FFFF), (u64::from(single >> 31), u64::from(single & 0x3F_FFFF)), "{what}: sign and payload");
    } else {
        assert_eq!(register.to_bits(), f64::from(value).to_bits(), "{what}");
    }
}

fn check_read_scalar(random: &mut Random, memory: &mut [u64], object: u32, single: u32, direct: bool) {
    let at = object.wrapping_add(0x70);
    put32(memory, at, single);
    let c = context(random, object);
    let what = format!("read_scalar({object:#x}: {single:#010x}), direct {direct}");
    let after = run(Function::ReadScalar, &what, &c, memory, direct);
    if in_page(&[at]) {
        assert_widened(after.fpr[1], single, &what);
        assert_eq!(get32(memory, at), single, "{what}: memory");
        assert_eq!(after.gpr, c.gpr, "{what}");
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn read_scalar() {
    let mut random = Random(0x3086_1958);
    let mut memory = arena(&mut random);
    let mut compares = 0;
    for value in SINGLES {
        for direct in [true, false] {
            let object = DIRECT + 4 * random.below(900);
            check_read_scalar(&mut random, &mut memory, object, value, direct);
            compares += 1;
        }
    }
    for round in 0..20_000 {
        let object = field_address(&mut random).wrapping_sub(0x70);
        let value = single(&mut random);
        check_read_scalar(&mut random, &mut memory, object, value, round % 2 == 0);
        compares += 1;
    }
    assert_eq!(compares, 20 * 2 + 20_000);
    println!("read_scalar: {compares} comparisons");
}

fn check_copy_scalar(random: &mut Random, memory: &mut [u64], object: u32, single: u32, destination: u32, direct: bool) {
    let (from, to) = (object.wrapping_add(0x1D8), object.wrapping_add(0x90));
    put32(memory, to, destination);
    put32(memory, from, single);
    let c = context(random, object);
    let what = format!("copy_scalar({object:#x}: {single:#010x} over {destination:#010x}), direct {direct}");
    let after = run(Function::CopyScalar, &what, &c, memory, direct);
    if in_page(&[from, to]) {
        assert_widened(after.fpr[0], single, &what);
        // Bit for bit, a signalling NaN too: only the register shows it quiet.
        assert_eq!(get32(memory, to), single, "{what}: stored");
        assert_eq!(get32(memory, from), single, "{what}: source");
        assert_eq!(after.gpr, c.gpr, "{what}");
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn copy_scalar() {
    let mut random = Random(0x3087_A820);
    let mut memory = arena(&mut random);
    let mut compares = 0;
    for value in SINGLES {
        for destination in [0, 0xFFFF_FFFF, 0x7FC0_0000, 0xDEAD_BEEF] {
            for direct in [true, false] {
                let object = DIRECT + 4 * random.below(900);
                check_copy_scalar(&mut random, &mut memory, object, value, destination, direct);
                compares += 1;
            }
        }
    }
    for round in 0..20_000 {
        let object = field_address(&mut random).wrapping_sub(if round % 4 < 2 { 0x1D8 } else { 0x90 });
        let (value, destination) = (single(&mut random), single(&mut random));
        check_copy_scalar(&mut random, &mut memory, object, value, destination, round % 2 == 0);
        compares += 1;
    }
    assert_eq!(compares, 20 * 4 * 2 + 20_000);
    println!("copy_scalar: {compares} comparisons");
}

// ---- 0x3075D284: flag getter ------------------------------------------------

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn read_flag_for_every_word() {
    let mut random = Random(0x3075_D284);
    let mut memory = arena(&mut random);
    let mut compares = 0;
    for direct in [true, false] {
        for flags in 0..=u16::MAX {
            // Even and odd addresses: the word is read from either alignment.
            let object = DIRECT + random.below(0xF00);
            put(&mut memory, object + 4, &flags.to_be_bytes());
            let c = context(&mut random, object);
            let what = format!("read_flag({object:#x}: {flags:#06x}), direct {direct}");
            let after = run(Function::ReadFlag, &what, &c, &mut memory, direct);
            assert_eq!(after.gpr[3], u64::from(flags >> 1 & 1), "{what}");
            compares += 1;
        }
    }
    // Across the edges, where part of the word is missing.
    for round in 0..2_000 {
        let object = field_address(&mut random).wrapping_sub(4);
        put(&mut memory, object.wrapping_add(4), &(random.next_u64() as u16).to_be_bytes());
        let c = context(&mut random, object);
        run(Function::ReadFlag, &format!("read_flag({object:#x})"), &c, &mut memory, round % 2 == 0);
        compares += 1;
    }
    assert_eq!(compares, 2 * 65_536 + 2_000);
    println!("read_flag: {compares} comparisons");
}

// ---- 0x3084EFC0: word increment ---------------------------------------------

fn check_increment(random: &mut Random, memory: &mut [u64], object: u32, value: u32, direct: bool) {
    let at = object.wrapping_add(0x350);
    put32(memory, at, value);
    let c = context(random, object);
    let what = format!("increment_word({object:#x}: {value:#x}), direct {direct}");
    let after = run(Function::IncrementWord, &what, &c, memory, direct);
    if in_page(&[at]) {
        assert_eq!(get32(memory, at), value.wrapping_add(1), "{what}: memory wraps");
        assert_eq!(after.gpr[9], u64::from(value) + 1, "{what}: r9 does not");
        assert_eq!(after.gpr[3], c.gpr[3], "{what}: r3");
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn increment_word() {
    let mut random = Random(0x3084_EFC0);
    let mut memory = arena(&mut random);
    let mut compares = 0;
    for value in [0, 1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFE, 0xFFFF_FFFF] {
        for direct in [true, false] {
            let object = DIRECT + 0x400 + 4 * random.below(100) - 0x350;
            check_increment(&mut random, &mut memory, object, value, direct);
            compares += 1;
        }
    }
    for round in 0..10_000 {
        let object = field_address(&mut random).wrapping_sub(0x350);
        let value = if random.below(8) == 0 { u32::MAX } else { random.next_u64() as u32 >> random.below(32) };
        check_increment(&mut random, &mut memory, object, value, round % 2 == 0);
        compares += 1;
    }
    assert_eq!(compares, 6 * 2 + 10_000);
    println!("increment_word: {compares} comparisons");
}

// ---- EBOOT 0x24C718: vblank -------------------------------------------------

/// All of guest memory up to the end of the counter's page, zeroed.
fn vblank_arena() -> Vec<u64> {
    vec![0; VBLANK_ARENA as usize / 8]
}

fn check_vblank(random: &mut Random, memory: &mut [u64], count: u32, failures: u32, direct: bool) {
    put32(memory, VBLANK_COUNT, count);
    put32(memory, VBLANK_COUNT - 4, 0xCA11_AB1E);
    put32(memory, VBLANK_COUNT + 4, 0x0DDB_A115);
    let anything = random.next_u64() as u32; // no argument is read
    let c = context(random, anything);
    let what = format!("vblank({count:#x}), {failures} lost reservations, direct {direct}");
    let mut calls = 0;
    let after = compare(&what, &c, memory, |c, m, rust| {
        let result = harness::call(Function::Vblank, c, m, rust, direct, failures);
        calls = result.1;
        result
    });
    assert_eq!(get32(memory, VBLANK_COUNT), count.wrapping_add(1), "{what}: one more, once");
    assert_eq!((get32(memory, VBLANK_COUNT - 4), get32(memory, VBLANK_COUNT + 4)), (0xCA11_AB1E, 0x0DDB_A115), "{what}: neighbours");
    assert_eq!((after.gpr[3], after.gpr[4], after.gpr[5]), (0, VBLANK_COUNT.into(), count.wrapping_add(1).into()), "{what}");
    assert_eq!(after.cr, c.cr & 0x0FFF_FFFF | (2 | c.xer >> 31) << 28, "{what}: CR0");
    assert_eq!(after.xer, c.xer & !(1 << 29), "{what}: carry");
    assert_eq!((after.reserve_addr, after.reserve_value, after.reserve_valid), (0, count.into(), c.reserve_valid), "{what}: reservation");
    // One conditional store per attempt; with direct access off, one load each too.
    assert_eq!(calls, u64::from(failures + 1) * if direct { 1 } else { 2 }, "{what}: attempts");
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn vblank_counts_once_whatever_the_reservation_does() {
    let mut random = Random(0x0024_C718);
    let mut memory = vblank_arena();
    let mut compares = 0;
    for count in [0, 1, 2, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFE, 0xFFFF_FFFF] {
        for failures in [0, 1, 2, 5] {
            for direct in [true, false] {
                check_vblank(&mut random, &mut memory, count, failures, direct);
                compares += 1;
            }
        }
    }
    for round in 0..300 {
        let (count, failures) = (random.next_u64() as u32 >> random.below(32), random.below(4));
        check_vblank(&mut random, &mut memory, count, failures, round % 2 == 0);
        compares += 1;
    }
    assert_eq!(compares, 7 * 4 * 2 + 300);
    println!("vblank: {compares} comparisons");
}

/// Rust and the original count on two threads while a third takes the count and
/// zeroes it, as the game's frame end does. No vblank may be lost or counted twice.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn vblank_races_resets_without_losing_or_repeating_a_count() {
    const EACH: u64 = 200_000;
    let _guard = harness::LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut memory = vblank_arena();
    let base = memory.as_mut_ptr().cast::<u8>();
    // SAFETY: the arena outlives the threads, the lock is held, and from here on
    // the counter is only touched atomically.
    let counter = unsafe {
        harness::share_memory(base, VBLANK_ARENA);
        AtomicU32::from_ptr(base.add(VBLANK_COUNT as usize).cast())
    };
    let (finished, retries) = (AtomicU32::new(0), AtomicU32::new(0));
    let mut taken = 0u64;
    let mut resets = 0u64;
    std::thread::scope(|scope| {
        for rust in [true, false] {
            let (finished, retries) = (&finished, &retries);
            scope.spawn(move || {
                let mut c = Random(u64::from(rust)).context();
                for _ in 0..EACH {
                    let calls = harness::call_shared(Function::Vblank, &mut c, rust);
                    assert_eq!((c.gpr[3], c.gpr[4], c.reserve_addr), (0, VBLANK_COUNT.into(), 0));
                    assert_eq!(c.gpr[5], (c.reserve_value + 1) & 0xFFFF_FFFF);
                    retries.fetch_add(calls as u32 - 1, Ordering::Relaxed);
                }
                finished.fetch_add(1, Ordering::Release);
            });
        }
        while finished.load(Ordering::Acquire) < 2 {
            taken += u64::from(u32::from_be(counter.swap(0, Ordering::SeqCst)));
            resets += 1;
            std::hint::spin_loop();
        }
    });
    taken += u64::from(u32::from_be(counter.swap(0, Ordering::SeqCst)));
    assert_eq!(taken, 2 * EACH, "every vblank counted exactly once");
    println!("vblank race: {} increments, {resets} resets, {} retried stores", 2 * EACH, retries.load(Ordering::Relaxed));
}

// ---- the comparison itself --------------------------------------------------

/// A replacement that is wrong in one way: what is done to Rust's result.
#[derive(Clone, Copy, Debug)]
enum Fault {
    Result,
    ScratchHighBit,
    ConditionBit,
    FloatPayload,
    FloatSign,
    Carry,
    Reservation,
    StrayWrite,
    TargetByte,
    RuntimeCalls,
}
const FAULTS: [Fault; 10] = [
    Fault::Result, Fault::ScratchHighBit, Fault::ConditionBit, Fault::FloatPayload, Fault::FloatSign,
    Fault::Carry, Fault::Reservation, Fault::StrayWrite, Fault::TargetByte, Fault::RuntimeCalls,
];

/// Every kind of difference, for every function, has to fail the comparison,
/// and name the right part.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn a_wrong_replacement_is_caught() {
    let mut random = Random(0xFA17);
    let mut small = arena(&mut random);
    let mut large = vblank_arena();
    let (mut caught, mut clean) = (0, 0);
    for function in FUNCTIONS {
        let object = DIRECT + 0x400;
        let (memory, target) = match function {
            Function::Vblank => (&mut large, VBLANK_COUNT),
            Function::AddCapped => (&mut small, object + 0xC),
            Function::ReadScalar => (&mut small, object + 0x70),
            Function::ReadFlag => (&mut small, object + 4),
            Function::IncrementWord => (&mut small, object + 0x350),
            Function::CopyScalar => (&mut small, object + 0x90),
        };
        let c = context(&mut random, object);
        let before = memory.clone();
        try_compare("unharmed", &c, memory, |c, m, rust| harness::call(function, c, m, rust, true, 0))
            .unwrap_or_else(|error| panic!("{function:?}: {error}"));
        clean += 1;
        for fault in FAULTS {
            memory.copy_from_slice(&before);
            let result = try_compare("harmed", &c, memory, |c, m, rust| {
                let (mut trace, calls) = harness::call(function, c, m, rust, true, 0);
                if rust {
                    match fault {
                        Fault::Result => c.gpr[3] ^= 1,
                        Fault::ScratchHighBit => c.gpr[9] ^= 1 << 32,
                        Fault::ConditionBit => c.cr ^= 1,
                        Fault::FloatPayload => c.fpr[1] = f64::from_bits(c.fpr[1].to_bits() ^ 1),
                        Fault::FloatSign => c.fpr[0] = -c.fpr[0],
                        Fault::Carry => c.xer ^= 1 << 29,
                        Fault::Reservation => c.reserve_value ^= 1,
                        Fault::StrayWrite => put8(m, DIRECT + 0xF00, get8(m, DIRECT + 0xF00) ^ 1),
                        Fault::TargetByte => put8(m, target + 1, get8(m, target + 1) ^ 0x80),
                        Fault::RuntimeCalls => trace ^= 1,
                    }
                }
                (trace, calls)
            });
            let error = result.expect_err(&format!("{function:?} with {fault:?} passed"));
            let part = match fault {
                Fault::StrayWrite | Fault::TargetByte => "memory differs",
                Fault::RuntimeCalls => "runtime calls differ",
                _ => "registers differ",
            };
            assert!(error.contains(part), "{function:?} with {fault:?}: {error}");
            caught += 1;
        }
    }

    // Four replacements that are wrong the way a plausible rewrite would be.
    let object = DIRECT + 0x800;
    let mut wrong = |function: Function, set: &dyn Fn(&mut [u64]), harm: &dyn Fn(&mut PpuContext, &mut [u64])| {
        set(&mut small);
        let c = context(&mut random, object);
        let before = small.clone();
        try_compare("unharmed", &c, &mut small, |c, m, rust| harness::call(function, c, m, rust, true, 0)).unwrap();
        small.copy_from_slice(&before);
        try_compare("harmed", &c, &mut small, |c, m, rust| {
            let result = harness::call(function, c, m, rust, true, 0);
            if rust {
                harm(c, m);
            }
            result
        })
        .expect_err(&format!("a wrong {function:?} passed"));
        caught += 1;
    };
    // A signalling NaN widened without being made quiet, as a real PPU would.
    wrong(Function::ReadScalar, &|m| put32(m, object + 0x70, 0x7F80_0001), &|c, _| {
        c.fpr[1] = f64::from_bits(0x7FF0_0000_2000_0000)
    });
    // A counter that stops at the maximum instead of wrapping.
    wrong(Function::IncrementWord, &|m| put32(m, object + 0x350, u32::MAX), &|_, m| {
        put32(m, object + 0x350, u32::MAX)
    });
    // A copy that stores the NaN the way the register shows it: quiet.
    wrong(Function::CopyScalar, &|m| put32(m, object + 0x1D8, 0xFF80_0001), &|_, m| {
        put32(m, object + 0x90, 0xFFC0_0001)
    });
    // A pool above its limit brought back to it, with everything returned.
    wrong(
        Function::AddCapped,
        &|m| {
            put32(m, object + 4, 10);
            put32(m, object + 0xC, 12);
        },
        &|c, m| {
            c.gpr[4] = c.gpr[4] >> 32 << 32 | 5;
            put32(m, object + 0xC, 10);
        },
    );
    assert_eq!((clean, caught), (6, 6 * 10 + 4));
    println!("faults: {caught} caught, {clean} unharmed runs agree");
}
