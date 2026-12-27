//! What GameLogic's objects tell each other in a fight: the states of all objects,
//! the combo scorer, and the meter that counts the hits.
//!
//! A send runs the receiver to its end before it returns, and that can send more,
//! or change anything. So every handle, global and payload is read again after a
//! call, and the engine's functions are looked up for every one: the port's cheats
//! put themselves around both sends while the game runs. They also write the combo
//! sums between any two sends. All state stays in guest memory.
//!
//! Some originals look a send up before they make another call. Those do so here.
//! Payloads are where the originals have them, for whoever keeps the pointer.
//! Scratch registers are not reproduced: no caller reads them.
//!
//! The rules: `docs/wave2_combat_messaging.md`.

use crate::caller::{Caller, Engine, Frame, SELF};
use crate::float::{add, mul, single, sub};
use crate::gamelogic::{copy_single, read_single, write_single};
use crate::guest::{GuestCalls, GuestMemory, PpuContext};

mod global {
    /// How far the timer and the meter got: the meter's data pointer is there.
    pub const METER_DATA: u32 = 0x30A9_117C;
    pub const TIMER: u32 = 0x30A1_5490;
    pub const TIMER_PARENT: u32 = 0x30A1_5494;
    /// Handles.
    pub const SCORER: u32 = 0x30A1_5498;
    pub const METERS: u32 = 0x30A2_AF44;
    pub const WIDGET_COUNT: u32 = 0x30A2_4E5C;
    pub const WIDGETS: u32 = 0x30AA_0404;
    /// Which of the four heroes is played, from 1 on.
    pub const HERO_IN_PLAY: u32 = 0x30AB_0468;
    /// {u32 hours, u32 minutes, f32 seconds}
    pub const HIT_CLOCK: u32 = 0x30AB_05BC;
    /// Seconds between two hits of a combo, at most.
    pub const COMBO_WINDOW: u32 = 0x30AB_0428;
}

/// The statistics of the level that is played. Those of a meter are 4 bytes times
/// its number further on: there is only one, number 0, and those of others would
/// overlap.
pub(crate) mod statistics {
    pub const LIVE: u32 = 0x30AA_F9A0;
    pub const BEST_RANK: u32 = LIVE + 0x350;
    pub const COMBOS_ENDED: u32 = LIVE + 0x354;
    pub const AVERAGE_COMBO: u32 = LIVE + 0x358;
    /// The hits of the combo that is going on.
    pub const HIT_COUNT: u32 = LIVE + 0x35C;
    pub const LAST_HIT_TIME: u32 = LIVE + 0x360;
    pub const HITS: u32 = LIVE + 0x378;
    pub const COMBO_WEIGHT_SUM: u32 = LIVE + 0x384;
    pub const COMBO_COUNT: u32 = LIVE + 0x388;
}

/// The scorer's moves, and what each combo is worth now.
mod scorer {
    pub const STATE: u32 = 0x30A9_1188;
    /// {u32 move, u8 whether it landed}, 8 bytes each.
    pub const MOVES: u32 = STATE;
    pub const MOST_MOVES: u32 = 20;
    /// Points at a pointer.
    pub const CONFIG: u32 = STATE + 0xA0;
    pub const ROW_COUNT: u32 = STATE + 0xA4;
    pub const WEIGHTS: u32 = STATE + 0xA8;
    pub const NO_MOVE: u32 = 0x51;

    /// In the object: how many moves there are.
    pub const LENGTH: u32 = 0x40;
}

/// A combo in the scorer's configuration.
mod row {
    /// A u16 from here on to where the moves are, words.
    pub const MOVES: u32 = 0x4;
    pub const LENGTH: u32 = 0x6;
    pub const START_WEIGHT: u32 = 0xC;
    /// For each time it is done again.
    pub const REPEAT: u32 = 0x14;
}

/// What every object with states has.
mod object {
    /// What its prefab has for it.
    pub const DATA: u32 = 0x4;
    pub const STATE_COUNT: u32 = 0x10;
    pub const REQUESTED: u32 = 0x14;
    /// A u16.
    pub const CURRENT: u32 = 0x18;
}

