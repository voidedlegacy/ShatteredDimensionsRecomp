//! Who takes how much damage in GameLogic: the modifiers of an actor's numbers, the
//! Scorpion with his rounds and his shield, sand enemies, the hero, civilians and
//! the metro. And what the level counts of it, the emblems too.
//!
//! What a hit does is the receiver's business: it gets a record, takes some of its
//! health, and writes there how that went. It can change the damage as well.
//!
//! The engine, and whoever gets a message, can change anything, so all state is read
//! again after every call. The port's cheats count on more than that: they are put
//! around the two sends and some of these functions while the game runs, and write
//! the damage, the sand enemies' wetness and the found emblems. Nothing here knows
//! about cheats; it leaves everything in guest memory, and looks every engine
//! function up for every call. See [`crate::messaging`] for sends.
//!
//! The rules: `docs/wave2_combat_messaging.md`.

use crate::caller::{Caller, Engine, Frame, NO_HANDLE, SELF};
use crate::float::{add, div, mul, mul_add, single, sub, to_i64};
use crate::gamelogic::{read_single, write_single};
use crate::guest::{GuestCalls, GuestMemory, PpuContext};
use crate::messaging::{follow, requested_state_of, state_of, statistics};

/// What somebody is hit with. An attacker sends one.
mod hit {
    pub const KIND: u32 = 0x0;
    pub const DAMAGE: u32 = 0x18;
    pub const POSITION: u32 = 0x20;
    pub const DIRECTION: u32 = 0x2C;
    pub const ATTACKER: u32 = 0x44;
    pub const FLAGS: u32 = 0x4C;
    pub const RESULT: u32 = 0x5C;
    pub const SIZE: u32 = 0x9C;

    /// [`FLAGS`]: the hero takes this much, whatever the difficulty.
    pub const UNSCALED: u32 = 0x1000;
}
/// [`hit::RESULT`].
mod result {
    pub const ACCEPTED: u32 = 1;
    pub const REFUSED: u32 = 2;
    pub const IGNORED: u32 = 3;
}
/// [`hit::KIND`].
mod kind {
    pub const EGG: u32 = 0x26;
    pub const HARMLESS: u32 = 0x3A;
    /// Three kinds of water.
    pub const WATER: [u32; 3] = [WATER_WEB, 0x44, 0x45];
    pub const WATER_WEB: u32 = 0x3C;
    pub const SPLASH: u32 = 0x44;
}
/// What the engine says attackers are.
mod entity {
    pub const HERO: u32 = 9;
    pub const CHARACTER: u32 = 0xA;
}

mod global {
    /// Handles.
    pub const REMINDERS: u32 = 0x30A1_5E20;
    pub const HEALTH: u32 = 0x30A9_5FE8;
    pub const LEVEL_MANAGER: u32 = 0x30A2_4DF8;
    pub const EGG_LISTENER: u32 = 0x30A2_4E50;
    /// The object that controls each part of a level.
    pub const CONTROLS: u32 = 0x30A9_9D18;

    pub const LEVEL: u32 = 0x30A2_595C;
    pub const DIFFICULTY: u32 = 0x30A2_5960;
    pub const PHASE: u32 = 0x30AA_6E40;
    pub const PLAYING: u32 = 2;
    /// {u32 hours, u32 minutes, f32 seconds}
    pub const LEVEL_TIME: u32 = 0x30AB_05C8;

    /// What the managers remember of the level.
    pub const LEVEL_STATE: u32 = 0x30A2_AF30;
    pub const WET_CUE: u32 = 0x30AA_521C;
}

mod engine {
    use super::Engine;
    const MESSAGES: u32 = 0x30AA_5120;
    const WORLD: u32 = 0x30AA_515C;
    const SELF_ONLY: u32 = 0x30AA_5124;
    /// () -> whether, in the low byte. Three things about who plays along.
    pub const IS_58: Engine = (MESSAGES, 0x58);
    pub const IS_6C: Engine = (MESSAGES, 0x6C);
    pub const IS_48: Engine = (0x30AA_5140, 0x48);
    /// (0) -> which entry of a list, a u16.
    pub const LIST_INDEX: Engine = (MESSAGES, 0x68);
    /// (table, hash of the name) -> a text.
    pub const FIND_TEXT: Engine = (0x30AA_5148, 0x18);
    /// (entity, 0, cue).
    pub const PLAY_CUE: Engine = (0x30AA_5174, 0xC4);
    /// (entity, 0, forward, 0, 0, position): vectors to fill, or 0.
    pub const GET_TRANSFORM: Engine = (WORLD, 0x3C);
    /// (entity, 0) -> bits.
    pub const GET_FLAGS: Engine = (WORLD, 0x54);
    pub const GET_TYPE: Engine = (WORLD, 0x60);
    /// (type, hash of the name) -> a handle.
    pub const FIND_RESOURCE: Engine = (WORLD, 0xCC);
    /// (entity, 0, 0, , 1), f1 = seconds.
    pub const FADE: Engine = (WORLD, 0xD8);
    /// (entity, 0, mesh).
    pub const PREPARE_MESH: Engine = (SELF_ONLY, 0xA8);
    /// (entity, 0, from, to).
    pub const CHANGE_MESH: Engine = (SELF_ONLY, 0xB0);
    /// (entity, 0, mesh, material, 1, -1, 0).
    pub const SET_MATERIAL: Engine = (SELF_ONLY, 0xD4);
}

/// Functions of the same module, called directly.
mod module {
    /// (challenge, by). See [`crate::progression`].
    pub const ADD_PROGRESS: u32 = 0x308F_5174;
    /// (health, full health, which bar), f1 = f2 = 1.
    pub const SET_HEALTH_BAR: u32 = 0x3083_81D8;
    /// Eight arguments, and a u64 in the frame.
    pub const PLAY_SOUND: u32 = 0x3072_1BA0;
    /// (text), f1 = seconds, f2 = f3 = 0.
    pub const SHOW_CAPTION: u32 = 0x3053_DF94;
    /// (effect, position, 0, 0, 0, 0).
    pub const PLAY_EFFECT_AT: u32 = 0x3076_D0A4;
    /// (entity, 0, effect, 0, where the handle goes, 0, 0, 0), and a u64 in the frame.
    pub const START_EFFECT: u32 = 0x3076_B488;
    /// (enemy, state).
    pub const SET_HEAVY_STATE: u32 = 0x3012_1B48;
    // The Scorpion's, when an egg gets him.
    /// (effect, 0, its value).
    pub const STOP_EFFECT: u32 = 0x3083_E9B4;
    /// (Scorpion, 0).
    pub const EGG_STEPS: [u32; 2] = [0x304E_F0D0, 0x304D_AB2C];
    /// (which) -> whether.
    pub const IS_OFF: u32 = 0x3072_D4D0;
}

mod message {
    pub const HIT: u32 = 0x43CB_755E;
    pub const HEALTH_CHANGED: u32 = 0x5C8A_565E;
    /// -> the class of the receiver.
    pub const GET_CLASS: u32 = 0x429B_8109;
    pub const DEACTIVATE: u32 = 0xA55B_A8CB;
    pub const EXPLODE: u32 = 0xCD98_FA75;
    /// To the level manager -> which control is in charge.
    pub const GET_CURRENT: u32 = 0x3EB;
    /// {u32}
    pub const EGG_HIT: u32 = 0x3EB;
    /// {u32 health taken, u8 whether that was all}, by the health manager.
    pub const DAMAGE: u32 = 0x3EC;
    /// {f32 how much of its health the metro has}, to itself.
    pub const METRO_HEALTH: u32 = 0x3EC;
    pub const METRO_LOST: u32 = 0xF38D_32F5;
    /// {u32 which}
    pub const REMIND: u32 = 0x3ED;
    /// {u8 whether}, by the hero.
    pub const IS_GLIDING: u32 = 0x23DC_001C;
    /// {u32 who}, or {u32 who, u32 damage}, to the control.
    pub const WORKER_HIT: u32 = 0x4063_3CE8;
    pub const SURVIVOR_HIT: u32 = 0xEF6B_6588;
}

mod challenge {
    pub const WET_WITH_WEB: u32 = 0x17;
    pub const SPLASHED: u32 = 0x1A;
    /// The one about emblems of each level, from the first on.
    pub const EMBLEMS: [u32; 12] = [0x0D, 0x3A, 0x94, 0x76, 0x2B, 0x49, 0xA3, 0x67, 0x1C, 0x58, 0xB2, 0x85];
}

