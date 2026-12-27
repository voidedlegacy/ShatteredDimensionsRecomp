//! Health: GameLogic's `HealthBar` and the `HealthManager` that owns the hero's.
//!
//! The first half is the bar's arithmetic on plain values, and the five methods
//! around it, which work on registers and memory and leave both exactly as the
//! originals do. The heat vision, spider sense and Ultimate bars use them too.
//!
//! The second half is the manager. It talks to the engine, and whatever it calls
//! can change its state or call it again before it returns. So its state stays
//! in guest memory, where other classes use it as well, and is read again after
//! every call.
//!
//! The rules, message by message: `docs/wave2_health_manager.md`.

use crate::float;
use crate::gamelogic::read_single;
use crate::guest::{GuestCalls, GuestMemory, PpuContext, call_descriptor};
use std::cmp::Ordering;

// ---- the arithmetic ----------------------------------------------------------

/// A bar's amount after a change, and what the change had left over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    /// The bar's new amount.
    pub current: u32,
    /// What did not fit, or was not there to be taken.
    pub excess: u32,
}

/// Takes `amount` from a bar.
pub const fn subtract(current: u32, amount: u32) -> Change {
    if current < amount {
        Change { current: 0, excess: amount - current }
    } else {
        Change { current: current - amount, excess: 0 }
    }
}

/// Adds `amount` to a bar.
///
/// The room left is `limit - current`, wrapping: a bar already above its limit
/// is not corrected, it just has a very large room.
pub const fn add_capped(limit: u32, current: u32, amount: u32) -> Change {
    let room = limit.wrapping_sub(current);
    if amount > room {
        Change { current: limit, excess: amount - room }
    } else {
        Change { current: current.wrapping_add(amount), excess: 0 }
    }
}

/// Sets a bar to `amount`.
pub const fn set_current(limit: u32, amount: u32) -> Change {
    if amount > limit { Change { current: limit, excess: amount - limit } } else { Change { current: amount, excess: 0 } }
}

/// The nearest single: a count as the originals calculate with it.
fn single(count: u32) -> f64 {
    f64::from(count as f32)
}

/// What a drain takes, as 64 bits of which a bar uses the low 32. Fractions are
/// lost, every time: at 60 frames a second, 30 a second is nothing.
pub fn drain_amount(per_second: u32, seconds: f64) -> u64 {
    float::to_i64(float::single(float::mul(single(per_second), seconds)))
}

/// What regeneration adds, as 64 bits of which a bar uses the low 32, and the
/// fraction it keeps for the next time.
pub fn regenerate(per_second: u32, seconds: f64, fraction: f64) -> (u64, f64) {
    let sum = float::single(float::mul_add(seconds, single(per_second), fraction));
    let whole = float::to_i64(sum);
    (whole, float::single(float::sub(sum, single(whole as u32))))
}

/// How much of an upgrade the player has: 1.0 with all of it, or with more.
fn upgrade_ratio(owned: u32, total: u32) -> f64 {
    let ratio = float::single(float::div(single(owned), single(total)));
    if ratio < 1.0 { ratio } else { 1.0 }
}

/// The value `ratio` of the way from `low` to `high`.
fn upgraded(low: u32, high: u32, ratio: f64) -> u32 {
    low.wrapping_add(float::to_i64(float::single(float::mul(ratio, single(high.wrapping_sub(low))))) as u32)
}

// ---- a bar in guest memory ---------------------------------------------------

/// The fields of a `HealthBar`, after its vtable pointer.
mod bar {
    pub const LIMIT: u32 = 0x4;
    pub const UPGRADED_LIMIT: u32 = 0x8;
    pub const CURRENT: u32 = 0xC;
    pub const DRAIN_PER_SECOND: u32 = 0x10;
    pub const REGEN_PER_SECOND: u32 = 0x14;
    pub const TIME_SINCE_DAMAGE: u32 = 0x18;
    pub const REGEN_DELAY: u32 = 0x1C;
    pub const REGEN_FRACTION: u32 = 0x20;
    pub const SIZE: u32 = 0x24;
}

/// The address `offset` bytes from the one in `register`, of which the low 32
/// bits count.
fn at(register: u64, offset: i32) -> u32 {
    (register as u32).wrapping_add_signed(offset)
}

/// 0x3054ADD8: takes r4 from the bar at r3. r3 = what the bar did not have.
/// The time since the last damage starts again, even if the amount is 0.
pub fn bar_subtract(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (this, amount) = (c.gpr[3] as u32, c.gpr[4]);
    let current = memory.read_u32(this.wrapping_add(bar::CURRENT));
    let change = subtract(current, amount as u32);
    c.set_cr_field(7, current.cmp(&(amount as u32)));
    memory.write_u32(this.wrapping_add(bar::TIME_SINCE_DAMAGE), 0);
    memory.write_u32(this.wrapping_add(bar::CURRENT), change.current);

    // The original works in 64-bit registers; r4 may have anything above bit 31.
    c.gpr[9] = current.into();
    if current < amount as u32 {
        c.gpr[0] = 0;
        c.gpr[11] = amount.wrapping_sub(current.into());
    } else {
        c.gpr[0] = u64::from(current).wrapping_sub(amount);
        c.gpr[11] = 0;
    }
    c.gpr[3] = change.excess.into();
}

/// 0x3054AE14: adds r4 to the bar at r3. r3 = what did not fit.
pub fn bar_add(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (this, amount) = (c.gpr[3] as u32, c.gpr[4]);
    let current = memory.read_u32(this.wrapping_add(bar::CURRENT));
    let limit = memory.read_u32(this.wrapping_add(bar::LIMIT));
    let change = add_capped(limit, current, amount as u32);
    memory.write_u32(this.wrapping_add(bar::CURRENT), change.current);

    let room = u64::from(limit).wrapping_sub(current.into());
    c.gpr[0] = room;
    c.gpr[9] = limit.into();
    c.gpr[10] = if change.excess != 0 { amount.wrapping_sub(room) } else { 0 };
    c.gpr[11] = amount.wrapping_add(current.into());
    c.gpr[3] = change.excess.into();
    c.set_cr_field(7, (room as u32).cmp(&(amount as u32)));
}

