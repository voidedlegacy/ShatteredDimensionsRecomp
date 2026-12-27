//! `memcpy`, `memset` and `memcmp`: Rust against the recompiled originals. Each
//! test counts its comparisons, so a loop that quietly shrinks is noticed.
#![cfg_attr(not(have_recompiled), allow(dead_code, unused_imports))]

use differential::harness::{Access, Answers, Arena, DIRECT, Function};
use differential::{PpuContext, Random};

/// The end of the null page and two pages after it: 0xFF00 to 0x12000.
const END: u32 = DIRECT + 0x2000;

fn arena(random: &mut Random) -> Arena {
    #[allow(clippy::single_range_in_vec_init)]
    Arena::new(random, &[DIRECT - 0x100..END])
}

/// A register file of garbage with these arguments in the low halves of r3 to r5.
/// Pointers may have anything above the address; lengths are clean.
fn context(random: &mut Random, [a, b, length]: [u32; 3]) -> PpuContext {
    let mut c = random.context();
    c.gpr[3] = c.gpr[3] << 32 | u64::from(a);
    c.gpr[4] = c.gpr[4] << 32 | u64::from(b);
    c.gpr[5] = length.into();
    c
}

fn access(random: &mut Random) -> Access {
    Access::ALL[random.below(5) as usize]
}

/// Mostly in the pages, sometimes across the edge of the null page or the end.
fn anywhere(random: &mut Random) -> u32 {
    match random.below(8) {
        0 => DIRECT - 0x40 + random.below(0x80),
        1 => END - 0x80 + random.below(0x100),
        _ => DIRECT + random.below(END - DIRECT - 0x400),
    }
}