/// The originals' stack frames.
mod frame {
    use super::Frame;
    pub const SCORPION_ON_HIT: Frame = (0x307C_F3C8, 0xC0);
    pub const COUNT_DAMAGE: Frame = (0x307C_D3F0, 0x90);
    pub const SCORPION_BASE_ON_HIT: Frame = (0x304E_8268, 0x1B0);
    pub const SEND_AROUND: Frame = (0x304D_AEE4, 0xD0);
    pub const COLLECT_EMBLEM: Frame = (0x3084_D370, 0x80);
    pub const DAMAGE_METRO: Frame = (0x306B_20C0, 0xE0);
    pub const IS_ATTACKER_ALLOWED: Frame = (0x3018_C620, 0xA0);
    pub const SAND_ON_HIT: Frame = (0x3024_4F50, 0xC0);
    pub const REFRESH_SAND: Frame = (0x3024_4B70, 0xA0);
    pub const HEAVY_SAND_ON_HIT: Frame = (0x3024_ADD4, 0xD0);
    pub const HERO_ON_HIT: Frame = (0x3095_69F0, 0xC0);
    pub const WORKER_ON_HIT: Frame = (0x3020_7618, 0xD0);
    pub const SURVIVOR_ON_HIT: Frame = (0x304F_8364, 0xB0);
}
/// Where frames have what a call points to. A call with nine arguments has the last
/// one there, so what is around during such a call is above.
const PAYLOAD: u32 = 0x70;
const NINTH: u32 = 0x70;
const ABOVE_NINTH: u32 = 0x80;

/// The single nearest to 0.1.
const TENTH: f64 = 0.1f32 as f64;

fn change_bits(memory: &impl GuestMemory, address: u32, clear: u32, set: u32) {
    memory.write_u32(address, memory.read_u32(address) & !clear | set);
}
/// A single with the value of a word.
fn unsigned(value: u32) -> f64 {
    single(value.into())
}
fn signed(value: u32) -> f64 {
    single((value as i32).into())
}
/// The game never divides by 0. The recompiled code makes that 0.
fn divide(value: u32, by: u32) -> u32 {
    value.checked_div(by).unwrap_or(0)
}

// ---- an actor's numbers --------------------------------------------------------

/// 19 numbers, and what they can be.
mod stats {
    pub const BASE: u32 = 0x50;
    pub const MIN: u32 = 0x9C;
    pub const MAX: u32 = 0xE8;
    /// Those that are singles, in the original's order.
    pub const SINGLES: [u32; 14] = [0x4, 0x8, 0xC, 0x10, 0x18, 0x14, 0x1C, 0x20, 0x24, 0x28, 0x34, 0x30, 0x38, 0x2C];
    /// Those that are words. The first is the health.
    pub const WORDS: [u32; 5] = [0x0, 0x3C, 0x40, 0x44, 0x48];
}

/// Adds to each number at `out` a part of what it is at first. One that would be
/// less than nothing wraps, and becomes the most there can be.
fn modify(memory: &impl GuestMemory, block: u32, out: u32, modifiers: u32) {
    let of_block = |table: u32, offset: u32| block.wrapping_add(table + offset);
    let part = |offset| Some(read_single(memory, modifiers.wrapping_add(offset))).filter(|&part| part != 0.0);
    for offset in stats::SINGLES {
        let Some(part) = part(offset) else { continue };
        let read = |table| read_single(memory, of_block(table, offset));
        let at = out.wrapping_add(offset);
        let value = single(mul_add(part, read(stats::BASE), read_single(memory, at)));
        let (min, max) = (read(stats::MIN), read(stats::MAX));
        write_single(memory, at, if value > max { max } else if value < min { min } else { value });
    }
    for offset in stats::WORDS {
        let Some(part) = part(offset) else { continue };
        let read = |table| memory.read_u32(of_block(table, offset));
        let at = out.wrapping_add(offset);
        let more = to_i64(single(mul(part, unsigned(read(stats::BASE))))) as u32;
        let value = more.wrapping_add(memory.read_u32(at));
        let (min, max) = (read(stats::MIN), read(stats::MAX));
        memory.write_u32(at, if value > max { max } else { value.max(min) });
    }
}

// ---- the Scorpion --------------------------------------------------------------

mod scorpion {
    /// Points at a pointer: what all of his kind have.
    pub const PART_CONFIG: u32 = 0x528;
    pub const EGG_SOUND: u32 = 0x554;
    pub const HEALTH: u32 = 0x564;
    pub const NEXT_STATE: u32 = 0x570;
    /// How likely each attack is, and the sum of that.
    pub const WEIGHTS: u32 = 0x574;
    pub const WEIGHT_SUM: u32 = 0x594;
    pub const LAST_KIND: u32 = 0x5A8;
    pub const SHIELD_EFFECT: u32 = 0x5B4;
    pub const SHIELD_EFFECT_VALUE: u32 = 0x5F8;
    pub const SHIELD_OBJECT: u32 = 0x1138;
    pub const ROUND_WORD: u32 = 0x1160;
    pub const COUNTER_DAMAGE: u32 = 0x1234;
    pub const BITS: u32 = 0x1290;
    /// Points at a pointer: about his rounds.
    pub const ROUND_CONFIG: u32 = 0x1294;
    pub const ROUND: u32 = 0x1298;
    pub const EGG_WORDS: u32 = 0x129C;
    pub const EGG: u32 = 0x12A8;
    /// The health he lost in this round.
    pub const LOST: u32 = 0x12AC;
    pub const ROUND_LIMIT: u32 = 0x1304;
    pub const ROUND_WORDS: u32 = 0x130C;
    pub const FLAGS: u32 = 0x1334;

    /// [`BITS`].
    pub mod bit {
        /// Hits are refused, though they take health.
        pub const UNCOUNTED: u32 = 0x8000_0000;
        /// He takes all of the damage, and shows it.
        pub const EXPOSED: u32 = 0x0100_0000;
        pub const COUNTERED: u32 = 0x0080_0000;
        pub const REFUSES: u32 = 0x0002_0000;
        pub const EGG_HIT: u32 = 0x0001_0000;
    }
    /// [`FLAGS`].
    pub mod flag {
        pub const SHIELD: u32 = 0x4040_0000;
        /// Of those, the one that keeps hits off.
        pub const SHIELDED: u32 = 0x0040_0000;
        pub const HALF_DONE: u32 = 0x1000_0000;
        pub const AT_HALF: u32 = 0x3040_0000;
        pub const WAITS_FOR_EGG: u32 = 0x0800_0000;
        pub const ONE_SHOT: u32 = 0x0100_0000;
        pub const EGG_HIT: u32 = 0x0080_0000;
    }
    pub mod part_config {
        pub const FULL_HEALTH: u32 = 0x14;
        pub const COUNTER_EFFECT: u32 = 0x30;
        /// What his damage is divided by, unless he is exposed.
        pub const ARMOR: u32 = 0xA0;
        pub const ROUND_VALUE: u32 = 0xCC;
    }
    pub mod round_config {
        pub const FULL_HEALTH: u32 = 0x14;
        pub const ONE_SHOT_VALUE: u32 = 0xD4;
        /// A u16 from here on to a word for each round.
        pub const LIMITS: u32 = 0x10C;
    }
    pub mod method {
        /// (animation, 0x18, , 0, 0, 0), f1 = 0.1, f2 = 1, f3 = 0, a u64 in the frame.
        pub const PLAY_ANIMATION: u32 = 0x40;
        /// (round).
        pub const BEGIN_ROUND: u32 = 0xC4;
        pub const AFTER_EGG: u32 = 0xCC;
        /// (damage).
        pub const COUNT_DAMAGE: u32 = 0x100;
    }
    /// The states here, as far as they have a meaning.
    pub mod state {
        pub const EGG_HIT: u32 = 0x9;
        pub const WAITS: [u32; 2] = [0x30, 0x33];
        pub const EXPOSED: u32 = 0x35;
        pub const REACTS: u32 = 0x37;
        pub const REACTS_AGAIN: u32 = 0x38;
        pub const DEAD: u32 = 0x3A;
    }
}

/// One of his configurations, by way of two pointers that can both change.
fn config(memory: &impl GuestMemory, this: u32, which: u32) -> u32 {
    memory.read_u32(memory.read_u32(this.wrapping_add(which)))
}

