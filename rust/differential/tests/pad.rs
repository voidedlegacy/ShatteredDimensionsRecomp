//! EBOOT `0x2ACB48`, pad data to axis values: Rust against the recompiled
//! original.
//!
//! The original loads and stores the axes with the vector unit, which the
//! recompiler takes straight to memory. Rust uses the ordinary accesses, which
//! give the same in the game's memory, and go to the runtime where it wants to
//! know. So what is asked of the runtime is only compared where neither should.
#![cfg_attr(not(have_recompiled), allow(dead_code, unused_imports))]

use differential::harness::{Access, Answers, Arena, Function};
use differential::Random;

const MANAGER: u32 = 0x0002_0000;
const OUTPUTS: u32 = 0x0002_2000;
const OUTPUT: u32 = 0x0002_2100;
const STACK: u32 = 0x0002_2300;
const CONSTANTS: u32 = 0x002A_CB20;

/// The constants as they are in the game: 1, the middle, what scales to -1..1,
/// the dead zone, 0, the stretch, -1, and the scales of pressure and motion.
const GAME: [f32; 9] = [1.0, 127.5, 1.0 / 127.5, 0.3, 0.0, 1.0 / 0.6, -1.0, 1.0 / 255.0, 1.0 / 1023.0];

fn arena(random: &mut Random) -> Arena {
    let mut arena = Arena::new(random, &[
        MANAGER..MANAGER + 0x10,
        MANAGER + 0x1330..MANAGER + 0x1800, // eight controllers
        OUTPUTS..STACK + 0x40,
        CONSTANTS - 0x10..CONSTANTS + 0x40,
    ]);
    arena.put32(MANAGER + 8, OUTPUTS);
    set_constants(&mut arena, GAME.map(f32::to_bits));
    arena
}

fn set_constants(arena: &mut Arena, constants: [u32; 9]) {
    for (i, constant) in constants.into_iter().enumerate() {
        arena.put32(CONSTANTS + 4 * i as u32, constant);
    }
}

/// What the controller says.
#[derive(Clone, Copy, Debug)]
struct Pad {
    port: u32,
    flags: u32,
    /// The two button words, then the axes: right x, y, left x, y.
    words: [u16; 6],
}

/// Converts and returns the 24 outputs. The pressure and motion values are
/// whatever is in memory.
fn run(random: &mut Random, arena: &mut Arena, pad: Pad, output: u32, access: Access) -> [f32; 24] {
    let controller = MANAGER + 136 * pad.port + 0x1330;
    arena.put32(OUTPUTS + 4 * pad.port, output);
    arena.put32(controller, pad.flags);
    for (i, word) in pad.words.into_iter().enumerate() {
        arena.put(controller + 12 + 2 * i as u32, &word.to_be_bytes());
    }
    // An output that is not a multiple of 4 is not all inside.
    let garbage: Vec<u8> = (0..0x70).map(|_| random.next_u64() as u8).collect();
    arena.put(output, &garbage);

    let mut c = random.context();
    c.fpr.fill_with(|| f64::from_bits(random.next_u64()));
    c.gpr[1] = STACK.into();
    c.gpr[3] = c.gpr[3] << 32 | u64::from(MANAGER);
    c.gpr[4] = c.gpr[4] << 32 | u64::from(pad.port);
    let result = arena.try_compare(Function::ConvertPadData, &c, access, Answers::default(), &mut |_, _, _, calls| {
        if access != Access::Inline {
            *calls = (0, 0);
        }
        assert_eq!(calls.1, 0, "ordinary memory needs no runtime");
    });
    let after = result.unwrap_or_else(|error| panic!("{pad:x?}, output {output:#x}, {access:?}: {error}"));
    assert_eq!((after.gpr[1], &after.gpr[13..], after.lr), (c.gpr[1], &c.gpr[13..], c.lr), "{pad:x?}");
    std::array::from_fn(|i| f32::from_bits(arena.get32(output + 4 * i as u32)))
}