fn check_copy(random: &mut Random, arena: &mut Arena, [to, from, length]: [u32; 3], access: Access) {
    let c = context(random, [to, from, length]);
    // What must come out, where nothing overlaps and all of it exists.
    let inside = |a: u32| a >= DIRECT - 0x100 && a + length <= END;
    let known = inside(to) && inside(from) && (to + length <= from || from + length <= to);
    let want = if known { arena.bytes(from, length) } else { vec![] };
    let what = || format!("memcpy({to:#x}, {from:#x}, {length})");
    let (after, calls) = arena.compare(&what, Function::Memcpy, &c, access, Answers::default());
    assert_eq!(after.gpr[3], to.into(), "{}", what());
    assert_eq!((after.gpr[1], after.gpr[2], after.lr, after.xer), (c.gpr[1], c.gpr[2], c.lr, c.xer), "{}", what());
    if known {
        assert!(arena.bytes(to, length) == want, "{}: the copy", what());
        if access == Access::Inline && to >= DIRECT && from >= DIRECT {
            assert_eq!(calls.1, 0, "{}: ordinary memory needs no runtime", what());
        }
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn memcpy_every_alignment_and_length() {
    let mut random = Random(0x004B_A4AC);
    let mut arena = arena(&mut random);
    let lengths: Vec<u32> = (0..=136).chain([143, 144, 145, 191, 192, 193]).chain(252..=264).chain([303, 304, 352, 400, 511, 700]).collect();
    // The source lower in its page than the target, and higher: down and up.
    for (from, to) in [(DIRECT + 0x100, DIRECT + 0x1600), (DIRECT + 0x600, DIRECT + 0x1100)] {
        for alignments in 0..64 {
            let (from, to) = (from + alignments % 8, to + alignments / 8);
            for &length in &lengths {
                for access in [Access::Traced, Access::Inline] {
                    check_copy(&mut random, &mut arena, [to, from, length], access);
                }
            }
        }
    }
    let compares = arena.finish();
    assert_eq!(compares, 2 * 64 * 162 * 2);
    println!("memcpy: {compares} comparisons of every alignment and length");
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn memcpy_every_overlap() {
    let mut random = Random(0x4BA4_AC02);
    let mut arena = arena(&mut random);
    // In the middle of a page, and across the edge of one, where the original
    // picks the wrong direction for some.
    for from in [DIRECT + 0x800, DIRECT + 0xFD0] {
        for alignment in 0..8 {
            for distance in 0..=140 {
                for length in [1, 3, 7, 8, 9, 15, 16, 23, 24, 31, 40, 48, 57, 97, 150, 270] {
                    let from = from + alignment;
                    check_copy(&mut random, &mut arena, [from + distance - 70, from, length], Access::Traced);
                }
            }
        }
    }
    let compares = arena.finish();
    assert_eq!(compares, 2 * 8 * 141 * 16);
    println!("memcpy: {compares} comparisons of overlapping blocks");
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn memcpy_anywhere() {
    let mut random = Random(0x4BA4_AC03);
    let mut arena = arena(&mut random);
    for _ in 0..30_000 {
        let (from, to) = (anywhere(&mut random), anywhere(&mut random));
        let length = match random.below(4) {
            0 => random.below(16),
            1 => random.below(1024),
            _ => random.below(200),
        };
        let access = access(&mut random);
        check_copy(&mut random, &mut arena, [to, from, length], access);
    }
    let compares = arena.finish();
    assert_eq!(compares, 30_000);
    println!("memcpy: {compares} comparisons anywhere, under every kind of access");
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn memset() {
    let mut random = Random(0x004D_ECCC);
    let mut arena = arena(&mut random);
    let mut check = |random: &mut Random, to: u32, length: u32, access: Access| {
        let value = random.next_u64() as u32;
        let mut c = context(random, [to, value, length]);
        c.gpr[3] = to.into(); // this one is used as a 64-bit number
        let around = |arena: &Arena| (arena.get((to - 1).min(END - 1)), arena.get((to + length).min(END - 1)));
        let neighbours = around(&arena);
        let what = || format!("memset({to:#x}, {value:#x}, {length})");
        let (after, _) = arena.compare(&what, Function::Memset, &c, access, Answers::default());
        assert_eq!(after.gpr[3], to.into(), "{}", what());
        if to + length < END {
            assert!(arena.bytes(to, length).iter().all(|&b| b == value as u8), "{}", what());
            assert_eq!(around(&arena), neighbours, "{}: neighbours", what());
        }
    };
    for alignment in 0..16 {
        for length in (0..=300).chain([511, 512, 513, 1000, 1024]) {
            for access in [Access::Traced, Access::Inline] {
                check(&mut random, DIRECT + 0x400 + alignment, length, access);
            }
        }
    }
    for _ in 0..20_000 {
        let to = anywhere(&mut random);
        let length = if random.below(3) == 0 { random.below(12) } else { random.below(400) };
        let access = access(&mut random);
        check(&mut random, to, length, access);
    }
    let compares = arena.finish();
    assert_eq!(compares, 16 * 306 * 2 + 20_000);
    println!("memset: {compares} comparisons");
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn memcmp() {
    let mut random = Random(0x004D_EDA0);
    let mut arena = arena(&mut random);
    let check = |random: &mut Random, arena: &mut Arena, [a, b, length]: [u32; 3], access: Access, known: bool| {
        let mut c = context(random, [a, b, length]);
        c.gpr[5] |= random.next_u64() << 32; // only the low half counts
        let what = || format!("memcmp({a:#x}, {b:#x}, {length})");
        let (after, _) = arena.compare(&what, Function::Memcmp, &c, access, Answers::default());
        if known {
            let want = arena.bytes(a, length).cmp(&arena.bytes(b, length));
            assert_eq!(after.gpr[3] as i64, want as i64, "{}", what());
        }
    };
    // Equal but for one byte, in every place, by a little and by the sign.
    for alignments in 0..64 {
        let (a, b) = (DIRECT + 0x200 + alignments % 8, DIRECT + 0x900 + alignments / 8);
        for length in (0..=26).chain([31, 32, 33, 40, 47]) {
            let block = arena.bytes(a, length + 1);
            arena.put(b, &block);
            for different in 0..=length {
                let byte = block[different as usize];
                arena.put(b + different, &[byte ^ if different % 2 == 0 { 0x80 } else { 1 + random.below(255) as u8 }]);
                let access = if random.below(2) == 0 { Access::Traced } else { Access::Inline };
                check(&mut random, &mut arena, [a, b, length], access, true);
                arena.put(b + different, &[byte]);
            }
        }
    }
    for _ in 0..20_000 {
        let (a, b, length) = (anywhere(&mut random), anywhere(&mut random), random.below(200));
        for i in 0..random.below(length + 1) {
            if (a.wrapping_add(i).max(b.wrapping_add(i))) < END {
                let byte = arena.get(a + i);
                arena.put(b + i, &[byte]);
            }
        }
        let access = access(&mut random);
        check(&mut random, &mut arena, [a, b, length], access, a.max(b) + length <= END);
    }
    let compares = arena.finish();
    assert_eq!(compares, 64 * ((0..=26).sum::<u64>() + 27 + 31 + 32 + 33 + 40 + 47 + 5) + 20_000);
    println!("memcmp: {compares} comparisons");
}

/// Two blocks the game copies right behind themselves while other threads count
/// in the source. `PORT_RUST=check` can see such a count change between its two
/// runs and report that byte. With the memory at rest there is no difference.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn memcpy_of_blocks_that_other_threads_write() {
    let mut random = Random(0x004F_DE8C);
    let mut arena = arena(&mut random);
    for round in 0..5_000 {
        for [to, from, length] in [[0x1400, 0xB80, 0x880], [0x380, 0x180, 0x200]] {
            let noise: Vec<u8> = (0..length).map(|_| random.next_u64() as u8).collect();
            arena.put(DIRECT + from, &noise);
            check_copy(&mut random, &mut arena, [DIRECT + to, DIRECT + from, length], Access::ALL[round % 5]);
        }
    }
    assert_eq!(arena.finish(), 10_000);
    println!("memcpy: 10000 comparisons of blocks other threads write");
}