/// What a hit takes from him.
fn scaled_damage(memory: &impl GuestMemory, this: u32, damage: u32) -> u32 {
    if memory.read_u32(this.wrapping_add(scorpion::BITS)) & scorpion::bit::EXPOSED != 0 {
        return damage;
    }
    let config = config(memory, this, scorpion::PART_CONFIG);
    divide(damage, memory.read_u32(config.wrapping_add(scorpion::part_config::ARMOR)))
}

fn start_round(memory: &impl GuestMemory, this: u32, round: u32) {
    let at = |offset| this.wrapping_add(offset);
    let of_round = |table: u32| memory.read_u32(table.wrapping_add(round.wrapping_mul(4)));
    memory.write_u32(at(scorpion::ROUND), round);
    memory.write_u32(at(scorpion::ROUND_WORD), of_round(at(scorpion::ROUND_WORDS)));
    let limits = config(memory, this, scorpion::ROUND_CONFIG).wrapping_add(scorpion::round_config::LIMITS);
    let limit = of_round(follow(memory, limits));
    memory.write_u32(at(scorpion::LOST), 0);
    memory.write_u32(at(scorpion::ROUND_LIMIT), limit);
    change_bits(memory, at(scorpion::BITS), scorpion::bit::EXPOSED, 0);
    // He has his shield from the second one on.
    let shield = if matches!(round, 1 | 2) { scorpion::flag::SHIELD } else { 0 };
    change_bits(memory, at(scorpion::FLAGS), scorpion::flag::HALF_DONE, shield);

    let weight = |i: u32| at(scorpion::WEIGHTS + 4 * i);
    if round <= 2 {
        for (i, value) in [(7, 0.0), (2, 0.0), (5, 0.0), (3, 0.0), (6, 1.0)] {
            write_single(memory, weight(i), value);
        }
    }
    let read = |i| read_single(memory, weight(i));
    let sum = (1..7).fold(single(add(read(0), 0.0)), |sum, i| single(add(sum, read(i))));
    write_single(memory, at(scorpion::WEIGHT_SUM), single(add(read(7), sum)));
}

/// Whether an attacker's direction is that of `forward`, over the ground.
fn is_from_behind(memory: &impl GuestMemory, direction: u32, forward: u32) -> bool {
    let read = |vector: u32, i: u32| read_single(memory, vector.wrapping_add(4 * i));
    let up = single(mul(read(direction, 1), 0.0));
    let sideways = single(mul_add(read(direction, 0), read(forward, 0), up));
    single(mul_add(read(direction, 2), read(forward, 2), sideways)) > 0.0
}