/// 0x3054AE4C: sets the bar at r3 to r4. r3 = what did not fit.
pub fn bar_set_current(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (this, amount) = (c.gpr[3] as u32, c.gpr[4]);
    let limit = memory.read_u32(this.wrapping_add(bar::LIMIT));
    let change = set_current(limit, amount as u32);
    memory.write_u32(this.wrapping_add(bar::CURRENT), amount as u32);
    if change.excess != 0 {
        memory.write_u32(this.wrapping_add(bar::CURRENT), change.current);
    }
    c.gpr[0] = limit.into();
    c.gpr[11] = if change.excess != 0 { amount.wrapping_sub(limit.into()) } else { 0 };
    c.gpr[3] = change.excess.into();
    c.set_cr_field(7, (amount as u32).cmp(&limit));
}

/// The frame Drain and Update make, and where in it numbers become floating
/// point. Not needed to run, but left as the originals leave it.
const BAR_FRAME: i32 = 0xA0;
const BAR_SCRATCH: i32 = 0x70 - BAR_FRAME;

fn enter_bar_frame(c: &PpuContext, memory: &impl GuestMemory) {
    memory.write_u64(at(c.gpr[1], -BAR_FRAME), c.gpr[1]);
    memory.write_u64(at(c.gpr[1], -0x8), c.fpr[31].to_bits());
    memory.write_u64(at(c.gpr[1], -0x18), c.gpr[31]);
    memory.write_u64(at(c.gpr[1], 0x10), c.lr);
}

fn leave_bar_frame(c: &mut PpuContext, memory: &impl GuestMemory, result: bool) {
    c.gpr[3] = result.into();
    c.gpr[0] = memory.read_u64(at(c.gpr[1], 0x10));
    c.fpr[31] = f64::from_bits(memory.read_u64(at(c.gpr[1], -0x8)));
    c.lr = c.gpr[0];
}

/// Passes 64 bits through the frame, as the originals do to move them between
/// general and floating-point registers.
fn through_bar_frame(c: &PpuContext, memory: &impl GuestMemory, bits: u64) {
    memory.write_u64(at(c.gpr[1], BAR_SCRATCH), bits);
    memory.read_u64(at(c.gpr[1], BAR_SCRATCH));
}

/// Whether the game is frozen (0x3072CD8C and 0x3077DA7C, which stay as they
/// are for everyone else): whether any of a list of flag words is not 0.
///
/// `frame` is the caller's r1, and `link` where the original call returns to.
fn frozen(c: &mut PpuContext, memory: &impl GuestMemory, frame: u64, link: u64) -> bool {
    memory.write_u64(at(frame, -0x80), frame);
    memory.write_u64(at(frame, -0x10), c.gpr[30]);
    let constants = memory.read_u32(at(c.gpr[2], -0x7564));
    memory.write_u64(at(frame, 0x10), link);
    let list = memory.read_u32(at(constants.into(), -0x7FD8)).wrapping_add(0x114);
    let count = memory.read_u32(list.wrapping_add(0x104));
    let mut nonzero = 0u64;
    let mut last = 0;
    for i in 0..count {
        last = memory.read_u32(list.wrapping_add(i.wrapping_mul(8)).wrapping_add(8));
        nonzero += u64::from(last != 0);
    }
    memory.read_u64(at(frame, 0x10));

    (c.gpr[4], c.gpr[5]) = (0xFFFF_FFFF, 0);
    c.gpr[11] = nonzero;
    if count != 0 {
        c.gpr[9] = (last != 0).into();
        c.gpr[10] = i64::from(last as i32 >> 31) as u64;
        c.ctr = 0;
    }
    c.set_carry(false);
    nonzero != 0
}

/// 0x3054AE70: takes f1 seconds' worth from the bar at r3.
///
/// r3 = whether nothing is left, but also 1 while the game is frozen, when
/// nothing is taken.
pub fn bar_drain(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (this, seconds) = (c.gpr[3] as u32, c.fpr[1]);
    enter_bar_frame(c, memory);
    if memory.read_u32(this.wrapping_add(bar::CURRENT)) == 0 {
        c.set_cr_field(7, Ordering::Equal);
        return leave_bar_frame(c, memory, true);
    }
    let frozen = frozen(c, memory, c.gpr[1].wrapping_sub(BAR_FRAME as u64), 0x3054_AEBC);
    c.gpr[9] = frozen.into();
    if frozen {
        c.set_cr_field(7, Ordering::Greater);
        return leave_bar_frame(c, memory, true);
    }
    let per_second = memory.read_u32(this.wrapping_add(bar::DRAIN_PER_SECOND));
    let current = memory.read_u32(this.wrapping_add(bar::CURRENT));
    through_bar_frame(c, memory, per_second.into());
    let amount = drain_amount(per_second, seconds);
    through_bar_frame(c, memory, amount);
    let change = subtract(current, amount as u32);
    memory.write_u32(this.wrapping_add(bar::CURRENT), change.current);

    c.gpr[11] = current.into();
    c.fpr[0] = f64::from_bits(amount);
    c.fpr[13] = per_second.into();
    c.set_cr_field(7, (amount as u32).cmp(&current));
    leave_bar_frame(c, memory, change.current == 0);
}

