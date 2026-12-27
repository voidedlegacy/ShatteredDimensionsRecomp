//! `HealthBar` and `HealthManager`: Rust against the recompiled originals.
//!
//! The bar's methods have to agree on everything: registers, memory, stack, and
//! the order of all accesses. The manager's functions call the engine, which is
//! played here. They have to make the same calls in the same order, with the
//! same arguments, payloads, stack pointer and state of memory at each, and leave
//! the same memory. The engine changes state in the middle of calls and calls the
//! message handler again, as the game's does.
//!
//! The tables are those of `docs/wave2_health_manager.md`.
#![cfg_attr(not(have_recompiled), allow(dead_code, unused_imports))]

use differential::harness::{Access, Answers, Arena, DIRECT, Function, Machine, Setting, call_with_engine};
use differential::{PpuContext, Random, difference};
use std::cell::RefCell;
use std::ops::Range;

const SINGLES: [u32; 22] = [
    0, 0x8000_0000, 0x3F80_0000, 0xBF80_0000, // zeros, ones
    0x7F80_0000, 0xFF80_0000, 0x7FC0_0000, 0xFFC1_2345, 0x7F80_0001, 0xFFA0_0010, // infinities, NaNs
    1, 0x807F_FFFF, 0x7F7F_FFFF, // subnormals, the largest
    0x3D08_8889, 0x3C88_8889, 0x3C08_8889, 0x3DCC_CCCD, // 1/30, 1/60, 1/120, 0.1
    0x403F_FFFF, 0x4040_0000, 0x4040_0001, 0x4220_0000, 0x3E19_999A, // around 3.0, 40.0, 0.15
];

fn number(random: &mut Random, limit: u32) -> u32 {
    let numbers = [
        0, 1, 2, limit.wrapping_sub(1), limit, limit.wrapping_add(1), limit / 7, 90_000,
        0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFE, 0xFFFF_FFFF, (1 << 24) + 1,
    ];
    match random.below(20) {
        i @ 0..13 => numbers[i as usize],
        13..17 => random.below(100_000),
        _ => random.next_u64() as u32,
    }
}

fn single(random: &mut Random) -> u32 {
    match random.below(8) {
        0..5 => SINGLES[random.below(SINGLES.len() as u32) as usize],
        5..7 => (random.below(100_000) as f32 / 1000.0).to_bits(),
        _ => random.next_u64() as u32,
    }
}

/// A value for a floating-point register: mostly a single, as in the game.
fn double(random: &mut Random) -> f64 {
    if random.below(8) == 0 { f64::from_bits(random.next_u64()) } else { f64::from(f32::from_bits(single(random))) }
}

/// Garbage in the half of a register that an address or a 32-bit number leaves.
fn high(random: &mut Random, low: u32) -> u64 {
    random.next_u64() << 32 | u64::from(low)
}

// ==== the bar =================================================================

const STACK: Range<u32> = DIRECT + 0x1000..DIRECT + 0x2000;
const BAR: u32 = DIRECT + 0x400;
/// The two constants through which the original finds the list of freeze flags.
const CONSTANT: u32 = DIRECT + 0x2800;
const OBJECT: u32 = DIRECT + 0x2820;
const FREEZE_LIST: u32 = DIRECT + 0x2900;
const BAR_ARENA_END: u32 = DIRECT + 0x3000;

const BAR_METHODS: [Function; 4] = [Function::BarSubtract, Function::BarSetCurrent, Function::BarDrain, Function::BarUpdate];

fn bar_arena(random: &mut Random) -> Arena {
    let whole = DIRECT - 0x100..BAR_ARENA_END; // with the edge of the null page
    let mut arena = Arena::new(random, std::slice::from_ref(&whole));
    arena.put32(CONSTANT, OBJECT + 0x7FD8);
    arena.put32(OBJECT, FREEZE_LIST - 0x114);
    freeze(&mut arena, &[]);
    arena
}

fn freeze(arena: &mut Arena, flags: &[u32]) {
    arena.put32(FREEZE_LIST + 0x104, flags.len() as u32);
    for (i, &flag) in flags.iter().enumerate() {
        arena.put32(FREEZE_LIST + 8 + 8 * i as u32, flag);
    }
}

fn bar_context(random: &mut Random, bar: u32, amount: u32, seconds: f64) -> PpuContext {
    let mut c = random.context();
    c.fpr.fill_with(|| f64::from_bits(random.next_u64()));
    let stack = STACK.start + 0x400 + 16 * random.below(0x80);
    c.gpr[1] = high(random, stack);
    c.gpr[2] = high(random, CONSTANT + 0x7564);
    c.gpr[3] = high(random, bar);
    c.gpr[4] = high(random, amount);
    c.fpr[1] = seconds;
    c
}

/// One bar, before or after: the words at +4, +0xC, +0x10, +0x14, +0x18, +0x1C, +0x20.
type Bar = [u32; 7];
const BAR_OFFSETS: [u32; 7] = [0x4, 0xC, 0x10, 0x14, 0x18, 0x1C, 0x20];

fn put_bar(arena: &mut Arena, bar: u32, words: Bar) {
    for (offset, word) in BAR_OFFSETS.into_iter().zip(words) {
        arena.put32(bar.wrapping_add(offset), word);
    }
}
fn get_bar(arena: &Arena, bar: u32) -> Bar {
    BAR_OFFSETS.map(|offset| arena.get32(bar + offset))
}

const LT: u32 = 8;
const GT: u32 = 4;
const EQ: u32 = 2;

/// What a call leaves behind: the bar, r3 and CR7.
type Left = (Bar, u32, u32);

