//! What fights are counted with, and calls nothing: Rust against the recompiled
//! originals. See `fights/mod.rs` for how. The tables are those of
//! `docs/wave2_combat_messaging.md`.
#![cfg_attr(not(have_gamelogic_image), allow(dead_code, unused_imports))]

mod fights;

use differential::harness::Function::{self, *};
use fights::*;

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_numbers() {
    fuzz(0x3050_E1B4, &[(ApplyModifier, 60_000)]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_scorpion_values() {
    fuzz(0x307C_D558, &[(ScaleDamage, 15_000), (BeginRound, 30_000), (RoundValue, 6_000), (OneShotValue, 9_000), (PickAttack, 9_000)]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_statistics() {
    fuzz(0x3084_DAC8, &[
        (BestRank, 9_000), (SetComboHandle, 3_000), (ClearBlock, 3_000), (ResetStats, 4_000), (StoreEssence, 3_000), (CurrentState, 3_000),
        (RequestedState, 3_000), (RequestedStateToo, 3_000),
    ]);
}

// ==== the document's tables ===================================================

/// Compares one call, that may not call anything.
#[track_caller]
fn leaf(world: &mut World, function: Function, arguments: &[u32]) -> Outcome {
    let outcome = step(world, function, arguments, &plain);
    assert!(outcome.calls.is_empty(), "{function:?} calls something");
    outcome
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_of_words() {
    with_world(|world| {
        for (base, before, part, min, max, after) in [
            (1000, 1000, 0.5, 0, 5000, 1500), (1000, 1000, -0.25, 0, 5000, 750),
            // Less than nothing wraps, and becomes the most there can be.
            (1000, 1000, -2.0, 0, 5000, 5000), (1000, 1000, -2.0, 100, NONE, 0xFFFF_FC18), (3, 10, 0.5, 0, 100, 11), (3, 10, -0.5, 0, 100, 9),
            (0x8000_0000, 0, 1.0, 0, NONE, 0x8000_0000), (16_777_217, 0, 1.0, 0, NONE, 16_777_216), (1000, 4999, 1.0, 0, 5000, 5000),
            (5, 7, f32::NAN, 0, 100, 7), (5, 7, f32::INFINITY, 0, 100, 6), (5, 7, 0.0, 100, 200, 7),
            // 2^32 - 1 times 2 does not fit: the low word of what does.
            (NONE, 0, 2.0, 0, NONE, 0), (1, 0, -1.0, 0, NONE, NONE), (1 << 31, 5, 4.0, 0, NONE, 5), (1 << 31, 0, 1e30, 0, NONE, NONE),
            (1 << 31, 9, -1e30, 0, NONE, 9), (100, 10, 1.0, 50, 20, 20), (5, 10, 1.0, 50, 20, 50),
        ] {
            for offset in [0, 0x3C, 0x40, 0x44, 0x48] {
                world.base();
                for (at, value) in [(THIS + 0x50, base), (THIS + 0x9C, min), (THIS + 0xE8, max), (TAB, before), (TAB + 0x100, part.to_bits())] {
                    world.put32(at + offset, value);
                }
                leaf(world, ApplyModifier, &[THIS, TAB, TAB + 0x100]);
                assert_eq!(world.get32(TAB + offset), after, "{base} {before} {part} {min} {max} at {offset:#x}");
            }
        }
    });
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_of_singles() {
    with_world(|world| {
        for (base, before, part, min, max, after) in [
            (2f32, 1f32, 0.5f32, 0f32, 10f32, 2f32), (2.0, 1.0, -1.0, 0.0, 10.0, 0.0), (2.0, 1.0, 20.0, 0.0, 10.0, 10.0), (2.0, 50.0, 0.0, 0.0, 10.0, 50.0),
            (1.0, 1.0, f32::NAN, 0.0, 10.0, f32::NAN), (1.0, 5.0, 1.0, 9.0, 3.0, 3.0), (1.0, -5.0, 1.0, 9.0, 3.0, 9.0),
            // One rounding, not two; and the smallest there are.
            (1.000_000_1, -1.0, 1.000_000_1, -9.0, 9.0, 1.000_000_1f32.mul_add(1.000_000_1, -1.0)), (1e-45, 1e-45, 1.0, 0.0, 1.0, 3e-45),
        ] {
            for offset in (4..0x3C).step_by(4) {
                world.base();
                for (at, value) in [(THIS + 0x50, base), (THIS + 0x9C, min), (THIS + 0xE8, max), (TAB, before), (TAB + 0x100, part)] {
                    world.put32(at + offset, value.to_bits());
                }
                leaf(world, ApplyModifier, &[THIS, TAB, TAB + 0x100]);
                let is = world.single(TAB + offset);
                assert!(is.to_bits() == after.to_bits() || is.is_nan() && after.is_nan(), "{base} {before} {part} {min} {max} at {offset:#x}: {is}");
            }
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn scorpion_values() {
    with_world(|world| {
        // What a hit is to him: divided, not times, and all of it while he is exposed.
        for (bits, by, damage, after) in [
            (0, 10, 505, 50u32), (0x0100_0000, 10, 505, 505), (0, 0, 505, 0), (0, 0x8000_0000, NONE, 1), (0, 3, NONE, 0x5555_5555), (!0x0100_0000, 2, 9, 4),
        ] {
            world.base();
            world.put_words(THIS + 0x528, &[POINTER]);
            world.put32(THIS + 0x1290, bits);
            world.put32(CONFIG + 0xA0, by);
            assert_eq!(leaf(world, ScaleDamage, &[THIS, damage]).c.gpr[3], u64::from(after), "{bits:#x} {by} {damage}");
        }
        // His rounds.
        for (round, flags, next, weights) in [
            (0, 0x1000_0001, 1, [1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 4.0]), (1, 0x1000_0001, 0x4040_0001, [1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 4.0]),
            (2, 0, 0x4040_0000, [1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 4.0]), (3, 0x1000_0000, 0, [1.0; 9]),
        ] {
            world.base();
            world.put32(THIS + 0x1294, OTHER_POINTER);
            world.put_words(THIS + 0x574, &[1f32.to_bits(); 8]);
            world.put_words(THIS + 0x130C, &[70, 71, 72, 73]);
            world.put16(OTHER_CONFIG + 0x10C, 0x40);
            world.put_words(OTHER_CONFIG + 0x14C, &[80, 81, 82, 83]);
            for (offset, value) in [(0x1290, 0x8100_0000), (0x1334, flags), (0x12AC, 99)] {
                world.put32(THIS + offset, value);
            }
            leaf(world, BeginRound, &[THIS, round]);
            let is = |offset| world.get32(THIS + offset);
            assert_eq!([is(0x1298), is(0x1160), is(0x1304), is(0x12AC), is(0x1290), is(0x1334)], [round, 70 + round, 80 + round, 0, 0x8000_0000, next]);
            let sum = if round == 3 { 8.0 } else { weights[8] };
            assert_eq!([0, 1, 2, 3, 4, 5, 6, 7, 8].map(|i| world.single(THIS + 0x574 + 4 * i)), [&weights[..8], &[sum]].concat()[..], "round {round}");
        }
        // The value that is 5 once.
        world.base();
        world.put_words(THIS + 0x1294, &[OTHER_POINTER]);
        world.put_words(THIS + 0x528, &[POINTER]);
        world.put32(THIS + 0x1334, 0x0100_0010);
        world.put32(OTHER_CONFIG + 0xD4, 2.5f32.to_bits());
        world.put32(CONFIG + 0xCC, 7.5f32.to_bits());
        assert_eq!(leaf(world, OneShotValue, &[THIS]).c.fpr[1], 5.0);
        assert_eq!(world.get32(THIS + 0x1334), 0x10);
        assert_eq!(leaf(world, OneShotValue, &[THIS]).c.fpr[1], 2.5);
        assert_eq!(leaf(world, RoundValue, &[THIS]).c.fpr[1], 7.5);
        for (bits, round, state, next) in [(0x0080_0000, 1, 0x2A, 0), (0, 0, 0x29, 0), (0, 1, 0x2C, 2), (!0x0080_0000, 9, 0x2C, 2)] {
            world.base();
            world.put32(THIS + 0x1290, bits);
            world.put32(THIS + 0x1298, round);
            assert_eq!(leaf(world, PickAttack, &[THIS]).c.gpr[3], state);
            assert_eq!(world.get32(THIS + 0x570), next);
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn statistics_and_states() {
    with_world(|world| {
        for (old, new, after) in [(3, 2, 3), (3, 4, 4), (0x7FFF_FFFF, 0x8000_0000, 0x8000_0000), (NONE, 0, NONE)] {
            world.put32(BEST_RANK, old);
            leaf(world, BestRank, &[new, 0]);
            assert_eq!(world.get32(BEST_RANK), after);
        }
        leaf(world, SetComboHandle, &[0x1234, 2]);
        assert_eq!(world.get32(METERS + 8), 0x1234);

        world.put(TAB, &[0xAB; 0x400]);
        leaf(world, ClearBlock, &[TAB]);
        for offset in 0..0x400 {
            let expected = match offset {
                0..4 | 0x328..0x345 | 0x348..0x37C => 0,
                8..0x328 => 0xFF,
                _ => 0xAB, // 4 to 7 and the three bytes after the bits, too
            };
            assert_eq!(world.get8(TAB + offset), expected, "+{offset:#x}");
        }

        world.put(LIVE, &[0xAB; 0xA90]);
        world.put(LEVEL_STATE, &[0xAB; 0x24]);
        world.put(LEVEL_CLOCK, &[0xAB; 12]);
        leaf(world, ResetStats, &[]);
        for offset in 0..0xA90 {
            let expected = match offset {
                0..0x32C => 0xFF,
                0x32C..0x349 | 0x34C..0x38C | 0xA84..0xA88 => 0,
                _ => 0xAB,
            };
            assert_eq!(world.get8(LIVE + offset), expected, "+{offset:#x}");
        }
        assert_eq!([0, 4, 8, 0xC, 0x10, 0x14, 0x18, 0x1C].map(|offset| world.get32(LEVEL_STATE + offset)),
            [0x01AB_ABAB, 0xABAB_ABAB, 0x01AB_ABAB, NONE, NONE, 0xABAB_ABAB, NONE, 0xABAB_ABAB]);
        assert_eq!([0, 4, 8].map(|offset| world.get32(LEVEL_CLOCK + offset)), [0; 3]);

        world.put32(LIVE + 0xA84, 4711);
        leaf(world, StoreEssence, &[]);
        assert_eq!([world.get32(0x30AA_FD2C), world.get32(0x30AB_00A8)], [4711; 2]);

        world.put32(THIS + 0x14, 0xFFFF_0007);
        world.put32(THIS + 0x18, 0x8001_0009);
        assert_eq!(leaf(world, CurrentState, &[THIS]).c.gpr[3], 0x8001);
        assert_eq!(leaf(world, RequestedState, &[THIS]).c.gpr[3], 0xFFFF_0007);
        assert_eq!(leaf(world, RequestedStateToo, &[THIS]).c.gpr[3], 0xFFFF_0007);
    });
}