/// 0x3054AF48: f1 seconds pass for the bar at r3. Once it has been left alone
/// for long enough, it fills up again.
///
/// r3 = whether it regenerated, which does not mean that it changed.
pub fn bar_update(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (this, seconds) = (c.gpr[3] as u32, c.fpr[1]);
    enter_bar_frame(c, memory);
    let current = memory.read_u32(this.wrapping_add(bar::CURRENT));
    let limit = memory.read_u32(this.wrapping_add(bar::LIMIT));
    c.gpr[9] = limit.into();
    if current == limit {
        c.set_cr_field(7, Ordering::Equal);
        return leave_bar_frame(c, memory, false);
    }
    if frozen(c, memory, c.gpr[1].wrapping_sub(BAR_FRAME as u64), 0x3054_AF98) {
        c.set_cr_field(7, Ordering::Greater);
        return leave_bar_frame(c, memory, false);
    }
    let time = read_single(memory, this.wrapping_add(bar::TIME_SINCE_DAMAGE));
    let time = float::single(float::add(seconds, time));
    let delay = read_single(memory, this.wrapping_add(bar::REGEN_DELAY));
    c.set_cr_float(7, delay, time);
    memory.write_u32(this.wrapping_add(bar::TIME_SINCE_DAMAGE), float::narrow(time));
    if delay > time { // a NaN does not wait
        (c.fpr[0], c.fpr[13]) = (time, delay);
        return leave_bar_frame(c, memory, false);
    }
    let per_second = memory.read_u32(this.wrapping_add(bar::REGEN_PER_SECOND));
    let fraction = read_single(memory, this.wrapping_add(bar::REGEN_FRACTION));
    let current = memory.read_u32(this.wrapping_add(bar::CURRENT));
    let limit = memory.read_u32(this.wrapping_add(bar::LIMIT));
    through_bar_frame(c, memory, per_second.into());
    let (whole, fraction) = regenerate(per_second, seconds, fraction);
    through_bar_frame(c, memory, whole);
    let whole = whole as u32;
    through_bar_frame(c, memory, whole.into());
    let new = current.wrapping_add(whole);
    memory.write_u32(this.wrapping_add(bar::CURRENT), new);
    memory.write_u32(this.wrapping_add(bar::REGEN_FRACTION), float::narrow(fraction));
    if new > limit {
        memory.write_u32(this.wrapping_add(bar::CURRENT), limit);
    }

    c.gpr[9] = whole.into();
    c.gpr[10] = limit.into();
    c.gpr[11] = current.into();
    c.fpr[0] = single(whole);
    c.fpr[12] = whole.into();
    c.fpr[13] = fraction;
    c.set_cr_field(7, new.cmp(&limit));
    leave_bar_frame(c, memory, true);
}

// ---- the manager -------------------------------------------------------------

/// The manager's state. Everything is at a fixed address: there is one.
mod state {
    const STATE: u32 = 0x30A9_5F70;
    pub const BAR_COUNT: u32 = STATE;
    /// `BAR_COUNT` bars in a row. The game has one, and there is room for one.
    pub const BARS: u32 = STATE + 0x4;
    /// Seven words, copied from a resource. The first is their size.
    pub const CONFIG: u32 = STATE + 0x28;
    pub const REGEN_BASE: u32 = STATE + 0x2C;
    pub const REGEN_BASE_UPGRADED: u32 = STATE + 0x30;
    pub const CRITICAL_REGEN_MULTIPLIER: u32 = STATE + 0x34;
    pub const CRITICAL_THRESHOLD: u32 = STATE + 0x38;
    pub const REGEN_DELAY: u32 = STATE + 0x3C;
    pub const BOOST_MULTIPLIER: u32 = STATE + 0x40;
    /// Regeneration with the player's upgrades.
    pub const REGEN_BASE_CURRENT: u32 = STATE + 0x44;
    pub const REGEN_BOOST: u32 = STATE + 0x48;
    pub const ACTIVE_BAR: u32 = STATE + 0x4C;
    pub const OVERDRIVE_AVAILABLE: u32 = STATE + 0x50;
    pub const OVERDRIVE_POOL: u32 = STATE + 0x54;
    /// The manager's own handle.
    pub const HANDLE: u32 = STATE + 0x78;
    pub const OVERDRIVE_ACTIVE: u32 = STATE + 0x7D;
    pub const OVERDRIVE_TIME: u32 = STATE + 0x80;
    pub const OVERDRIVE_MIN_TIME: u32 = STATE + 0x84;
    /// While this is set, the pool does not drain and does not end the overdrive.
    pub const OVERDRIVE_HOLD: u32 = STATE + 0x88;
    /// What the bars' regeneration was last set to.
    pub const REGEN_APPLIED: u32 = STATE + 0x8C;
    pub const OVERDRIVE_TOTAL_TIME: u32 = STATE + 0x90;
}

/// Whether the bars are critical, in the manager's object: the one thing it has there.
const CRITICAL_HEALTH: u32 = 0x3D;

/// Other classes' variables.
mod global {
    pub const HEALTH_CONFIG_ID: u32 = 0x30A1_5E9C;
    pub const REMINDER_MANAGER: u32 = 0x30A1_5E20;
    pub const CUTSCENE_MANAGER: u32 = 0x30A2_4E50;
    pub const HUD_WIDGET_COUNT: u32 = 0x30A2_4E5C;
    pub const GAME_MODE: u32 = 0x30A2_595C;
    pub const HERO: u32 = 0x30A2_AF54;
    pub const HUD_WIDGETS: u32 = 0x30AA_0404;
    pub const DAMAGE_TAKEN: u32 = 0x30AA_FD14;
    /// Upgrades, 8 bytes each: how many the player has, and how many there are.
    pub const HEALTH_UPGRADES: u32 = 0x30AB_9584 + 8;
    pub const REGEN_UPGRADES: u32 = 0x30AB_9584 + 3 * 8;
    /// The health to come back with, and two counters like it. A health upgrade
    /// makes them unknown.
    pub const SAVED: [u32; 3] = [0x30AA_FD30, 0x30A2_AF3C, 0x30AB_00AC];
}

/// The engine's functions: a pointer to a table of descriptors, and the place in it.
mod engine {
    const MESSAGES: u32 = 0x30AA_5120;
    const RESOURCES: u32 = 0x30AA_5148;
    const ENTITIES: u32 = 0x30AA_515C;
    /// (to, 0, message, payload) -> the answer.
    pub const SEND: (u32, u32) = (MESSAGES, 0x00);
    /// (to, 0, message, payload, bytes, 0).
    pub const SEND_SIZED: (u32, u32) = (MESSAGES, 0x28);
    pub const GET_CONFIG: (u32, u32) = (MESSAGES, 0x54);
    pub const FIND_RESOURCE: (u32, u32) = (RESOURCES, 0x20);
    pub const RESOLVE_ENTITY: (u32, u32) = (ENTITIES, 0x04);
    pub const ENTITY_TIME_SCALE: (u32, u32) = (ENTITIES, 0x6C);
    pub const ENTITY_USES_OWN_TIME: (u32, u32) = (ENTITIES, 0x74);
    pub const ENTITY_FLAG_78: (u32, u32) = (ENTITIES, 0x78);
    pub const GET_DELTA: (u32, u32) = (0x30AA_5140, 0x1C);
    /// Who asks for the config.
    pub const SELF: u32 = 0x8000_0001;
}

/// Functions of the same module, called directly.
mod function {
    /// The base class's message handler.
    pub const BASE_ON_MESSAGE: u32 = 0x308D_3E00;
    /// (object, state).
    pub const REQUEST_STATE: u32 = 0x3078_73F4;
    /// (f1 = seconds): how long overdrives have lasted.
    pub const OVERDRIVE_LASTED: u32 = 0x3082_9338;
}