mod engine {
    use super::Engine;
    const MESSAGES: u32 = 0x30AA_5120;
    const WORLD: u32 = 0x30AA_515C;
    /// (to, selector, message, payload) -> what the receiver returns.
    pub const SEND: Engine = (MESSAGES, 0);
    /// (to, selector, message, payload, bytes, 0).
    pub const SEND_SIZED: Engine = (MESSAGES, 0x28);
    /// (object, state).
    pub const STATE_REQUESTED: Engine = (MESSAGES, 0x34);
    /// (handle, 0) -> a pointer.
    pub const PREFAB_DATA: Engine = (MESSAGES, 0x54);
    /// (parent, 0, 0) -> a handle.
    pub const NEW_TIMER: Engine = (WORLD, 0xA8);
    pub const FREE_TIMER: Engine = (WORLD, 0xAC);
    pub const STOP_TIMER: Engine = (WORLD, 0xB0);
    /// (timer), f1 = seconds.
    pub const SET_TIMER: Engine = (WORLD, 0xB8);
    pub const RESTART_TIMER: Engine = (WORLD, 0xBC);
}

/// Functions of the same module that others have replaced too, or could.
mod module {
    pub const SET_STATE: u32 = 0x3078_73F4;
    pub const BASE_ON_MESSAGE: u32 = 0x3078_72C4;
}

mod message {
    /// All objects: there they are.
    pub const LOAD: u32 = 0x1B;

    // The scorer's. {move}
    pub const PUSH: u32 = 0x3E8;
    pub const CLEAR: u32 = 0x3E9;
    pub const SCORE: u32 = 0x3EA;
    /// {move}: to push it, by way of the engine.
    pub const FORWARD: u32 = 0x3EB;
    pub const LANDED: u32 = 0x3EC;
    pub const RESET_WEIGHTS: u32 = 0x3ED;

    // The meter's.
    /// {?, whether it goes on}
    pub const LEVEL: u32 = 7;
    /// {hits}: a combo is over.
    pub const COMBO_ENDED: u32 = 0x4D98_1157;
    pub const HIT_LANDED: u32 = 0x85AC_BF21;

    // To a widget. {u8: whether}
    pub const SHOW: u32 = 0xBF1F_CDA7;
    pub const HIT_COUNT: u32 = 0xD114_1565;

    // To the hero, who answers in the payload. {u8}
    pub const MAY_FINISH: u32 = 0x49F2_622F;
    pub const IS_BUSY: u32 = 0x7083_5B9B;
}

mod frame {
    use super::Frame;
    pub const SET_STATE: Frame = (0x3078_73F4, 0x80);
    pub const BASE_ON_MESSAGE: Frame = (0x3078_72C4, 0x80);
    pub const SCORER_ON_MESSAGE: Frame = (0x3046_79A0, 0xC0);
    pub const FINISH_SEQUENCE: Frame = (0x3046_78B4, 0x90);
    pub const PUSH_MOVE: Frame = (0x3046_6F08, 0x80);
    pub const CLEAR_SEQUENCE: Frame = (0x3046_6F74, 0x80);
    pub const SCORE_SEQUENCE: Frame = (0x3046_6FDC, 0x80);
    pub const RESET_WEIGHTS: Frame = (0x3046_7044, 0x80);
    pub const MARK_LANDED: Frame = (0x3046_7294, 0x80);
    pub const END_COMBO: Frame = (0x3046_3DB0, 0xB0);
    pub const REFRESH_COMBO: Frame = (0x3046_4284, 0x90);
    pub const METER_ON_MESSAGE: Frame = (0x3046_51E8, 0xC0);
    pub const IS_MOVE_BLOCKED: Frame = (0x3046_455C, 0xA0);
    pub const UPDATE_RANK: Frame = (0x3084_CB28, 0x90);
    pub const LAND_HIT: Frame = (0x3084_DDCC, 0xD0);
}
/// Where most frames have what a send points to.
const PAYLOAD: u32 = 0x70;
/// For some it is above the frame: where the caller has room for the argument.
const HOME: u32 = 0x30;

/// A combo has at most this many hits.
const MOST_HITS: u32 = 999;

/// The place of a move of the sequence.
fn move_at(i: u32) -> u32 {
    scorer::MOVES.wrapping_add(i.wrapping_mul(8))
}
const LANDED: u32 = 4;

/// Follows a u16 that says how far on something is.
pub(crate) fn follow(memory: &impl GuestMemory, address: u32) -> u32 {
    address.wrapping_add(memory.read_u16(address).into())
}

/// The state an object is in.
pub(crate) fn state_of(memory: &impl GuestMemory, this: u32) -> u32 {
    memory.read_u16(this.wrapping_add(object::CURRENT)).into()
}
/// The state it was asked to go to.
pub(crate) fn requested_state_of(memory: &impl GuestMemory, this: u32) -> u32 {
    memory.read_u32(this.wrapping_add(object::REQUESTED))
}