/// Every position of a stick: the edges of the dead zone, the corners, full tilt.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn every_stick_position() {
    let mut random = Random(0x002A_CB48);
    let mut arena = arena(&mut random);
    let (mut dead, mut full) = (0, 0);
    for x in 0..256u16 {
        for y in 0..256u16 {
            // The other stick is in another place at the same time.
            let pad = Pad { port: u32::from(x + y) % 8, flags: 0, words: [0, 0, y, 255 - x, x, y] };
            let out = run(&mut random, &mut arena, pad, OUTPUT, Access::Inline);

            // What the engine is meant to get, worked out another way.
            let cut = |v: u16| { let v = (f64::from(v) - 127.5) / 127.5; if v.abs() < 0.3 { 0.0 } else { v } };
            let (cx, cy) = (cut(x), cut(y));
            let radius = cx.hypot(cy);
            let scale = if radius == 0.0 { 0.0 } else { ((radius - 0.3) / 0.6).min(1.0) / radius };
            assert!((f64::from(out[8]) - cx * scale).abs() < 1e-5 && (f64::from(out[9]) - cy * scale).abs() < 1e-5,
                    "({x}, {y}) -> ({}, {})", out[8], out[9]);
            dead += u32::from(radius == 0.0);
            full += u32::from(radius >= 0.9);
        }
    }
    // 0.3 of the way is 38.25 steps from the middle: 89.25 to 165.75.
    assert_eq!(dead, 76 * 76);
    let compares = arena.finish();
    assert_eq!(compares, 65_536);
    println!("pad: {compares} comparisons, every stick position ({dead} dead, {full} at full tilt)");
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn every_button_word() {
    let mut random = Random(0x2ACB_4801);
    let mut arena = arena(&mut random);
    for buttons in 0..=u16::MAX {
        let pad = Pad { port: 0, flags: random.below(16), words: [buttons, buttons.rotate_left(7) ^ 0x5A5A, 128, 128, 128, 128] };
        let access = Access::ALL[usize::from(buttons) % 5];
        let out = run(&mut random, &mut arena, pad, OUTPUT, access);
        if pad.flags & 4 == 0 {
            // Where each bit of the first word goes.
            for (bit, to) in [(5, 17), (7, 16), (4, 18), (6, 19), (0, 13), (3, 12), (2, 15), (1, 14)] {
                assert!(buttons >> bit & 1 == 0 || out[to] == 1.0, "{pad:x?}: bit {bit}");
            }
        }
    }
    let compares = arena.finish();
    assert_eq!(compares, 65_536);
    println!("pad: {compares} comparisons, every button word");
}

/// Pressure and motion values, words beyond what a pad gives, outputs at any
/// address, and constants that are not numbers.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn any_state_and_any_constants() {
    const ODD: [u32; 12] = [
        0, 0x8000_0000, 1, 0x807F_FFFF, 0x7F80_0000, 0xFF80_0000, 0x7FC0_0000, 0xFFC1_2345, 0xFFFF_FFFF,
        0x7F7F_FFFF, 0x0080_0000, 0xBF80_0000,
    ];
    let mut random = Random(0x2ACB_4802);
    let mut arena = arena(&mut random);
    for round in 0..60_000 {
        let mut constants = GAME.map(f32::to_bits);
        if round % 2 == 1 {
            for constant in &mut constants {
                // Not signalling NaNs: what storing one gives is up to the C++ compiler.
                match random.below(8) {
                    0 => *constant = ODD[random.below(12) as usize],
                    1 => *constant = (random.next_u64() as u32 & 0x3FFF_FFFF) | random.next_u64() as u32 & 0x8000_0000,
                    _ => {}
                }
            }
        }
        set_constants(&mut arena, constants);
        let port = random.below(8);
        // Fills in the pressure and motion values, small ones more often.
        for i in 0..18 {
            let value = random.next_u64() as u16 >> random.below(16);
            arena.put(MANAGER + 136 * port + 0x1330 + 24 + 2 * i, &value.to_be_bytes());
        }
        let word = |random: &mut Random| match random.below(4) {
            0 => random.next_u64() as u16,
            1 => 88 + random.below(4) as u16,
            _ => random.below(256) as u16,
        };
        let pad = Pad {
            port,
            flags: random.next_u64() as u32,
            words: [random.next_u64() as u16, random.next_u64() as u16, word(&mut random), word(&mut random), word(&mut random), word(&mut random)],
        };
        let output = OUTPUT + if random.below(4) == 0 { random.below(16) } else { 0 };
        run(&mut random, &mut arena, pad, output, Access::ALL[round % 5]);
    }
    let compares = arena.finish();
    assert_eq!(compares, 60_000);
    println!("pad: {compares} comparisons of any state");
}
