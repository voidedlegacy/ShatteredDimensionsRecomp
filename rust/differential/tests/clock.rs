//! EBOOT `0x474FF0`, the frame clock: Rust against the recompiled original, with
//! the timebase and the sleep under the test's control.
#![cfg_attr(not(have_recompiled), allow(dead_code, unused_imports))]

use differential::harness::{Access, Answers, Arena, Calls, Function};
use differential::{PpuContext, Random};

const APP: u32 = 0x0002_0000;
const STACK: u32 = 0x0003_0800;
const LIMITS: u32 = 0x0047_4FE0;
const SHORTEST: u32 = LIMITS + 4; // the one port/frame_rate.cpp writes
const TICK_SECONDS: u32 = 0x0078_D10C;

const TICKS_PER_SECOND: f64 = 79_800_000.0;
/// What the port sets the shortest step to: at 30 and 60, and at 120 and uncapped.
const FLOOR_30_60: f32 = 1.0 / 120.0;
const FLOOR_120_UNCAPPED: f32 = 1.0 / 1000.0;

/// The memory it uses, with the constants as they are in the game.
fn arena(random: &mut Random) -> Arena {
    let mut arena = Arena::new(random, &[
        APP..APP + 0x400,
        STACK - 0x200..STACK + 0x100,
        LIMITS - 0x20..LIMITS + 0x20,
        TICK_SECONDS - 0xC..TICK_SECONDS + 0xC,
    ]);
    set_constants(&mut arena, [0.0, FLOOR_30_60, 1000.0, 0.1, (1.0 / TICKS_PER_SECOND) as f32].map(f32::to_bits));
    arena
}

/// Zero, the shortest step, milliseconds a second, the longest step, seconds a tick.
fn set_constants(arena: &mut Arena, constants: [u32; 5]) {
    for (i, constant) in constants[..4].iter().enumerate() {
        arena.put32(LIMITS + 4 * i as u32, *constant);
    }
    arena.put32(TICK_SECONDS, constants[4]);
}

/// The state of the application object before a call.
#[derive(Clone, Copy, Debug)]
struct Before {
    running: u32,
    pending: u64,
    last: u64,
    fixed: u8,
}

struct Frame {
    after: PpuContext,
    calls: Calls,
    /// f1 and the raw measurement, as singles.
    step: f32,
    measured: f32,
}

fn run(random: &mut Random, arena: &mut Arena, before: Before, times: &[u64], access: Access) -> Frame {
    arena.put32(APP + 0x2A8, before.running);
    arena.put(APP + 0x2B0, &before.pending.to_be_bytes());
    arena.put(APP + 0x2B8, &before.last.to_be_bytes());
    arena.put(APP + 0x2CB, &[before.fixed]);
    let mut c = random.context();
    // f30 and f31 go through the stack and have to come back as they were.
    c.fpr.fill_with(|| f64::from_bits(random.next_u64()));
    c.gpr[1] = STACK.into();
    c.gpr[3] = c.gpr[3] << 32 | u64::from(APP);
    let result = if random.below(4) == 0 { random.next_u64() } else { 0 };
    let what = || format!("measure_frame_time({before:x?}), times {times:x?}, {access:?}");
    let (after, calls) = arena.compare(&what, Function::MeasureFrameTime, &c, access, Answers { times, result });

    let kept = |c: &PpuContext| {
        let mut kept: Vec<u64> = c.gpr[13..].to_vec();
        kept.extend([c.gpr[1], c.gpr[2], c.lr]);
        kept.extend(c.fpr[14..].iter().map(|f| f.to_bits()));
        kept
    };
    assert_eq!(kept(&after), kept(&c), "{}: registers a caller relies on", what());
    Frame { step: after.fpr[1] as f32, measured: f32::from_bits(arena.get32(APP + 0x2D0)), after, calls }
}

fn ticks(seconds: f64) -> u64 {
    (seconds * TICKS_PER_SECOND) as u64
}

/// Values of a single from every corner: around the interesting numbers, NaNs of
/// both kinds, infinities, zeros, and any bits.
fn single(random: &mut Random) -> u32 {
    const CORNERS: [u32; 12] = [
        0, 0x8000_0000, 1, 0x7F80_0000, 0xFF80_0000, 0x7FC0_0000, 0xFFC1_2345, 0x7F80_0001, 0xFFBF_FFFF,
        0x7F7F_FFFF, 0x3F80_0000, 0xBF80_0000,
    ];
    if random.below(2) == 0 { CORNERS[random.below(12) as usize] } else { random.next_u64() as u32 }
}