/// What a clock shows, in seconds. The part without the seconds wraps.
fn seconds_of(memory: &impl GuestMemory, clock: u32) -> f64 {
    let [hours, minutes] = [0, 4].map(|offset| memory.read_u32(clock + offset));
    let whole = hours.wrapping_mul(3600).wrapping_add(minutes.wrapping_mul(60));
    single(add(single(whole.into()), read_single(memory, clock + 8)))
}

/// Raises the best rank of a meter.
fn raise_best_rank(memory: &impl GuestMemory, rank: u32, meter: u32) {
    let best = statistics::BEST_RANK.wrapping_add(meter.wrapping_mul(4));
    if rank > memory.read_u32(best) {
        memory.write_u32(best, rank);
    }
}

/// The combos the scorer knows, looked up now.
fn row_at(memory: &impl GuestMemory, table: u32, i: u32) -> u32 {
    let first = follow(memory, table);
    first.wrapping_add(i.wrapping_mul(memory.read_u32(first)))
}
fn row_table(memory: &impl GuestMemory) -> u32 {
    memory.read_u32(memory.read_u32(scorer::CONFIG)).wrapping_add(4)
}
fn weight_at(i: u32) -> u32 {
    scorer::WEIGHTS.wrapping_add(i.wrapping_mul(4))
}
fn restore_weight(memory: &impl GuestMemory, table: u32, i: u32) {
    copy_single(memory, weight_at(i), row_at(memory, table, i).wrapping_add(row::START_WEIGHT));
}

/// If one of the moves landed and they are a combo, adds what that is worth. It is
/// worth less each time, until another one is done.
fn score(memory: &impl GuestMemory, length: u32) {
    if !(0..length).any(|i| memory.read_u8(move_at(i).wrapping_add(LANDED)) != 0) {
        return;
    }
    let rows = memory.read_u32(scorer::ROW_COUNT);
    if rows == 0 {
        return;
    }
    let table = row_table(memory);
    let is_done = |&i: &u32| {
        let row = row_at(memory, table, i);
        u32::from(memory.read_u16(row.wrapping_add(row::LENGTH))) == length && {
            let moves = follow(memory, row.wrapping_add(row::MOVES));
            (0..length).all(|i| memory.read_u32(moves.wrapping_add(4 * i)) == memory.read_u32(move_at(i)))
        }
    };
    let Some(done) = (0..rows).find(is_done) else { return };

    let read = |address| read_single(memory, address);
    let write = |address, value| write_single(memory, address, value);
    let (sum, count, weight) = (read(statistics::COMBO_WEIGHT_SUM), read(statistics::COMBO_COUNT), read(weight_at(done)));
    write(statistics::COMBO_COUNT, single(add(count, 1.0)));
    write(statistics::COMBO_WEIGHT_SUM, single(add(weight, sum)));
    write(weight_at(done), single(mul(weight, read(row_at(memory, table, done).wrapping_add(row::REPEAT)))));
    (0..rows).filter(|&i| i != done).for_each(|i| restore_weight(memory, table, i));
}

fn restore_weights(memory: &impl GuestMemory) {
    let rows = memory.read_u32(scorer::ROW_COUNT);
    if rows != 0 {
        let table = row_table(memory);
        (0..rows).for_each(|i| restore_weight(memory, table, i));
    }
}