/// The messages the manager answers.
mod message {
    pub const ENGINE_1B: u32 = 0x1B;
    pub const ENGINE_76: u32 = 0x76;
    pub const ENABLE: u32 = 0x3E8;
    pub const DISABLE: u32 = 0x3E9;
    pub const LOAD_HEALTH_CONFIG: u32 = 0x3EA;
    pub const HEAL: u32 = 0x3EB;
    pub const DAMAGE: u32 = 0x3EC;
    pub const SETUP_OVERDRIVE_POOL: u32 = 0x3ED;
    pub const DISABLE_OVERDRIVE_POOL: u32 = 0x3EE;
    pub const START_OVERDRIVE: u32 = 0x3EF;
    pub const STOP_OVERDRIVE: u32 = 0x3F0;
    pub const HEAL_TOO: u32 = 0x3F1;
    pub const ADD_OVERDRIVE_ENERGY: u32 = 0x3F2;
    pub const ENABLE_REGEN_BOOST: u32 = 0x3F3;
    pub const DISABLE_REGEN_BOOST: u32 = 0x3F4;
    pub const SET_OVERDRIVE_MIN_TIME: u32 = 0x3F5;
    pub const UPGRADE_CHANGED: u32 = 0x23B4_D9CB;
    pub const FULL_HEAL: u32 = 0x75A3_43C0;
    pub const GET_TOTAL_HEALTH: u32 = 0x96F2_DD1A;
    pub const SET_TOTAL_HEALTH: u32 = 0xCFEF_CB4D;
}

/// The messages it sends, but for its own.
mod sent {
    pub const HEALTH_CHANGED: u32 = 0x7AA2_777B;
    pub const SET_CRITICAL_HEALTH: u32 = 0x8D1A_8AF6;
    pub const SET_INSTANT_UPDATE: u32 = 0x95F1_5709;
    pub const OVERDRIVE_MODE_START: u32 = 0xF379_CD47;
    pub const OVERDRIVE_MODE_STOP: u32 = 0xBF5B_33E2;
    /// To the cutscene manager: whether the overdrive has to end.
    pub const CUTSCENE_3F3: u32 = 0x3F3;
    pub const REMINDER_3E8: u32 = 0x3E8;
}

const NO_HANDLE: u32 = 0xFFFF_FFFF;

/// Where calls say they come from, for whoever reads a trace: the message
/// handler. Nothing returns there.
const LINK: u64 = 0x3054_DBE4;

/// Where bar `i` is.
fn bar_at(i: u32) -> u32 {
    state::BARS.wrapping_add(i.wrapping_mul(bar::SIZE))
}

/// One call of a manager's function.
struct Manager<'a, M, G> {
    c: &'a mut PpuContext,
    memory: &'a M,
    calls: &'a G,
    /// The object.
    this: u32,
}