impl<M: GuestMemory, G: GuestCalls> Caller<'_, M, G> {
    fn has_bits(&self, address: u32, bits: u32) -> bool {
        self.read(address) & bits != 0
    }
    fn clear_bits(&self, address: u32, bits: u32) {
        change_bits(self.memory, address, bits, 0);
    }
    fn set_bits(&self, address: u32, bits: u32) {
        change_bits(self.memory, address, 0, bits);
    }

    // ---- hits ----

    fn kind_of(&self, hit: u32) -> u32 {
        self.read(hit.wrapping_add(hit::KIND))
    }
    fn answer(&self, hit: u32, result: u32) {
        self.write(hit.wrapping_add(hit::RESULT), result);
    }
    /// Whether the hero is the attacker. Without a hero, nobody is.
    fn is_from_hero(&mut self, hit: u32) -> bool {
        let attacker = self.read(hit.wrapping_add(hit::ATTACKER));
        self.resolve_hero() == attacker
    }
    fn attacker_type(&mut self, hit: u32) -> u32 {
        self.call(engine::GET_TYPE, [self.read(hit.wrapping_add(hit::ATTACKER)), 0])
    }

    // ---- the engine and the module ----

    fn position_of(&mut self, entity: u32, position: u32) {
        self.call(engine::GET_TRANSFORM, [entity, 0, 0, 0, 0, position]);
    }
    fn find_resource(&mut self, kind: u32, name: u32) -> u32 {
        self.call(engine::FIND_RESOURCE, [kind, name])
    }
    fn find_effect(&mut self, name: u32) -> u32 {
        self.find_resource(0x103, name)
    }
    fn play_effect_at_hit(&mut self, name: u32, hit: u32) {
        let effect = self.find_effect(name);
        self.call_module(module::PLAY_EFFECT_AT, [effect, hit.wrapping_add(hit::POSITION), 0, 0, 0, 0]);
    }
    /// Starts an effect that goes with who runs. Its handle goes to `handle`.
    fn start_effect(&mut self, name: u32, handle: u32) {
        let effect = self.find_effect(name);
        self.memory.write_u64(self.local(NINTH), 0);
        self.call_module(module::START_EFFECT, [SELF, 0, effect, 0, handle, 0, 0, 0]);
    }
    fn play_sound(&mut self, arguments: [u32; 8]) {
        self.memory.write_u64(self.local(NINTH), 3);
        self.call_module(module::PLAY_SOUND, arguments);
    }
    fn set_health_bar(&mut self, health: u32, full: u32, bar: u32) {
        self.with([1.0, 1.0]).call_module(module::SET_HEALTH_BAR, [health, full, bar]);
    }
    fn add_progress(&mut self, challenge: u32) {
        self.call_module(module::ADD_PROGRESS, [challenge, 1]);
    }
    /// The entry of a list of singles that the engine picks.
    fn pick(&mut self, list: u32) -> f64 {
        let i = self.call(engine::LIST_INDEX, [0]) as u16;
        self.single(follow(self.memory, list).wrapping_add(4 * u32::from(i)))
    }

    // ---- the Scorpion ----

    fn scorpion_config(&self, this: u32, which: u32, offset: u32) -> u32 {
        self.read(config(self.memory, this, which).wrapping_add(offset))
    }

    /// Returns whether he does something about it.
    fn scorpion_on_hit(&mut self, this: u32, hit: u32) -> u32 {
        use scorpion::{bit, flag};
        let at = |offset| this.wrapping_add(offset);
        self.framed(frame::SCORPION_ON_HIT, |m| {
            if m.kind_of(hit) == kind::HARMLESS {
                m.answer(hit, result::IGNORED);
                return 0;
            }
            if m.read(at(scorpion::HEALTH)) == 0 {
                m.clear_bits(at(scorpion::BITS), bit::EXPOSED);
            } else {
                let damage = scaled_damage(m.memory, this, m.read(hit.wrapping_add(hit::DAMAGE)));
                // His shield does not help against the last one.
                if m.read(at(scorpion::HEALTH)) <= damage {
                    m.write(at(scorpion::HEALTH), 0);
                    m.clear_bits(at(scorpion::BITS), bit::EXPOSED);
                    m.set_bits(at(scorpion::FLAGS), flag::SHIELD);
                    m.answer(hit, result::ACCEPTED);
                    return 1;
                }
            }
            if m.has_bits(at(scorpion::FLAGS), flag::WAITS_FOR_EGG) && m.kind_of(hit) == kind::EGG && m.is_from_hero(hit) {
                m.break_shield(this, hit);
                return 1;
            }
            if m.read(at(scorpion::HEALTH)) == 0 {
                m.answer(hit, result::REFUSED);
                return 0;
            }
            if m.has_bits(at(scorpion::FLAGS), flag::SHIELDED) {
                m.answer(hit, result::IGNORED);
                m.clear_bits(at(scorpion::BITS), bit::EXPOSED);
                return 0;
            }
            m.scorpion_base_on_hit(this, hit) & 0xFF
        })
    }

    /// An egg got him while he waited for one.
    fn break_shield(&mut self, this: u32, hit: u32) {
        use scorpion::{bit, flag};
        const NOTHING: u32 = 0xC;
        let at = |offset| this.wrapping_add(offset);
        self.send_around(message::EXPLODE);
        self.answer(hit, result::ACCEPTED);
        self.clear_bits(at(scorpion::BITS), bit::UNCOUNTED);
        change_bits(self.memory, at(scorpion::FLAGS), flag::WAITS_FOR_EGG, flag::EGG_HIT);
        self.call_module(module::STOP_EFFECT, [at(scorpion::SHIELD_EFFECT), 0, self.read(at(scorpion::SHIELD_EFFECT_VALUE))]);
        self.send(self.read(at(scorpion::SHIELD_OBJECT)), message::DEACTIVATE, 0);
        for step in module::EGG_STEPS {
            self.call_module(step, [this, 0]);
        }
        if self.call_module(module::IS_OFF, [NOTHING]) == 0 {
            let egg = self.read(at(scorpion::EGG));
            let payload = self.local(PAYLOAD);
            self.write(payload, self.read(at(scorpion::EGG_WORDS).wrapping_add(egg.wrapping_mul(4))));
            let mut is = |question| self.call(question, []) as u8 != 0;
            let with_size = is(engine::IS_58) || is(engine::IS_6C) || !is(engine::IS_48);
            let listener = self.read(global::EGG_LISTENER);
            if with_size {
                self.send_sized(listener, message::EGG_HIT, payload, 4);
            } else {
                self.send(listener, message::EGG_HIT, payload);
            }
        }
        self.answer(hit, result::ACCEPTED);
        self.call_method(this, scorpion::method::AFTER_EGG, []);
    }

    /// Sends to all that are near whoever runs.
    fn send_around(&mut self, message: u32) {
        /// Everybody a question is about.
        const ALL: u32 = 0x8000_0004;
        const POSITION: u32 = PAYLOAD + 0xC;
        const DISTANCE: f32 = 500.0;
        const WHO: u32 = 0x0020_1102;
        self.framed(frame::SEND_AROUND, |m| {
            let question = m.local(PAYLOAD);
            let words = [0x33A6_0000, 0x38, 0x1F, 0, 0, 0, DISTANCE.to_bits(), 0x11, 0, 0, 0, 0, 0, NO_HANDLE];
            (0..).zip(words).for_each(|(i, word)| m.write(question.wrapping_add(4 * i), word));
            m.position_of(SELF, m.local(POSITION));
            m.write(question.wrapping_add(8), WHO);
            m.send_selected(ALL, question, message);
        });
    }

    /// He lost health. After half of what a round is he gets his shield again, and
    /// when a round's is gone the next one begins.
    fn count_damage(&mut self, this: u32, damage: u32) {
        use scorpion::{bit, flag, round_config};
        let at = |offset| this.wrapping_add(offset);
        self.framed(frame::COUNT_DAMAGE, |m| {
            let lost = m.read(at(scorpion::LOST)).wrapping_add(damage);
            m.write(at(scorpion::LOST), lost);
            let full = signed(m.scorpion_config(this, scorpion::ROUND_CONFIG, round_config::FULL_HEALTH));
            if !m.has_bits(at(scorpion::FLAGS), flag::HALF_DONE) && unsigned(lost) > single(mul(single(div(full, 3.0)), 0.5)) {
                m.set_bits(at(scorpion::FLAGS), flag::AT_HALF);
                m.clear_bits(at(scorpion::BITS), bit::EXPOSED);
            }
            let next = m.read(at(scorpion::ROUND)).wrapping_add(1);
            let left = single(div(unsigned(m.read(at(scorpion::HEALTH))), full));
            if left <= single(add(single(div(signed(next), -3.0)), 1.0)) {
                m.call_method(this, scorpion::method::BEGIN_ROUND, [next]);
            }
        });
    }

    /// What he does without a shield. The low byte says whether he does something.
    fn scorpion_base_on_hit(&mut self, this: u32, hit: u32) -> u32 {
        use scorpion::{bit, part_config, state};
        const HEALTH_BAR: u32 = 0xA371_35EE;
        let at = |offset| this.wrapping_add(offset);
        let bits_at = at(scorpion::BITS);
        self.framed(frame::SCORPION_BASE_ON_HIT, |m| {
            if m.attacker_type(hit) == entity::CHARACTER || m.kind_of(hit) == kind::HARMLESS {
                m.answer(hit, result::IGNORED);
                return 0;
            }
            let state = state_of(m.memory, this);
            if m.has_bits(bits_at, bit::REFUSES) {
                m.answer(hit, result::REFUSED);
                return 0;
            }
            m.answer(hit, result::ACCEPTED);
            if state::WAITS.contains(&state) && matches!(m.kind_of(hit), 6 | 0x13) && m.is_from_hero(hit) && !m.has_bits(bits_at, bit::COUNTERED) {
                m.counter(this, hit);
                return 1;
            }
            if m.kind_of(hit) == kind::EGG && m.is_from_hero(hit) {
                if matches!(state, 5..=8 | 0x18..=0x1B) {
                    m.set_bits(bits_at, bit::EGG_HIT);
                    let text = m.call(engine::FIND_TEXT, [0xC, 0xA723_5147]);
                    m.play_sound([text, 2, SELF, m.read(at(scorpion::EGG_SOUND)), NO_HANDLE, 1, 0, 1]);
                    m.request_state(this, state::EGG_HIT);
                } else {
                    m.answer(hit, result::REFUSED);
                }
                return 1;
            }

            let (bits, damage) = (m.read(bits_at), scaled_damage(m.memory, this, m.read(hit.wrapping_add(hit::DAMAGE))));
            let health = m.read(at(scorpion::HEALTH));
            if damage > health {
                m.request_state(this, state::DEAD);
                return 1;
            }
            let health = health - damage;
            m.write(at(scorpion::HEALTH), health);
            if bits & bit::UNCOUNTED != 0 {
                m.answer(hit, result::REFUSED);
                return 0;
            }
            m.set_health_bar(health, m.scorpion_config(this, scorpion::PART_CONFIG, part_config::FULL_HEALTH), HEALTH_BAR);
            m.write(at(scorpion::LAST_KIND), m.kind_of(hit));
            m.call_method(this, scorpion::method::COUNT_DAMAGE, [damage]);
            // With that he may have his shield again.
            if m.has_bits(bits_at, bit::EXPOSED) {
                match state {
                    state::EXPOSED => m.request_state(this, state::REACTS),
                    state::REACTS | state::REACTS_AGAIN => m.react(this, hit),
                    _ => {}
                }
            }
            1
        })
    }

    /// He strikes back, in the frame of the hit.
    fn counter(&mut self, this: u32, hit: u32) {
        const POSITIONS: u32 = 0x80;
        const RECORD: u32 = 0x98;
        /// Of an entity: it can be hit.
        const VULNERABLE: u32 = 0x20;
        self.set_bits(this.wrapping_add(scorpion::BITS), scorpion::bit::COUNTERED);
        let his = self.cleared(POSITIONS, 6);
        let own = his.wrapping_add(0xC);
        self.position_of(self.read(hit.wrapping_add(hit::ATTACKER)), his);
        self.position_of(SELF, own);
        let me = self.own_handle();
        let damage = self.read(this.wrapping_add(scorpion::COUNTER_DAMAGE));
        let name = self.scorpion_config(this, scorpion::PART_CONFIG, scorpion::part_config::COUNTER_EFFECT);
        let effect = self.find_resource(0x106, name);

        let record = self.cleared(RECORD, hit::SIZE / 4);
        let words = [
            (0x00, 0x17), (0x04, 0xA), (0x08, 7), (0x10, 0x7FFF_FFFF), (hit::DAMAGE, damage), (hit::ATTACKER, me), (0x48, NO_HANDLE),
            (hit::FLAGS, 2), (0x60, effect), (0x64, NO_HANDLE), (0x68, NO_HANDLE), (0x6C, NO_HANDLE), (0x7C, 0x0001_0000), (0x8C, 0x0100_0000),
        ];
        for (offset, word) in words {
            self.write(record.wrapping_add(offset), word);
        }
        for (offset, higher) in [(0, 0.0), (4, 1.0), (8, 0.0)] {
            let to = self.single(his.wrapping_add(offset));
            let from = self.single(own.wrapping_add(offset));
            let way = single(sub(to, from));
            self.set(record.wrapping_add(hit::POSITION + offset), to);
            self.set(record.wrapping_add(0x70 + offset), to);
            self.set(record.wrapping_add(hit::DIRECTION + offset), if higher == 0.0 { way } else { single(add(way, higher)) });
        }
        let hero = self.resolve_hero();
        if self.call(engine::GET_FLAGS, [hero, 0]) & VULNERABLE != 0 {
            self.send_sized(hero, message::HIT, record, hit::SIZE);
        }
    }

    /// He shows where the hit came from.
    fn react(&mut self, this: u32, hit: u32) {
        const FORWARD: u32 = 0x8C;
        const NINTH_OF_METHOD: u32 = 0x78;
        let animation = if self.kind_of(hit) == 4 {
            0x5C
        } else {
            let forward = self.cleared(FORWARD, 3);
            self.call(engine::GET_TRANSFORM, [SELF, 0, forward, 0, 0, 0]);
            let direction = hit.wrapping_add(hit::DIRECTION);
            self.write(direction.wrapping_add(4), 0);
            if is_from_behind(self.memory, direction, forward) { 0x5B } else { 0x5A }
        };
        self.memory.write_u64(self.local(NINTH_OF_METHOD), 0);
        self.with([TENTH, 1.0, 0.0]).call_method(this, scorpion::method::PLAY_ANIMATION, [animation, 0x18, 0, 0, 0, 0]);
    }

    // ---- sand enemies ----

    /// Whether an attacker is of a class that a list has.
    fn is_attacker_allowed(&mut self, attacker: u32, list: u32) -> u32 {
        self.framed(frame::IS_ATTACKER_ALLOWED, |m| {
            let count = u32::from(m.memory.read_u16(list.wrapping_add(2)));
            if count == 0 || m.call(engine::GET_TYPE, [attacker, 0]) != entity::CHARACTER {
                return 0;
            }
            let class = m.send(attacker, message::GET_CLASS, 0);
            let classes = follow(m.memory, list);
            (0..count).any(|i| m.read(classes.wrapping_add(4 * i)) == class).into()
        })
    }

    /// A web of water that takes no health is worth something.
    fn reward_wetting(&mut self, hit: u32) {
        if self.kind_of(hit) == kind::WATER_WEB && self.is_from_hero(hit) && self.read(hit.wrapping_add(hit::DAMAGE)) == 0 {
            self.add_progress(challenge::WET_WITH_WEB);
        }
    }

    /// Returns whether that was all. A wet enemy leaves the hit to its base class,
    /// which takes the health. A dry one takes nothing.
    fn sand_on_hit(&mut self, this: u32, hit: u32) -> u32 {
        const DRYING: [u32; 2] = [0x89, 0x8A];
        let at = |offset| this.wrapping_add(offset);
        let wet_at = at(sand::BITS);
        self.framed(frame::SAND_ON_HIT, |m| {
            let state = state_of(m.memory, this);
            if kind::WATER.contains(&m.kind_of(hit)) {
                m.reward_wetting(hit);
                if state_of(m.memory, this) == 0x8E {
                    m.clear_bits(wet_at, sand::BIT_8);
                }
                m.write(hit.wrapping_add(hit::DAMAGE), 0);
                if DRYING.contains(&state) && m.kind_of(hit) == kind::SPLASH {
                    m.answer(hit, result::REFUSED);
                    return 1;
                }
                m.set(at(sand::WET_SECONDS), 25.0);
                if !m.has_bits(wet_at, sand::WET) {
                    m.set_bits(wet_at, sand::WET);
                    m.refresh_sand(this);
                    m.call(engine::PLAY_CUE, [SELF, 0, global::WET_CUE]);
                    if m.kind_of(hit) == kind::SPLASH {
                        m.add_progress(challenge::SPLASHED);
                    }
                } else if matches!(m.kind_of(hit), 0x44 | 0x45) {
                    m.answer(hit, result::REFUSED);
                    return 1;
                }
            }

            let effects = m.read(at(sand::EFFECTS)).wrapping_add(if m.has_bits(wet_at, sand::WET) { 0xC } else { 8 });
            m.play_effect_at_hit(m.read(follow(m.memory, effects).wrapping_add(4)), hit);
            m.turn_to_attacker(this, hit);
            if m.has_bits(wet_at, sand::WET) {
                return 0;
            }
            m.answer(hit, result::IGNORED);
            if !matches!(state, 0x89..=0x8B) {
                m.call_method(this, sand::method::SET_STATE, [0x8C]);
            }
            1
        })
    }
    fn turn_to_attacker(&mut self, this: u32, hit: u32) {
        let attacker_at = hit.wrapping_add(hit::ATTACKER);
        let attacker = self.read(attacker_at);
        if attacker == NO_HANDLE || attacker == self.read(this.wrapping_add(sand::TARGET)) {
            return;
        }
        if self.attacker_type(hit) != entity::HERO {
            let allowed = self.read(this.wrapping_add(sand::CONFIG)).wrapping_add(0x148);
            if self.is_attacker_allowed(self.read(attacker_at), allowed) as u8 == 0 {
                return;
            }
        }
        self.call_method(this, sand::method::SET_TARGET, [self.read(attacker_at)]);
        self.clear_bits(this.wrapping_add(sand::TARGET_BITS), 0x0002_0000);
    }

    /// Gives a sand enemy the looks of a wet or a dry one, whichever it is.
    fn refresh_sand(&mut self, this: u32) {
        let at = |offset| this.wrapping_add(offset);
        self.framed(frame::REFRESH_SAND, |m| {
            let [body, arms] = sand::LOOKS;
            if m.has_bits(at(sand::BITS), sand::WET) {
                m.change_look(at(body), at(body + 8));
                m.start_effect(0xCA38_C6BB, at(sand::WET_EFFECT));
                m.change_look(at(arms), at(arms + 8));
            } else {
                let effect = m.read(at(sand::WET_EFFECT));
                if effect != NO_HANDLE {
                    m.send_sized(effect, message::DEACTIVATE, 0, 0);
                    m.write(at(sand::WET_EFFECT), NO_HANDLE);
                }
                for look in [body, arms] {
                    m.call(engine::PREPARE_MESH, [SELF, 0, m.read(at(look + 8))]);
                    let mesh = m.read(at(look));
                    m.call(engine::CHANGE_MESH, [SELF, 0, mesh, mesh]);
                    m.set_material(at(look));
                }
            }
        });
    }
    /// From one mesh to another. A mesh has its material in the word after it.
    fn change_look(&mut self, from: u32, to: u32) {
        self.call(engine::PREPARE_MESH, [SELF, 0, self.read(from)]);
        self.call(engine::CHANGE_MESH, [SELF, 0, self.read(from), self.read(to)]);
        self.set_material(to);
    }
    fn set_material(&mut self, look: u32) {
        self.call(engine::SET_MATERIAL, [SELF, 0, self.read(look), self.read(look.wrapping_add(4)), 1, NO_HANDLE, 0]);
    }

    /// The same as [`Self::sand_on_hit`] for the big ones, that stay wet.
    fn heavy_sand_on_hit(&mut self, this: u32, hit: u32) -> u32 {
        const DRYING: [u32; 2] = [0x2F, 0x30];
        const STAGGERS: u32 = 0x14;
        const SHRUGS_OFF: u32 = 0x29;
        let at = |offset| this.wrapping_add(offset);
        self.framed(frame::HEAVY_SAND_ON_HIT, |m| {
            let was_wet = m.read_u8(at(heavy::IS_WET)) != 0;
            let state = state_of(m.memory, this);
            if kind::WATER.contains(&m.kind_of(hit)) {
                m.reward_wetting(hit);
                m.write(hit.wrapping_add(hit::DAMAGE), 0);
                if DRYING.contains(&state) && m.kind_of(hit) == kind::SPLASH {
                    m.answer(hit, result::REFUSED);
                    return 1;
                }
                let seconds = m.pick(config(m.memory, this, heavy::CONFIG).wrapping_add(0xC));
                m.set(at(heavy::WET_SECONDS), single(mul(seconds, 45.0)));
                if m.read_u8(at(heavy::IS_WET)) == 0 {
                    m.write_u8(at(heavy::IS_WET), 1);
                    m.set_bits(at(heavy::BITS), heavy::WET);
                    m.call(engine::CHANGE_MESH, [SELF, 0, m.read(at(heavy::MESHES)), m.read(at(heavy::MESHES + 4))]);
                    m.start_effect(0xADD0_E449, at(heavy::EFFECT));
                    if m.kind_of(hit) == kind::SPLASH {
                        m.add_progress(challenge::SPLASHED);
                    }
                }
            }

            if m.read_u8(at(heavy::IS_WET)) != 0 {
                if m.kind_of(hit) != kind::SPLASH {
                    return 0;
                }
                m.answer(hit, if was_wet { result::REFUSED } else { result::ACCEPTED });
                if !was_wet && state != STAGGERS {
                    m.call_module(module::SET_HEAVY_STATE, [this, STAGGERS]);
                }
                return 1;
            }
            m.answer(hit, result::IGNORED);
            let target = m.read(at(sand::TARGET));
            if m.has_bits(at(heavy::BITS), heavy::WET) || state != 0x28 || m.resolve_hero() != target {
                m.play_effect_at_hit(0xFEF5_72F7, hit);
                m.call_module(module::SET_HEAVY_STATE, [this, SHRUGS_OFF]);
            }
            1
        })
    }

    // ---- the hero and those to protect ----

    /// Hits the hero. Returns whether that was all he could take: the health
    /// manager's byte, as it is.
    fn hero_on_hit(&mut self, this: u32, hit: u32) -> u32 {
        const HARD: u32 = 2;
        const HARD_FACTOR: f64 = 2.35;
        const WAS_HIT: u32 = 7;
        self.framed(frame::HERO_ON_HIT, |m| {
            let payload = m.local(PAYLOAD);
            m.write(payload, WAS_HIT);
            m.send_sized(m.read(global::REMINDERS), message::REMIND, payload, 4);
            let mut damage = m.read(hit.wrapping_add(hit::DAMAGE));
            if !m.has_bits(hit.wrapping_add(hit::FLAGS), hit::UNSCALED) {
                let is_hard = !matches!(m.read(global::LEVEL), 2 | 3 | 8) && m.read(global::DIFFICULTY) == HARD && {
                    m.write_u8(payload, 0);
                    m.send(SELF, message::IS_GLIDING, payload);
                    m.read_u8(payload) & 1 == 0
                };
                let scaled = if is_hard {
                    mul(unsigned(damage), HARD_FACTOR) // the one product that is not a single
                } else {
                    let factor = m.pick(config(m.memory, this, hero::CONFIG).wrapping_add(8));
                    single(mul(unsigned(damage), factor))
                };
                damage = to_i64(scaled) as u32;
            }
            let payload = payload.wrapping_add(4);
            m.write(payload, damage);
            m.write_u8(payload.wrapping_add(4), 0);
            m.send(m.read(global::HEALTH), message::DAMAGE, payload);
            m.read_u8(payload.wrapping_add(4)).into()
        })
    }

    /// The object that controls the part of the level that is played.
    fn current_control(&mut self) -> u32 {
        let i = self.send(self.read(global::LEVEL_MANAGER), message::GET_CURRENT, 0);
        self.read(global::CONTROLS.wrapping_add(i.wrapping_mul(4)))
    }

    fn worker_on_hit(&mut self, this: u32, hit: u32) {
        const DEAD: u32 = 0x10;
        let at = |offset| this.wrapping_add(offset);
        self.framed(frame::WORKER_ON_HIT, |m| {
            let state = state_of(m.memory, this);
            if m.is_from_hero(hit) || state == DEAD || m.read_u8(at(worker::IS_HIT)) != 0 {
                m.answer(hit, result::REFUSED);
                return;
            }
            m.answer(hit, result::ACCEPTED);
            let payload = m.local(ABOVE_NINTH);
            let me = m.own_handle();
            m.write(payload, me);
            let send = m.look_up_send_sized();
            let control = m.current_control();
            m.call_descriptor(send, [control, 0, message::WORKER_HIT, payload, 4, 0]);
            let sound = m.read(at(worker::SOUND));
            if sound != NO_HANDLE {
                m.play_sound([sound, 2, SELF, 0, NO_HANDLE, 0, 1, 1]);
            }
            m.send_sized(SELF, message::HEALTH_CHANGED, 0, 0);
            m.write(at(worker::LAST_STATE), state);
            if !matches!(state, 5..=7) {
                m.request_state(this, DEAD);
            }
            m.write_u8(at(worker::IS_HIT), 1);
            m.with([TENTH]).call(engine::FADE, [SELF, 0, 0, 0, 1]);
        });
    }

    fn survivor_on_hit(&mut self, this: u32, hit: u32) {
        const DEAD: u32 = 0x10;
        let at = |offset| this.wrapping_add(offset);
        self.framed(frame::SURVIVOR_ON_HIT, |m| {
            m.answer(hit, result::REFUSED);
            if m.read(global::PHASE) != global::PLAYING {
                return;
            }
            let state = state_of(m.memory, this);
            // The states he can be hit in. Only six bits of a shift count.
            let can_be_hit = 1u64.wrapping_shl(state) as u32 & m.read(at(survivor::STATES)) != 0;
            if state != requested_state_of(m.memory, this) || m.read_u8(at(survivor::IS_READY)) == 0 || state == DEAD || !can_be_hit
                || m.attacker_type(hit) != entity::CHARACTER
            {
                return;
            }
            m.write_u8(at(survivor::IS_READY), 0);
            let payload = m.local(PAYLOAD);
            let me = m.own_handle();
            m.write(payload, me);
            m.write(payload.wrapping_add(4), m.read(hit.wrapping_add(hit::DAMAGE)));
            // One look for both sends.
            let send = m.look_up_send();
            let i = m.call_descriptor(send, [m.read(global::LEVEL_MANAGER), 0, message::GET_CURRENT, 0]);
            let control = m.read(global::CONTROLS.wrapping_add(i.wrapping_mul(4)));
            m.call_descriptor(send, [control, 0, message::SURVIVOR_HIT, payload]);
            m.request_state(this, DEAD);
            m.answer(hit, result::ACCEPTED);
            m.write(at(survivor::LAST_STATE), state);
        });
    }

    /// Hurts the metro, whoever that is from. `payload` has the damage, and gets
    /// what is left.
    fn damage_metro(&mut self, this: u32, payload: u32) {
        const DAMAGE: u32 = 4;
        const LEFT: u32 = 8;
        const RATIO: u32 = 0x80;
        const HEALTH_BAR: u32 = 0x33E2_5016;
        let at = |offset| this.wrapping_add(offset);
        self.framed(frame::DAMAGE_METRO, |m| {
            m.write(payload.wrapping_add(LEFT), 0x00FF_FFFF);
            if m.read(global::PHASE) != global::PLAYING || state_of(m.memory, this) != 2 {
                return;
            }
            let left = m.read(at(metro::HEALTH)).wrapping_sub(m.read(payload.wrapping_add(DAMAGE)));
            m.write(at(metro::HEALTH), left);
            m.write(payload.wrapping_add(LEFT), left);
            let flags = m.memory.read_u16(at(metro::FLAGS));
            m.memory.write_u16(at(metro::FLAGS), flags | metro::HIT);

            // The payload can be a part of the metro.
            let health = m.read(at(metro::HEALTH));
            if health as i32 >= 0 {
                let full = m.read(config(m.memory, this, metro::CONFIG).wrapping_add(0x44));
                let ratio = single(div(signed(health), unsigned(full)));
                let shared = m.local(RATIO);
                m.set(shared, ratio);
                let warns = m.read_u8(at(metro::HAS_WARNED)) == 0 && m.read(at(metro::NO_WARNING)) == 0 && ratio < 0.75;
                if warns {
                    m.write_u8(at(metro::HAS_WARNED), 1);
                    let text = m.call(engine::FIND_TEXT, [0x83, 0x6FFD_2CA9]);
                    m.with([5.0, 0.0, 0.0]).call_module(module::SHOW_CAPTION, [text]);
                }
                let health = if warns { m.read(at(metro::HEALTH)) } else { health };
                m.set_health_bar(health, full, HEALTH_BAR);
                m.send_sized(SELF, message::METRO_HEALTH, shared, 4);
            } else if flags & metro::LOST == 0 {
                m.memory.write_u16(at(metro::FLAGS), flags | metro::HIT | metro::LOST);
                let [a, b, c, d] = metro::SOUND.map(|offset| m.read(at(offset)));
                let me = m.own_handle();
                m.play_sound([a, b, c, d, me, 0, m.read_u8(at(metro::SOUND_BYTE)).into(), 0]);
                let send = m.look_up_send();
                let hero = m.resolve_hero();
                m.call_descriptor(send, [hero, 0, message::METRO_LOST, 0]);
            }
        });
    }

    // ---- emblems ----

    /// Marks an emblem as found: the bit of its place in the level's table, not of
    /// its number. One that is not in there gets the bit after the last one, which
    /// nobody counts.
    fn collect_emblem(&mut self, emblem: u32, table: u32) {
        const PLACES: u32 = 200;
        self.framed(frame::COLLECT_EMBLEM, |m| {
            let places = emblems::PLACES.wrapping_add(table.wrapping_mul(0x324));
            let is_empty = m.read(places.wrapping_add(4 * PLACES)) == 0;
            let place = (0..PLACES).map(|i| (emblem % PLACES + i) % PLACES)
                .find(|&place| !is_empty && m.read(places.wrapping_add(4 * place)) == emblem)
                .unwrap_or(PLACES);
            let byte = emblems::FOUND.wrapping_add(table.wrapping_mul(emblems::FOUND_SIZE)).wrapping_add(place / 8);
            m.write_u8(byte, m.read_u8(byte) | 1 << (place % 8));
            let level = m.read(global::LEVEL);
            if let Some(&challenge) = challenge::EMBLEMS.get((level as usize).wrapping_sub(1)) {
                m.add_progress(challenge);
            }
        });
    }
}