/// Compares one call on a bar for which the result is known, however the runtime
/// treats memory. XER's summary overflow is copied into CR7 by integer compares.
fn known(random: &mut Random, arena: &mut Arena, function: Function, before: Bar, (amount, seconds): (u32, f32), (after, r3, cr7): Left) {
    for access in Access::ALL {
        for overflow in [0, 1 << 31] {
            put_bar(arena, BAR, before);
            let mut c = bar_context(random, BAR, amount, seconds.into());
            c.xer = c.xer & 0x7FFF_FFFF | overflow;
            let what = || format!("{function:?} of {before:x?}, amount {amount:#x}, {seconds} s");
            let (result, _) = arena.compare(&what, function, &c, access, Answers::default());
            assert_eq!(get_bar(arena, BAR), after, "{}: {access:?}: the bar", what());
            assert_eq!(result.gpr[3], r3.into(), "{}: r3", what());
            assert_eq!(result.cr & 0xE, cr7, "{}: CR7", what());
        }
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn bar_tables() {
    const ALL: u32 = u32::MAX;
    let mut random = Random(0x3054_ADD8);
    let mut arena = bar_arena(&mut random);
    let two = 2f32.to_bits();
    for (current, amount, after, r3, cr7) in [
        (90_000, 1000, 89_000, 0, GT), (90_000, 90_000, 0, 0, EQ), (90_000, 90_001, 0, 1, LT), (90_000, ALL, 0, 0xFFFE_A06F, LT),
        (0, ALL, 0, ALL, LT), (0, 0, 0, 0, EQ), (0x8000_0000, 0x7FFF_FFFF, 1, 0, GT),
    ] {
        let bar = |current, time| [90_000, current, 1, 2, time, 3, 4];
        known(&mut random, &mut arena, Function::BarSubtract, bar(current, two), (amount, 1.0), (bar(after, 0), r3, cr7));
    }
    for (limit, amount, after, r3, cr7) in [
        (90_000, 0, 0, 0, LT), (90_000, 90_000, 90_000, 0, EQ), (90_000, 90_001, 90_000, 1, GT), (90_000, ALL, 90_000, 0xFFFE_A06F, GT),
        (0, 5, 0, 5, GT),
    ] {
        let bar = |current| [limit, current, 1, 2, two, 3, 4];
        known(&mut random, &mut arena, Function::BarSetCurrent, bar(7), (amount, 1.0), (bar(after), r3, cr7));
    }

    let (thirtieth, sixtieth) = (1.0 / 30.0, 1.0 / 60.0);
    for (current, drain, seconds, frozen, after, r3, cr7) in [
        (1000, 100, thirtieth, false, 997, 0, LT), (1000, 30, sixtieth, false, 1000, 0, LT), (4, 100, thirtieth, false, 1, 0, LT),
        (3, 100, thirtieth, false, 0, 1, EQ), (0, 100, thirtieth, false, 0, 1, EQ), (0, 100, thirtieth, true, 0, 1, EQ),
        (1000, 100, thirtieth, true, 1000, 1, GT), (1000, 100, f32::NAN, false, 1000, 0, LT), (1000, 100, -1.0, false, 0, 1, GT),
        (1000, 100, f32::INFINITY, false, 0, 1, GT), (ALL, ALL, 1.0, false, ALL, 0, LT),
    ] {
        freeze(&mut arena, if frozen { &[0, 4] } else { &[0, 0] });
        let bar = |current| [1000, current, drain, 2, two, 3, 4];
        known(&mut random, &mut arena, Function::BarDrain, bar(current), (9, seconds), (bar(after), r3, cr7));
    }

    let nan = f32::NAN;
    // limit, current, regen, time, delay, fraction; seconds, frozen; current, time and fraction after, r3, CR7.
    type Update = (u32, u32, u32, f32, f32, f32, f32, bool, u32, u32, u32, u32, u32);
    let rows: [Update; 18] = [
        (90_000, 100, 10, 3.0, 3.0, 0.0, thirtieth, false, 100, 0x4042_2222, 0x3EAA_AAAB, 1, LT),
        (90_000, 100, 10, 3.0, 3.0, 0.9, thirtieth, false, 101, 0x4042_2222, 0x3E6E_EEF0, 1, LT),
        (90_000, 100, 10, 2.95, 3.0, 0.0, thirtieth, false, 100, 0x403E_EEEF, 0, 0, GT),
        (90_000, 100, 10, 2.0, 3.0, 0.0, 1.0, false, 110, 0x4040_0000, 0, 1, LT),
        (90_000, 100, 320, 5.0, 3.0, 0.0, thirtieth, false, 110, 0x40A1_1111, 0x3F2A_AAB0, 1, LT),
        (90_000, 89_999, 320, 5.0, 3.0, 0.0, thirtieth, false, 90_000, 0x40A1_1111, 0x3F2A_AAB0, 1, GT),
        (90_000, 90_000, 320, 5.0, 3.0, 0.0, thirtieth, false, 90_000, 0x40A0_0000, 0, 0, EQ),
        (90_000, 90_005, 10, 5.0, 3.0, 0.0, thirtieth, false, 90_000, 0x40A1_1111, 0x3EAA_AAAB, 1, GT),
        (90_000, 100, 0, 5.0, 3.0, 0.5, thirtieth, false, 100, 0x40A1_1111, 0x3F00_0000, 1, LT),
        (90_000, 100, 10, 5.0, 3.0, 0.0, thirtieth, true, 100, 0x40A0_0000, 0, 0, GT),
        (90_000, 100, 10, nan, 3.0, 0.0, thirtieth, false, 100, 0x7FC0_0000, 0x3EAA_AAAB, 1, LT),
        (90_000, 100, 10, 5.0, 3.0, 0.0, nan, false, 100, 0x7FC0_0000, 0x7FC0_0000, 1, LT),
        (90_000, 100, 10, 5.0, nan, 0.0, thirtieth, false, 100, 0x40A1_1111, 0x3EAA_AAAB, 1, LT),
        (90_000, 100, 10, 5.0, 3.0, nan, thirtieth, false, 100, 0x40A1_1111, 0x7FC0_0000, 1, LT),
        (90_000, 100, 10, 9.0, 3.0, 0.0, -1.0, false, 90, 0x4100_0000, 0xCF80_0000, 1, LT),
        (90_000, 5, 10, 9.0, 3.0, 0.0, -1.0, false, 90_000, 0x4100_0000, 0xCF80_0000, 1, GT),
        (90_000, 100, 10, 5.0, 3.0, 0.0, 0.0, false, 100, 0x40A0_0000, 0, 1, LT),
        (ALL, 0xFFFF_FFF0, 32, 5.0, 3.0, 0.0, 1.0, false, 16, 0x40C0_0000, 0, 1, LT),
    ];
    for (limit, current, regen, time, delay, fraction, seconds, frozen, current_after, time_after, fraction_after, r3, cr7) in rows {
        freeze(&mut arena, if frozen { &[0x8000_0000] } else { &[] });
        let bar = |current, time, fraction| [limit, current, 1, regen, time, delay.to_bits(), fraction];
        let (before, after) = (bar(current, time.to_bits(), fraction.to_bits()), bar(current_after, time_after, fraction_after));
        known(&mut random, &mut arena, Function::BarUpdate, before, (9, seconds), (after, r3, cr7));
    }
    assert_eq!(arena.finish(), (7 + 5 + 11 + 18) * 10);
}

/// Any numbers, any bar address, and any freeze list, with garbage in every
/// register. The bar may lie on the edge of memory, or on the stack.
fn bar_fuzz(function: Function, seed: u64) {
    let mut random = Random(seed);
    let mut arena = bar_arena(&mut random);
    let count = if cfg!(debug_assertions) { 20_000 } else { 100_000 };
    let mut seen = [0u32; 2];
    for i in 0..count {
        let bar = match random.below(8) {
            0 => DIRECT.wrapping_sub(0x24) + random.below(0x48),
            1 => BAR_ARENA_END - 0x24 + random.below(0x48),
            2 => STACK.start + random.below(STACK.end - STACK.start - 0x24),
            _ => DIRECT + 0x40 + random.below(0xF00),
        };
        let limit = number(&mut random, 90_000);
        let words = [
            limit, number(&mut random, limit), number(&mut random, limit), number(&mut random, limit),
            single(&mut random), single(&mut random), single(&mut random),
        ];
        let mut flags = vec![0; [0, 1, 2, 32][random.below(4) as usize]];
        if let Some(last) = flags.last_mut() && random.below(4) == 0 {
            *last = [1, 0x8000_0000, 0xFFFF_FFFF][random.below(3) as usize];
        } else if !flags.is_empty() && random.below(8) == 0 {
            flags[0] = 2;
        }
        freeze(&mut arena, &flags);
        put_bar(&mut arena, bar, words);
        // Not over the constants, which would make a list without an end.
        arena.put32(CONSTANT, OBJECT + 0x7FD8);
        arena.put32(OBJECT, FREEZE_LIST - 0x114);
        let amount = number(&mut random, limit);
        let seconds = double(&mut random);
        let c = bar_context(&mut random, bar, amount, seconds);
        let what = || format!("{function:?} {i} at {bar:#x} of {words:x?}, amount {amount:#x}, {:#x} s, flags {flags:x?}", seconds.to_bits());
        let access = Access::ALL[i % 5];
        let (after, _) = arena.compare(&what, function, &c, access, Answers::default());
        seen[usize::from(after.gpr[3] != 0)] += 1;
    }
    assert!(seen.iter().all(|&n| n > count as u32 / 20), "one-sided: {seen:?}");
    println!("{function:?}: {} comparisons, r3 was 0 in {} and something else in {}", arena.finish(), seen[0], seen[1]);
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn bar_subtract_fuzz() {
    bar_fuzz(Function::BarSubtract, 1);
}
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn bar_set_current_fuzz() {
    bar_fuzz(Function::BarSetCurrent, 2);
}
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn bar_drain_fuzz() {
    bar_fuzz(Function::BarDrain, 3);
}
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn bar_update_fuzz() {
    bar_fuzz(Function::BarUpdate, 4);
}

/// A bar method that is wrong in any one way fails the comparison.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn a_wrong_bar_method_is_caught() {
    type Fault = fn(&mut PpuContext, &mut [u64], &mut (u64, u64));
    fn byte(memory: &mut [u64], address: u32) {
        let mut bytes = memory[address as usize / 8].to_ne_bytes();
        bytes[address as usize % 8] ^= 1;
        memory[address as usize / 8] = u64::from_ne_bytes(bytes);
    }
    let faults: [(&str, Fault); 23] = [
        ("r3", |c, _, _| c.gpr[3] ^= 1), ("r3, high half", |c, _, _| c.gpr[3] ^= 1 << 32),
        ("r0", |c, _, _| c.gpr[0] ^= 1), ("r1", |c, _, _| c.gpr[1] ^= 16), ("r9", |c, _, _| c.gpr[9] ^= 1),
        ("r10", |c, _, _| c.gpr[10] ^= 1 << 63), ("r11", |c, _, _| c.gpr[11] ^= 1), ("r31", |c, _, _| c.gpr[31] ^= 1),
        ("f0", |c, _, _| c.fpr[0] = f64::from_bits(c.fpr[0].to_bits() ^ 1)),
        ("f13, sign", |c, _, _| c.fpr[13] = f64::from_bits(c.fpr[13].to_bits() ^ 1 << 63)),
        ("f31", |c, _, _| c.fpr[31] = f64::from_bits(c.fpr[31].to_bits() ^ 1)),
        ("CR7, overflow", |c, _, _| c.cr ^= 1), ("CR7, order", |c, _, _| c.cr ^= 0xC), ("CR6", |c, _, _| c.cr ^= 0x10),
        ("carry", |c, _, _| c.xer ^= 1 << 29), ("CTR", |c, _, _| c.ctr ^= 1), ("LR", |c, _, _| c.lr ^= 4),
        ("current", |_, m, _| byte(m, BAR + 0xF)), ("limit", |_, m, _| byte(m, BAR + 0x7)), ("fraction", |_, m, _| byte(m, BAR + 0x20)),
        ("the word after the bar", |_, m, _| byte(m, BAR + 0x24)), ("the stack", |_, m, _| byte(m, STACK.start + 0x800)),
        ("the order of accesses", |_, _, calls| calls.0 ^= 1),
    ];
    let mut random = Random(0xFA17_3054);
    let mut arena = bar_arena(&mut random);
    let mut caught = 0;
    for function in BAR_METHODS {
        for (name, fault) in faults {
            put_bar(&mut arena, BAR, [90_000, 80_000, 100, 320, 5f32.to_bits(), 3f32.to_bits(), 0]);
            let c = bar_context(&mut random, BAR, 1000, 0.1f32.into());
            arena.try_compare(function, &c, Access::Traced, Answers::default(), &mut |_, _, _, _| {}).unwrap();
            put_bar(&mut arena, BAR, [90_000, 80_000, 100, 320, 5f32.to_bits(), 3f32.to_bits(), 0]);
            let result = arena.try_compare(function, &c, Access::Traced, Answers::default(), &mut |c, memory, rust, calls| {
                if rust {
                    fault(c, memory, calls);
                }
            });
            assert!(result.is_err(), "{function:?} with a wrong {name} passed");
            caught += 1;
        }
    }
    println!("bar faults: {caught} caught");
    assert_eq!(caught, 4 * 23);
}

// ==== the manager =============================================================

const TOC: u32 = 0x30A8_C7B0;
const STATE: u32 = 0x30A9_5F70;
const CONFIG: u32 = STATE + 0x28;
const POOL: u32 = STATE + 0x54;
const HUD_COUNT: u32 = 0x30A2_4E5C;
const HUD_TABLE: u32 = 0x30AA_0404;
const HEALTH_UPGRADES: u32 = 0x30AB_958C;
const REGEN_UPGRADES: u32 = 0x30AB_959C;
const HERO: u32 = 0x30A2_AF54;
const CONFIG_ID: u32 = 0x30A1_5E9C;
const GAME_MODE: u32 = 0x30A2_595C;
const DAMAGE_TAKEN: u32 = 0x30AA_FD14;
const SAVED: [u32; 3] = [0x30A2_AF3C, 0x30AA_FD30, 0x30AB_00AC];
const FLAGS: u32 = 0x30A9_98D4;
const FLAG_COUNT: u32 = 0x30A9_99D0;

/// Made up, in low memory: the engine's tables, what they lead to, and objects.
const DESCRIPTORS: u32 = 0x1_0000;
const MESSAGE_TABLE: u32 = 0x1_0100;
const RESOURCE_TABLE: u32 = 0x1_0200;
const ENTITY_TABLE: u32 = 0x1_0300;
const CLOCK_TABLE: u32 = 0x1_0400;
const LIMITS: u32 = 0x1_0500;
const RESOURCE: u32 = 0x1_0600;
const RESOURCE_CONFIG: u32 = 0x1_0610;
const MANAGER: u32 = 0x1_0640;
const PAYLOADS: u32 = 0x1_0680; // 16 bytes for each level of calls
const WIDGET: u32 = 0x1_06C0;
const MANAGER_STACK: Range<u32> = 0x1_4000..0x1_8000;
const MEMORY_END: u32 = 0x30AB_A000;

/// All memory that is compared: everything but the stack.
const REGIONS: [Range<u32>; 18] = [
    0..8, DESCRIPTORS..0x1_0700,
    0x30A1_5E18..0x30A1_5E28, 0x30A1_5E98..0x30A1_5EA0, 0x30A2_4E50..0x30A2_4E60, 0x30A2_5958..0x30A2_5960,
    0x30A2_AF38..0x30A2_AF58, 0x30A4_D928..0x30A4_D9A0, 0x30A5_3A38..0x30A5_3A40, 0x30A8_4F20..0x30A8_4F28, 0x30A8_5248..0x30A8_5250,
    0x30A9_5F60..0x30A9_6010, 0x30A9_98C8..0x30A9_99D8, 0x30AA_0400..0x30AA_0408, 0x30AA_5120..0x30AA_5160,
    0x30AA_FD10..0x30AA_FD38, 0x30AB_00A8..0x30AB_00B0, 0x30AB_9580..0x30AB_95A8,
];

/// The engine's functions: a name, the table, the place in it, and how many
/// arguments they take. Their addresses are `ENGINE + index`.
const ENGINE: u32 = 0x4000_0000;
const ENGINE_FUNCTIONS: [(&str, u32, u32, usize); 9] = [
    ("Send", MESSAGE_TABLE, 0x00, 4), ("SendSized", MESSAGE_TABLE, 0x28, 6), ("GetConfig", MESSAGE_TABLE, 0x54, 2),
    ("FindResource", RESOURCE_TABLE, 0x20, 2), ("ResolveEntity", ENTITY_TABLE, 0x04, 2), ("EntityTimeScale", ENTITY_TABLE, 0x6C, 2),
    ("EntityUsesOwnTime", ENTITY_TABLE, 0x74, 2), ("EntityFlag78", ENTITY_TABLE, 0x78, 3), ("GetDelta", CLOCK_TABLE, 0x1C, 1),
];

const MESSAGES: [u32; 20] = [
    0x1B, 0x76, 0x3E8, 0x3E9, 0x3EA, 0x3EB, 0x3EC, 0x3ED, 0x3EE, 0x3EF, 0x3F0, 0x3F1, 0x3F2, 0x3F3, 0x3F4, 0x3F5,
    0x23B4_D9CB, 0x75A3_43C0, 0x96F2_DD1A, 0xCFEF_CB4D,
];
const OTHER_MESSAGES: [u32; 7] = [0x1A, 0x77, 0x3E7, 0x3F6, 0x75A3_43C1, 0, 0xFFFF_FFFF];

const FATAL: u32 = 0xFFFF_FFFF;

/// The game's memory. Nearly all of its 800 MB is never touched.
struct World {
    memory: Vec<u64>,
}

impl World {
    fn put<const N: usize>(&mut self, address: u32, bytes: [u8; N]) {
        for (i, byte) in bytes.into_iter().enumerate() {
            let at = address as usize + i;
            let mut word = self.memory[at / 8].to_ne_bytes();
            word[at % 8] = byte;
            self.memory[at / 8] = u64::from_ne_bytes(word);
        }
    }
    fn put32(&mut self, address: u32, value: u32) {
        self.put(address, value.to_be_bytes());
    }
    fn put_words(&mut self, address: u32, words: &[u32]) {
        for (i, &word) in words.iter().enumerate() {
            self.put32(address + 4 * i as u32, word);
        }
    }
    fn get32(&self, address: u32) -> u32 {
        let byte = |i: usize| self.memory[(address as usize + i) / 8].to_ne_bytes()[(address as usize + i) % 8];
        u32::from_be_bytes(std::array::from_fn(byte))
    }

    /// The fixture of the document's tables.
    fn new() -> Self {
        let mut world = Self { memory: vec![0; MEMORY_END as usize / 8] };
        // The constants the originals find everything through. Rust knows the addresses.
        let constants = 0x30A5_5928;
        world.put32(TOC - 0x788C, constants);
        for (offset, value) in [
            (0x8000, 0x30AA_5120), (0x7FFC, STATE), (0x7FF8, CONFIG_ID), (0x7FF4, 0x30AA_5148), (0x7FF0, HUD_COUNT),
            (0x7FEC, HUD_TABLE), (0x7FE8, 1f32.to_bits()), (0x7FE0, 0x30AB_9584), (0x7FD0, 0x30AA_515C), (0x7FBC, HERO),
            (0x7FB8, 0.1f32.to_bits()), (0x7FB0, STATE + 4), (0x7FAC, 0x30AA_5140), (0x7FA8, 0x30A2_4E50), (0x7FA4, GAME_MODE),
            (0x7FA0, 0x30A1_5E20), (0x7F9C, DAMAGE_TAKEN), (0x7F98, SAVED[0]), (0x7F94, SAVED[2] - 4), (0x7F90, SAVED[1] - 4),
        ] {
            world.put32(constants - offset, value);
        }
        world.put32(TOC - 0x7564, 0x30A5_BA14);
        world.put32(0x30A5_BA14 - 0x7FD8, 0x30A9_97B8);
        // The engine.
        world.put_words(0x30AA_5120, &[MESSAGE_TABLE]);
        world.put_words(0x30AA_5140, &[CLOCK_TABLE]);
        world.put_words(0x30AA_5148, &[RESOURCE_TABLE]);
        world.put_words(0x30AA_515C, &[ENTITY_TABLE]);
        for (i, (_, table, slot, _)) in ENGINE_FUNCTIONS.into_iter().enumerate() {
            let i = i as u32;
            world.put32(table + slot, DESCRIPTORS + 8 * i);
            world.put_words(DESCRIPTORS + 8 * i, &[ENGINE + i, 0x0070_0000 + i]);
        }
        // Limits: a table 12 bytes after the count, 0x18 bytes an entry.
        world.put32(LIMITS + 4, 12 << 16 | 1);
        world.put_words(LIMITS + 16, &[0x18, 90_000, 0, 0, 0, 360_000]);
        world.put_words(LIMITS + 16 + 0x18, &[0, 5_000, 0, 0, 0, 7_000]);
        world.put_words(LIMITS + 16 + 0x30, &[0, 300, 0, 0, 0, 100]);
        // A config that can be loaded, with other values.
        world.put32(RESOURCE, RESOURCE_CONFIG);
        world.put_words(RESOURCE_CONFIG, &[0x1C, 8, 12, 30f32.to_bits(), 0.25f32.to_bits(), 4f32.to_bits(), 2f32.to_bits()]);
        // Handles and counts.
        world.put32(0, 0x0BAD_0000);
        world.put32(WIDGET, 0x0011_0001);
        world.put32(HUD_COUNT, 12);
        world.put32(HUD_TABLE, WIDGET - 0x764);
        world.put32(HERO, 0x022B_0001);
        world.put32(CONFIG_ID, 0x1234);
        world.put32(0x30A2_4E50, 0x0044_0001);
        world.put32(0x30A1_5E20, 0x0055_0001);
        world.put32(DAMAGE_TAKEN, 100);
        world.put_words(HEALTH_UPGRADES, &[0, 4]);
        world.put_words(REGEN_UPGRADES, &[0, 2]);
        // The state.
        let (delay, time) = (3f32.to_bits(), 5f32.to_bits());
        world.put_words(STATE, &[1, 0x30A3_4E08, 90_000, 360_000, 90_000, 0, 10, time, delay, 0]);
        world.put_words(CONFIG, &[0x1C, 10, 20, 40f32.to_bits(), 0.15f32.to_bits(), delay, 1.5f32.to_bits()]);
        world.put32(STATE + 0x44, 10);
        world.put32(STATE + 0x78, 0x0066_0001);
        world.put32(STATE + 0x8C, 10);
        world.put_words(POOL, &[0x30A3_4E08, 100, 100, 0, 50, 0, 0, 0, 0]);
        world
    }

    fn regions(&self) -> Vec<Vec<u64>> {
        REGIONS.map(|r| self.memory[r.start as usize / 8..r.end as usize / 8].to_vec()).into()
    }
    fn restore(&mut self, regions: &[Vec<u64>]) {
        for (range, words) in REGIONS.into_iter().zip(regions) {
            self.memory[range.start as usize / 8..range.end as usize / 8].copy_from_slice(words);
        }
        self.memory[MANAGER_STACK.start as usize / 8..MANAGER_STACK.end as usize / 8].fill(0x5AA5_5AA5_5AA5_5AA5);
    }
}

/// Everything about one call of the engine that a callee could see, and that has
/// a meaning: not the scratch registers, and not LR.
#[derive(Clone, Debug, PartialEq)]
struct Call {
    name: &'static str,
    stack: u64,
    toc: u64,
    arguments: Vec<u64>,
    /// f1, where it is an argument.
    seconds: Option<u64>,
    payload: Vec<u8>,
    /// All memory but the stack, at this moment.
    memory: u64,
}

/// The engine and the rest of the game, for one run of one version.
struct Play {
    calls: Vec<Call>,
    /// Without: the answers below, and nothing else happens.
    random: Option<Random>,
    cutscene: u64,
    delta: f64,
    time_scale: f64,
    own_time: u64,
    /// How often the handler was called again, and how deep it is now.
    entered: u32,
    depth: u32,
}

impl Play {
    fn fixed() -> Self {
        Self { calls: vec![], random: None, cutscene: 0, delta: 0.1f32.into(), time_scale: 1.0, own_time: 0, entered: 0, depth: 0 }
    }
    fn random(seed: u64) -> Self {
        Self { random: Some(Random(seed)), ..Self::fixed() }
    }
}

fn play(play: &RefCell<Play>, m: &mut Machine, target: u32) {
    let (name, arguments) = match target {
        0x307873F4 => ("RequestState", 2),
        0x30829338 => ("OverdriveLasted", 0),
        0x308D3E00 => ("BaseOnMessage", 3),
        _ => {
            let (name, _, _, arguments) = ENGINE_FUNCTIONS[(target - ENGINE) as usize];
            (name, arguments)
        }
    };
    let arguments = m.c.gpr[3..3 + arguments].to_vec();
    let payload = match name {
        "Send" if arguments[3] != 0 => m.read::<1>(arguments[3] as u32).to_vec(),
        "SendSized" if arguments[3] != 0 => (0..arguments[4] as u32).map(|i| m.read::<1>(arguments[3] as u32 + i)[0]).collect(),
        _ => vec![],
    };
    let memory = REGIONS.into_iter().flat_map(|r| r.step_by(8)).fold(0u64, |hash, a| {
        (hash ^ u64::from_ne_bytes(m.read(a))).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29)
    });
    let seconds = (name == "OverdriveLasted").then(|| m.c.fpr[1].to_bits());
    let call = Call { name, stack: m.c.gpr[1], toc: m.c.gpr[2], arguments: arguments.clone(), seconds, payload, memory };

    let mut p = play.borrow_mut();
    p.calls.push(call);
    assert!(p.calls.len() < 1000, "it does not end");
    let (mut result, mut seconds) = match name {
        "Send" => (p.cutscene, None),
        "ResolveEntity" => (arguments[0], None),
        "GetConfig" => (LIMITS.into(), None),
        "EntityTimeScale" => (0, Some(p.time_scale)),
        "GetDelta" => (0, Some(p.delta)),
        "EntityUsesOwnTime" => (p.own_time, None),
        "FindResource" => {
            m.write32(arguments[1] as u32, 0x1C);
            (RESOURCE.into(), None)
        }
        "BaseOnMessage" => (0xABCD_0000_1111_2222, None),
        _ => (0, None),
    };
    if let Some(mut random) = p.random.take() {
        match name {
            "Send" => result = [0, 1, 1 << 32, 0xFFFF_FFFF][random.below(4) as usize],
            "ResolveEntity" if random.below(3) == 0 => result = 0x0333_0001,
            "GetConfig" | "BaseOnMessage" => result = high(&mut random, result as u32),
            "EntityUsesOwnTime" => result = [0, 1, 0x100, 0xFFFF_FF00, 0x80][random.below(5) as usize],
            "FindResource" => {
                m.write32(arguments[1] as u32, if random.below(4) == 0 { 0x18 } else { 0x1C });
                result = if random.below(5) == 0 { 0 } else { high(&mut random, RESOURCE) };
            }
            _ => {}
        }
        seconds = seconds.map(|_| double(&mut random));
        // Anyone may change anything while the manager waits.
        if random.below(2) == 0 {
            for _ in 0..random.below(3) + 1 {
                let (address, bytes) = change(&mut random);
                m.write::<4>(address & !3, {
                    let mut word = m.read::<4>(address & !3);
                    word[(address & 3) as usize..][..bytes.len()].copy_from_slice(&bytes);
                    word
                });
            }
            let count = m.read32(STATE);
            if m.read32(STATE + 0x4C) >= count {
                m.write32(STATE + 0x4C, count - 1);
            }
        }
        // And the cheats unlock upgrades there, whose message comes right here.
        let again = p.depth < 2 && random.below(12) == 0;
        if again {
            p.entered += 1;
            p.depth += 1;
            let payload = PAYLOADS + 16 * p.depth;
            for i in 0..2 {
                m.write32(payload + 4 * i, message_word(&mut random));
            }
            let mut c = m.c.clone();
            c.gpr[1] -= 0x400;
            c.gpr[2] = TOC.into();
            c.gpr[3] = MANAGER.into();
            c.gpr[4] = if random.below(2) == 0 { 0x23B4_D9CB } else { message(&mut random).into() };
            c.gpr[5] = payload.into();
            p.random = Some(random);
            drop(p);
            m.run(Function::HealthOnMessage, &mut c);
            p = play.borrow_mut();
            random = p.random.take().unwrap();
            p.depth -= 1;
            // What it left behind counts too.
            p.calls.push(Call { name: "returned", stack: c.gpr[1], toc: c.gpr[2], arguments: vec![c.gpr[3]], seconds: None, payload: vec![], memory: 0 });
        }
        p.random = Some(random);
    }
    // Whatever a callee may overwrite, it does.
    let mut garbage = Random(p.calls.len() as u64);
    for register in [0, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
        m.c.gpr[register] = garbage.next_u64();
    }
    m.c.fpr[..14].fill_with(|| f64::from_bits(garbage.next_u64()));
    m.c.cr = m.c.cr & 0x00FF_F000 | garbage.next_u64() as u32 & 0xFF00_0FFF;
    (m.c.ctr, m.c.lr, m.c.xer) = (garbage.next_u64(), garbage.next_u64(), garbage.next_u64() as u32);
    if (ENGINE..ENGINE + 0x100).contains(&target) {
        m.c.gpr[2] = garbage.next_u64(); // another module's
    }
    m.c.gpr[3] = result;
    if let Some(seconds) = seconds {
        m.c.fpr[1] = seconds;
    }
}

fn message(random: &mut Random) -> u32 {
    if random.below(10) == 0 {
        OTHER_MESSAGES[random.below(OTHER_MESSAGES.len() as u32) as usize]
    } else {
        MESSAGES[random.below(MESSAGES.len() as u32) as usize]
    }
}

/// A word for a payload that suits any message: an amount, a category, a flag in
/// its first byte, a time.
fn message_word(random: &mut Random) -> u32 {
    match random.below(8) {
        0..3 => number(random, 90_000),
        3 => random.below(4),
        4 => random.below(3) << 24,
        5 => single(random),
        _ => random.below(100_000),
    }
}

/// One change of state: an address and the bytes for it. Never one that makes
/// the original run for hours: it takes `active_bar < bar_count` on trust.
fn change(random: &mut Random) -> (u32, Vec<u8>) {
    let word = |address, value: u32| (address, value.to_be_bytes().to_vec());
    let bar = STATE + 4 + 0x24 * random.below(3);
    match random.below(24) {
        0 => word(STATE, random.below(3) + 1),
        1 => word(STATE + 0x4C, random.below(3)), // checked afterwards
        2 | 3 => word(bar + 0x4, number(random, 90_000)),
        4..6 => word(bar + 0xC, number(random, 90_000)),
        6 => word(CONFIG + 4 + 4 * random.below(2), random.below(1000)),
        7..10 => word(CONFIG + 12 + 4 * random.below(4), single(random)),
        10 => word(STATE + 0x44, random.below(1000)),
        11 | 12 => (STATE + 0x48, vec![random.below(3) as u8]),
        13 => word(STATE + 0x8C, random.below(1000)),
        14 => (STATE + 0x7D, vec![random.below(2) as u8]),
        15 => (STATE + 0x88, vec![random.below(2) as u8]),
        16 => word(STATE + 0x80 + 4 * [0, 1, 4][random.below(3) as usize], single(random)),
        17 => word(HERO, [0x022B_0001, 0x0333_0001, 0xFFFF_FFFF][random.below(3) as usize]),
        18 => (MANAGER + 0x3D, vec![[0, 1, 0xFF][random.below(3) as usize]]),
        19 => word(HUD_COUNT, [0, 11, 12, 0xFFFF_FFFF][random.below(4) as usize]),
        20 => word([HEALTH_UPGRADES, REGEN_UPGRADES][random.below(2) as usize] + 4 * random.below(2), random.below(6)),
        21 => word(GAME_MODE, random.below(2) + 2),
        22 => word(FLAGS + 8 * random.below(3), [0, 0, 1][random.below(3) as usize]),
        _ => word(PAYLOADS + 4 * random.below(2), message_word(random)),
    }
}

fn manager_context(random: &mut Random) -> PpuContext {
    let mut c = random.context();
    c.fpr.fill_with(|| f64::from_bits(random.next_u64()));
    c.gpr[1] = (MANAGER_STACK.end - 0x100).into();
    c.gpr[2] = TOC.into();
    c.gpr[3] = high(random, MANAGER);
    c
}

/// Changes what a version left, before it is compared: registers, memory, calls,
/// and where it stored.
type Harm<'a> = &'a dyn Fn(&mut PpuContext, &mut World, &mut Vec<Call>, &mut Vec<u32>);

/// What both versions did, if it was the same. Memory is left as they left it.
struct Outcome {
    c: PpuContext,
    calls: Vec<Call>,
    entered: u32,
}

/// Runs both versions from the same state, with the same engine.
fn try_compare(world: &mut World, function: Function, c: &PpuContext, traced: bool, god: bool, script: &dyn Fn() -> Play, harm: Option<Harm>) -> Result<Outcome, String> {
    let before = world.regions();
    let mut run = |rust: bool| {
        world.restore(&before);
        let mut c = c.clone();
        let state = RefCell::new(script());
        let engine = |m: &mut Machine, target: u32| play(&state, m, target);
        let mut stores = call_with_engine(function, &mut c, &mut world.memory, rust, Setting { engine: &engine, traced, god });
        stores.retain(|address| !MANAGER_STACK.contains(address));
        let Play { mut calls, entered, .. } = state.into_inner();
        if let Some(harm) = harm && rust {
            harm(&mut c, world, &mut calls, &mut stores);
        }
        (c, calls, stores, world.regions(), entered)
    };
    let (original, rust) = (run(false), run(true));
    for i in 0..original.1.len().max(rust.1.len()) {
        if rust.1.get(i) != original.1.get(i) {
            return Err(format!("call {i} differs: {:x?}, original {:x?}", rust.1.get(i), original.1.get(i)));
        }
    }
    for ((range, rust), original) in REGIONS.into_iter().zip(&rust.3).zip(&original.3) {
        if let Some(i) = (0..rust.len()).find(|&i| rust[i] != original[i]) {
            let at = range.start as usize + i * 8;
            return Err(format!("memory differs at {at:#x}: {:x?}, original {:x?}", rust[i].to_ne_bytes(), original[i].to_ne_bytes()));
        }
    }
    if rust.2 != original.2 {
        let only = |a: &[u32], b: &[u32]| a.iter().filter(|x| !b.contains(x)).map(|x| format!("{x:#x}")).collect::<Vec<_>>();
        return Err(format!("stores differ: only Rust {:?}, only the original {:?}", only(&rust.2, &original.2), only(&original.2, &rust.2)));
    }
    // The registers a caller may use: those the ABI keeps, and the result.
    let mut masked = original.0.clone();
    for register in [0, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
        masked.gpr[register] = rust.0.gpr[register];
    }
    if !matches!(function, Function::HealthHeal | Function::HealthOnMessage | Function::HealthOnMessageHooked) {
        masked.gpr[3] = rust.0.gpr[3];
    }
    masked.fpr[..14].copy_from_slice(&rust.0.fpr[..14]);
    masked.cr = original.0.cr & 0x00FF_F000 | rust.0.cr & 0xFF00_0FFF;
    (masked.ctr, masked.xer) = (rust.0.ctr, rust.0.xer);
    if let Some(register) = difference(&rust.0, &masked) {
        return Err(format!("registers differ: {register}"));
    }
    for (name, kept) in [("r1", rust.0.gpr[1] == c.gpr[1]), ("r2", rust.0.gpr[2] == c.gpr[2]), ("LR", rust.0.lr == c.lr)] {
        if !kept {
            return Err(format!("{name} is not kept"));
        }
    }
    Ok(Outcome { c: rust.0, calls: rust.1, entered: rust.4 })
}

/// The messages among the calls, in words.
fn sends(calls: &[Call]) -> String {
    let mut names = vec![];
    for call in calls.iter().filter(|c| c.name.starts_with("Send")) {
        let (to, id) = (call.arguments[0] as u32, call.arguments[2] as u32);
        names.push(match (call.name, to, id) {
            ("Send", 0x0011_0001, 0x7AA2_777B) => "Update".into(),
            ("SendSized", 0x0011_0001, 0x8D1A_8AF6) => format!("Critical {}", call.payload[0]),
            ("SendSized", 0x0011_0001, 0x95F1_5709) => "SetInstantUpdate".into(),
            ("SendSized", 0x022B_0001, 0xF379_CD47) => "OverdriveModeStart".into(),
            ("SendSized", 0x022B_0001, 0xBF5B_33E2) => "OverdriveModeStop".into(),
            ("Send", 0x0044_0001, 0x3F3) => "Ask".into(),
            ("Send", 0x0066_0001, 0x3F0) => format!("Stop {}", call.payload[0]),
            ("SendSized", 0x0055_0001, 0x3E8) => format!("Reminder {:?}", call.payload),
            other => format!("{other:x?}"),
        });
    }
    names.join(", ")
}

const CURRENT: u32 = STATE + 0x10;
const REGEN: u32 = STATE + 0x18;
const TIME: u32 = STATE + 0x1C;
const ACTIVE: u32 = STATE + 0x7C; // the word whose second byte says that the overdrive is on
const HOLD: u32 = STATE + 0x88; // whose first byte it is
const APPLIED: u32 = STATE + 0x8C;
const CRITICAL: u32 = MANAGER + 0x3C; // whose second byte it is

/// Runs one row of a table: the words changed at first, a message with two words
/// of payload, the words that have to be different after it, all others being the
/// same, and the messages sent.
fn row(name: &str, function: Function, god: bool, start: &[(u32, u32)], [id, amount, second]: [u32; 3], after: &[(u32, u32)], expected: &str) -> Outcome {
    thread_local!(static WORLD: RefCell<Option<World>> = const { RefCell::new(None) });
    WORLD.with_borrow_mut(|world| {
        // Making one is slow only because it is so large.
        let fixture = world.get_or_insert_with(World::new).regions();
        let world = world.as_mut().unwrap();
        for &(address, value) in start {
            world.put32(address, value);
        }
        world.put_words(PAYLOADS, &[amount, second]);
        let before = world.regions();
        let mut c = manager_context(&mut Random(id.into()));
        (c.gpr[4], c.gpr[5]) = (high(&mut Random(1), id), PAYLOADS.into());
        c.fpr[1] = f64::from(f32::from_bits(amount));
        let outcome = try_compare(world, function, &c, true, god, &Play::fixed, None).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(sends(&outcome.calls), expected, "{name}");
        if function != Function::HealthUpdate {
            let last = outcome.calls.last().unwrap();
            assert_eq!((last.name, &last.arguments[..]), ("BaseOnMessage", &[MANAGER.into(), id.into(), PAYLOADS.into()][..]), "{name}");
            assert_eq!(outcome.calls.iter().filter(|c| c.name == "BaseOnMessage").count(), 1, "{name}");
            assert_eq!(outcome.c.gpr[3], 0x1111_2222, "{name}: the answer");
        }
        let result = world.regions();
        world.restore(&before);
        for &(address, value) in after {
            world.put32(address, value);
        }
        for (range, (got, wanted)) in REGIONS.into_iter().zip(result.iter().zip(world.regions())) {
            for i in 0..got.len() {
                let at = range.start + 8 * i as u32;
                assert_eq!(got[i].to_ne_bytes(), wanted[i].to_ne_bytes(), "{name}: the 8 bytes at {at:#x} (state + {:#x})", at.wrapping_sub(STATE));
            }
        }
        world.restore(&fixture);
        outcome
    })
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn message_table() {
    const HEAL: u32 = 0x3EB;
    const DAMAGE: u32 = 0x3EC;
    const TOTAL: u32 = 0xCFEF_CB4D;
    const UPGRADE: u32 = 0x23B4_D9CB;
    const START: u32 = 0x3EF;
    const STOP: u32 = 0x3F0;
    let pool = |current| (POOL + 0xC, current);
    let one = 1f32.to_bits();
    let two = 2f32.to_bits();
    let is_critical = |yes: u32| (CRITICAL, yes << 16);
    let regen = |v| [(REGEN, v), (APPLIED, v)];
    let died = |yes: u32| (PAYLOADS + 4, yes << 24);
    let left = |amount| (PAYLOADS, amount);
    /// A row: its name, what is different at first, the message, what is different afterwards, what is sent.
    type Row<'a> = (&'a str, Vec<(u32, u32)>, [u32; 3], Vec<(u32, u32)>, &'a str);
    let saved = SAVED.map(|a| (a, 0xFFFF_FFFF));
    let hurt = |current, taken: u32| vec![(CURRENT, current), (TIME, 0), (DAMAGE_TAKEN, 100u32.wrapping_add(taken))];
    let with = |mut a: Vec<(u32, u32)>, b: &[(u32, u32)]| { a.extend(b); a };
    let low = |regeneration| [regen(regeneration)[0], regen(regeneration)[1], is_critical(1)];
    let high = [regen(10)[0], regen(10)[1], is_critical(0)];
    let was_low = [regen(400)[1], is_critical(1), regen(400)[0]];
    let rows: Vec<Row> = vec![
        ("damage", vec![], [DAMAGE, 1000, 0], with(hurt(89_000, 1000), &[left(0)]), "Update"),
        ("down to 15 percent", vec![], [DAMAGE, 76_500, 0], with(hurt(13_500, 76_500), &[left(0)]), "Update"),
        ("below 15 percent", vec![], [DAMAGE, 76_501, 0], with(with(hurt(13_499, 76_501), &[left(0)]), &low(400)), "Update, Critical 1"),
        ("boosted", vec![(STATE + 0x48, 1 << 24)], [DAMAGE, 80_000, 0], with(with(hurt(10_000, 80_000), &[left(0)]), &low(600)), "Update, Critical 1"),
        ("one left", vec![], [DAMAGE, 89_999, 0], with(with(hurt(1, 89_999), &[left(0)]), &low(400)), "Update, Critical 1"),
        ("exactly dead", vec![], [DAMAGE, 90_000, 0], with(with(hurt(0, 90_000), &[left(0), died(1)]), &low(400)), "Update, Critical 1"),
        ("more than dead", vec![], [DAMAGE, 90_001, 0], with(with(hurt(0, 90_001), &[left(1), died(1)]), &low(400)), "Update, Critical 1"),
        ("fatal fall", vec![], [DAMAGE, FATAL, 0], with(with(hurt(0, FATAL), &[left(0xFFFE_A06F), died(1)]), &low(400)), "Update, Critical 1"),
        ("fatal fall of the dead", vec![(CURRENT, 0), is_critical(1)], [DAMAGE, FATAL, 0],
            with(with(hurt(0, FATAL), &[died(1)]), &regen(400)), "Update"),
        ("no damage", vec![], [DAMAGE, 0, 0xFF00_0000], vec![died(0)], "Update"),
        ("damage leaves the bytes after died", vec![], [DAMAGE, 0, 0xFF12_3456], vec![(PAYLOADS + 4, 0x0012_3456)], "Update"),
        ("heal", vec![(CURRENT, 89_000)], [HEAL, 500, 0], vec![(CURRENT, 89_500)], "Update"),
        ("heal too much", vec![(CURRENT, 89_000)], [HEAL, 5000, 0], vec![(CURRENT, 90_000)], "Update"),
        ("heal nothing", vec![(CURRENT, 89_000)], [HEAL, 0, 0], vec![], "Update"),
        ("heal the dead", vec![(CURRENT, 0), is_critical(1)], [HEAL, 5000, 0], vec![], ""),
        ("heal by the other", with(vec![(CURRENT, 10_000)], &was_low), [0x3F1, 5000, 0], with(vec![(CURRENT, 15_000)], &high), "Update, Critical 0"),
        ("set all", with(vec![(CURRENT, 0)], &was_low), [TOTAL, 100_000, 0], with(vec![(CURRENT, 90_000)], &high), "Update, Critical 0, SetInstantUpdate"),
        ("set nothing", vec![], [TOTAL, 0, 0], with(vec![(CURRENT, 0)], &low(400)), "Update, Critical 1, SetInstantUpdate"),
        ("full heal", with(vec![(CURRENT, 5)], &was_low), [0x75A3_43C0, 0, 0], with(vec![(CURRENT, 90_000), (TIME, 0)], &high), "Update, Critical 0"),
        ("get", vec![(CURRENT, 1234)], [0x96F2_DD1A, 0, 0], vec![left(1234)], ""),
        ("two of four upgrades", vec![(CURRENT, 5), (HEALTH_UPGRADES, 2)], [UPGRADE, 1, 0],
            with(vec![(STATE + 8, 225_000), (CURRENT, 225_000), (TIME, 0)], &saved), "Update"),
        ("five of four", vec![(CURRENT, 5), (HEALTH_UPGRADES, 5)], [UPGRADE, 1, 0],
            with(vec![(STATE + 8, 360_000), (CURRENT, 360_000), (TIME, 0)], &saved), "Update"),
        ("no upgrades exist", vec![(CURRENT, 5), (HEALTH_UPGRADES + 4, 0)], [UPGRADE, 1, 0], with(vec![(CURRENT, 90_000), (TIME, 0)], &saved), "Update"),
        ("faster regeneration", vec![(REGEN_UPGRADES, 1)], [UPGRADE, 3, 0], with(vec![(STATE + 0x44, 15)], &regen(15)), ""),
        ("another upgrade", vec![], [UPGRADE, 2, 0], vec![], ""),
        ("overdrive with nothing", vec![], [START, 0, 0], vec![], ""),
        ("overdrive", vec![pool(100), (STATE + 0x80, one)], [START, 0, 0], vec![(ACTIVE, 1 << 16), (STATE + 0x80, 0)], "OverdriveModeStart"),
        ("overdrive, held", vec![pool(100), (STATE + 0x80, one)], [START, 1 << 24, 0],
            vec![(ACTIVE, 1 << 16), (STATE + 0x80, 0), (HOLD, 1 << 24), pool(95)], "OverdriveModeStart"),
        ("stop too early", vec![(ACTIVE, 1 << 16), (STATE + 0x80, one), (STATE + 0x84, two)], [STOP, 1 << 24, 0], vec![], ""),
        ("stop early", vec![(ACTIVE, 1 << 16), (HOLD, 1 << 24), (STATE + 0x80, one), (STATE + 0x84, two)], [STOP, 0, 0],
            vec![(ACTIVE, 0), (HOLD, 0)], "OverdriveModeStop"),
        ("stop at a NaN", vec![(ACTIVE, 1 << 16), (STATE + 0x80, 0x7FC0_0000), (STATE + 0x84, two)], [STOP, 1 << 24, 0], vec![(ACTIVE, 0)], "OverdriveModeStop"),
        ("stop what is not on", vec![(HOLD, 1 << 24)], [STOP, 0, 0], vec![], ""),
        ("energy", vec![pool(20)], [0x3F2, 150, 0], vec![pool(100)], ""),
        ("a pool", vec![(POOL + 0x14, 7), pool(20)], [0x3ED, 500, 25],
            vec![(STATE + 0x50, 1 << 24), (POOL + 4, 500), (POOL + 0x10, 25), (POOL + 0x14, 0)], ""),
        ("no pool", vec![(STATE + 0x50, 1 << 24)], [0x3EE, 0, 0], vec![(STATE + 0x50, 0)], ""),
        ("boost", vec![], [0x3F3, 0, 0], vec![(STATE + 0x48, 1 << 24)], ""),
        ("no boost", vec![(STATE + 0x48, 1 << 24)], [0x3F4, 0, 0], vec![(STATE + 0x48, 0)], ""),
        ("shortest overdrive", vec![], [0x3F5, two, 0], vec![(STATE + 0x84, two)], ""),
        ("load a config", vec![], [0x3EA, 77, 0], vec![
            (CONFIG_ID, 77), (CONFIG + 4, 8), (CONFIG + 8, 12), (CONFIG + 12, 30f32.to_bits()), (CONFIG + 16, 0.25f32.to_bits()),
            (CONFIG + 20, 4f32.to_bits()), (CONFIG + 24, 2f32.to_bits()),
        ], ""),
        ("load no config", vec![], [0x3EA, 0xFFFF_FFFF, 0], vec![(CONFIG_ID, 0xFFFF_FFFF)], ""),
        ("load a config of another size", vec![(RESOURCE_CONFIG, 0x18)], [0x3EA, 77, 0], vec![(CONFIG_ID, 77)], ""),
        ("limits again", vec![(STATE + 8, 225_000)], [0x1B, 0, 0], vec![(STATE + 8, 90_000)], ""),
        ("config again", vec![(REGEN_UPGRADES, 1)], [0x76, 0, 0], with(vec![
            (CONFIG + 4, 8), (CONFIG + 8, 12), (CONFIG + 12, 30f32.to_bits()), (CONFIG + 16, 0.25f32.to_bits()),
            (CONFIG + 20, 4f32.to_bits()), (CONFIG + 24, 2f32.to_bits()), (STATE + 0x44, 10), (STATE + 0x20, 4f32.to_bits()),
        ], &[(REGEN, 8)]), ""), // 10 is what was applied before: the bar stays at the base
        ("enable", vec![], [0x3E8, 0, 0], vec![], ""),
        ("disable", vec![], [0x3E9, 0, 0], vec![], ""),
        ("unknown", vec![], [0x77, 0, 0], vec![], ""),
    ];
    for (name, start, message, after, sent) in &rows {
        let outcome = row(name, Function::HealthOnMessage, false, start, *message, after, sent);
        let states: Vec<_> = outcome.calls.iter().filter(|c| c.name == "RequestState").map(|c| c.arguments.clone()).collect();
        let wanted = match message[0] { 0x3E8 => vec![vec![MANAGER.into(), 1]], 0x3E9 => vec![vec![MANAGER.into(), 0]], _ => vec![] };
        assert_eq!(states, wanted, "{name}");
    }
    let seen: std::collections::BTreeSet<_> = rows.iter().map(|r| r.2[0]).collect();
    assert!(MESSAGES.iter().all(|id| seen.contains(id)), "every message has a row");
    println!("messages: {} rows", rows.len());
}

/// God Mode is `cheats.mm`'s own `health_hook`, around the version under test.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn god_mode_and_the_fatal_fall() {
    let died = (PAYLOADS + 4, 1 << 24);
    let mut rows = 0;
    let mut hit = |name: &str, god: bool, start: &[(u32, u32)], amount: u32, after: &[(u32, u32)], sent: &str| {
        row(name, Function::HealthOnMessageHooked, god, start, [0x3EC, amount, 0], after, sent);
        rows += 1;
    };
    for amount in [0, 1, 1000, 90_000, 90_001, 0x7FFF_FFFF, 0x8000_0000, FATAL - 1] {
        hit("a hit with God Mode", true, &[], amount, &[(PAYLOADS, 0)], "Update");
    }
    // A critical bar stays critical, and an empty one empty: still alive for the game.
    hit("critical, with God Mode", true, &[(CURRENT, 5)], 1000, &[(PAYLOADS, 0), (CRITICAL, 1 << 16), (REGEN, 400), (APPLIED, 400)], "Update, Critical 1");
    hit("a hit without", false, &[], 1000, &[(PAYLOADS, 0), (CURRENT, 89_000), (TIME, 0), (DAMAGE_TAKEN, 1100)], "Update");
    for god in [false, true] {
        let fallen = [(CURRENT, 0), (TIME, 0), (DAMAGE_TAKEN, 99), (REGEN, 400), (APPLIED, 400), (CRITICAL, 1 << 16), died];
        for health in [90_000, 1, 89_999] {
            let mut after = fallen.to_vec();
            after.push((PAYLOADS, FATAL - health));
            hit("a fatal fall", god, &[(CURRENT, health)], FATAL, &after, "Update, Critical 1");
        }
        hit("a fatal fall at no health", god, &[(CURRENT, 0)], FATAL, &fallen, "Update, Critical 1");
        hit("a fatal fall at no health, critical", god, &[(CURRENT, 0), (CRITICAL, 1 << 16)], FATAL, &fallen, "Update");
        // The most a bar can hold.
        let start = [(CURRENT, FATAL), (STATE + 8, FATAL)];
        hit("a fatal fall with all the health there is", god, &start, FATAL, &[&fallen[..], &[(PAYLOADS, 0)]].concat(), "Update, Critical 1");
    }
    // God Mode only looks at damage.
    row("heal with God Mode", Function::HealthOnMessageHooked, true, &[(CURRENT, 1000), (CRITICAL, 1 << 16), (APPLIED, 400), (REGEN, 400)],
        [0x3EB, 500, 0], &[(CURRENT, 1500)], "Update");
    println!("God Mode: {} rows", rows + 1);
    assert_eq!(rows, 22);
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn update_table() {
    let tenth = 0x3DCC_CCCD;
    let pool = |current| (POOL + 0xC, current);
    let on = (ACTIVE, 1 << 16);
    let (time, total) = ((STATE + 0x80, tenth), (STATE + 0x90, tenth));
    let run = |name, start: &[(u32, u32)], seconds: f32, after: &[(u32, u32)], sent: &str| {
        row(name, Function::HealthUpdate, false, start, [0, seconds.to_bits(), 0], after, sent)
    };
    let quiet = run("full health", &[], 0.1, &[], "");
    assert_eq!(quiet.calls.len(), 1, "only GetConfig");
    run("dead", &[(CURRENT, 0)], 0.1, &[], "");
    run("regenerates", &[(CURRENT, 80_000)], 0.1, &[(CURRENT, 80_001), (TIME, 0x40A3_3333)], "Update");
    let drained = run("overdrive", &[pool(100), on], 0.5, &[pool(95), time, total], "Ask");
    let lasted: Vec<_> = drained.calls.iter().filter_map(|c| c.seconds).collect();
    assert_eq!(lasted, [f64::from(0.1f32).to_bits()], "told how long it has lasted");
    run("overdrive runs out", &[pool(3), on], 0.5, &[pool(0), time, total], "Ask, Stop 0");
    run("runs out in mode 3", &[pool(3), on, (GAME_MODE, 3)], 0.5, &[pool(0), time, total], "Ask, Reminder [0, 0, 0, 6], Stop 0");
    run("held with nothing", &[on, (HOLD, 1 << 24)], 0.5, &[time, total], "Ask");
    let frozen = run("frozen", &[pool(100), on, (FLAG_COUNT, 2), (FLAGS + 8, 1)], 0.5, &[time], "Ask");
    assert!(frozen.calls.iter().all(|c| c.name != "OverdriveLasted"));
    run("no hero", &[pool(100), on, (HERO, 0xFFFF_FFFF)], 0.5, &[pool(95), time, total], "Ask");
}

const FUZZED: [Function; 9] = [
    Function::HealthOnMessage, Function::HealthOnMessageHooked, Function::HealthUpdate, Function::HealthHeal, Function::HealthSetTotal,
    Function::HealthDamage, Function::HealthApplyRegenUpgrade, Function::HealthEnterState1, Function::HealthOnInit,
];

/// How often things happened, so a test that no longer gets anywhere is noticed.
#[derive(Default, Debug)]
struct Reached {
    cases: u32,
    calls: u64,
    critical: u32,
    died: u32,
    entered: u32,
    stopped: u32,
    reminders: u32,
    messages: std::collections::BTreeMap<u32, u32>,
}

/// Any state, any message, and an engine that does anything.
fn manager_fuzz(seed: u64) {
    let mut world = World::new();
    let fixture = world.regions();
    let mut random = Random(seed);
    let mut reached = Reached::default();
    let cases = if cfg!(debug_assertions) { 6_000 } else { 60_000 };
    for i in 0..cases {
        world.restore(&fixture);
        // The original trusts these: see `change`. A bar after the first lies on the config.
        let bars = [1, 1, 1, 2, 3][random.below(5) as usize];
        for _ in 0..random.below(24) {
            let (address, bytes) = change(&mut random);
            for (i, byte) in bytes.into_iter().enumerate() {
                world.put(address + i as u32, [byte]);
            }
        }
        world.put32(STATE, bars);
        world.put32(STATE + 0x4C, random.below(bars));
        world.put32(POOL + 0xC, number(&mut random, 100));
        world.put32(POOL + 0x10, number(&mut random, 100));
        world.put_words(FLAG_COUNT, &[random.below(4)]);
        if random.below(2) == 0 {
            world.put(STATE + 0x7D, [1]);
        }
        let entries = random.below(3) + 1;
        world.put32(LIMITS + 4, 12 << 16 | entries);
        for entry in 0..3 {
            if random.below(4) == 0 {
                world.put32(LIMITS + 16 + 0x18 * entry + 4, number(&mut random, 90_000));
                world.put32(LIMITS + 16 + 0x18 * entry + 0x14, number(&mut random, 90_000));
            }
        }
        for word in 1..7 {
            let value = if word < 3 { random.below(1000) } else { single(&mut random) };
            world.put32(RESOURCE_CONFIG + 4 * word, value);
        }
        world.put32(CONFIG_ID, [77, 0xFFFF_FFFF][random.below(2) as usize]);
        world.put_words(PAYLOADS, &[message_word(&mut random), message_word(&mut random)]);

        let function = FUZZED[if random.below(2) == 0 { 0 } else { random.below(9) as usize }];
        let mut c = manager_context(&mut random);
        let (mut id, damage, regular) = (message(&mut random), random.below(3) == 0, i % 8 == 0);
        match function {
            Function::HealthOnMessage | Function::HealthOnMessageHooked => {
                if damage {
                    id = 0x3EC;
                }
                c.gpr[4] = high(&mut random, id);
                c.gpr[5] = high(&mut random, PAYLOADS);
                *reached.messages.entry(id).or_default() += 1;
            }
            Function::HealthDamage => c.gpr[4] = high(&mut random, PAYLOADS),
            _ => {
                let amount = number(&mut random, 90_000);
                c.gpr[4] = high(&mut random, amount);
            }
        }
        c.fpr[1] = double(&mut random);
        let (traced, god, seed) = (random.below(4) != 0, random.below(2) == 0, random.next_u64());
        let script = || if regular { Play::fixed() } else { Play::random(seed) };
        let outcome = try_compare(&mut world, function, &c, traced, god, &script, None)
            .unwrap_or_else(|e| panic!("{i}: {function:?}, message {id:#x}, {bars} bars, traced {traced}, God Mode {god}, regular {regular}: {e}"));

        reached.cases += 1;
        reached.calls += outcome.calls.len() as u64;
        reached.entered += outcome.entered;
        let has = |id: u64| u32::from(outcome.calls.iter().any(|c| c.name.starts_with("Send") && c.arguments[2] == id));
        reached.critical += has(0x8D1A_8AF6);
        reached.stopped += has(0x3F0);
        reached.reminders += has(0x3E8);
        reached.died += u32::from(id == 0x3EC && function == Function::HealthOnMessage && world.get32(PAYLOADS + 4) >> 24 == 1);
    }
    println!("manager: {reached:?}");
    let least = cases / 400;
    assert!([reached.critical, reached.died, reached.entered, reached.stopped, reached.reminders].iter().all(|&n| n > least), "{reached:?}");
    assert!(MESSAGES.iter().all(|id| reached.messages.get(id).is_some_and(|&n| n > least / 2)), "{reached:?}");
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn manager_fuzz_1() {
    manager_fuzz(0x3054_DBE4);
}
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn manager_fuzz_2() {
    manager_fuzz(0x3054_C280);
}

/// Setting up with no bars at all, which only that function survives.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn init_without_bars() {
    let mut world = World::new();
    world.put32(LIMITS + 4, 12 << 16);
    let c = manager_context(&mut Random(5));
    let outcome = try_compare(&mut world, Function::HealthOnInit, &c, true, false, &Play::fixed, None).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(world.get32(STATE), 0);
    let names: Vec<_> = outcome.calls.iter().map(|c| c.name).collect();
    assert_eq!(names, ["GetConfig", "GetConfig", "EntityFlag78"]);
}

/// A manager that is wrong in any one way fails the comparison.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn a_wrong_manager_is_caught() {
    let mut world = World::new();
    let fixture = world.regions();
    let flip = |world: &mut World, address: u32| world.put32(address, world.get32(address) ^ 1);
    let faults: [(&str, &str, Harm); 24] = [
        ("a missing call", "call", &|_, _, calls, _| { calls.remove(0); }),
        ("an extra call", "call", &|_, _, calls, _| { let last = calls.last().unwrap().clone(); calls.push(last); }),
        ("the order of calls", "call", &|_, _, calls, _| calls.swap(0, 1)),
        ("a receiver", "call", &|_, _, calls, _| calls[0].arguments[0] ^= 1),
        ("the high half of an argument", "call", &|_, _, calls, _| calls[0].arguments[2] |= 1 << 32),
        ("a payload", "call", &|_, _, calls, _| calls[1].payload[0] ^= 1),
        ("state at a call", "call", &|_, _, calls, _| calls[1].memory ^= 1),
        ("the stack pointer at a call", "call", &|_, _, calls, _| calls[0].stack ^= 16),
        ("r2 at a call", "call", &|_, _, calls, _| calls[0].toc ^= 1),
        ("current", "memory", &|_, w, _, _| flip(w, CURRENT)),
        ("regeneration", "memory", &|_, w, _, _| flip(w, REGEN)),
        ("died", "memory", &|_, w, _, _| flip(w, PAYLOADS + 4)),
        ("the amount left", "memory", &|_, w, _, _| flip(w, PAYLOADS)),
        ("the damage counter", "memory", &|_, w, _, _| flip(w, DAMAGE_TAKEN)),
        ("a neighbour of the state", "memory", &|_, w, _, _| flip(w, STATE + 0x94)),
        ("a store of what was there", "stores", &|_, _, _, stores| stores.push(STATE)),
        ("a far store", "stores", &|_, _, _, stores| stores.push(0x2000_0000)),
        ("a store that is not made", "stores", &|_, _, _, stores| { stores.pop(); }),
        ("the answer", "registers", &|c, _, _, _| c.gpr[3] ^= 1),
        ("the answer's high half", "registers", &|c, _, _, _| c.gpr[3] ^= 1 << 40),
        ("r14", "registers", &|c, _, _, _| c.gpr[14] ^= 1),
        ("f31", "registers", &|c, _, _, _| c.fpr[31] = -c.fpr[31]),
        ("CR4", "registers", &|c, _, _, _| c.cr ^= 0x1000),
        ("LR", "registers", &|c, _, _, _| c.lr ^= 4),
    ];
    let mut c = manager_context(&mut Random(7));
    (c.gpr[4], c.gpr[5]) = (0x3EC, PAYLOADS.into());
    for amount in [90_000, FATAL] {
        for (name, part, fault) in faults {
            for harm in [None, Some(fault)] {
                world.restore(&fixture);
                world.put_words(PAYLOADS, &[amount, 0]);
                let result = try_compare(&mut world, Function::HealthOnMessage, &c, true, false, &Play::fixed, harm);
                match (harm, result) {
                    (None, Ok(_)) => {}
                    (Some(_), Err(error)) => assert!(error.contains(part), "a wrong {name}: {error}"),
                    (None, Err(error)) => panic!("unharmed: {error}"),
                    (Some(_), Ok(_)) => panic!("a wrong {name} passed"),
                }
            }
        }
    }
    println!("manager faults: {} caught", 2 * faults.len());
}