impl<M: GuestMemory, G: GuestCalls> Manager<'_, M, G> {
    fn read(&self, address: u32) -> u32 {
        self.memory.read_u32(address)
    }
    fn write(&self, address: u32, value: u32) {
        self.memory.write_u32(address, value);
    }
    fn flag(&self, address: u32) -> bool {
        self.memory.read_u8(address) != 0
    }
    fn set_flag(&self, address: u32, value: bool) {
        self.memory.write_u8(address, value.into());
    }
    fn bar_count(&self) -> u32 {
        self.read(state::BAR_COUNT)
    }

    // ---- calls ----

    /// Runs `body` in a stack frame of `size` bytes, the original's size. The
    /// registers a caller counts on come back whatever the callees did.
    fn framed<R>(&mut self, size: u64, body: impl FnOnce(&mut Self) -> R) -> R {
        let (stack, link) = (self.c.gpr[1], self.c.lr);
        let mut kept = [0; 18];
        kept.copy_from_slice(&self.c.gpr[14..]);
        self.memory.write_u64(at(stack, 0x10), link);
        self.c.gpr[1] = stack.wrapping_sub(size);
        self.memory.write_u64(self.c.gpr[1] as u32, stack);
        let result = body(self);
        self.c.gpr[14..].copy_from_slice(&kept);
        (self.c.gpr[1], self.c.lr) = (stack, link);
        result
    }

    /// The part of the frame for what a call points to: small payloads, results.
    fn scratch(&self) -> u32 {
        at(self.c.gpr[1], 0x70)
    }

    fn arguments<const N: usize>(&mut self, arguments: [u32; N]) {
        for (register, argument) in self.c.gpr[3..].iter_mut().zip(arguments) {
            *register = argument.into();
        }
    }

    /// The descriptor of an engine function.
    fn engine_function(&self, (table, slot): (u32, u32)) -> u32 {
        self.read(self.read(table).wrapping_add(slot))
    }

    /// Calls an engine function. The results are r3, returned, and f1.
    fn call<const N: usize>(&mut self, descriptor: u32, arguments: [u32; N]) -> u32 {
        self.arguments(arguments);
        self.c.lr = LINK;
        call_descriptor(self.c, self.memory, self.calls, descriptor);
        self.c.gpr[3] as u32
    }

    fn call_module<const N: usize>(&mut self, function: u32, arguments: [u32; N]) -> u32 {
        self.arguments(arguments);
        self.c.lr = LINK;
        self.calls.direct(self.c, function);
        self.c.gpr[3] as u32
    }

    fn send(&mut self, to: u32, message: u32, payload: u32) -> u32 {
        self.call(self.engine_function(engine::SEND), [to, 0, message, payload])
    }
    fn send_sized(&mut self, to: u32, message: u32, payload: u32, bytes: u32) {
        self.call(self.engine_function(engine::SEND_SIZED), [to, 0, message, payload, bytes, 0]);
    }
    /// The limits of all bars. Asked for more often than used.
    fn get_config(&mut self) -> Limits {
        Limits(self.call(self.engine_function(engine::GET_CONFIG), [engine::SELF, 0]).wrapping_add(4))
    }

    /// The health display. Without one the original reads address 0, too.
    fn health_widget(&self) -> u32 {
        let there = self.read(global::HUD_WIDGET_COUNT) > 11;
        self.read(if there { self.read(global::HUD_WIDGETS).wrapping_add(0x764) } else { 0 })
    }

    /// The hero's handle, forgotten first if it is no longer the hero's.
    fn hero(&mut self) -> u32 {
        let hero = self.read(global::HERO);
        if hero != NO_HANDLE {
            let resolved = self.call(self.engine_function(engine::RESOLVE_ENTITY), [hero, 0]);
            if self.read(global::HERO) != resolved {
                self.write(global::HERO, NO_HANDLE);
            }
        }
        self.read(global::HERO)
    }

    // ---- the bars ----

    /// Calls one of the methods above on a bar. Returns r3.
    fn bar_method(&mut self, method: fn(&mut PpuContext, &M), bar: u32, amount: u32) -> u32 {
        self.arguments([bar, amount]);
        method(self.c, self.memory);
        self.c.gpr[3] as u32
    }
    fn drain_pool(&mut self, seconds: f64) {
        self.c.fpr[1] = seconds;
        self.arguments([state::OVERDRIVE_POOL]);
        bar_drain(self.c, self.memory);
    }

    /// All health up to and including the active bar's.
    fn total_health(&self) -> u32 {
        let active = self.read(state::ACTIVE_BAR);
        let full = (0..active).fold(0u32, |sum, i| sum.wrapping_add(self.read(bar_at(i).wrapping_add(bar::LIMIT))));
        full.wrapping_add(self.read(bar_at(active).wrapping_add(bar::CURRENT)))
    }
    /// The most that can be.
    fn total_limit(&self) -> u32 {
        let active = self.read(state::ACTIVE_BAR);
        (0..=active).fold(0u32, |sum, i| sum.wrapping_add(self.read(bar_at(i).wrapping_add(bar::LIMIT))))
    }

    /// Tells the display, then sees what the change means for regeneration.
    fn health_changed(&mut self) {
        self.send(self.health_widget(), sent::HEALTH_CHANGED, 0);
        self.refresh_regeneration();
    }

    /// Sets the bars' regeneration, which is faster when health is critical, and
    /// tells the display when that changes.
    fn refresh_regeneration(&mut self) {
        let base = self.read(state::REGEN_BASE_CURRENT);
        let part = float::single(float::div(single(self.total_health()), single(self.total_limit())));
        let critical = part < read_single(self.memory, state::CRITICAL_THRESHOLD); // not if it is a NaN
        let known = self.this.wrapping_add(CRITICAL_HEALTH);
        if self.memory.read_u8(known) != u8::from(critical) {
            self.set_flag(known, critical);
            self.set_flag(self.scratch(), critical);
            self.send_sized(self.health_widget(), sent::SET_CRITICAL_HEALTH, self.scratch(), 1);
        }
        // Read after the message, whoever changed them. The rest stays as it was.
        let multiplier = |on: bool, address| if on { read_single(self.memory, address) } else { 1.0 };
        let faster = multiplier(critical, state::CRITICAL_REGEN_MULTIPLIER);
        let boosted = multiplier(self.flag(state::REGEN_BOOST), state::BOOST_MULTIPLIER);
        let regen = float::single(float::mul(faster, single(base)));
        let regen = float::to_i64(float::single(float::mul(boosted, regen))) as u32;
        if regen != self.read(state::REGEN_APPLIED) {
            self.write(state::REGEN_APPLIED, regen);
            for i in 0..self.bar_count() {
                self.write(bar_at(i).wrapping_add(bar::REGEN_PER_SECOND), regen);
            }
        }
    }

    /// Fills every bar, and makes the last one active.
    fn refill(&mut self) {
        for i in 0..self.bar_count() {
            let limit = self.read(bar_at(i).wrapping_add(bar::LIMIT));
            self.write(bar_at(i).wrapping_add(bar::TIME_SINCE_DAMAGE), 0);
            self.write(bar_at(i).wrapping_add(bar::CURRENT), limit);
        }
        self.write(state::ACTIVE_BAR, self.bar_count().wrapping_sub(1));
    }

    // ---- the config ----

    /// Sets up the bars without upgrades. Does not fill them.
    fn load_limits(&mut self, limits: Limits) {
        self.write(state::BAR_COUNT, limits.count(self.memory));
        for i in 0..self.bar_count() {
            self.write(bar_at(i).wrapping_add(bar::LIMIT), limits.limit(self.memory, i));
            self.write(bar_at(i).wrapping_add(bar::UPGRADED_LIMIT), limits.upgraded_limit(self.memory, i));
        }
    }

    /// Raises the bars' limits by the health upgrades the player has.
    fn upgrade_limits(&mut self, limits: Limits) {
        let total = self.read(global::HEALTH_UPGRADES + 4);
        if total == 0 {
            return;
        }
        let ratio = upgrade_ratio(self.read(global::HEALTH_UPGRADES), total);
        for i in 0..self.bar_count() {
            let limit = upgraded(limits.limit(self.memory, i), limits.upgraded_limit(self.memory, i), ratio);
            self.write(bar_at(i).wrapping_add(bar::LIMIT), limit);
        }
    }

    /// Loads the health config from a resource, if there is one of the right size.
    fn load_config(&mut self, id: u32) {
        if id == NO_HANDLE {
            return;
        }
        let size = self.scratch();
        let found = self.call(self.engine_function(engine::FIND_RESOURCE), [id, size]);
        if found == 0 {
            return;
        }
        let config = self.read(found);
        if self.read(config) == self.read(size) {
            for word in 0..7 {
                self.write(state::CONFIG + 4 * word, self.read(config.wrapping_add(4 * word)));
            }
        }
    }

    // ---- the eight functions ----

    /// 0x3054C280.
    fn on_init(&mut self) {
        self.framed(0xA0, |m| {
            let limits = m.get_config();
            m.load_limits(limits);
            let limits = m.get_config();
            m.upgrade_limits(limits);
            m.call(m.engine_function(engine::ENTITY_FLAG_78), [engine::SELF, 0, 1]);
        });
    }

    /// 0x3054C528. Returns what did not fit. Does nothing for the dead.
    fn heal(&mut self, amount: u32) -> u32 {
        self.framed(0xD0, |m| {
            if m.total_health() == 0 {
                return amount;
            }
            let mut rest = amount;
            while rest != 0 {
                let active = m.read(state::ACTIVE_BAR);
                rest = m.bar_method(bar_add, bar_at(active), rest);
                if rest == 0 || m.bar_count().wrapping_sub(1) <= active {
                    break;
                }
                m.write(state::ACTIVE_BAR, active.wrapping_add(1));
            }
            m.health_changed();
            rest
        })
    }

    /// 0x3054C8E0: a frame of `seconds`.
    fn update(&mut self, seconds: f64) {
        self.framed(0xE0, |m| {
            m.get_config();
            let active = bar_at(m.read(state::ACTIVE_BAR));
            if m.read(active.wrapping_add(bar::CURRENT)) != 0 {
                m.c.fpr[1] = seconds;
                m.arguments([active]);
                bar_update(m.c, m.memory);
                if m.c.gpr[3] != 0 {
                    m.health_changed();
                }
            }
            if m.flag(state::OVERDRIVE_ACTIVE) {
                m.update_overdrive(seconds);
            }
        });
    }

    fn update_overdrive(&mut self, seconds: f64) {
        self.call(self.engine_function(engine::GET_DELTA), [2]);
        let mut delta = self.c.fpr[1];
        if !frozen(self.c, self.memory, self.c.gpr[1], 0x3054_C9E4) {
            let total = float::single(float::add(delta, read_single(self.memory, state::OVERDRIVE_TOTAL_TIME)));
            self.write(state::OVERDRIVE_TOTAL_TIME, float::narrow(total));
            self.c.fpr[1] = total;
            self.call_module(function::OVERDRIVE_LASTED, []);
        }
        // The functions are looked up before the hero is.
        let uses_own_time = self.engine_function(engine::ENTITY_USES_OWN_TIME);
        let hero = self.hero();
        if self.call(uses_own_time, [hero, 0]) as u8 != 0 {
            delta = seconds;
        }
        let time_scale = self.engine_function(engine::ENTITY_TIME_SCALE);
        let hero = self.hero();
        self.call(time_scale, [hero, 0]);
        let delta = float::single(float::mul(delta, self.c.fpr[1]));
        let time = float::single(float::add(delta, read_single(self.memory, state::OVERDRIVE_TIME)));
        let hold = self.flag(state::OVERDRIVE_HOLD);
        self.write(state::OVERDRIVE_TIME, float::narrow(time));
        if !hold {
            self.drain_pool(delta);
        }

        let has_to_end = self.send(self.read(global::CUTSCENE_MANAGER), sent::CUTSCENE_3F3, 0) != 0;
        let empty = || !self.flag(state::OVERDRIVE_HOLD) && self.read(state::OVERDRIVE_POOL + bar::CURRENT) == 0;
        if has_to_end || empty() {
            if self.read(global::GAME_MODE) == 3 {
                self.write(self.scratch(), 6);
                self.send_sized(self.read(global::REMINDER_MANAGER), sent::REMINDER_3E8, self.scratch(), 4);
            }
            // To itself, but through the engine.
            self.set_flag(self.scratch(), false);
            self.send(self.read(state::HANDLE), message::STOP_OVERDRIVE, self.scratch());
        }
    }

    /// 0x3054CEB0.
    fn apply_regen_upgrade(&mut self) {
        self.framed(0xD0, |m| {
            m.get_config();
            let total = m.read(global::REGEN_UPGRADES + 4);
            if total == 0 {
                return;
            }
            let ratio = upgrade_ratio(m.read(global::REGEN_UPGRADES), total);
            let base = upgraded(m.read(state::REGEN_BASE), m.read(state::REGEN_BASE_UPGRADED), ratio);
            m.write(state::REGEN_BASE_CURRENT, base);
            m.refresh_regeneration();
        });
    }

    /// 0x3054D1BC. Leaves [`state::REGEN_APPLIED`] alone: if the upgrades then
    /// come to the same value as before, the bars stay at the base.
    fn enter_state_1(&mut self) {
        // Through a floating-point register, which only a signalling NaN shows.
        let delay = float::narrow(read_single(self.memory, state::REGEN_DELAY));
        let base = self.read(state::REGEN_BASE);
        for i in 0..self.bar_count() {
            self.write(bar_at(i).wrapping_add(bar::REGEN_DELAY), delay);
            self.write(bar_at(i).wrapping_add(bar::REGEN_PER_SECOND), base);
        }
        self.write(state::REGEN_BASE_CURRENT, self.read(state::REGEN_BASE));
        self.apply_regen_upgrade();
    }

    /// 0x3054D210. Does not say that the hero died, even if `total` is 0.
    fn set_total_health(&mut self, total: u32) {
        self.framed(0xD0, |m| {
            let mut rest = total.min(m.total_limit());
            m.write(state::ACTIVE_BAR, 0);
            let mut i = 0;
            while i < m.bar_count() {
                rest = m.bar_method(bar_set_current, bar_at(i), rest);
                i += 1;
                if rest != 0 && i < m.bar_count() {
                    m.write(state::ACTIVE_BAR, i);
                }
            }
            m.health_changed();
            m.send_sized(m.health_widget(), sent::SET_INSTANT_UPDATE, 0, 0);
        });
    }

    /// 0x3054D5C4. The payload is the amount, which becomes what the bars did
    /// not have, and a byte that becomes 1 if that was all of them.
    ///
    /// The amount is read here and not before: God Mode is a hook around the
    /// message handler that changes it. All ones, a fatal fall, is a number like
    /// any other, so it empties any bar.
    fn damage(&mut self, payload: u32) {
        self.framed(0xD0, |m| {
            let died = payload.wrapping_add(4);
            let taken = m.read(payload).wrapping_add(m.read(global::DAMAGE_TAKEN));
            m.write(global::DAMAGE_TAKEN, taken);
            // The original calls 0x308F5214 here, which does nothing for these arguments.
            let mut amount = m.read(payload);
            m.set_flag(died, false);
            while amount != 0 {
                let excess = m.bar_method(bar_subtract, bar_at(m.read(state::ACTIVE_BAR)), amount);
                m.write(payload, excess);
                let active = m.read(state::ACTIVE_BAR);
                if m.read(bar_at(active).wrapping_add(bar::CURRENT)) != 0 {
                    break;
                }
                if active == 0 {
                    m.set_flag(died, true);
                    break;
                }
                m.write(state::ACTIVE_BAR, active.wrapping_sub(1));
                amount = m.read(payload);
            }
            m.health_changed();
        });
    }

    fn start_overdrive(&mut self, hold: u8) {
        if self.read(state::OVERDRIVE_POOL + bar::CURRENT) == 0 {
            return;
        }
        self.write(state::OVERDRIVE_TIME, 0);
        self.set_flag(state::OVERDRIVE_ACTIVE, true);
        self.memory.write_u8(state::OVERDRIVE_HOLD, hold);
        if hold != 0 {
            self.drain_pool(0.1f32.into()); // once, for holding
        }
        self.send_to_hero(sent::OVERDRIVE_MODE_START);
    }

    fn stop_overdrive(&mut self, respect_min_time: bool) {
        if !self.flag(state::OVERDRIVE_ACTIVE) {
            return;
        }
        let time = |address| read_single(self.memory, address);
        if respect_min_time && time(state::OVERDRIVE_TIME) < time(state::OVERDRIVE_MIN_TIME) {
            return;
        }
        self.set_flag(state::OVERDRIVE_HOLD, false);
        self.set_flag(state::OVERDRIVE_ACTIVE, false);
        self.send_to_hero(sent::OVERDRIVE_MODE_STOP);
    }

    fn send_to_hero(&mut self, message: u32) {
        let send = self.engine_function(engine::SEND_SIZED); // looked up before the hero is
        let hero = self.hero();
        self.call(send, [hero, 0, message, 0, 0, 0]);
    }

    fn upgrade_changed(&mut self, category: u32) {
        match category {
            1 => {
                let limits = self.get_config();
                self.upgrade_limits(limits);
                self.refill();
                self.health_changed();
                for saved in global::SAVED {
                    self.write(saved, 0xFFFF_FFFF);
                }
            }
            3 => self.apply_regen_upgrade(),
            _ => {}
        }
    }

    /// Engine message 0x76: loads the config again and starts from it.
    fn reload_config(&mut self) {
        self.load_config(self.read(global::HEALTH_CONFIG_ID));
        // Like entering state 1, except that the config is read for every bar:
        // a second bar would lie on top of it.
        for i in 0..self.bar_count() {
            self.write(bar_at(i).wrapping_add(bar::REGEN_PER_SECOND), self.read(state::REGEN_BASE));
            self.write(bar_at(i).wrapping_add(bar::REGEN_DELAY), self.read(state::REGEN_DELAY));
        }
        self.write(state::REGEN_BASE_CURRENT, self.read(state::REGEN_BASE));
        self.apply_regen_upgrade();
    }

    /// 0x3054DBE4. Every message goes to the base class as well, afterwards.
    fn on_message(&mut self, id: u32, payload: u32) -> u32 {
        self.framed(0xE0, |m| {
            match id {
                message::ENABLE => { m.call_module(function::REQUEST_STATE, [m.this, 1]); }
                message::DISABLE => { m.call_module(function::REQUEST_STATE, [m.this, 0]); }
                message::LOAD_HEALTH_CONFIG => {
                    let config = m.read(payload);
                    m.write(global::HEALTH_CONFIG_ID, config);
                    m.load_config(config);
                }
                message::HEAL | message::HEAL_TOO => { m.heal(m.read(payload)); }
                message::DAMAGE => m.damage(payload),
                message::SETUP_OVERDRIVE_POOL => {
                    let (drain, limit) = (m.read(payload.wrapping_add(4)), m.read(payload));
                    m.set_flag(state::OVERDRIVE_AVAILABLE, true);
                    m.write(state::OVERDRIVE_POOL + bar::REGEN_PER_SECOND, 0);
                    m.write(state::OVERDRIVE_POOL + bar::LIMIT, limit);
                    m.write(state::OVERDRIVE_POOL + bar::DRAIN_PER_SECOND, drain);
                }
                message::DISABLE_OVERDRIVE_POOL => m.set_flag(state::OVERDRIVE_AVAILABLE, false),
                message::START_OVERDRIVE => m.start_overdrive(m.memory.read_u8(payload)),
                message::STOP_OVERDRIVE => m.stop_overdrive(m.flag(payload)),
                message::ADD_OVERDRIVE_ENERGY => { m.bar_method(bar_add, state::OVERDRIVE_POOL, m.read(payload)); }
                message::ENABLE_REGEN_BOOST => m.set_flag(state::REGEN_BOOST, true),
                message::DISABLE_REGEN_BOOST => m.set_flag(state::REGEN_BOOST, false),
                message::SET_OVERDRIVE_MIN_TIME => m.write(state::OVERDRIVE_MIN_TIME, m.read(payload)),
                message::UPGRADE_CHANGED => m.upgrade_changed(m.read(payload)),
                message::FULL_HEAL => {
                    m.refill();
                    m.health_changed();
                }
                message::GET_TOTAL_HEALTH => m.write(payload, m.total_health()),
                message::SET_TOTAL_HEALTH => m.set_total_health(m.read(payload)),
                message::ENGINE_1B => {
                    let limits = m.get_config();
                    m.load_limits(limits);
                }
                message::ENGINE_76 => m.reload_config(),
                _ => {}
            }
            m.call_module(function::BASE_ON_MESSAGE, [m.this, id, payload])
        })
    }
}