/// A sand enemy. The big ones have [`TARGET`](sand::TARGET) there too.
mod sand {
    pub const TARGET: u32 = 0x1F4;
    pub const CONFIG: u32 = 0x534;
    pub const TARGET_BITS: u32 = 0xD1C;
    /// What the effects of hits are called, dry and wet.
    pub const EFFECTS: u32 = 0xEA0;
    pub const WET_SECONDS: u32 = 0xEAC;
    /// {dry mesh, its material, wet mesh, its material}
    pub const LOOKS: [u32; 2] = [0xEB0, 0xEC4];
    pub const WET_EFFECT: u32 = 0xEC0;
    pub const BITS: u32 = 0xF1C;
    /// [`BITS`].
    pub const WET: u32 = 0x8000_0000;
    pub const BIT_8: u32 = 0x0800_0000;

    pub mod method {
        /// (entity).
        pub const SET_TARGET: u32 = 0x44;
        /// (state).
        pub const SET_STATE: u32 = 0xE0;
    }
}
mod heavy {
    /// Points at a pointer.
    pub const CONFIG: u32 = 0x53C;
    pub const BITS: u32 = 0x550;
    pub const WET: u32 = 0x2000;
    pub const MESHES: u32 = 0xA28;
    pub const WET_SECONDS: u32 = 0xA34;
    pub const IS_WET: u32 = 0xA38;
    pub const EFFECT: u32 = 0xA3C;
}
mod hero {
    /// Points at a pointer.
    pub const CONFIG: u32 = 0x48;
}
/// Who works at the dam. The hero cannot hurt him.
mod worker {
    pub const LAST_STATE: u32 = 0x5F4;
    pub const SOUND: u32 = 0x600;
    pub const IS_HIT: u32 = 0x608;
}
/// Who has to survive the Scorpion.
mod survivor {
    pub const IS_READY: u32 = 0x644;
    pub const LAST_STATE: u32 = 0x648;
    pub const STATES: u32 = 0x64C;
}
mod metro {
    /// Points at a pointer.
    pub const CONFIG: u32 = 0x58;
    pub const HEALTH: u32 = 0x7C;
    pub const FLAGS: u32 = 0x80;
    pub const NO_WARNING: u32 = 0x88;
    pub const HAS_WARNED: u32 = 0xD4;
    pub const SOUND: [u32; 4] = [0xF8, 0x104, 0xFC, 0x100];
    pub const SOUND_BYTE: u32 = 0x108;

