//! Fights: hits, combos and messages between objects, Rust against the recompiled
//! originals. See `fights/mod.rs` for how. The tables are those of
//! `docs/wave2_combat_messaging.md`.
#![cfg_attr(not(have_gamelogic_image), allow(dead_code, unused_imports))]

mod fights;

use differential::Random;
use differential::harness::Function::*;
use differential::harness::Machine;
use fights::*;

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_scorpion() {
    fuzz(0x307C_F3C8, &[(ScorpionOnHit, 40_000), (CountDamage, 20_000), (ScorpionBaseOnHit, 40_000), (SendAround, 2_000)]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_scorer() {
    fuzz(0x3046_79A0, &[
        (ScorerOnMessage, 50_000), (FinishSequence, 3_000), (PushMove, 2_000), (ClearSequence, 1_000), (ScoreSequence, 1_000),
        (ResetWeights, 1_000), (MarkLanded, 1_000),
    ]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_meter() {
    fuzz(0x3046_51E8, &[
        (EndCombo, 15_000), (RefreshCombo, 6_000), (MeterOnMessage, 24_000), (UpdateRank, 9_000), (LandHit, 24_000), (IsMoveBlocked, 15_000),
    ]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_sand() {
    fuzz(0x3024_4F50, &[(SandOnHit, 36_000), (RefreshSand, 6_000), (HeavySandOnHit, 36_000), (IsAttackerAllowed, 9_000)]);
}
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn fuzz_others() {
    fuzz(0x3095_69F0, &[
        (HeroOnHit, 24_000), (WorkerOnHit, 15_000), (SurvivorOnHit, 18_000), (DamageMetro, 24_000), (CollectEmblem, 12_000), (SetState, 6_000),
        (StateOnMessage, 3_000),
    ]);
}

// ==== the document's tables ===================================================

/// The engine of the tables, whose attackers are of this type.
fn typed(kind: u64) -> impl Fn(&Game, &Machine, &str, &[u32]) -> u64 {
    move |play, m, name, arguments| if name == "Type" { kind } else { plain(play, m, name, arguments) }
}
/// The Scorpion with these fields, 20000 health at most, and a hit of the hero's.
fn scorpion(world: &mut World, fields: &[(u32, u32)]) {
    world.base();
    world.put32(CONFIG + 0x14, 20_000);
    world.put32(CONFIG + 0xA0, 10);
    world.put32(OTHER_CONFIG + 0x14, 20_000);
    world.put16(OTHER_CONFIG + 0x10C, 0x40);
    world.put32(THIS + 0x528, POINTER);
    world.put32(THIS + 0x1294, OTHER_POINTER);
    world.put32(THIS + 0x564, 20_000);
    for &(offset, value) in fields {
        world.put32(THIS + offset, value);
    }
}
fn hit(world: &mut World, kind: u32, damage: u32) {
    world.put(PAYLOAD, &[0; 0x9C]);
    world.put32(PAYLOAD, kind);
    world.put32(PAYLOAD + 0x18, damage);
    world.put32(PAYLOAD + 0x44, HE);
}
const EXPOSED: u32 = 0x0100_0000;

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_scorpion_hit() {
    with_world(|world| {
        for (health, bits, flags, state, kind, damage, [answer, result, left, bits_after, flags_after]) in [
            (20_000, 0, 0, 0x10, 1, 500, [1, 1, 19_950, 0, 0]), (20_000, EXPOSED, 0, 0x10, 1, 500, [1, 1, 19_500, EXPOSED, 0]),
            (20_000, 0, 0x0040_0000, 0x10, 1, 500, [0, 3, 20_000, 0, 0x0040_0000]),
            // The last one counts, shield or not.
            (50, 0, 0x0040_0000, 0x10, 1, 500, [1, 1, 0, 0, 0x4040_0000]), (50, EXPOSED, 0, 0x10, 1, 50, [1, 1, 0, 0, 0x4040_0000]),
            (0, EXPOSED, 0, 0x10, 1, 50, [0, 2, 0, 0, 0]), (20_000, EXPOSED, 0, 0x10, 0x3A, 500, [0, 3, 20_000, EXPOSED, 0]),
            (20_000, 0x8000_0000, 0, 0x10, 1, 500, [0, 2, 19_950, 0x8000_0000, 0]), (20_000, 0x0002_0000, 0, 0x10, 1, 500, [0, 2, 20_000, 0x0002_0000, 0]),
            (20_000, EXPOSED, 0x1000_0000, 0x35, 1, 500, [1, 1, 19_500, EXPOSED, 0x1000_0000]),
            (20_000, 0, 0x0840_0000, 0x10, 0x26, 2000, [1, 1, 20_000, 0, 0x00C0_0000]),
        ] {
            scorpion(world, &[(0x564, health), (0x1290, bits), (0x1334, flags), (0x18, state << 16)]);
            hit(world, kind, damage);
            let outcome = step(world, ScorpionOnHit, &[THIS, PAYLOAD], &typed(9));
            let is = |offset| world.get32(THIS + offset);
            assert_eq!([outcome.r3(), world.get32(PAYLOAD + 0x5C), is(0x564), is(0x1290), is(0x1334)], [answer, result, left, bits_after, flags_after],
                "{health} {bits:#x} {flags:#x} {state:#x} {kind:#x} {damage}");
            assert_eq!(outcome.call("SetState").map(|call| call.arguments[1]), (state == 0x35).then_some(0x37));
            assert_eq!(outcome.call("AfterEgg").is_some(), kind == 0x26);
        }
    });
}

/// An egg gets him: who hears of it, in which order, and which of the two sends.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn scorpion_and_eggs() {
    with_world(|world| {
        for (answers, last) in [([0, 0, 1], "Send"), ([0x100, 0, 0x101], "Send"), ([1, 0, 1], "SendSized"), ([0, 2, 1], "SendSized"), ([0, 0, 0x100], "SendSized")] {
            scorpion(world, &[(0x1334, 0x0800_0000), (0x1290, 0x8000_0000), (0x129C, 41), (0x12A0, 42), (0x12A8, 1), (0x5F8, 99), (0x1138, 0x77)]);
            hit(world, 0x26, 1);
            let reply = |play: &Game, m: &Machine, name: &str, arguments: &[u32]| match name {
                "Is58" => answers[0],
                "Is6C" => answers[1],
                "Is48" => answers[2],
                _ => plain(play, m, name, arguments),
            };
            let outcome = step(world, ScorpionOnHit, &[THIS, PAYLOAD], &reply);
            let names: Vec<_> = outcome.names().into_iter().filter(|name| !name.starts_with("Is")).collect();
            assert_eq!(names, ["Resolve", "Transform", "Send", "StopEffect", "Send", "EggStep1", "EggStep2", last, "AfterEgg"], "{answers:x?}");
            let sent = outcome.sent();
            assert_eq!([sent[0].0, sent[0].1, sent[1].0, sent[1].1], [0x8000_0004, 0xCD98_FA75, 0x77, 0xA55B_A8CB]);
            assert_eq!(sent[2], (0x8005, 0x3EB, &42u32.to_be_bytes()[..]));
            assert_eq!(outcome.call("StopEffect").unwrap().arguments, [THIS + 0x5B4, 0, 99]);
            assert_eq!([0x1290, 0x1334].map(|offset| world.get32(THIS + offset)), [0, 0x0080_0000]);
        }
        // With his shield down it is a hit like others, in some states.
        for (state, answer) in [(4, 2), (5, 1), (8, 1), (9, 2), (0x17, 2), (0x18, 1), (0x1B, 1), (0x1C, 2)] {
            scorpion(world, &[(0x18, state << 16)]);
            hit(world, 0x26, 1);
            let outcome = step(world, ScorpionBaseOnHit, &[THIS, PAYLOAD], &typed(9));
            assert_eq!((outcome.r3(), world.get32(PAYLOAD + 0x5C)), (1, answer), "{state:#x}");
            assert_eq!(world.get32(THIS + 0x1290), if answer == 1 { 0x0001_0000 } else { 0 });
        }
        // Without a hero the egg of nobody is his: the handles are the same.
        scorpion(world, &[(0x1334, 0x0800_0000)]);
        hit(world, 0x26, 1);
        world.put32(PAYLOAD + 0x44, NONE);
        world.put32(HERO, NONE);
        assert!(step(world, ScorpionOnHit, &[THIS, PAYLOAD], &plain).call("AfterEgg").is_some());
    });
}

/// He strikes back once, and shows where a hit came from.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn scorpion_reacts() {
    /// The hero is at 1 2 3, he is at 10 20 30, and looks along `forward`.
    fn placed(forward: [f32; 3]) -> impl Fn(&Game, &Machine, &str, &[u32]) -> u64 {
        move |play, m, name, arguments| {
            if name == "Transform" {
                let position = if arguments[0] == HE { [1f32, 2.0, 3.0] } else { [10.0, 20.0, 30.0] };
                for (vector, values) in [(arguments[2], forward), (arguments[5], position)] {
                    for (i, value) in (0..).zip(values).filter(|_| vector != 0) {
                        m.write32(vector + 4 * i, value.to_bits());
                    }
                }
            }
            match name {
                "Type" => 9,
                "Flags" => 0x20,
                "Find" => 0xF00D,
                _ => plain(play, m, name, arguments),
            }
        }
    }
    with_world(|world| {
        for (state, kind, bits, strikes) in [(0x30, 6, 0, true), (0x33, 0x13, 0, true), (0x31, 6, 0, false), (0x30, 5, 0, false), (0x30, 6, 0x0080_0000, false)] {
            scorpion(world, &[(0x18, state << 16), (0x1290, bits), (0x1234, 77)]);
            hit(world, kind, 100);
            let outcome = step(world, ScorpionBaseOnHit, &[THIS, PAYLOAD], &placed([0.0; 3]));
            assert_eq!(world.get32(THIS + 0x1290), if strikes { 0x0080_0000 } else { bits });
            let sent = outcome.sent();
            assert_eq!(sent.len(), usize::from(strikes), "{state:#x} {kind:#x}");
            for (to, message, record) in sent {
                assert_eq!((to, message, record.len()), (HE, HIT, 0x9C));
                let word = |offset: usize| u32::from_be_bytes(record[offset..offset + 4].try_into().unwrap());
                let singles = [0x20, 0x24, 0x28, 0x2C, 0x30, 0x34, 0x70, 0x74, 0x78].map(|offset| f32::from_bits(word(offset)));
                assert_eq!(singles, [1.0, 2.0, 3.0, -9.0, -17.0, -27.0, 1.0, 2.0, 3.0]);
                assert_eq!([word(0), word(4), word(8), word(0x10), word(0x18), word(0x44), word(0x48), word(0x60)], [0x17, 0xA, 7, 0x7FFF_FFFF, 77, 0x7001, NONE, 0xF00D]);
            }
        }
        for (state, kind, forward, animation) in [
            (0x37, 4, [1f32, 0.0, 0.0], Some(0x5C)), (0x37, 1, [1.0, 0.0, 0.0], Some(0x5B)), (0x38, 1, [-1.0, 0.0, 0.0], Some(0x5A)), (0x38, 1, [0.0, 9.0, 0.0], Some(0x5A)),
            (0x37, 1, [f32::NAN, 0.0, 0.0], Some(0x5A)), (0x39, 1, [1.0, 0.0, 0.0], None),
        ] {
            scorpion(world, &[(0x18, state << 16), (0x1290, EXPOSED)]);
            hit(world, kind, 1);
            world.put_words(PAYLOAD + 0x2C, &[2f32, 3.0, 4.0].map(f32::to_bits));
            let outcome = step(world, ScorpionBaseOnHit, &[THIS, PAYLOAD], &placed(forward));
            assert_eq!(outcome.call("Animate").map(|call| call.arguments[1]), animation, "{state:#x} {kind} {forward:?}");
            if let Some(call) = outcome.call("Animate") {
                assert_eq!(call.singles, [f64::from(0.1f32), 1.0, 0.0]);
            }
        }
        // More than he has: the state of the dead. As much as he has is not.
        for (health, damage, left, state) in [(50, 501, 50, None), (50, 510, 50, Some(0x3A)), (50, 500, 0, None)] {
            scorpion(world, &[(0x564, health), (0x1298, 2), (0x1334, 0x1000_0000)]);
            hit(world, 1, damage);
            let outcome = step(world, ScorpionBaseOnHit, &[THIS, PAYLOAD], &typed(9));
            assert_eq!(outcome.call("SetState").map(|call| call.arguments[1]), state);
            assert_eq!(world.get32(THIS + 0x564), if damage == 501 { 0 } else { left });
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_count_damage() {
    with_world(|world| {
        const HALF: u32 = 0x1000_0000;
        for (full, health, lost, round, flags, amount, [lost_after, bits_after, flags_after], begins) in [
            (20_000, 16_667, 2833, 0, 0, 500, [3333, EXPOSED, 0], None), (20_000, 16_667, 2834, 0, 0, 500, [3334, 0, 0x3040_0000], None),
            (20_000, 13_334, 0, 0, HALF, 10, [10, EXPOSED, HALF], None), (20_000, 13_333, 0, 0, HALF, 10, [10, EXPOSED, HALF], Some(1)),
            (20_000, 6667, 0, 1, HALF, 10, [10, EXPOSED, HALF], None), (20_000, 6666, 0, 1, HALF, 10, [10, EXPOSED, HALF], Some(2)),
            (20_000, 1, 0, 2, HALF, 10, [10, EXPOSED, HALF], None), (300, 200, 0, 0, HALF, 1, [1, EXPOSED, HALF], None),
            (6, 4, 0, 0, HALF, 1, [1, EXPOSED, HALF], None), (1000, 666, 0, 0, HALF, 1, [1, EXPOSED, HALF], Some(1)),
            // His full health is signed, what he lost is not.
            (0x8000_0000, 1, 0, 0, 0, 1, [1, 0, 0x3040_0000], Some(1)), (20_000, 16_667, 0, 0, 0, 0x8000_0000, [0x8000_0000, 0, 0x3040_0000], None),
        ] {
            scorpion(world, &[(0x564, health), (0x12AC, lost), (0x1298, round), (0x1290, EXPOSED), (0x1334, flags)]);
            world.put32(OTHER_CONFIG + 0x14, full);
            let outcome = step(world, CountDamage, &[THIS, amount], &plain);
            assert_eq!([0x12AC, 0x1290, 0x1334].map(|offset| world.get32(THIS + offset)), [lost_after, bits_after, flags_after], "{full} {health} {lost} {round}");
            assert_eq!(outcome.call("BeginRound").map(|call| call.arguments[1]), begins, "{full} {health} {lost} {round}");
        }
    });
}

/// A combo: its moves, its first weight, and its multiplier.
type Combo<'a> = (&'a [u32], f32, f32);
/// The scorer with this sequence, which of it landed, these combos and their weights.
fn scorer(world: &mut World, sequence: &[u32], landed: &[u8], combos: &[Combo], weights: &[f32]) {
    const STRIDE: u32 = 0x18;
    let rows = CONFIG + 0x14;
    world.put16(CONFIG + 4, 0x10);
    let mut moves_at = rows + STRIDE * combos.len() as u32;
    for (i, &(moves, weight, repeat)) in (0..).zip(combos) {
        let row = rows + STRIDE * i;
        world.put32(row, STRIDE);
        world.put16(row + 4, moves_at - (row + 4));
        world.put16(row + 6, moves.len() as u32);
        world.put32(row + 0xC, weight.to_bits());
        world.put32(row + 0x14, repeat.to_bits());
        world.put_words(moves_at, moves);
        moves_at += 4 * moves.len() as u32;
    }
    for i in 0..20 {
        world.put32(MOVES + 8 * i, sequence.get(i as usize).copied().unwrap_or(0x51));
        world.put8(MOVES + 8 * i + 4, landed.get(i as usize).copied().unwrap_or(0));
    }
    world.put_words(MOVES + 0xA0, &[POINTER, combos.len() as u32]);
    world.put_words(WEIGHTS, &weights.iter().map(|w| w.to_bits()).collect::<Vec<_>>());
    world.put32(THIS + 0x40, sequence.len() as u32);
}
const COMBOS_OF_TABLE: [Combo; 4] = [(&[1, 1], 200.0, 0.5), (&[1, 1, 2], 500.0, 0.8), (&[1, 1, 2], 900.0, 0.8), (&[3], 50.0, 1.0)];

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_scorer() {
    with_world(|world| {
        type Row<'a> = (&'a [u32], &'a [u8], [f32; 4], [f32; 2], [f32; 4]);
        let rows: [Row; 5] = [
            (&[1, 1, 2], &[0, 0, 1], [200.0, 500.0, 900.0, 50.0], [1500.0, 5.0], [200.0, 400.0, 900.0, 50.0]),
            (&[1, 1, 2], &[0, 0, 0], [200.0, 500.0, 900.0, 50.0], [1000.0, 4.0], [200.0, 500.0, 900.0, 50.0]),
            (&[1, 1], &[1, 0], [100.0, 400.0, 900.0, 50.0], [1100.0, 5.0], [50.0, 500.0, 900.0, 50.0]),
            (&[2, 1], &[1, 1], [100.0, 400.0, 900.0, 50.0], [1000.0, 4.0], [100.0, 400.0, 900.0, 50.0]),
            (&[3], &[1], [100.0, 400.0, 900.0, 50.0], [1050.0, 5.0], [200.0, 500.0, 900.0, 50.0]),
        ];
        for (sequence, landed, before, sums, after) in rows {
            world.base();
            scorer(world, sequence, landed, &COMBOS_OF_TABLE, &before);
            world.put_words(WEIGHT_SUM, &[1000f32.to_bits(), 4f32.to_bits()]);
            let outcome = step(world, ScorerOnMessage, &[THIS, 0x3EA, PAYLOAD], &plain);
            assert_eq!(outcome.names(), ["Base"]);
            assert_eq!([world.single(WEIGHT_SUM), world.single(COMBO_COUNT)], sums, "{sequence:?}");
            assert_eq!([0, 4, 8, 12].map(|offset| world.single(WEIGHTS + offset)), after, "{sequence:?}");
        }

        // The other messages. A full sequence takes no more, and an empty one is not paid.
        world.base();
        scorer(world, &[], &[], &COMBOS_OF_TABLE, &[1.0; 4]);
        for (message, calls) in [(0x3E9, 0), (0x3EA, 0), (0x3EC, 1), (0x3E7, 1)] {
            let before = world.regions();
            assert_eq!(step(world, ScorerOnMessage, &[THIS, message, PAYLOAD], &plain).calls.len(), calls);
            assert_eq!(world.regions(), before);
        }
        for i in 0..22 {
            world.put32(PAYLOAD, 100 + i);
            assert_eq!(step(world, ScorerOnMessage, &[THIS, 0x3E8, PAYLOAD], &plain).calls.len(), usize::from(i < 20));
        }
        assert_eq!([THIS + 0x40, MOVES, MOVES + 8 * 19].map(|at| world.get32(at)), [20, 100, 119]);
        step(world, ScorerOnMessage, &[THIS, 0x3EC, PAYLOAD], &plain);
        assert_eq!([world.get8(MOVES + 8 * 18 + 4), world.get8(MOVES + 8 * 19 + 4)], [0, 1]);
        step(world, ScorerOnMessage, &[THIS, 0x3ED, PAYLOAD], &plain);
        assert_eq!([0, 4, 8, 12].map(|offset| world.single(WEIGHTS + offset)), [200.0, 500.0, 900.0, 50.0]);
        let outcome = step(world, ScorerOnMessage, &[THIS, 0x3EB, PAYLOAD], &plain);
        assert_eq!(outcome.sent(), [(0x8002, 0x3E8, &121u32.to_be_bytes()[..])]);
        assert_eq!(step(world, ScorerOnMessage, &[THIS, 0x3E9, PAYLOAD], &plain).names(), [""; 0]);
        assert_eq!([THIS + 0x40, MOVES, MOVES + 8 * 19].map(|at| world.get32(at)), [0, 0x51, 0x51]);
        assert_eq!(world.get8(MOVES + 8 * 19 + 4), 0);

        // Who sends those.
        let sent = |world: &mut World, function, arguments: &[u32]| {
            step(world, function, arguments, &plain).sent().into_iter().map(|(to, message, payload)| (to, message, payload.to_vec())).collect::<Vec<_>>()
        };
        for (function, message) in [(ClearSequence, 0x3E9), (ScoreSequence, 0x3EA), (ResetWeights, 0x3ED), (MarkLanded, 0x3EC)] {
            assert_eq!(sent(world, function, &[]), [(0x8002, message, vec![])]);
        }
        assert_eq!(sent(world, PushMove, &[7]), [(0x8002, 0x3E8, vec![0, 0, 0, 7])]);
        assert_eq!(sent(world, FinishSequence, &[7]), [(0x8002, 0x3EA, vec![]), (0x8002, 0x3E9, vec![]), (0x8002, 0x3EB, vec![0, 0, 0, 7])]);
    });
}

fn set_time(world: &mut World, seconds: f32) {
    let whole = seconds as u32;
    world.put_words(HIT_CLOCK, &[whole / 3600, whole / 60 % 60, (seconds % 60.0).to_bits()]);
}
fn meter(world: &mut World, count: u32, last: f32, now: f32, [ended, average]: [u32; 2]) {
    world.base();
    world.put(LIVE, &[0; 0xA90]);
    world.put_words(COMBOS, &[ended, average, count, last.to_bits()]);
    world.put32(WINDOW, 3f32.to_bits());
    set_time(world, now);
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_land_hit() {
    with_world(|world| {
        for (count, last, now, ended, landed, kind, after, ended_after, hits, sent) in [
            (0, 0.0, 100.0, [0, 0], 1, 1, 1, [0, 0], 1, 1), (4, 99.0, 100.0, [0, 0], 1, 1, 5, [0, 0], 1, 1), (4, 97.0, 100.0, [0, 0], 1, 1, 5, [0, 0], 1, 1),
            (4, 96.5, 100.0, [2, 10], 1, 1, 1, [3, 8], 1, 2), (999, 99.0, 100.0, [0, 0], 1, 1, 999, [0, 0], 1, 1), (4, 99.0, 100.0, [0, 0], 0, 1, 4, [0, 0], 1, 0),
            (4, 99.0, 100.0, [0, 0], 1, 0x3A, 4, [0, 0], 0, 0), (5, 3599.0, 3601.0, [0, 0], 1, 1, 6, [0, 0], 1, 1), (4, f32::NAN, 100.0, [0, 0], 1, 1, 5, [0, 0], 1, 1),
            // The average is 0 when the number of combos wraps.
            (4, 9.0, 100.0, [NONE, 10], 1, 1, 1, [0, 0], 1, 2),
        ] {
            meter(world, count, last, now, ended);
            let outcome = step(world, LandHit, &[landed, kind, 0, 0], &plain);
            assert_eq!([HIT_COUNT, COMBOS, COMBOS + 4, HITS].map(|at| world.get32(at)), [after, ended_after[0], ended_after[1], hits], "{count} {last} {kind}");
            let messages = [(0x8010, COMBO_ENDED, &count.to_be_bytes()[..]), (0x8010, HIT_LANDED, &[])];
            assert_eq!(outcome.sent(), messages[2 - sent..]);
            assert_eq!(world.single(LAST_HIT), if sent == 0 { last } else { now });
        }

        // Meter 1 has its count where meter 0 has its time: with 0 there the count is
        // read again after the time was stored.
        meter(world, 0, 0.0, 100.0, [0, 0]);
        step(world, LandHit, &[1, 1, 0, 1], &plain);
        assert_eq!(world.get32(LAST_HIT), 100f32.to_bits() + 1);
        // Not if there was a count: that goes on from what it was.
        meter(world, 0, 0.0, 100.0, [0, 0]);
        world.put32(LAST_HIT, 7);
        world.put32(WINDOW, 1e9f32.to_bits());
        step(world, LandHit, &[1, 1, 0, 1], &plain);
        assert_eq!(world.get32(LAST_HIT), 8);

        // Whoever is told that a combo ended can change how long it was.
        meter(world, 4, 9.0, 100.0, [1, 10]);
        let longer = |_: &Game, m: &Machine, name: &str, arguments: &[u32]| {
            if name == "Send" && arguments[2] == COMBO_ENDED {
                m.write32(arguments[3], 30);
            }
            0
        };
        step(world, UpdateRank, &[4, 0], &longer);
        assert_eq!([world.get32(COMBOS), world.get32(COMBOS + 4)], [2, 20]);
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_meter() {
    with_world(|world| {
        for (count, last, after, ended, shown) in [(4, 99.0, 4, [0, 0], 1), (4, 97.0, 4, [0, 0], 1), (4, 96.5, 0, [1, 4], 0), (0, 0.0, 0, [0, 0], 0)] {
            meter(world, count, last, 100.0, [0, 0]);
            let outcome = step(world, EndCombo, &[], &plain);
            assert_eq!([HIT_COUNT, COMBOS, COMBOS + 4].map(|at| world.get32(at)), [after, ended[0], ended[1]]);
            assert_eq!(u32::from(world.get8(WIDGET + 0xA4)), shown);
            assert_eq!(outcome.sent().last().unwrap().1, 0xD114_1565);
            meter(world, count, last, 100.0, [0, 0]);
            assert_eq!(step(world, RefreshCombo, &[], &plain).names()[..2], ["StopTimer", "RestartTimer"]);
        }
        // 16 widgets are not enough for it: then it is at address 0.
        meter(world, 4, 99.0, 100.0, [0, 0]);
        world.put32(WIDGET_COUNT, 16);
        assert_eq!(step(world, EndCombo, &[], &plain).sent()[0].0, 0x8800);
        assert_eq!([world.get8(0xA4), world.get8(WIDGET + 0xA4)], [1, 0]);

        // The rank of a combo: how many of the numbers it reached.
        for (hits, count, best, after) in [(2, 4, 0, 0), (3, 4, 0, 1), (15, 4, 1, 3), (30, 4, 1, 4), (30, 2, 1, 2), (30, 6, 0, 4), (3, 4, 9, 9), (NONE, 0, 0, 0)] {
            meter(world, 0, 0.0, 100.0, [0, 0]);
            world.put32(METER_DATA, POINTER);
            world.put16(CONFIG + 0xC, 0x10);
            world.put16(CONFIG + 0xE, count);
            world.put_words(CONFIG + 0x1C, &[3, 8, 15, 30, 1, 1]);
            world.put32(PAYLOAD, hits);
            world.put32(BEST_RANK, best);
            step(world, MeterOnMessage, &[THIS, COMBO_ENDED, PAYLOAD], &plain);
            assert_eq!(world.get32(BEST_RANK), after, "{hits} of {count}");
        }
        // The level begins, or the game goes on.
        for (goes_on, names) in [(0, &["SendSized", "SendSized"][..]), (1, &["Base"])] {
            meter(world, 0, 0.0, 100.0, [0, 0]);
            world.put_words(PAYLOAD, &[0, goes_on]);
            let outcome = step(world, MeterOnMessage, &[THIS, 7, PAYLOAD], &plain);
            assert_eq!((outcome.names(), outcome.r3()), (names.to_vec(), if goes_on == 0 { 2 } else { 0 }));
        }
        meter(world, 0, 0.0, 100.0, [0, 0]);
        world.put32(CONFIG + 8, 4.5f32.to_bits());
        let loads = |_: &Game, _: &Machine, name: &str, _: &[u32]| match name {
            "Data" => CONFIG.into(),
            "NewTimer" => 0x4711,
            _ => 0,
        };
        let outcome = step(world, MeterOnMessage, &[THIS, LOAD, PAYLOAD], &loads);
        assert_eq!(outcome.names(), ["Data", "FreeTimer", "NewTimer", "SetTimer", "Base"]);
        assert_eq!(outcome.call("SetTimer").unwrap().singles, [4.5]);
        assert_eq!([THIS + 4, METER_DATA, TIMER, WINDOW].map(|at| world.get32(at)), [CONFIG, THIS + 4, 0x4711, 4.5f32.to_bits()]);
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_move_blocked() {
    with_world(|world| {
        for (action, flags, kind, abilities, hero, byte, blocked) in [
            (0x4F, 0, 0, 0, 3, None, 0), (0x4F, 0, 0, 0, 2, None, 1), (0x1E, 0x1_0000, 0, 0, 1, None, 0), (0x1F, 0, 0, 0, 1, None, 1), (0x2D, 0, 1, 4, 1, None, 0),
            (0x2D, 0, 1, 0, 1, None, 1), (0x2D, 0, 0, 4, 1, None, 1), (0x4A, 0, 0, 0, 4, None, 1), (0x4A, 0, 0, 0, 3, Some(1), 1), (0x4E, 0, 0, 0, 4, Some(1), 0),
            (0x4A, 0, 0, 0, 4, Some(3), 2), (0xD, 0, 0, 0, 1, None, 1), (0x33, 0, 0, 0, 1, Some(0), 0), (0x33, 0, 0, 0, 1, Some(255), 1), (5, 0, 0, 0, 1, None, 1),
        ] {
            world.base();
            world.put32(HERO_IN_PLAY, hero);
            let answers = |play: &Game, m: &Machine, name: &str, arguments: &[u32]| {
                if let ("Send", Some(byte)) = (name, byte) {
                    m.write(arguments[3], [byte]);
                }
                plain(play, m, name, arguments)
            };
            assert_eq!(step(world, IsMoveBlocked, &[action, flags, kind, abilities], &answers).c.gpr[3], blocked, "{action:#x} {hero} {byte:?}");
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_emblems() {
    with_world(|world| {
        type Row<'a> = (u32, &'a [(u32, u32)], u32, u32, (u32, u8), Option<u32>);
        let rows: [Row; 9] = [
            (205, &[(5, 205)], 1, 4, (0x330, 0x20), Some(0x76)), (405, &[(5, 205), (6, 405)], 2, 4, (0x330, 0x40), Some(0x76)),
            (599, &[(199, 399), (0, 599)], 2, 1, (0x330, 1), Some(0xD)),
            // One that is not there: the bit after the last, in the byte after the bits.
            (405, &[(5, 205)], 1, 0, (0x349, 1), None), (205, &[], 0, 12, (0x349, 1), Some(0x85)), (205, &[(5, 205)], 0, 13, (0x349, 1), None),
            (0xDEAD_BEEF, &[(159, 0xDEAD_BEEF)], 1, 9, (0x343, 0x80), Some(0x1C)), (NONE, &[], 1, NONE, (0x330 + 11, 0x80), None),
            (199, &[(199, 199)], 1, 2, (0x348, 0x80), Some(0x3A)),
        ];
        for (id, places, count, level, (byte, bits), challenge) in rows {
            for table in [0, 1] {
                world.base();
                world.put(LIVE, &[0; 0xA90]);
                world.put_words(PLACES + 0x324 * table, &[NONE; 200]);
                for &(place, id) in places {
                    world.put32(PLACES + 0x324 * table + 4 * place, id);
                }
                world.put32(PLACES + 0x324 * table + 0x320, count);
                // For the second table its places are over the first one's bits.
                let before = world.get8(LIVE + byte + 25 * table);
                world.put32(LEVEL, level);
                let outcome = step(world, CollectEmblem, &[id, table], &plain);
                if id == NONE {
                    // The empty place is one like others: NONE % 200 is 95.
                    assert_eq!(world.get8(LIVE + byte + 25 * table), before | bits);
                    continue;
                }
                assert_eq!(world.get8(LIVE + byte + 25 * table), before | bits, "{id:#x} in {table}");
                assert_eq!(outcome.call("Progress").map(|call| call.arguments[0]), challenge);
            }
        }
        // The challenges of all levels.
        let challenges: Vec<_> = (0..16).map(|level| {
            world.put32(LEVEL, level);
            step(world, CollectEmblem, &[1, 0], &plain).call("Progress").map_or(0, |call| call.arguments[0])
        }).collect();
        assert_eq!(challenges, [0, 0x0D, 0x3A, 0x94, 0x76, 0x2B, 0x49, 0xA3, 0x67, 0x1C, 0x58, 0xB2, 0x85, 0, 0, 0]);
    });
}

const WET: u32 = 0x8000_0000;
fn sand(world: &mut World, state: u32, wet: bool) {
    world.base();
    for (offset, value) in [(0x18, state << 16), (0xF1C, 0x0800_0000 | if wet { WET } else { 0 }), (0xEA0, CONFIG), (0x534, OTHER_CONFIG), (0xEC0, NONE)] {
        world.put32(THIS + offset, value);
    }
    world.put_words(THIS + 0xEB0, &[11, 12, 13, 14]);
    world.put_words(THIS + 0xEC4, &[21, 22, 23, 24]);
    world.put_words(CONFIG + 8, &[0x0040_0000, 0x0060_0000]);
    world.put32(CONFIG + 0x4C, 0xD2F);
    world.put32(CONFIG + 0x70, 0x3E7);
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_sand() {
    with_world(|world| {
        // Dry: 1, nothing taken. Wet: 0, and the base class takes it.
        for (wet, state, kind, damage, [answer, result, damage_after, bits_after], seconds, challenge) in [
            (false, 0x10, 1, 500, [1, 3, 500, 0x0800_0000], 0.0, None), (false, 0x89, 1, 500, [1, 3, 500, 0x0800_0000], 0.0, None),
            (true, 0x10, 1, 500, [0, 0, 500, 0x8800_0000], 0.0, None), (false, 0x10, 0x3C, 0, [0, 0, 0, 0x8800_0000], 25.0, Some(0x17)),
            (false, 0x10, 0x44, 300, [0, 0, 0, 0x8800_0000], 25.0, Some(0x1A)), (true, 0x10, 0x44, 300, [1, 2, 0, 0x8800_0000], 25.0, None),
            (true, 0x10, 0x3C, 300, [0, 0, 0, 0x8800_0000], 25.0, None), (false, 0x89, 0x44, 300, [1, 2, 0, 0x0800_0000], 0.0, None),
            (true, 0x8E, 0x45, 300, [1, 2, 0, WET], 25.0, None), (false, 0x89, 0x45, 300, [0, 0, 0, 0x8800_0000], 25.0, None),
        ] {
            sand(world, state, wet);
            hit(world, kind, damage);
            let outcome = step(world, SandOnHit, &[THIS, PAYLOAD], &typed(9));
            assert_eq!([outcome.r3(), world.get32(PAYLOAD + 0x5C), world.get32(PAYLOAD + 0x18), world.get32(THIS + 0xF1C)],
                [answer, result, damage_after, bits_after], "{wet} {state:#x} {kind:#x}");
            assert_eq!(world.single(THIS + 0xEAC), seconds);
            assert_eq!(outcome.call("Progress").map(|call| call.arguments[0]), challenge);
            assert_eq!(outcome.call("SandState").map(|call| call.arguments[1]), (result == 3 && state == 0x10).then_some(0x8C));
        }
        // Whom it turns to: the hero, or who is of a class that it knows.
        for (kind, class, attacker, target, turns) in [
            (9, 0, HE, 0, true), (0xA, 0x3F0, ALLY, 0, true), (0xA, 0x3F1, ALLY, 0, false), (0x11, 0x3F0, ALLY, 0, false), (9, 0, HE, HE, false), (9, 0, NONE, 0, false),
        ] {
            sand(world, 0x10, true);
            hit(world, 1, 5);
            world.put32(PAYLOAD + 0x44, attacker);
            world.put32(THIS + 0x1F4, target);
            world.put32(THIS + 0xD1C, NONE);
            world.put32(OTHER_CONFIG + 0x148, 0x0008_0002);
            world.put_words(OTHER_CONFIG + 0x150, &[0x3EF, 0x3F0, 0x3F1]);
            let reply = |play: &Game, m: &Machine, name: &str, arguments: &[u32]| match name {
                "Type" => kind,
                "Send" if arguments[2] == GET_CLASS => class,
                _ => plain(play, m, name, arguments),
            };
            let outcome = step(world, SandOnHit, &[THIS, PAYLOAD], &reply);
            assert_eq!(outcome.call("SetTarget").map(|call| call.arguments[1]), turns.then_some(attacker), "{kind} {class:#x}");
            assert_eq!(world.get32(THIS + 0xD1C), if turns { !0x0002_0000 } else { NONE });
            assert_eq!(step(world, IsAttackerAllowed, &[attacker, OTHER_CONFIG + 0x148], &reply).r3(), u32::from(kind == 0xA && class == 0x3F0));
        }
        // Its looks.
        let meshes = |outcome: &Outcome| outcome.calls.iter().filter(|call| call.name == "SetMaterial").map(|call| [call.arguments[2], call.arguments[3]]).collect::<Vec<_>>();
        sand(world, 0x10, true);
        let outcome = step(world, RefreshSand, &[THIS], &plain);
        assert_eq!((meshes(&outcome), outcome.call("StartEffect").unwrap().arguments[4]), (vec![[13, 14], [23, 24]], THIS + 0xEC0));
        sand(world, 0x10, false);
        world.put32(THIS + 0xEC0, 0x9900);
        let outcome = step(world, RefreshSand, &[THIS], &plain);
        assert_eq!((meshes(&outcome), outcome.sent()), (vec![[11, 12], [21, 22]], vec![(0x9900, 0xA55B_A8CB, &[][..])]));
        assert_eq!(world.get32(THIS + 0xEC0), NONE);
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_heavy_sand() {
    with_world(|world| {
        for (wet, state, kind, damage, [answer, result, damage_after], seconds, next) in [
            (false, 0x10, 1, 500, [1, 3, 500], 0.0, Some(0x29)), (false, 0x28, 1, 500, [1, 3, 500], 0.0, None), (true, 0x10, 1, 500, [0, 0, 500], 0.0, None),
            (false, 0x10, 0x3C, 0, [0, 0, 0], 45.0, None), (false, 0x10, 0x44, 300, [1, 1, 0], 45.0, Some(0x14)), (false, 0x14, 0x44, 300, [1, 1, 0], 45.0, None),
            (true, 0x10, 0x44, 300, [1, 2, 0], 45.0, None), (true, 0x10, 0x45, 300, [0, 0, 0], 45.0, None), (false, 0x2F, 0x44, 300, [1, 2, 0], 0.0, None),
            (false, 0x30, 0x45, 300, [0, 0, 0], 45.0, None),
        ] {
            world.base();
            for (offset, value) in [(0x18, state << 16), (0x53C, POINTER), (0x1F4, HE)] {
                world.put32(THIS + offset, value);
            }
            world.put8(THIS + 0xA38, wet.into());
            world.put16(CONFIG + 0xC, 0x40);
            world.put_words(CONFIG + 0x4C, &[7f32.to_bits(), 1f32.to_bits()]);
            hit(world, kind, damage);
            // The place in the list is 16 bits.
            let reply = |play: &Game, m: &Machine, name: &str, arguments: &[u32]| if name == "Pick" { 0xFFFF_0001 } else { plain(play, m, name, arguments) };
            let outcome = step(world, HeavySandOnHit, &[THIS, PAYLOAD], &reply);
            assert_eq!([outcome.r3(), world.get32(PAYLOAD + 0x5C), world.get32(PAYLOAD + 0x18)], [answer, result, damage_after], "{wet} {state:#x} {kind:#x}");
            assert_eq!(world.single(THIS + 0xA34), seconds);
            assert_eq!(outcome.call("HeavyState").map(|call| call.arguments[1]), next);
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_hero() {
    with_world(|world| {
        for (damage, flags, level, difficulty, glides, factor, sent) in [
            (100, 0, 4, 1, 0, 0.5, 50), (100, 0, 4, 2, 0, 0.5, 235), (100, 0, 3, 2, 0, 0.5, 50), (100, 0, 2, 2, 0, 0.5, 50), (100, 0, 8, 2, 0, 0.5, 50),
            (100, 0, 9, 2, 0, 0.5, 235), (100, 0, 4, 3, 0, 0.5, 50), (100, 0, 4, 2, 1, 0.5, 50), (100, 0, 4, 2, 2, 0.5, 235), (100, 0x1000, 4, 2, 0, 0.5, 100),
            (33, 0, 4, 0, 0, 0.1, 3), (16_777_217, 0, 4, 0, 0, 1.0, 16_777_216), (3, 0, 4, 0, 0, f32::NAN, 0),
            // Too much for a word wraps, and less than nothing, too: no saturation.
            (NONE, 0, 4, 0, 0, 2.0, 0), (10, 0, 4, 0, 0, -1.0, (-10i32) as u32), (NONE, 0, 4, 2, 0, 1.0, (4_294_967_296.0f64 * 2.35) as u64 as u32),
            (1, 0, 4, 0, 0, f32::INFINITY, NONE), (1, 0, 4, 0, 0, f32::NEG_INFINITY, 0),
            // 20 times 2.35 is 47, not a bit less: the factor is a double.
            (20, 0, 4, 2, 0, 1.0, 47),
        ] {
            for last in [0u8, 1, 255] {
                world.base();
                world.put32(LEVEL, level);
                world.put32(DIFFICULTY, difficulty);
                world.put32(THIS + 0x48, POINTER);
                world.put16(CONFIG + 8, 0x40);
                world.put32(CONFIG + 0x48, factor.to_bits());
                hit(world, 1, damage);
                world.put32(PAYLOAD + 0x4C, flags);
                let reply = |play: &Game, m: &Machine, name: &str, arguments: &[u32]| {
                    match (name, arguments.get(2)) {
                        ("Send", Some(&IS_GLIDING)) => m.write(arguments[3], [glides]),
                        ("Send", Some(0x3EC)) => m.write(arguments[3] + 4, [last]),
                        _ => {}
                    }
                    plain(play, m, name, arguments)
                };
                let outcome = step(world, HeroOnHit, &[THIS, PAYLOAD], &reply);
                let &(to, message, payload) = outcome.sent().last().unwrap();
                assert_eq!((to, message, payload), (0x8003, 0x3EC, &[&sent.to_be_bytes()[..], &[0]].concat()[..]), "{damage} {flags:#x} {level} {difficulty} {factor}");
                assert_eq!(outcome.c.gpr[3], last.into());
            }
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_metro() {
    with_world(|world| {
        for (phase, state, health, full, damage, flags, [left, told, flags_after], names) in [
            (2, 2, 100, 100, 10, 0, [90, 90, 4], &["HealthBar", "SendSized"][..]), (2, 2, 80, 100, 10, 0, [70, 70, 4], &["Text", "Caption", "HealthBar", "SendSized"]),
            (2, 2, 85, 100, 10, 0, [75, 75, 4], &["HealthBar", "SendSized"]), (2, 2, 10, 100, 10, 0, [0, 0, 4], &["Text", "Caption", "HealthBar", "SendSized"]),
            (2, 2, 5, 100, 10, 0, [-5i32 as u32, -5i32 as u32, 0x44], &["Resolve", "Sound", "Resolve", "Send"]), (2, 2, 5, 100, 10, 0x40, [-5i32 as u32, -5i32 as u32, 0x44], &[]),
            (1, 2, 100, 100, 10, 0, [100, 0x00FF_FFFF, 0], &[]), (2, 1, 100, 100, 10, 0, [100, 0x00FF_FFFF, 0], &[]),
            (2, 2, 100, NONE, 0, 0, [100, 100, 4], &["Text", "Caption", "HealthBar", "SendSized"]), (2, 2, 0, 0, 0, 0, [0, 0, 4], &["HealthBar", "SendSized"]),
        ] {
            world.base();
            for (offset, value) in [(0x18, state << 16), (0x7C, health), (0x58, POINTER), (0x80, flags << 16)] {
                world.put32(THIS + offset, value);
            }
            world.put32(PHASE, phase);
            world.put32(CONFIG + 0x44, full);
            world.put_words(PAYLOAD, &[0, damage, 0]);
            let outcome = step(world, DamageMetro, &[THIS, PAYLOAD], &plain);
            assert_eq!([world.get32(THIS + 0x7C), world.get32(PAYLOAD + 8), world.get(THIS + 0x80, 2)], [left, told, flags_after]);
            assert_eq!(outcome.names(), names, "{health} of {full}");
            assert_eq!(u32::from(world.get8(THIS + 0xD4)), u32::from(names.contains(&"Caption")));
        }
        // What is left, 0xFF, goes over the lower half of the health too: 0 is read again, and that is little enough for a warning.
        world.base();
        for (offset, value) in [(0x18, 2 << 16), (0x7C, 100), (0x58, POINTER)] {
            world.put32(THIS + offset, value);
        }
        world.put32(PHASE, 2);
        world.put32(CONFIG + 0x44, 0x100);
        let outcome = step(world, DamageMetro, &[THIS, THIS + 0x76], &plain);
        assert_eq!(world.get32(THIS + 0x7C), 0);
        assert_eq!(outcome.names(), ["Text", "Caption", "HealthBar", "SendSized"]);
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_workers_and_survivors() {
    with_world(|world| {
        // Whoever protects them is asked for: control number 3.
        let reply = |play: &Game, m: &Machine, name: &str, arguments: &[u32]| match (name, arguments.get(2)) {
            ("Send", Some(0x3EB)) => 3,
            ("Type", _) => 0xA,
            _ => plain(play, m, name, arguments),
        };
        for (attacker, state, is_hit, sound, result, next, calls) in [
            (HE, 4, 0, 77, 2, None, 1), (ALLY, 0x10, 0, 77, 2, None, 1), (ALLY, 4, 1, 77, 2, None, 1), (ALLY, 4, 0, 77, 1, Some(0x10), 8),
            (ALLY, 5, 0, 77, 1, None, 7), (ALLY, 7, 0, NONE, 1, None, 6), (ALLY, 8, 0, NONE, 1, Some(0x10), 7),
        ] {
            world.base();
            world.put32(THIS + 0x18, state << 16);
            world.put32(THIS + 0x600, sound);
            world.put8(THIS + 0x608, is_hit);
            hit(world, 1, 5);
            world.put32(PAYLOAD + 0x44, attacker);
            let outcome = step(world, WorkerOnHit, &[THIS, PAYLOAD], &reply);
            assert_eq!((world.get32(PAYLOAD + 0x5C), outcome.calls.len()), (result, calls), "{:?}", outcome.names());
            assert_eq!(outcome.call("SetState").map(|call| call.arguments[1]), next);
            if result == 1 {
                assert_eq!(outcome.sent()[1], (0x9003, 0x4063_3CE8, &0x7001u32.to_be_bytes()[..]));
                assert_eq!((world.get32(THIS + 0x5F4), world.get8(THIS + 0x608)), (state, 1));
                assert_eq!(outcome.call("Fade").unwrap().singles, [f64::from(0.1f32)]);
            }
        }
        for (phase, state, requested, ready, states, result) in [
            (2, 5, 5, 1, NONE, 1), (1, 5, 5, 1, NONE, 2), (2, 5, 6, 1, NONE, 2), (2, 5, 5, 0, NONE, 2), (2, 0x10, 0x10, 1, NONE, 2), (2, 5, 5, 1, !0x20, 2), (2, 5, 5, 1, 0x20, 1),
            // A shift by 32 to 63 gives nothing, one by 64 is one by 0.
            (2, 37, 37, 1, NONE, 2), (2, 69, 69, 1, 0x20, 1),
        ] {
            world.base();
            for (offset, value) in [(0x18, state << 16), (0x14, requested), (0x644, ready << 24), (0x64C, states)] {
                world.put32(THIS + offset, value);
            }
            world.put32(PHASE, phase);
            hit(world, 1, 0x1234);
            let outcome = step(world, SurvivorOnHit, &[THIS, PAYLOAD], &reply);
            assert_eq!(world.get32(PAYLOAD + 0x5C), result, "{phase} {state} {requested} {ready} {states:#x}");
            if result == 1 {
                assert_eq!(outcome.sent()[1], (0x9003, 0xEF6B_6588, &[0, 0, 0x70, 1, 0, 0, 0x12, 0x34][..]));
                assert_eq!((world.get32(THIS + 0x648), world.get8(THIS + 0x644)), (state, 0));
            }
        }
    });
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn table_states() {
    with_world(|world| {
        for (states, state, asked) in [(5, 4, true), (5, 5, false), (NONE, 0x8000_0000, true), (0x8000_0000, 7, true), (5, NONE, false), (0, 0, false)] {
            world.base();
            world.put32(THIS + 0x10, states);
            world.put32(THIS + 0x14, 0x99);
            let outcome = step(world, SetState, &[THIS, state], &plain);
            assert_eq!((outcome.calls.len(), world.get32(THIS + 0x14)), if asked { (1, state) } else { (0, 0x99) }, "{state} of {states}");
        }
        for (message, data) in [(LOAD, 0x4711), (LOAD - 1, 0)] {
            world.base();
            let outcome = step(world, StateOnMessage, &[THIS, message, 0], &|_, _, _, _| 0x4711);
            assert_eq!((outcome.c.gpr[3], world.get32(THIS + 4)), (0, data));
        }
    });
}

// ==== fights that go on =======================================================

/// The Scorpion's methods are his own, and he goes to the states he is asked for.
fn fighting(play: &Game, m: &Machine, name: &str, arguments: &[u32]) -> u64 {
    match name {
        "BeginRound" => play.run(m, BeginRound, arguments),
        "CountDamage" => play.run(m, CountDamage, arguments),
        "SetState" => play.run(m, SetState, arguments),
        "StateRequested" => {
            m.write(arguments[0] + 0x18, (arguments[1] as u16).to_be_bytes());
            0
        }
        "Type" => 9,
        "Resolve" if arguments[0] != HE => 0x7001,
        _ => plain(play, m, name, arguments),
    }
}
/// What the port's cheat makes of a hit: all he can take in this step of the round.
fn cheat(world: &World, kind: u32) -> u32 {
    let is = |offset| world.get32(THIS + offset);
    let (health, flags, round, lost, full) = (is(0x564), is(0x1334), is(0x1298), is(0x12AC), world.get32(OTHER_CONFIG + 0x14));
    if health == 0 || kind == 0x26 || flags & 0x0040_0000 != 0 || is(0x1290) >> 31 != 0 && health > 1 {
        return u32::from(health > 1);
    }
    if flags & 0x1000_0000 == 0 {
        let half = full / 6 + 1;
        return if half > lost { half - lost } else { 1 }.min(if round >= 2 { health } else { health - 1 });
    }
    if round >= 2 {
        return health;
    }
    let left = full * (2 - round) / 3;
    if health > left { health - left } else { 1 }
}
/// Fights him until he has no health. Returns the hits, the eggs, and his health
/// before and after the hit that began each round.
fn fight(world: &mut World, seed: u64, full: u32, armor: u32, cheats: bool) -> (u32, u32, Vec<[u32; 3]>) {
    let random = &mut Random(seed);
    scorpion(world, &[(0x564, full), (0x18, 0x35 << 16)]);
    for config in [CONFIG, OTHER_CONFIG] {
        world.put32(config + 0x14, full);
    }
    world.put32(CONFIG + 0xA0, armor);
    step(world, BeginRound, &[THIS, 0], &plain);
    let (mut hits, mut eggs, mut rounds) = (0, 0, vec![]);
    while world.get32(THIS + 0x564) != 0 {
        if world.get32(THIS + 0x1334) & 0x0040_0000 != 0 {
            // He has his shield: nothing gets through but an egg, when he waits for it.
            let health = world.get32(THIS + 0x564);
            hit(world, 1, 0);
            step(world, ScorpionOnHit, &[THIS, PAYLOAD], &fighting);
            assert_eq!([world.get32(THIS + 0x564), world.get32(PAYLOAD + 0x5C)], [health, 3]);
            world.set_bits(THIS + 0x1334, 0, 0x0800_0000);
            hit(world, 0x26, 0);
            step(world, ScorpionOnHit, &[THIS, PAYLOAD], &fighting);
            assert_eq!([world.get32(PAYLOAD + 0x5C), world.get32(THIS + 0x1334) & 0x0880_0000], [1, 0x0080_0000]);
            eggs += 1;
            world.set_bits(THIS + 0x1334, 0x00C0_0000, 0);
            world.put16(THIS + 0x18, 0x35);
            continue;
        }
        if chance(random, 20) {
            world.set_bits(THIS + 0x1290, 0, EXPOSED);
        }
        let kind = 1 + random.below(4);
        let times = if world.get32(THIS + 0x1290) & EXPOSED != 0 { 1 } else { armor };
        let most = full / one(&[9, 20, 60], random);
        let damage = if cheats { cheat(world, kind) } else { 1 + random.below(most.max(2) - 1) };
        hit(world, kind, damage * times);
        let (round, health) = (world.get32(THIS + 0x1298), world.get32(THIS + 0x564));
        step(world, ScorpionOnHit, &[THIS, PAYLOAD], &fighting);
        hits += 1;
        assert!(hits < 3000, "it does not end");
        if world.get32(THIS + 0x1298) != round {
            rounds.push([world.get32(THIS + 0x1298), health, world.get32(THIS + 0x564)]);
        }
    }
    assert_eq!(world.get32(THIS + 0x1334) & 0x4040_0000, 0x4040_0000);
    (hits, eggs, rounds)
}
/// How many of each sequence.
fn sequences(count: u64) -> u64 {
    let part: u64 = std::env::var("FUZZ_PART").map_or(1, |part| part.parse().expect("a number"));
    (if cfg!(debug_assertions) { count / 8 } else { count } / part).max(3)
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn sequence_scorpion_fights() {
    with_world(|world| {
        // One hit for each step of a round, and an egg after each but the last.
        let (hits, eggs, rounds) = fight(world, 0, 20_000, 10, true);
        assert_eq!((hits, eggs), (6, 5));
        assert_eq!(rounds.iter().map(|round| [round[0], round[2]]).collect::<Vec<_>>(), [[1, 13_333], [2, 6666]]);
        let (mut hits, mut eggs) = (0, 0);
        let first = world.compares;
        for i in 0..sequences(48) {
            let (full, armor) = [(20_000, 10), (1000, 1), (300, 3), (6, 2), (777, 100)][i as usize % 5];
            for cheats in [false, true] {
                let fight = fight(world, i, full, armor, cheats);
                (hits, eggs) = (hits + fight.0, eggs + fight.1);
                if cheats || full >= 100 {
                    assert_eq!(fight.2.iter().map(|round| round[0]).collect::<Vec<_>>(), [1, 2], "{full} {armor} {cheats}");
                }
            }
        }
        println!("{} fights, {hits} hits, {eggs} eggs, {} comparisons", 2 * sequences(48), world.compares - first);
    });
}

/// The scorer and the meter get what is sent to them.
fn combo_going(play: &Game, m: &Machine, name: &str, arguments: &[u32]) -> u64 {
    const METER: u32 = THIS + 0x100;
    match (name, arguments) {
        ("Send" | "SendSized", &[0x8002, _, message, payload, ..]) => play.run(m, ScorerOnMessage, &[THIS, message, payload]),
        ("Send" | "SendSized", &[0x8010, _, message, payload, ..]) => play.run(m, MeterOnMessage, &[METER, message, payload]),
        ("Base", _) => play.run(m, StateOnMessage, arguments),
        ("SetState", _) => play.run(m, SetState, arguments),
        ("Data", _) => CONFIG.into(),
        _ => plain(play, m, name, arguments),
    }
}

#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn sequence_combos() {
    with_world(|world| {
        let first = world.compares;
        let (mut scored, mut ended, mut best) = (0.0, 0, 0);
        for seed in 0..sequences(40) {
            let random = &mut Random(seed);
            meter(world, 0, 0.0, 100.0, [0, 0]);
            let combos: Vec<Vec<u32>> = (0..12).map(|_| (0..=random.below(4)).map(|_| random.below(3)).collect()).collect();
            let combos: Vec<Combo> = combos.iter().map(|moves| (&moves[..], 100.0 + random.below(900) as f32, [0.5, 0.8, 1.0][random.below(3) as usize])).collect();
            scorer(world, &[], &[], &combos, &[1.0; 12]);
            // After the combos: the numbers of hits for the ranks.
            world.put32(METER_DATA, OTHER_POINTER);
            world.put_words(OTHER_CONFIG + 8, &[5f32.to_bits(), 0x0010_0004]);
            world.put_words(OTHER_CONFIG + 0x1C, &[3, 8, 15, 30]);
            step(world, ResetWeights, &[], &combo_going);
            assert_eq!(world.single(WEIGHTS), combos[0].1);
            let mut time = 100.0;
            for _ in 0..80 {
                time += one(&[0.2, 0.4, 0.9, 2.0, 6.0], random);
                set_time(world, time);
                let (function, arguments) = match random.below(100) {
                    0..40 => (PushMove, vec![random.below(3)]),
                    40..75 => (LandHit, vec![1, one(&[1, 2, 0x3A], random), 0, 0]),
                    75..80 => (ScoreSequence, vec![]),
                    80..85 => (ClearSequence, vec![]),
                    85..90 => (FinishSequence, vec![random.below(3)]),
                    90..94 => (EndCombo, vec![]),
                    94..97 => (RefreshCombo, vec![]),
                    97 => (ResetWeights, vec![]),
                    _ => {
                        // The port's cheat for combos writes both sums between two sends.
                        let (sum, count) = (world.single(WEIGHT_SUM), world.single(COMBO_COUNT));
                        if count <= 0.0 || sum / count < 10_000.0 {
                            world.put_words(WEIGHT_SUM, &[100_000f32.to_bits(), 1f32.to_bits()]);
                        }
                        continue;
                    }
                };
                step(world, function, &arguments, &combo_going);
            }
            (scored, ended, best) = (scored + world.single(COMBO_COUNT), ended + world.get32(COMBOS), best.max(world.get32(BEST_RANK)));
        }
        assert!(scored > 0.0 && ended > 0 && best > 0);
        println!("{} fights, {scored} combos scored, {ended} ended, best rank {best}, {} comparisons", sequences(40), world.compares - first);
    });
}

/// Dry, wet, dried and wet again. The test is the base class that takes the health.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn sequence_sand() {
    with_world(|world| {
        let (first, mut taken) = (world.compares, 0);
        for seed in 0..sequences(60) {
            for heavy in [false, true] {
                let random = &mut Random(seed);
                sand(world, 0x10, false);
                world.put32(THIS + 0x53C, POINTER);
                world.put16(CONFIG + 0xC, 0x60);
                world.put32(THIS + 0x258, 20_000);
                let is_wet = |world: &World| if heavy { world.get8(THIS + 0xA38) != 0 } else { world.get32(THIS + 0xF1C) & WET != 0 };
                for _ in 0..30 {
                    let kind = one(&[0x3C, 3, 3, 4, 1, 0x45], random);
                    // Now and then a hit that is enough for anybody, as the port's cheat makes it.
                    let damage = if chance(random, 10) { 1_000_000 } else { one(&[0, 100], random) };
                    hit(world, kind, damage);
                    let was_wet = is_wet(world);
                    let reply = |play: &Game, m: &Machine, name: &str, arguments: &[u32]| match name {
                        "Progress" | "SandState" => 0,
                        _ => typed(9)(play, m, name, arguments),
                    };
                    let outcome = step(world, if heavy { HeavySandOnHit } else { SandOnHit }, &[THIS, PAYLOAD], &reply);
                    let (health, damage) = (world.get32(THIS + 0x258), world.get32(PAYLOAD + 0x18));
                    if matches!(kind, 1 | 3 | 4) {
                        assert_eq!(outcome.r3(), u32::from(!was_wet), "a dry one takes nothing, a wet one all");
                    } else {
                        assert!(is_wet(world) && damage == 0);
                    }
                    if outcome.r3() == 0 {
                        world.put32(THIS + 0x258, health.saturating_sub(damage));
                        taken += damage.min(health);
                    }
                    if chance(random, 20) {
                        // It dries.
                        if heavy {
                            world.put8(THIS + 0xA38, 0);
                            world.set_bits(THIS + 0x550, 0x2000, 0);
                        } else {
                            world.set_bits(THIS + 0xF1C, WET, 0);
                            step(world, RefreshSand, &[THIS], &plain);
                        }
                        world.put32(THIS + 0x258, 20_000);
                    }
                }
            }
        }
        assert!(taken > 0);
        println!("{} enemies, {taken} health taken, {} comparisons", 2 * sequences(60), world.compares - first);
    });
}

/// The medals of the results screen, which stays recompiled, from what a level left
/// in memory. By the document's rules: time, combos, emblems and overall.
fn medals(world: &World, [times, combos, emblems]: [[f32; 3]; 3]) -> [usize; 4] {
    let [hours, minutes] = [0, 4].map(|offset| world.get32(LEVEL_CLOCK + offset));
    let time = (hours * 3600 + minutes * 60) as f32 + world.single(LEVEL_CLOCK + 8);
    let count = world.single(COMBO_COUNT);
    let average = if count > 0.0 { world.single(WEIGHT_SUM) / count } else { 0.0 };
    let found = (0..25).map(|i| world.get8(FOUND + i).count_ones()).sum::<u32>() as f32;
    let highest = |passes: &dyn Fn(usize) -> bool| (0..3).rev().find(|&i| passes(i)).map_or(0, |i| i + 1);
    let most = if world.get32(DIFFICULTY) as i32 <= 1 { 2 } else { 3 };
    let [a, b, c] = [highest(&|i| times[i] >= time), highest(&|i| combos[i] <= average), highest(&|i| emblems[i] <= found)].map(|medal| medal.min(most));
    [a, b, c, (a + b + c) / 3]
}

/// A level for each kind of medal: it begins, combos are scored, emblems found, and
/// what is counted is what the results screen makes medals of.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn sequence_medals() {
    const LIMITS: [[f32; 3]; 3] = [[900.0, 600.0, 300.0], [300.0, 500.0, 800.0], [40.0, 80.0, 120.0]];
    with_world(|world| {
        for (seconds, combo, emblems, difficulty, expected) in [
            (300, Some(1), 120, 2, [3, 3, 3, 3]), (301, Some(0), 119, 2, [2, 2, 2, 2]), (300, Some(1), 120, 1, [2, 2, 2, 2]), (900, Some(2), 40, 2, [1, 1, 1, 1]),
            (901, Some(3), 39, 2, [0, 0, 0, 0]), (300, None, 120, 2, [3, 0, 3, 2]), (600, Some(0), 40, 2, [2, 2, 1, 1]), (300, Some(1), 200, 2, [3, 3, 3, 3]),
        ] {
            meter(world, 0, 0.0, 1.0, [0, 0]);
            world.put32(DIFFICULTY, difficulty);
            step(world, ResetStats, &[], &plain);
            assert_eq!(medals(world, LIMITS), if difficulty == 2 { [3, 0, 0, 1] } else { [2, 0, 0, 0] }, "nothing was done yet");

            let combos: [Combo; 4] = [(&[0], 799.0, 1.0), (&[1], 800.0, 1.0), (&[2], 300.0, 1.0), (&[3], 299.0, 1.0)];
            scorer(world, &[], &[], &combos, &[799.0, 800.0, 300.0, 299.0]);
            for _ in 0..10 {
                let Some(action) = combo else { continue };
                step(world, PushMove, &[action], &combo_going);
                step(world, MarkLanded, &[], &combo_going);
                step(world, ScoreSequence, &[], &combo_going);
                step(world, ClearSequence, &[], &combo_going);
            }
            // Emblems with numbers that share places: each has the next free one.
            let ids: Vec<u32> = (0..200).map(|i| 1000 * i + 7 * (i % 3)).collect();
            let mut places = [NONE; 200];
            for id in &ids {
                let place = (0..200).map(|i| (id % 200 + i) as usize % 200).find(|&place| places[place] == NONE).unwrap();
                places[place] = *id;
            }
            world.put_words(PLACES, &places);
            world.put32(PLACES + 0x320, 200);
            for &id in ids.iter().take(emblems) {
                step(world, CollectEmblem, &[id, 0], &plain);
            }
            // One that was found is found, and one that is not there does not count.
            step(world, CollectEmblem, &[ids[0], 0], &plain);
            step(world, CollectEmblem, &[5, 0], &plain);
            assert_eq!(world.get8(FOUND + 25), 1);
            world.put_words(LEVEL_CLOCK, &[seconds / 3600, seconds / 60 % 60, ((seconds % 60) as f32).to_bits()]);
            assert_eq!(medals(world, LIMITS), expected, "{seconds} {combo:?} {emblems} {difficulty}");

            // The port's cheat for emblems fills the bits, and Rust leaves them alone.
            world.put(FOUND, &[0xFF; 25]);
            step(world, CollectEmblem, &[ids[1], 0], &plain);
            assert_eq!((0..25).map(|i| world.get8(FOUND + i).count_ones()).sum::<u32>(), 200);
            // Essence is kept for the next start.
            world.put32(LIVE + 0xA84, seconds);
            step(world, StoreEssence, &[], &plain);
            assert_eq!(world.get32(LIVE + 0x38C), seconds);
        }
    });
}

/// The port's cheats write between two sends, and put themselves around functions
/// of the engine's tables. A hook that is there at one call and gone at the next has
/// to be noticed.
#[test]
#[cfg_attr(not(have_gamelogic_image), ignore = "needs the recompiled code and the image of your own copy of the game")]
fn hooks_come_and_go() {
    with_world(|world| {
        meter(world, 4, 9.0, 100.0, [0, 0]);
        world.put32(DIFFICULTY, 0);
        world.put32(THIS + 0x48, POINTER);
        world.put16(CONFIG + 8, 0x40);
        world.put32(CONFIG + 0x48, 1f32.to_bits());
        hit(world, 1, 100);
        // Whoever hears of the hit writes the damage, and puts another Send in the table.
        let hooks = |_: &Game, m: &Machine, name: &str, arguments: &[u32]| {
            if name == "SendSized" && arguments[2] == 0x3ED {
                m.write32(PAYLOAD + 0x18, 5000);
                exchange(m, "Send");
            }
            0
        };
        let outcome = step(world, HeroOnHit, &[THIS, PAYLOAD], &hooks);
        assert_eq!(outcome.sent().last().unwrap().2, [0, 0, 0x13, 0x88, 0]);
        assert_eq!(outcome.calls.iter().map(|call| (call.name, call.is_other())).collect::<Vec<_>>(), [("SendSized", false), ("Pick", false), ("Send", true)]);
    });
}