impl<M: GuestMemory, G: GuestCalls> Caller<'_, M, G> {
    pub(crate) fn send(&mut self, to: u32, message: u32, payload: u32) -> u32 {
        self.call(engine::SEND, [to, 0, message, payload])
    }
    pub(crate) fn send_selected(&mut self, to: u32, selector: u32, message: u32) {
        self.call(engine::SEND, [to, selector, message, 0]);
    }
    pub(crate) fn send_sized(&mut self, to: u32, message: u32, payload: u32, bytes: u32) {
        self.call(engine::SEND_SIZED, [to, 0, message, payload, bytes, 0]);
    }
    /// The way out for a send, looked up before something else is called.
    pub(crate) fn look_up_send(&self) -> u32 {
        self.descriptor(engine::SEND)
    }
    pub(crate) fn look_up_send_sized(&self) -> u32 {
        self.descriptor(engine::SEND_SIZED)
    }
    /// Asks an object for another state, by way of whatever is around that.
    pub(crate) fn request_state(&mut self, this: u32, state: u32) {
        self.call_module(module::SET_STATE, [this, state]);
    }

    // ---- objects with states ----

    fn set_state(&mut self, this: u32, state: u32) {
        self.framed(frame::SET_STATE, |m| {
            if state < m.read(this.wrapping_add(object::STATE_COUNT)) {
                m.write(this.wrapping_add(object::REQUESTED), state);
                m.call(engine::STATE_REQUESTED, [this, state]);
            }
        });
    }
    fn state_on_message(&mut self, this: u32, id: u32, _payload: u32) -> u32 {
        self.framed(frame::BASE_ON_MESSAGE, |m| {
            if id == message::LOAD {
                m.load_data(this);
            }
        });
        0
    }
    fn load_data(&mut self, this: u32) {
        let data = self.call(engine::PREFAB_DATA, [SELF, 0]);
        self.write(this.wrapping_add(object::DATA), data);
    }

    // ---- the scorer ----

    fn tell_scorer(&mut self, message: u32, payload: u32, bytes: u32) {
        self.send_sized(self.read(global::SCORER), message, payload, bytes);
    }
    fn tell_scorer_only(&mut self, frame: Frame, message: u32) {
        self.framed(frame, |m| m.tell_scorer(message, 0, 0));
    }
    fn clear_sequence(&mut self) {
        self.tell_scorer_only(frame::CLEAR_SEQUENCE, message::CLEAR);
    }
    fn score_sequence(&mut self) {
        self.tell_scorer_only(frame::SCORE_SEQUENCE, message::SCORE);
    }
    fn reset_weights(&mut self) {
        self.tell_scorer_only(frame::RESET_WEIGHTS, message::RESET_WEIGHTS);
    }
    fn mark_landed(&mut self) {
        self.tell_scorer_only(frame::MARK_LANDED, message::LANDED);
    }
    fn push_move(&mut self, action: u32) {
        self.framed(frame::PUSH_MOVE, |m| {
            let payload = m.local(frame::PUSH_MOVE.1 + HOME);
            m.write(payload, action);
            m.tell_scorer(message::PUSH, payload, 4);
        });
    }
    /// The sequence is over, and `action` begins the next one.
    fn finish_sequence(&mut self, action: u32) {
        self.framed(frame::FINISH_SEQUENCE, |m| {
            let payload = m.local(frame::FINISH_SEQUENCE.1 + HOME);
            m.write(payload, action);
            m.tell_scorer(message::SCORE, 0, 0);
            m.tell_scorer(message::CLEAR, 0, 0);
            m.tell_scorer(message::FORWARD, payload, 4);
        });
    }

    fn scorer_on_message(&mut self, this: u32, id: u32, payload: u32) -> u32 {
        self.framed(frame::SCORER_ON_MESSAGE, |m| {
            let length_at = this.wrapping_add(scorer::LENGTH);
            match (id, m.read(length_at)) {
                (message::PUSH, scorer::MOST_MOVES..) | (message::CLEAR | message::SCORE, 0) => return 0,
                (message::PUSH, length) => {
                    m.write(move_at(length), m.read(payload));
                    m.write(length_at, m.read(length_at).wrapping_add(1));
                }
                (message::CLEAR, _) => {
                    m.write(length_at, 0);
                    for i in 0..scorer::MOST_MOVES {
                        m.write_u8(move_at(i) + LANDED, 0);
                        m.write(move_at(i), scorer::NO_MOVE);
                    }
                    return 0;
                }
                (message::SCORE, length) => score(m.memory, length),
                (message::FORWARD, _) => {
                    let copy = m.local(PAYLOAD);
                    m.write(copy, m.read(payload));
                    m.tell_scorer(message::PUSH, copy, 4);
                }
                (message::LANDED, length) if length != 0 => m.write_u8(move_at(length - 1).wrapping_add(LANDED), 1),
                (message::RESET_WEIGHTS, _) => restore_weights(m.memory),
                _ => {}
            }
            m.call_module(module::BASE_ON_MESSAGE, [this, id, payload])
        })
    }

    // ---- the meter ----

    /// Whether the last hit is too long ago for one at `now` to go on with it.
    fn is_combo_over(&self, now: f64) -> bool {
        single(sub(now, self.single(statistics::LAST_HIT_TIME))) > self.single(global::COMBO_WINDOW)
    }
    /// Tells a meter how long the combo was, and has it in the average. The receiver
    /// can change the number, which is at `payload`.
    fn report_combo(&mut self, payload: u32, hits: u32, meter: u32) {
        let at = |field: u32| field.wrapping_add(meter.wrapping_mul(4));
        self.write(payload, hits);
        self.send(self.read(at(global::METERS)), message::COMBO_ENDED, payload);
        let (hits, combos) = (self.read(payload), self.read(at(statistics::COMBOS_ENDED)));
        let all = combos.wrapping_mul(self.read(at(statistics::AVERAGE_COMBO))).wrapping_add(hits);
        let combos = combos.wrapping_add(1);
        self.write(at(statistics::COMBOS_ENDED), combos);
        self.write(at(statistics::AVERAGE_COMBO), all.checked_div(combos).unwrap_or(0));
    }
    fn update_rank(&mut self, hits: u32, meter: u32) {
        self.framed(frame::UPDATE_RANK, |m| m.report_combo(m.local(frame::UPDATE_RANK.1 + HOME), hits, meter));
    }

    /// A hit of kind `kind` got somebody, and `landed` if it was the hero's.
    fn land_hit(&mut self, landed: u32, kind: u32, meter: u32) {
        /// It takes no health, and is no part of a combo.
        const HARMLESS: u32 = 0x3A;
        let at = |field: u32| field.wrapping_add(meter.wrapping_mul(4));
        self.framed(frame::LAND_HIT, |m| {
            if kind == HARMLESS {
                return;
            }
            m.write(at(statistics::HITS), m.read(at(statistics::HITS)).wrapping_add(1));
            if landed == 0 {
                return;
            }
            let count_at = at(statistics::HIT_COUNT);
            let (count, now) = (m.read(count_at), seconds_of(m.memory, global::HIT_CLOCK));
            let is_over = count != 0 && m.is_combo_over(now);
            if is_over {
                m.report_combo(m.local(PAYLOAD), count, meter);
                m.write(count_at, 0);
            }
            m.set(statistics::LAST_HIT_TIME, now);
            // For meter 1 the time is where the count is, so that is read again.
            let count = if count == 0 || is_over { m.read(count_at).wrapping_add(1) } else { count.wrapping_add(1).min(MOST_HITS) };
            m.write(count_at, count);
            m.send(m.read(at(global::METERS)), message::HIT_LANDED, 0);
        });
    }

    /// The meter's widget, or 0 if there are not that many.
    fn meter_widget(&self) -> u32 {
        const WIDGET: u32 = 16;
        if self.read(global::WIDGET_COUNT) > WIDGET { self.read(global::WIDGETS).wrapping_add(WIDGET * 0xAC) } else { 0 }
    }
    /// Shows or hides it. The receiver can change its mind about that.
    fn show_meter(&mut self, shown: bool) {
        const SHOWN: u32 = 0xA4;
        let payload = self.local(PAYLOAD);
        self.write_u8(payload, shown.into());
        let widget = self.meter_widget();
        self.send_sized(self.read(widget), message::SHOW, payload, 1);
        self.write_u8(widget.wrapping_add(SHOWN), self.read_u8(payload));
    }

    fn end_combo(&mut self) {
        self.framed(frame::END_COMBO, |m| {
            let count = m.read(statistics::HIT_COUNT);
            if count != 0 && m.is_combo_over(seconds_of(m.memory, global::HIT_CLOCK)) {
                m.update_rank(count, 0);
                m.write(statistics::HIT_COUNT, 0);
            }
            m.show_meter(m.read(statistics::HIT_COUNT) != 0);
            m.send(m.read(m.meter_widget()), message::HIT_COUNT, 0);
        });
    }
    fn go_on_with_combo(&mut self) {
        self.call(engine::STOP_TIMER, [self.read(global::TIMER)]);
        self.call(engine::RESTART_TIMER, [self.read(global::TIMER)]);
        self.end_combo();
        self.mark_landed();
    }
    fn refresh_combo(&mut self) {
        self.framed(frame::REFRESH_COMBO, |m| m.go_on_with_combo());
    }

    fn meter_on_message(&mut self, this: u32, id: u32, payload: u32) -> u32 {
        self.framed(frame::METER_ON_MESSAGE, |m| {
            match id {
                message::HIT_LANDED => m.go_on_with_combo(),
                message::LOAD => {
                    const WINDOW: u32 = 8;
                    let data_at = this.wrapping_add(object::DATA);
                    m.load_data(this);
                    m.write(global::METER_DATA, data_at);
                    m.call(engine::FREE_TIMER, [m.read(global::TIMER)]);
                    let timer = m.call(engine::NEW_TIMER, [m.read(global::TIMER_PARENT), 0, 0]);
                    m.write(global::TIMER, timer);
                    let seconds = m.single(m.read(data_at).wrapping_add(WINDOW));
                    m.with([seconds]).call(engine::SET_TIMER, [timer]);
                    copy_single(m.memory, global::COMBO_WINDOW, m.read(data_at).wrapping_add(WINDOW));
                }
                message::COMBO_ENDED => {
                    // {u16: how far on they are, u16: how many}: the hits for each rank.
                    let ranks = m.read(m.read(global::METER_DATA)).wrapping_add(0xC);
                    let count = m.memory.read_u16(ranks.wrapping_add(2)).min(4);
                    let (first, hits) = (follow(m.memory, ranks), m.read(payload));
                    let rank = (0..count.into()).take_while(|i| m.read(first.wrapping_add(4 * i)) <= hits).count();
                    raise_best_rank(m.memory, rank as u32, 0);
                }
                message::LEVEL if m.read(payload.wrapping_add(4)) == 0 => {
                    m.reset_weights();
                    m.show_meter(false);
                    return 2;
                }
                _ => {}
            }
            m.call_module(module::BASE_ON_MESSAGE, [this, id, payload])
        })
    }

    /// Asks the hero something, with `byte` as the answer if there is none.
    fn ask_hero(&mut self, question: u32, byte: u8) -> u8 {
        let payload = self.local(PAYLOAD);
        self.write_u8(payload, byte);
        let send = self.look_up_send();
        let hero = self.resolve_hero();
        self.call_descriptor(send, [hero, 0, question, payload]);
        self.read_u8(payload)
    }
    /// Whether the hero cannot do a move now: 0 if there is nothing against it.
    fn is_move_blocked(&mut self, action: u32, [flags, kind, abilities]: [u32; 3]) -> u32 {
        self.framed(frame::IS_MOVE_BLOCKED, |m| {
            let hero = m.read(global::HERO_IN_PLAY);
            match action {
                0x4F => (hero != 3).into(),
                0x1E | 0x1F => (flags & 0x1_0000 == 0).into(),
                0x4A | 0x4E if hero == 4 => (m.ask_hero(message::MAY_FINISH, 0) ^ 1).into(),
                0xD | 0x33 => (m.ask_hero(message::IS_BUSY, 1) != 0).into(),
                0x2D if kind == 1 => (abilities & 4 == 0).into(),
                _ => 1,
            }
        })
    }
}