/// Every frame length from nothing to beyond the longest step, at each of the
/// port's settings, under every kind of access.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn frames_at_every_frame_rate_setting() {
    let mut random = Random(0x0047_4FF0);
    let mut arena = arena(&mut random);
    let (mut slept, mut cut) = (0, 0);
    for floor in [FLOOR_30_60, FLOOR_120_UNCAPPED] {
        arena.put32(SHORTEST, floor.to_bits());
        for i in 0..20_000 {
            // 0 to 120 ms, and the ticks right around both limits.
            let length = match i % 5 {
                0 => ticks(floor.into()) + u64::from(random.below(9)) - 4,
                1 => ticks(0.1) + u64::from(random.below(9)) - 4,
                2 => ticks(f64::from(i) / 20_000.0 * 0.01),
                _ => ticks(f64::from(i) / 20_000.0 * 0.12),
            };
            let last = random.next_u64() >> 8;
            let now = last + length;
            // The sleep takes a bit longer than asked for.
            let missing = (f64::from(floor) - length as f64 / TICKS_PER_SECOND).max(0.0);
            let woken = now + ticks((missing * 1000.0).floor() / 1000.0) + u64::from(random.below(20_000));
            if now as u32 == 0 || woken as u32 == 0 {
                continue; // see the test of the wrap
            }
            let before = Before { running: 1, pending: 0, last, fixed: 0 };
            let access = Access::ALL[i as usize % 5];
            let frame = run(&mut random, &mut arena, before, &[now, woken], access);

            let mut seconds = length as f64 / TICKS_PER_SECOND;
            if missing * 1000.0 >= 1.001 {
                seconds = (woken - last) as f64 / TICKS_PER_SECOND;
                slept += 1;
            } else if missing * 1000.0 > 0.999 {
                continue; // rounding decides
            }
            cut += u32::from(seconds > 0.1001);
            assert!((f64::from(frame.measured) - seconds).abs() < 1e-6, "{} {seconds}", frame.measured);
            assert_eq!(frame.step, frame.measured.clamp(floor, 0.1));
            if access == Access::Inline {
                assert_eq!(frame.calls.1, if missing * 1000.0 >= 1.001 { 3 } else { 1 }, "looks at the clock, and a sleep");
            }
        }
    }
    let compares = arena.finish();
    assert!(compares > 39_990 && slept > 3_000 && cut > 2_500, "{compares} {slept} {cut}");
    println!("frame clock: {compares} comparisons at both floors ({slept} slept, {cut} cut to 0.1 s)");
}

/// The setting can change between any two frames: each call has to look.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn the_floor_is_read_on_every_call() {
    let mut random = Random(0x4740_4FE4);
    let mut arena = arena(&mut random);
    let (last, length) = (1_000_000, ticks(0.0077));
    for i in 0..2_000 {
        let floor = match i % 3 { 0 => FLOOR_30_60, 1 => FLOOR_120_UNCAPPED, _ => 0.001 + random.below(6_000) as f32 * 1e-6 };
        arena.put32(SHORTEST, floor.to_bits());
        let before = Before { running: 1, pending: 0, last, fixed: 0 };
        let frame = run(&mut random, &mut arena, before, &[last + length], Access::Inline);
        // 7.7 ms: less than a millisecond short of 1/120 s, so it never sleeps.
        assert_eq!(frame.calls.1, 1);
        assert_eq!(frame.step, frame.measured.max(floor));
    }
    assert_eq!(arena.finish(), 2_000);
}