    /// [`FLAGS`].
    pub const HIT: u16 = 0x4;
    pub const LOST: u16 = 0x40;
}
mod emblems {
    use super::statistics::LIVE;
    pub const PLACES: u32 = LIVE + 0xC;
    /// A bit for each place.
    pub const FOUND: u32 = LIVE + 0x330;
    pub const FOUND_SIZE: u32 = 25;
}

// ---- entry points ------------------------------------------------------------

/// 0x3050E1B4: applies the modifiers r5 to the numbers r4, of an actor's block r3.
pub fn apply_modifier(c: &mut PpuContext, memory: &impl GuestMemory) {
    let [block, out, modifiers] = [3, 4, 5].map(|r: usize| c.gpr[r] as u32);
    modify(memory, block, out, modifiers);
}

/// 0x304DAD04: r3 = what the damage r4 is to the Scorpion r3.
pub fn scale_damage(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = scaled_damage(memory, c.gpr[3] as u32, c.gpr[4] as u32).into();
}

/// 0x307CD558: the Scorpion r3 begins his round r4.
pub fn begin_round(c: &mut PpuContext, memory: &impl GuestMemory) {
    start_round(memory, c.gpr[3] as u32, c.gpr[4] as u32);
}

/// 0x304DAD34: f1 = a value of the Scorpion r3.
pub fn round_value(c: &mut PpuContext, memory: &impl GuestMemory) {
    let config = config(memory, c.gpr[3] as u32, scorpion::PART_CONFIG);
    c.fpr[1] = read_single(memory, config.wrapping_add(scorpion::part_config::ROUND_VALUE));
}

