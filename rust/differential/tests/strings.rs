//! `strcpy`, `strncpy`, `strcmp`, `strncmp` and `wcslen`: Rust against the
//! recompiled originals.
#![cfg_attr(not(have_recompiled), allow(dead_code, unused_imports))]

use differential::harness::{Access, Answers, Arena, DIRECT, Function};
use differential::{PpuContext, Random};

const END: u32 = DIRECT + 0x1000;
const A: u32 = DIRECT + 0x200;
const B: u32 = DIRECT + 0x900;

/// The end of the null page and one page after it.
fn arena(random: &mut Random) -> Arena {
    #[allow(clippy::single_range_in_vec_init)]
    Arena::new(random, &[DIRECT - 0x100..END])
}

/// A register file of garbage with these in the low halves of r3 to r5.
fn context(random: &mut Random, arguments: [u32; 3]) -> PpuContext {
    let mut c = random.context();
    for (i, argument) in arguments.into_iter().enumerate() {
        c.gpr[3 + i] = c.gpr[3 + i] << 32 | u64::from(argument);
    }
    c
}

/// Traced or inline mostly, now and then one of the others.
fn access(random: &mut Random) -> Access {
    Access::ALL[(random.next_u64() % 12).min(5) as usize % 5]
}

/// Bytes without a zero, many of them ones that fool tricks for finding one.
fn text(random: &mut Random, length: u32) -> Vec<u8> {
    (0..length).map(|_| match random.below(3) {
        0 => [0x01, 0x7F, 0x80, 0x81, 0xFF][random.below(5) as usize],
        _ => 1 + random.below(255) as u8,
    }).collect()
}

/// Memory full of short strings, with the bytes from [`text`] in them.
fn scatter(random: &mut Random, arena: &mut Arena) {
    let zeros = 2 + random.below(100);
    let mut page = text(random, END - DIRECT + 0x100);
    page.iter_mut().for_each(|byte| if random.below(zeros) == 0 { *byte = 0 });
    arena.put(DIRECT - 0x100, &page);
}

/// Mostly in the page, sometimes across the edge of the null page or the end.
fn anywhere(random: &mut Random) -> u32 {
    match random.below(8) {
        0 => DIRECT - 0x40 + random.below(0x80),
        1 => END - 0x40 + random.below(0x60),
        _ => DIRECT + random.below(END - DIRECT - 0x100),
    }
}

/// The string at `address`, or `None` if it goes on past the end of memory.
fn string(arena: &Arena, address: u32) -> Option<Vec<u8>> {
    let bytes = arena.bytes(address, END.saturating_sub(address));
    bytes.iter().position(|&b| b == 0).map(|end| bytes[..end].to_vec())
}