/// The bars' limits in the engine's config: a table's place and length, 16 bits
/// each. A bar's entry is as long as the first word of the first one says.
#[derive(Clone, Copy)]
struct Limits(u32);

impl Limits {
    fn count(self, memory: &impl GuestMemory) -> u32 {
        memory.read_u16(self.0.wrapping_add(2)).into()
    }
    fn entry(self, memory: &impl GuestMemory, i: u32) -> u32 {
        let first = self.0.wrapping_add(memory.read_u16(self.0).into());
        first.wrapping_add(i.wrapping_mul(memory.read_u32(first)))
    }
    fn limit(self, memory: &impl GuestMemory, i: u32) -> u32 {
        memory.read_u32(self.entry(memory, i).wrapping_add(0x4))
    }
    fn upgraded_limit(self, memory: &impl GuestMemory, i: u32) -> u32 {
        memory.read_u32(self.entry(memory, i).wrapping_add(0x14))
    }
}

fn manager<'a, M: GuestMemory, G: GuestCalls>(c: &'a mut PpuContext, memory: &'a M, calls: &'a G) -> Manager<'a, M, G> {
    let this = c.gpr[3] as u32;
    Manager { c, memory, calls, this }
}

/// 0x3054C280: sets up the bars. r3 = the manager.
pub fn on_init(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    manager(c, memory, calls).on_init();
}