/// 0x307CCF04: f1 = another one, that is 5 once if a flag says so.
pub fn one_shot_value(c: &mut PpuContext, memory: &impl GuestMemory) {
    let this = c.gpr[3] as u32;
    let flags = this.wrapping_add(scorpion::FLAGS);
    c.fpr[1] = if memory.read_u32(flags) & scorpion::flag::ONE_SHOT != 0 {
        change_bits(memory, flags, scorpion::flag::ONE_SHOT, 0);
        5.0
    } else {
        read_single(memory, config(memory, this, scorpion::ROUND_CONFIG).wrapping_add(scorpion::round_config::ONE_SHOT_VALUE))
    };
}

/// 0x307CCEC8: r3 = the state for the next attack of the Scorpion r3.
pub fn pick_attack(c: &mut PpuContext, memory: &impl GuestMemory) {
    let at = |offset| (c.gpr[3] as u32).wrapping_add(offset);
    c.gpr[3] = if memory.read_u32(at(scorpion::BITS)) & scorpion::bit::COUNTERED != 0 {
        0x2A
    } else if memory.read_u32(at(scorpion::ROUND)) == 0 {
        0x29
    } else {
        memory.write_u32(at(scorpion::NEXT_STATE), 2);
        0x2C
    };
}

/// 0x3084CD18: empties the copy of a level's statistics at r3.
pub fn clear_block(c: &mut PpuContext, memory: &impl GuestMemory) {
    let at = |offset| (c.gpr[3] as u32).wrapping_add(offset);
    (0..200).for_each(|i| memory.write_u32(at(8 + 4 * i), NO_HANDLE));
    memory.write_u32(at(0x328), 0);
    (0..emblems::FOUND_SIZE).for_each(|i| memory.write_u8(at(0x32C + i), 0));
    (0x348..0x37C).step_by(4).chain([0]).for_each(|offset| memory.write_u32(at(offset), 0));
}

/// 0x3084DAC8: the level begins: nothing was counted yet.
pub fn reset_stats(_: &mut PpuContext, memory: &impl GuestMemory) {
    const COUNTERS: u32 = 0x34C;
    let live = |offset| statistics::LIVE + offset;
    (0..3).for_each(|i| memory.write_u32(live(4 * i), NO_HANDLE));
    (0..200).for_each(|i| memory.write_u32(emblems::PLACES + 4 * i, NO_HANDLE));
    memory.write_u32(live(0x32C), 0);
    (0..emblems::FOUND_SIZE).for_each(|i| memory.write_u8(emblems::FOUND + i, 0));
    (COUNTERS..0x38C).step_by(4).chain([essence::LIVE]).for_each(|offset| memory.write_u32(live(offset), 0));
    (0..3).for_each(|i| memory.write_u32(global::LEVEL_TIME + 4 * i, 0));
    [0, 8].into_iter().for_each(|offset| memory.write_u8(global::LEVEL_STATE + offset, 1));
    [0xC, 0x10, 0x18].into_iter().for_each(|offset| memory.write_u32(global::LEVEL_STATE + offset, NO_HANDLE));
}

/// In the statistics: the essence now, at the start of the level, and at the
/// checkpoint.
mod essence {
    pub const LIVE: u32 = 0xA84;
    pub const COPIES: [u32; 2] = [0x38C, 0x708];
}

/// 0x3084D350: keeps the essence for when the level starts again.
pub fn store_essence(_: &mut PpuContext, memory: &impl GuestMemory) {
    let essence = memory.read_u32(statistics::LIVE + essence::LIVE);
    essence::COPIES.into_iter().for_each(|offset| memory.write_u32(statistics::LIVE + offset, essence));
}