fn check_strcpy(random: &mut Random, arena: &mut Arena, to: u32, from: u32, access: Access) {
    let c = context(random, [to, from, random.0 as u32]);
    let source = string(arena, from);
    let what = || format!("strcpy({to:#x}, {from:#x})");
    let (after, _) = arena.compare(&what, Function::Strcpy, &c, access, Answers::default());
    assert_eq!(after.gpr[3], to.into(), "{}", what());
    if let Some(mut want) = source {
        want.push(0);
        let length = want.len() as u32;
        if to + length <= END && (to + length <= from || from + length <= to) {
            assert!(arena.bytes(to, length) == want, "{}: the copy", what());
        }
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn strcpy() {
    let mut random = Random(0x004D_522C);
    let mut arena = arena(&mut random);
    for alignments in 0..64 {
        for length in 0..80 {
            let from = A + alignments % 8;
            let mut source = text(&mut random, length);
            source.push(0);
            arena.put(from, &source);
            for access in [Access::Traced, Access::Inline] {
                check_strcpy(&mut random, &mut arena, B + alignments / 8, from, access);
            }
        }
    }
    // Onto itself further down. (Further up, a string may never end.)
    for distance in 0..40 {
        for alignment in 0..8 {
            for length in [0, 1, 6, 7, 8, 9, 17, 33, 60] {
                let mut source = text(&mut random, length);
                source.push(0);
                arena.put(A + alignment, &source);
                check_strcpy(&mut random, &mut arena, A + alignment - distance, A + alignment, Access::Traced);
            }
        }
    }
    for round in 0..20_000 {
        if round % 50 == 0 {
            scatter(&mut random, &mut arena);
        }
        let from = anywhere(&mut random);
        let mut to = anywhere(&mut random);
        while to > from && string(&arena, from).is_none_or(|s| to <= from + s.len() as u32) {
            to = anywhere(&mut random);
        }
        let access = access(&mut random);
        check_strcpy(&mut random, &mut arena, to, from, access);
    }
    let compares = arena.finish();
    assert_eq!(compares, 64 * 80 * 2 + 40 * 8 * 9 + 20_000);
    println!("strcpy: {compares} comparisons");
}

fn check_strncpy(random: &mut Random, arena: &mut Arena, [to, from, limit]: [u32; 3], access: Access) {
    let c = context(random, [to, from, limit]);
    let known = to + limit <= END && from + limit <= END && (to + limit <= from || from + limit <= to);
    let mut want = if known { arena.bytes(from, limit) } else { vec![] };
    if let Some(end) = want.iter().position(|&b| b == 0) {
        want[end..].fill(0);
    }
    let what = || format!("strncpy({to:#x}, {from:#x}, {limit})");
    let (after, _) = arena.compare(&what, Function::Strncpy, &c, access, Answers::default());
    assert_eq!(after.gpr[3], to.into(), "{}", what());
    if known {
        assert!(arena.bytes(to, limit) == want, "{}: the copy", what());
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn strncpy() {
    let mut random = Random(0x004D_5640);
    let mut arena = arena(&mut random);
    for alignments in 0..64 {
        for length in 0..28 {
            let from = A + alignments % 8;
            let mut source = text(&mut random, length);
            source.push(0);
            arena.put(from, &source);
            for limit in 0..36 {
                let access = if random.below(2) == 0 { Access::Traced } else { Access::Inline };
                check_strncpy(&mut random, &mut arena, [B + alignments / 8, from, limit], access);
            }
        }
    }
    for round in 0..20_000 {
        if round % 50 == 0 {
            scatter(&mut random, &mut arena);
        }
        let near = anywhere(&mut random);
        // One in four overlaps, up or down.
        let to = if random.below(4) == 0 { near.wrapping_add(random.below(64)).wrapping_sub(32) } else { anywhere(&mut random) };
        let (limit, access) = (random.below(150), access(&mut random));
        check_strncpy(&mut random, &mut arena, [to, near, limit], access);
    }
    let compares = arena.finish();
    assert_eq!(compares, 64 * 28 * 36 + 20_000);
    println!("strncpy: {compares} comparisons");
}

/// `limit` is `None` for `strcmp`.
fn check_compare(random: &mut Random, arena: &mut Arena, a: u32, b: u32, limit: Option<u32>, access: Access) {
    let function = if limit.is_some() { Function::Strncmp } else { Function::Strcmp };
    let c = context(random, [a, b, limit.unwrap_or(random.0 as u32)]);
    let what = || format!("{function:?}({a:#x}, {b:#x}, {limit:?})");
    let (after, _) = arena.compare(&what, function, &c, access, Answers::default());
    if let (Some(mut x), Some(mut y)) = (string(arena, a), string(arena, b)) {
        if let Some(limit) = limit {
            x.truncate(limit as usize);
            y.truncate(limit as usize);
        }
        assert_eq!(after.gpr[3] as i64, x.cmp(&y) as i64, "{}", what());
    }
}

/// Strings of up to 24 bytes, equal, or different in one place, or one of them
/// shorter; with garbage after the end, so that reading on would show.
fn pairs(random: &mut Random, arena: &mut Arena, mut check: impl FnMut(&mut Random, &mut Arena, u32, u32)) {
    for alignments in 0..64 {
        let (a, b) = (A + alignments % 8, B + alignments / 8);
        for length in 0..=24 {
            let mut source = text(random, length);
            source.push(0);
            source.extend(text(random, 8));
            arena.put(a, &source);
            source[length as usize + 1..].copy_from_slice(&text(random, 8));
            for different in 0..=length {
                let mut other = source.clone();
                if different < length {
                    other[different as usize] = match random.below(4) {
                        0 => 0,
                        1 => other[different as usize] ^ 0x80,
                        _ => random.next_u64() as u8,
                    };
                }
                arena.put(b, &other);
                check(random, arena, a, b);
            }
        }
    }
}
/// How many that are.
const PAIRS: u64 = 64 * (25 * 26 / 2);

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn strcmp() {
    let mut random = Random(0x004D_50D8);
    let mut arena = arena(&mut random);
    pairs(&mut random, &mut arena, |random, arena, a, b| {
        for access in [Access::Traced, Access::Inline] {
            check_compare(random, arena, a, b, None, access);
        }
    });
    let random_pairs = 20_000;
    scattered_pairs(&mut random, &mut arena, random_pairs, |_| None);
    let compares = arena.finish();
    assert_eq!(compares, PAIRS * 2 + random_pairs);
    println!("strcmp: {compares} comparisons");
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn strncmp() {
    let mut random = Random(0x004D_547C);
    let mut arena = arena(&mut random);
    pairs(&mut random, &mut arena, |random, arena, a, b| {
        for limit in [random.below(8), 8 + random.below(12), 8 + random.below(24), 40] {
            let access = if random.below(2) == 0 { Access::Traced } else { Access::Inline };
            check_compare(random, arena, a, b, Some(limit), access);
        }
    });
    // Every limit, for equal strings and ones that differ late.
    for alignments in 0..64 {
        let (a, b) = (A + alignments % 8, B + alignments / 8);
        let source = text(&mut random, 64);
        arena.put(a, &source);
        for limit in 0..56 {
            let mut other = source.clone();
            other[limit as usize] ^= 0x10; // just past the limit, then just inside it
            arena.put(b, &other);
            for limit in [limit, limit + 1] {
                check_compare(&mut random, &mut arena, a, b, Some(limit), Access::Traced);
            }
        }
    }
    let random_pairs = 20_000;
    scattered_pairs(&mut random, &mut arena, random_pairs, |random| Some(random.below(80)));
    let compares = arena.finish();
    assert_eq!(compares, PAIRS * 4 + 64 * 56 * 2 + random_pairs);
    println!("strncmp: {compares} comparisons");
}

/// Anywhere in scattered strings, with a stretch of the one copied to the other.
fn scattered_pairs(random: &mut Random, arena: &mut Arena, count: u64, limit: impl Fn(&mut Random) -> Option<u32>) {
    for round in 0..count {
        if round % 50 == 0 {
            scatter(random, arena);
        }
        let (a, b) = (anywhere(random), anywhere(random));
        let same = random.below(40).min(END.saturating_sub(a.max(b)));
        let bytes = arena.bytes(a.min(END), same);
        arena.put(b, &bytes);
        let (limit, access) = (limit(random), access(random));
        check_compare(random, arena, a, b, limit, access);
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn wcslen() {
    let mut random = Random(0x004B_F8EC);
    let mut arena = arena(&mut random);
    let check = |random: &mut Random, arena: &mut Arena, start: u32, access: Access, length: Option<u32>| {
        let c = context(random, [start, random.0 as u32, 0]);
        let what = || format!("wcslen({start:#x})");
        let (after, _) = arena.compare(&what, Function::Wcslen, &c, access, Answers::default());
        if let Some(length) = length {
            assert_eq!(after.gpr[3], length.into(), "{}", what());
        }
    };
    for alignment in 0..4 {
        for length in 0..200 {
            // Units with one byte zero do not end it.
            let units: Vec<u8> = (0..length).flat_map(|i| {
                let unit = 1 + random.below(0xFFFF) as u16;
                (if i % 3 == 0 { unit & 0xFF00 | 0x100 } else { unit }).to_be_bytes()
            }).chain([0, 0]).collect();
            arena.put(A + alignment, &units);
            for access in [Access::Traced, Access::Inline] {
                check(&mut random, &mut arena, A + alignment, access, Some(length));
            }
        }
    }
    for round in 0..10_000 {
        if round % 50 == 0 {
            scatter(&mut random, &mut arena);
            for _ in 0..100 {
                arena.put(DIRECT + random.below(END - DIRECT - 1), &[0, 0]);
            }
        }
        let (start, access) = (anywhere(&mut random), access(&mut random));
        check(&mut random, &mut arena, start, access, None);
    }
    let compares = arena.finish();
    assert_eq!(compares, 4 * 200 * 2 + 10_000);
    println!("wcslen: {compares} comparisons");
}