// ---- entry points ------------------------------------------------------------

/// 0x30787458: r3 = the state of the object r3.
pub fn current_state(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = state_of(memory, c.gpr[3] as u32).into();
}

/// 0x30787450, and 0x307874E0 again: r3 = the state the object r3 was asked to go to.
pub fn requested_state(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = requested_state_of(memory, c.gpr[3] as u32).into();
}

/// 0x3084CAF8: the best rank of the meter r4 is at least r3.
pub fn best_rank(c: &mut PpuContext, memory: &impl GuestMemory) {
    raise_best_rank(memory, c.gpr[3] as u32, c.gpr[4] as u32);
}

/// 0x3084CAD4: the meter r4 has the handle r3.
pub fn set_combo_handle(c: &mut PpuContext, memory: &impl GuestMemory) {
    memory.write_u32(global::METERS.wrapping_add((c.gpr[4] as u32).wrapping_mul(4)), c.gpr[3] as u32);
}

/// Declares entry points that take registers, and do something.
macro_rules! acting {
    ($($(#[$doc:meta])* $name:ident => $method:ident($($register:literal),*);)*) => {$(
        $(#[$doc])*
        pub fn $name(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
            let m = &mut Caller::new(c, memory, calls);
            m.$method($(m.c.gpr[$register] as u32),*);
        }
    )*};
}
acting! {
    /// 0x307873F4: asks the object r3 for the state r4, if it has one.
    set_state => set_state(3, 4);
    /// 0x30466F08: adds the move r3 to the sequence.
    push_move => push_move(3);
    /// 0x30466F74: forgets the sequence.
    clear_sequence => clear_sequence();
    /// 0x30466FDC: pays for the sequence, if it is a combo.
    score_sequence => score_sequence();
    /// 0x30467044: all combos are worth what they were at first.
    reset_weights => reset_weights();
    /// 0x30467294: the last move of the sequence got somebody.
    mark_landed => mark_landed();
    /// 0x304678B4: pays for the sequence and begins one with the move r3.
    finish_sequence => finish_sequence(3);
    /// 0x30463DB0: ends the combo if it is over, and shows how things are.
    end_combo => end_combo();
    /// 0x30464284: a hit: the time runs anew.
    refresh_combo => refresh_combo();
    /// 0x3084CB28: a combo of r3 hits is over, for the meter r4.
    update_rank => update_rank(3, 4);
    /// 0x3084DDCC: a hit of kind r4. r3: whether it counts for the combo of meter r6.
    land_hit => land_hit(3, 4, 6);
}

/// Declares entry points for message handlers: the object r3 gets the message r4
/// with what is at r5. r3 = its answer.
macro_rules! receiving {
    ($($(#[$doc:meta])* $name:ident => $method:ident;)*) => {$(
        $(#[$doc])*
        pub fn $name(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
            let [this, id, payload] = [3, 4, 5].map(|r: usize| c.gpr[r] as u32);
            c.gpr[3] = Caller::new(c, memory, calls).$method(this, id, payload).into();
        }
    )*};
}
receiving! {
    /// 0x307872C4: any object with states.
    state_on_message => state_on_message;
    /// 0x304679A0: `ComboScoreManager`.
    scorer_on_message => scorer_on_message;
    /// 0x304651E8: `ComboManager`.
    meter_on_message => meter_on_message;
}

/// 0x3046455C: r3 = 0 if the hero can do the move r3 now, going by r4, r5 and r6.
pub fn is_move_blocked(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [action, flags, kind, abilities] = [3, 4, 5, 6].map(|r: usize| c.gpr[r] as u32);
    c.gpr[3] = Caller::new(c, memory, calls).is_move_blocked(action, [flags, kind, abilities]).into();
}

/// A game of a few objects, for tests here and in [`crate::combat`].
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Memory that is 0 where nobody wrote.
    #[derive(Default)]
    pub(crate) struct Sparse(RefCell<HashMap<u32, u8>>);
    impl Sparse {
        fn load<const N: usize>(&self, address: u32) -> [u8; N] {
            let bytes = self.0.borrow();
            std::array::from_fn(|i| bytes.get(&(address + i as u32)).copied().unwrap_or(0))
        }
        fn store<const N: usize>(&self, address: u32, value: [u8; N]) {
            self.0.borrow_mut().extend((address..).zip(value));
        }
        /// Writes words one after the other.
        pub(crate) fn put(&self, address: u32, words: &[u32]) {
            (address..).step_by(4).zip(words).for_each(|(at, &word)| self.write_u32(at, word));
        }
    }
    impl GuestMemory for Sparse {
        fn read_u8(&self, a: u32) -> u8 { u8::from_be_bytes(self.load(a)) }
        fn read_u16(&self, a: u32) -> u16 { u16::from_be_bytes(self.load(a)) }
        fn read_u32(&self, a: u32) -> u32 { u32::from_be_bytes(self.load(a)) }
        fn read_u64(&self, a: u32) -> u64 { u64::from_be_bytes(self.load(a)) }
        fn write_u8(&self, a: u32, v: u8) { self.store(a, v.to_be_bytes()) }
        fn write_u16(&self, a: u32, v: u16) { self.store(a, v.to_be_bytes()) }
        fn write_u32(&self, a: u32, v: u32) { self.store(a, v.to_be_bytes()) }
        fn write_u64(&self, a: u32, v: u64) { self.store(a, v.to_be_bytes()) }
    }

    /// An engine whose functions are known by the pointer to their table and their
    /// place in there: 0x30AA515C + 4 is Resolve. Any other call has its address.
    #[derive(Default)]
    pub(crate) struct Heard(pub(crate) RefCell<Vec<(u32, [u32; 4])>>);
    const RESOLVE: u32 = 0x30AA_5160;
    impl GuestCalls for Heard {
        fn indirect(&self, c: &mut PpuContext) {
            let function = c.ctr as u32;
            self.direct(c, function);
            if function != RESOLVE {
                c.gpr[3] = 0;
            }
        }
        fn direct(&self, c: &mut PpuContext, address: u32) {
            self.0.borrow_mut().push((address, [3, 4, 5, 6].map(|r: usize| c.gpr[r] as u32)));
        }
        fn original(&self, _: &mut PpuContext, _: u32) { unreachable!() }
    }
    impl Heard {
        /// The messages that were sent since the last look.
        pub(crate) fn sent(&self) -> Vec<(u32, u32)> {
            self.0.take().into_iter().filter(|call| matches!(call.0, 0x30AA_5120 | 0x30AA_5148)).map(|(_, [to, _, message, _])| (to, message)).collect()
        }
    }

    /// The engine's tables, and an object's own.
    pub(crate) fn world(object: u32) -> Sparse {
        let memory = Sparse::default();
        for (i, cell) in (1..).zip([0x30AA_5120, 0x30AA_5124, 0x30AA_5140, 0x30AA_5148, 0x30AA_515C, 0x30AA_5174, object]) {
            memory.write_u32(cell, 0x1000 * i);
            for slot in (0..0x110).step_by(4) {
                memory.write_u32(0x1000 * i + slot, 0x1000 * i + 0x200 + 2 * slot);
                memory.write_u32(0x1000 * i + 0x200 + 2 * slot, cell + slot);
            }
        }
        memory
    }
    pub(crate) type Entry = fn(&mut PpuContext, &Sparse, &Heard);
    /// Calls an entry point. Returns r3. The registers that are kept are.
    pub(crate) fn run(entry: Entry, memory: &Sparse, heard: &Heard, arguments: &[u32]) -> u32 {
        let mut c = PpuContext::default();
        (c.gpr[1], c.gpr[31], c.lr) = (0x9_0000, 31, 77);
        c.gpr[3..].iter_mut().zip(arguments).for_each(|(register, &argument)| *register = argument.into());
        entry(&mut c, memory, heard);
        assert_eq!((c.gpr[1], c.gpr[31], c.lr), (0x9_0000, 31, 77));
        c.gpr[3] as u32
    }

    #[test]
    fn a_combo_is_worth_less_each_time() {
        const THIS: u32 = 0x2_0000;
        let (memory, heard) = (world(THIS), Heard::default());
        // Two combos of 0x18 bytes, 1 1 and 3, and where their moves are.
        memory.put(scorer::CONFIG, &[0x3_0000, 2]);
        memory.put(0x3_0000, &[0x4_0000]);
        memory.put(0x4_0000, &[0, 0x0010_0000]);
        memory.put(0x4_0014, &[0x18, 0x0100_0002, 0, 200f32.to_bits(), 0, 0.5f32.to_bits(), 0x18, 0x0100_0001, 0, 50f32.to_bits(), 0, 1f32.to_bits()]);
        memory.put(0x4_0118, &[1, 1]);
        memory.put(0x4_0130, &[3]);
        let say = |message, payload| run(scorer_on_message, &memory, &heard, &[THIS, message, payload]);
        say(message::RESET_WEIGHTS, 0);
        let is = |address| f32::from_bits(memory.read_u32(address));
        for (sum, weight) in [(200.0, 100.0), (300.0, 50.0), (350.0, 25.0)] {
            say(message::CLEAR, 0);
            memory.write_u32(0x5_0000, 1);
            say(message::PUSH, 0x5_0000);
            say(message::PUSH, 0x5_0000);
            say(message::SCORE, 0);
            say(message::LANDED, 0);
            say(message::SCORE, 0);
            assert_eq!([is(statistics::COMBO_WEIGHT_SUM), is(scorer::WEIGHTS), is(scorer::WEIGHTS + 4)], [sum, weight, 50.0]);
        }
        // Another one restores the first.
        say(message::CLEAR, 0);
        memory.write_u32(0x5_0000, 3);
        say(message::PUSH, 0x5_0000);
        say(message::LANDED, 0);
        say(message::SCORE, 0);
        assert_eq!([is(statistics::COMBO_WEIGHT_SUM), is(statistics::COMBO_COUNT), is(scorer::WEIGHTS)], [400.0, 4.0, 200.0]);
    }

    #[test]
    fn hits_in_time_are_one_combo() {
        let (memory, heard) = (world(0x2_0000), Heard::default());
        memory.write_u32(global::METERS, 0x77);
        memory.write_u32(global::COMBO_WINDOW, 3f32.to_bits());
        let hit = |seconds: f32| {
            memory.put(global::HIT_CLOCK, &[0, 1, seconds.to_bits()]);
            run(land_hit, &memory, &heard, &[1, 1, 0, 0]);
            (memory.read_u32(statistics::HIT_COUNT), heard.sent().len())
        };
        assert_eq!([hit(1.0), hit(4.0), hit(5.0), hit(8.5), hit(9.0)], [(1, 1), (2, 1), (3, 1), (1, 2), (2, 1)]);
        assert_eq!([statistics::COMBOS_ENDED, statistics::AVERAGE_COMBO, statistics::HITS].map(|at| memory.read_u32(at)), [1, 3, 5]);
        memory.write_u32(statistics::HIT_COUNT, MOST_HITS);
        assert_eq!(hit(9.5).0, MOST_HITS);
        // The count of meter 1 is where the time of meter 0 is.
        memory.write_u32(statistics::LAST_HIT_TIME, 0);
        run(land_hit, &memory, &heard, &[1, 1, 0, 1]);
        assert_eq!(memory.read_u32(statistics::LAST_HIT_TIME), 69.5f32.to_bits() + 1);
    }
}