/// Declares entry points of functions with two arguments, r3 and r4.
macro_rules! acting {
    ($($(#[$doc:meta])* $name:ident => $method:ident;)*) => {$(
        $(#[$doc])*
        pub fn $name(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
            let [r3, r4] = [3, 4].map(|r: usize| c.gpr[r] as u32);
            Caller::new(c, memory, calls).$method(r3, r4);
        }
    )*};
}
/// The same, with r3 as the result.
macro_rules! answering {
    ($($(#[$doc:meta])* $name:ident => $method:ident;)*) => {$(
        $(#[$doc])*
        pub fn $name(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
            let [r3, r4] = [3, 4].map(|r: usize| c.gpr[r] as u32);
            c.gpr[3] = Caller::new(c, memory, calls).$method(r3, r4).into();
        }
    )*};
}
answering! {
    /// 0x307CF3C8: the hit r4 gets the Scorpion r3. r3 = whether he does something.
    scorpion_on_hit => scorpion_on_hit;
    /// 0x304E8268: the same, if he has no shield.
    scorpion_base_on_hit => scorpion_base_on_hit;
    /// 0x3018C620: r3 = whether the attacker r3 is of a class in the list r4.
    is_attacker_allowed => is_attacker_allowed;
    /// 0x30244F50: the hit r4 gets the sand enemy r3. r3 = 0 if it takes health.
    sand_on_hit => sand_on_hit;
    /// 0x3024ADD4: the same for a big one.
    heavy_sand_on_hit => heavy_sand_on_hit;
    /// 0x309569F0: the hit r4 gets the hero r3. r3 = whether that was the last one.
    hero_on_hit => hero_on_hit;
}
acting! {
    /// 0x307CD3F0: the Scorpion r3 lost the health r4.
    count_damage => count_damage;
    /// 0x30207618: the hit r4 gets the dam worker r3.
    worker_on_hit => worker_on_hit;
    /// 0x304F8364: the hit r4 gets the civilian r3.
    survivor_on_hit => survivor_on_hit;
    /// 0x306B20C0: the metro r3 takes the damage at r4.
    damage_metro => damage_metro;
    /// 0x3084D370: the hero found the emblem r3, of the table r4.
    collect_emblem => collect_emblem;
}

/// 0x304DAEE4: sends r4 to all that are near.
pub fn send_around(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let message = c.gpr[4] as u32;
    Caller::new(c, memory, calls).send_around(message);
}

/// 0x30244B70: gives the sand enemy r3 its looks.
pub fn refresh_sand(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let this = c.gpr[3] as u32;
    Caller::new(c, memory, calls).refresh_sand(this);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messaging::tests::{Heard, Sparse, run, world};

    const THIS: u32 = 0x2_0000;
    const HIT: u32 = 0x5_0000;
    const HE: u32 = 0x4001;

    /// The Scorpion with 20000 health at most, and a tenth of all damage.
    fn scorpion(health: u32, flags: u32) -> Sparse {
        let memory = world(THIS);
        memory.write_u32(0x30A2_AF54, HE);
        for which in [scorpion::PART_CONFIG, scorpion::ROUND_CONFIG] {
            memory.write_u32(THIS + which, 0x3_0000);
        }
        memory.write_u32(0x3_0000, 0x4_0000);
        memory.write_u32(0x4_0000 + scorpion::part_config::FULL_HEALTH, 20_000);
        memory.write_u32(0x4_0000 + scorpion::part_config::ARMOR, 10);
        memory.write_u32(THIS + scorpion::HEALTH, health);
        memory.write_u32(THIS + scorpion::FLAGS, flags);
        memory
    }
    fn hit(memory: &Sparse, kind: u32, damage: u32) {
        memory.write_u32(HIT + hit::KIND, kind);
        memory.write_u32(HIT + hit::DAMAGE, damage);
        memory.write_u32(HIT + hit::ATTACKER, HE);
    }

    #[test]
    fn a_shield_does_not_help_against_the_last_hit() {
        for (health, damage, left, answer) in [(20_000, 500, 20_000, result::IGNORED), (50, 499, 50, result::IGNORED), (50, 500, 0, result::ACCEPTED)] {
            let (memory, heard) = (scorpion(health, scorpion::flag::SHIELDED), Heard::default());
            hit(&memory, 1, damage);
            assert_eq!(run(scorpion_on_hit, &memory, &heard, &[THIS, HIT]), u32::from(left == 0));
            assert_eq!((memory.read_u32(THIS + scorpion::HEALTH), memory.read_u32(HIT + hit::RESULT)), (left, answer));
        }
    }

    #[test]
    fn he_has_three_rounds() {
        let heard = Heard::default();
        let memory = scorpion(16_667, 0);
        run(count_damage, &memory, &heard, &[THIS, 3333]);
        assert_eq!(memory.read_u32(THIS + scorpion::FLAGS), 0);
        run(count_damage, &memory, &heard, &[THIS, 1]);
        assert_eq!(memory.read_u32(THIS + scorpion::FLAGS), scorpion::flag::AT_HALF);
        assert_eq!(heard.0.take(), []);
        for (health, round, begins) in [(13_334, 0, false), (13_333, 0, true), (6667, 1, false), (6666, 1, true), (1, 2, false)] {
            let memory = scorpion(health, scorpion::flag::HALF_DONE);
            memory.write_u32(THIS + scorpion::ROUND, round);
            run(count_damage, &memory, &heard, &[THIS, 1]);
            let called = heard.0.take();
            assert_eq!(called.iter().map(|call| call.1[1]).collect::<Vec<_>>(), if begins { vec![round + 1] } else { vec![] }, "{health}");
        }
    }

    #[test]
    fn numbers_wrap_and_then_have_limits() {
        for (before, part, after) in [(1000, 0.5f32, 1500), (1000, -0.25, 750), (1000, -2.0, 5000), (7, 0.0, 7), (7, f32::NAN, 7)] {
            let memory = Sparse::default();
            for (address, value) in [(THIS + stats::BASE, 1000), (THIS + stats::MAX, 5000), (0x3_0000, before), (0x4_0000, part.to_bits())] {
                memory.write_u32(address, value);
            }
            run(|c, memory, _| apply_modifier(c, memory), &memory, &Heard::default(), &[THIS, 0x3_0000, 0x4_0000]);
            assert_eq!(memory.read_u32(0x3_0000), after, "{part}");
        }
    }

    #[test]
    fn an_emblem_is_the_bit_of_its_place() {
        let (memory, heard) = (world(THIS), Heard::default());
        memory.put(emblems::PLACES + 4 * 199, &[399]);
        memory.put(emblems::PLACES, &[599]);
        memory.put(emblems::PLACES + 4 * 200, &[2]);
        let found = |emblem| {
            run(collect_emblem, &memory, &heard, &[emblem, 0]);
            [0, 24, 25].map(|i| memory.read_u8(emblems::FOUND + i))
        };
        assert_eq!([found(399), found(599)], [[0, 0x80, 0], [1, 0x80, 0]]);
        // One that is not there is after the last one.
        assert_eq!(found(12), [1, 0x80, 1]);
    }

    #[test]
    fn dry_sand_takes_nothing() {
        for (bits, answer) in [(0, 1), (sand::WET, 0)] {
            let (memory, heard) = (world(THIS), Heard::default());
            memory.write_u32(THIS + sand::BITS, bits);
            memory.write_u32(THIS + sand::EFFECTS, 0x4_0000);
            hit(&memory, 1, 500);
            assert_eq!(run(sand_on_hit, &memory, &heard, &[THIS, HIT]), answer);
            assert_eq!([hit::DAMAGE, hit::RESULT].map(|offset| memory.read_u32(HIT + offset)), [500, 3 * answer]);
        }
    }

    #[test]
    fn damage_to_the_hero_wraps() {
        for (damage, factor, level, sent) in [(100, 0.5f32, 4, 235), (100, 0.5, 3, 50), (u32::MAX, 2.0, 3, 0), (10, -1.0, 3, (-10i32) as u32), (3, f32::NAN, 3, 0)] {
            let (memory, heard) = (world(THIS), Heard::default());
            memory.write_u32(global::LEVEL, level);
            memory.write_u32(global::DIFFICULTY, 2);
            memory.write_u32(THIS + hero::CONFIG, 0x3_0000);
            memory.write_u32(0x3_0000, 0x4_0000);
            memory.put(0x4_0008, &[0x0040_0000]);
            memory.write_u32(0x4_0048, factor.to_bits());
            hit(&memory, 1, damage);
            run(hero_on_hit, &memory, &heard, &[THIS, HIT]);
            let payload = heard.0.borrow().last().unwrap().1[3];
            assert_eq!(memory.read_u32(payload), sent, "{damage} times {factor}");
        }
    }
}