/// 0x3054C528: r3 = the manager, r4 = an amount to heal. r3 = what did not fit,
/// sign-extended.
pub fn heal(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let amount = c.gpr[4] as u32;
    let rest = manager(c, memory, calls).heal(amount);
    c.gpr[3] = i64::from(rest as i32) as u64;
}

/// 0x3054C8E0: r3 = the manager, f1 = the seconds since the last time.
pub fn update(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let seconds = c.fpr[1];
    manager(c, memory, calls).update(seconds);
}

/// 0x3054CEB0: applies the regeneration upgrades. r3 = the manager.
pub fn apply_regen_upgrade(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    manager(c, memory, calls).apply_regen_upgrade();
}

/// 0x3054D1BC: starts regenerating. r3 = the manager.
pub fn enter_state_1(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    manager(c, memory, calls).enter_state_1();
}

/// 0x3054D210: r3 = the manager, r4 = the health all bars together get.
pub fn set_total_health(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let total = c.gpr[4] as u32;
    manager(c, memory, calls).set_total_health(total);
}

/// 0x3054D5C4: r3 = the manager, r4 = {u32 amount, u8 died}, both rewritten.
pub fn damage(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let payload = c.gpr[4] as u32;
    manager(c, memory, calls).damage(payload);
}

/// 0x3054DBE4: r3 = the manager, r4 = a message, r5 = its payload. r3 = the base
/// class's answer.
pub fn on_message(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let (id, payload) = (c.gpr[4] as u32, c.gpr[5] as u32);
    let answer = manager(c, memory, calls).on_message(id, payload);
    c.gpr[3] = answer.into();
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: u32 = u32::MAX;

    fn change(current: u32, excess: u32) -> Change {
        Change { current, excess }
    }

    #[test]
    fn subtract_stops_at_nothing() {
        assert_eq!(subtract(90_000, 1000), change(89_000, 0));
        assert_eq!(subtract(90_000, 90_000), change(0, 0));
        assert_eq!(subtract(90_000, 90_001), change(0, 1));
        assert_eq!(subtract(0x8000_0000, 0x7FFF_FFFF), change(1, 0));
    }

    #[test]
    fn a_fatal_fall_empties_any_bar() {
        assert_eq!(subtract(90_000, ALL), change(0, 0xFFFE_A06F));
        assert_eq!(subtract(0, ALL), change(0, ALL));
        assert_eq!(subtract(ALL, ALL), change(0, 0));
    }

    #[test]
    fn capped_add_fills_and_returns_the_rest() {
        assert_eq!(add_capped(10, 8, 5), change(10, 3));
        assert_eq!(add_capped(10, 8, 2), change(10, 0)); // exact fill
        assert_eq!(add_capped(10, 8, 3), change(10, 1)); // one over
        assert_eq!(add_capped(10, 8, 0), change(8, 0));
        assert_eq!(add_capped(10, 10, 7), change(10, 7));
        assert_eq!(add_capped(ALL, 0, ALL), change(ALL, 0));
        assert_eq!(add_capped(0, 0, ALL), change(0, ALL));
    }

    #[test]
    fn capped_add_does_not_correct_a_bar_above_its_limit() {
        // Room is 10 - 12 = 2^32 - 2: nearly everything "fits".
        assert_eq!(add_capped(10, 12, 5), change(17, 0));
        assert_eq!(add_capped(10, 12, ALL - 1), change(10, 0));
        assert_eq!(add_capped(10, 12, ALL), change(10, 1));
    }

    #[test]
    fn the_changes_agree_with_wide_arithmetic() {
        let values = [0u32, 1, 2, 9, 10, 11, 0x7FFF_FFFF, 0x8000_0000, ALL - 1, ALL];
        let wide = |c: Change| (u64::from(c.current), u64::from(c.excess));
        for limit in values {
            for amount in values {
                let set = u64::from(amount.min(limit));
                assert_eq!(wide(set_current(limit, amount)), (set, u64::from(amount) - set));
                for current in values {
                    let taken = u64::from(amount.min(current));
                    assert_eq!(wide(subtract(current, amount)), (u64::from(current) - taken, u64::from(amount) - taken));
                    if current <= limit {
                        let total = u64::from(current) + u64::from(amount);
                        let kept = total.min(limit.into());
                        assert_eq!(wide(add_capped(limit, current, amount)), (kept, total - kept));
                    }
                }
            }
        }
    }

    #[test]
    fn a_drain_loses_fractions_and_wraps() {
        let (thirtieth, sixtieth) = (f64::from(1.0f32 / 30.0), f64::from(1.0f32 / 60.0));
        assert_eq!((drain_amount(100, thirtieth), drain_amount(30, sixtieth)), (3, 0));
        assert_eq!(drain_amount(100, f64::NAN), 1 << 63); // its low word is 0
        assert_eq!(drain_amount(100, -1.0), -100i64 as u64);
        assert_eq!(drain_amount(100, f64::INFINITY), i64::MAX as u64);
        assert_eq!(drain_amount(ALL, 1.0), 1 << 32); // rounded up
    }

    #[test]
    fn regeneration_carries_fractions() {
        let thirtieth = f64::from(1.0f32 / 30.0);
        let bits = |(whole, fraction): (u64, f64)| (whole, float::narrow(fraction));
        assert_eq!(bits(regenerate(10, thirtieth, 0.0)), (0, 0x3EAA_AAAB));
        assert_eq!(bits(regenerate(10, thirtieth, 0.9f32.into())), (1, 0x3E6E_EEF0));
        assert_eq!(bits(regenerate(320, thirtieth, 0.0)), (10, 0x3F2A_AAB0));
        assert_eq!(bits(regenerate(10, -1.0, 0.0)), (-10i64 as u64, 0xCF80_0000));
        assert_eq!(bits(regenerate(10, f64::NAN, 0.0)), (1 << 63, 0x7FC0_0000));
    }

    #[test]
    fn upgrades_go_up_to_the_upgraded_value() {
        let limit = |owned, total| upgraded(90_000, 360_000, upgrade_ratio(owned, total));
        assert_eq!((limit(0, 4), limit(2, 4), limit(4, 4), limit(5, 4)), (90_000, 225_000, 360_000, 360_000));
        assert_eq!(upgraded(10, 20, upgrade_ratio(1, 2)), 15);
    }
}
