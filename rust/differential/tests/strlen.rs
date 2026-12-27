//! Guest `0x4BDE18`, `strlen`: Rust against the recompiled original.
#![cfg_attr(not(have_recompiled), allow(dead_code, unused_imports))]

use differential::{PpuContext, Random, compare};

const ARENA: u32 = 0x1_0000 + 0x1000; // the null page, then one page
const DIRECT: u32 = 0x1_0000;

#[cfg(have_recompiled)]
mod harness {
    use super::*;
    unsafe extern "C" {
        fn harness_set_memory(base: *mut u8, size: u32, direct: i32);
        fn harness_strlen(context: *mut PpuContext, rust: i32, calls: *mut u64) -> u64;
    }
    /// The harness has one global memory; tests run on several threads.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub fn strlen(c: &mut PpuContext, memory: &mut [u64], rust: bool, direct: bool) -> (u64, u64) {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut calls = 0;
        let trace = unsafe {
            harness_set_memory(memory.as_mut_ptr().cast(), size_of_val(memory) as u32, direct.into());
            harness_strlen(c, rust.into(), &mut calls)
        };
        (trace, calls)
    }
}
#[cfg(not(have_recompiled))]
mod harness {
    use super::*;
    pub fn strlen(_: &mut PpuContext, _: &mut [u64], _: bool, _: bool) -> (u64, u64) {
        unreachable!("the tests are ignored")
    }
}

fn arena() -> Vec<u64> {
    vec![0; ARENA as usize / 8]
}
fn set(memory: &mut [u64], address: u32, byte: u8) {
    let word = &mut memory[address as usize / 8];
    let mut bytes = word.to_ne_bytes();
    bytes[address as usize % 8] = byte;
    *word = u64::from_ne_bytes(bytes);
}

/// Compares one string, and checks the length itself where it is known.
fn check(random: &mut Random, memory: &mut [u64], start: u32, direct: bool, length: Option<u64>) {
    let mut context = random.context();
    // The guest is 64-bit: r3 can have anything above the address.
    context.gpr[3] = context.gpr[3] << 32 | u64::from(start);
    let what = format!("strlen({start:#x}), direct {direct}");
    let after = compare(&what, &context, memory, |c, m, rust| harness::strlen(c, m, rust, direct));
    if let Some(length) = length {
        assert_eq!(after.gpr[3], length, "{what}");
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn every_alignment_and_length() {
    let mut random = Random(1);
    // Up to 300 bytes: past the 16-word group the original counts in.
    for start in DIRECT..DIRECT + 8 {
        for length in 0..300 {
            let mut memory = arena();
            for a in DIRECT..start + length + 16 {
                set(&mut memory, a, (random.next_u64() as u8).max(1));
            }
            set(&mut memory, start + length, 0);
            for direct in [true, false] {
                check(&mut random, &mut memory, start, direct, Some(length.into()));
            }
        }
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn random_memory() {
    let mut random = Random(2);
    let mut memory = arena();
    for round in 0..20_000 {
        if round % 100 == 0 {
            // Bytes around the values that zero-byte tricks get wrong, and zeros
            // from very common to very rare.
            let zeros = 1 + random.below(400);
            for a in 0..ARENA {
                let byte = [0x01, 0x7F, 0x80, 0x81, 0xFF, 0x41][random.below(6) as usize];
                set(&mut memory, a, if random.below(zeros) == 0 { 0 } else { byte });
            }
        }
        // Anywhere: the null page, across its edge, up to and past the end.
        let start = match random.below(4) {
            0 => random.below(ARENA + 64),
            1 => DIRECT - 32 + random.below(64),
            2 => ARENA - 32 + random.below(64),
            _ => DIRECT + random.below(ARENA - DIRECT),
        };
        check(&mut random, &mut memory, start, round % 2 == 0, None);
    }
}