/// The timebase around the wrap of its lower half: 0 there means "look again".
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn the_timebase_wraps() {
    let mut random = Random(0x4747_7B00);
    let mut arena = arena(&mut random);
    for upper in [0u64, 1, 2, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF] {
        let wrap = upper << 32;
        for zeros in 0..5 {
            for offset in [1u64, 2, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF] {
                for back in [0u64, 1, 1000, ticks(0.004), ticks(0.02), ticks(0.2), u64::MAX / 2, u64::MAX] {
                    for access in [Access::Inline, Access::Traced] {
                        let now = wrap | offset;
                        let mut times = vec![wrap; zeros];
                        times.push(now);
                        // After a sleep, if there is one, zeros again.
                        times.extend(vec![wrap; zeros]);
                        times.push(now.wrapping_add(ticks(0.006)));
                        let before = Before { running: 1, pending: 0, last: now.wrapping_sub(back), fixed: 0 };
                        let frame = run(&mut random, &mut arena, before, &times, access);
                        if access == Access::Inline {
                            let looks = zeros as u64 + 1;
                            assert!([looks, 2 * looks + 1].contains(&frame.calls.1), "{:?}", frame.calls);
                        }
                    }
                }
            }
        }
    }
    let compares = arena.finish();
    assert_eq!(compares, 6 * 5 * 5 * 8 * 2);
    println!("frame clock: {compares} comparisons around the wrap");
}

/// A stopped clock, a fixed step, ticks left over, times that run backwards, and
/// constants that are not numbers.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn any_state_and_any_constants() {
    let mut random = Random(0x4744_0474);
    let mut arena = arena(&mut random);
    let (mut fixed, mut slept) = (0, 0);
    for i in 0..60_000u32 {
        let mut constants = [0.0, FLOOR_30_60, 1000.0, 0.1, (1.0 / TICKS_PER_SECOND) as f32].map(f32::to_bits);
        if i % 2 == 0 {
            for constant in &mut constants {
                if random.below(3) == 0 {
                    *constant = single(&mut random);
                }
            }
        }
        set_constants(&mut arena, constants);
        let step = single(&mut random);
        arena.put32(APP + 0x2CC, step);
        let any = |random: &mut Random| random.next_u64() >> random.below(64);
        let last = any(&mut random);
        let now = match random.below(4) {
            0 => any(&mut random),
            1 => last.wrapping_sub(any(&mut random)),
            _ => last.wrapping_add(u64::from(random.below(9_000_000))),
        };
        let before = Before {
            running: random.next_u64() as u32 | u32::from(random.below(8) != 0),
            pending: match random.below(4) { 0 => any(&mut random), 1 => random.below(1_000_000).into(), _ => 0 },
            last,
            fixed: if random.below(8) == 0 { random.next_u64() as u8 } else { 0 },
        };
        let times = [now, now.wrapping_add(random.below(2_000_000).into())];
        let frame = run(&mut random, &mut arena, before, &times, Access::ALL[i as usize % 5]);
        if before.fixed != 0 {
            fixed += 1;
            if !f32::from_bits(step).is_nan() {
                assert_eq!(frame.step.to_bits(), step);
            }
        } else if frame.after.gpr[11] == 141 {
            slept += 1;
        }
    }
    let compares = arena.finish();
    assert_eq!(compares, 60_000);
    assert!(fixed > 5_000 && slept > 5_000, "{fixed} {slept}");
    println!("frame clock: {compares} comparisons of any state ({fixed} with a fixed step, {slept} slept)");
}

/// A thousand frames in a row at each setting, each from what the last one left:
/// the game's clock has to come out the same, and right.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn a_run_of_frames_keeps_time() {
    let mut random = Random(0x4745_0474);
    let mut arena = arena(&mut random);
    for (floor, period) in [(FLOOR_30_60, 1.0 / 30.0), (FLOOR_30_60, 1.0 / 60.0), (FLOOR_120_UNCAPPED, 1.0 / 120.0), (FLOOR_120_UNCAPPED, 0.002)] {
        arena.put32(SHORTEST, floor.to_bits());
        let mut now = 0xFFF0_0000; // the lower half wraps on the way
        let (start, mut last, mut game) = (now, now, 0.0);
        for _ in 0..1_000 {
            now += ticks(period) + u64::from(random.below(1000));
            now += u64::from(now as u32 == 0);
            let before = Before { running: 1, pending: 0, last, fixed: 0 };
            let frame = run(&mut random, &mut arena, before, &[now], Access::Inline);
            assert_eq!(arena.bytes(APP + 0x2B8, 8), now.to_be_bytes());
            game += f64::from(frame.step);
            last = now;
        }
        let real = (now - start) as f64 / TICKS_PER_SECOND;
        assert!((game / real - 1.0).abs() < 1e-5, "{game} s in {real} s");
    }
    assert_eq!(arena.finish(), 4_000);
}
