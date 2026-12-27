//! Streaming: GameLogic's `LevelStreamingManager`, checkpoints, and starting
//! again from one.
//!
//! A level is a list of zones, and a zone a list of packages with something to do
//! about each. The manager loads what the current zone needs and tells the zone's
//! control object when it is there. Checkpoints say in which zone the hero starts.
//!
//! The first half calls nothing. The second half talks to the engine, and
//! whatever it calls can change the state or call it again before it returns. So
//! all state stays in guest memory and is read again after every call.
//!
//! The originals do not check zone numbers. One above 19 makes them take an
//! object's handle for the length of a list, and run through memory. That is left
//! to them: see [`GuestCalls::original`].
//!
//! The rules, message by message: `docs/wave2_streaming.md`.

use crate::gamelogic::{copy_single, read_single, write_single};
use crate::guest::{GuestCalls, GuestMemory, PpuContext, call_descriptor};

// ---- the state ---------------------------------------------------------------

/// The manager's fields.
mod manager {
    pub const ZONES: u32 = 0x1C;
    pub const COUNT: u32 = 0xC4C;
    pub const CURRENT: u32 = 0xC50;
    pub const PREVIOUS: u32 = 0xC54;
    /// For each zone, the handles of the areas that lead into it.
    pub const AREA_HANDLES: u32 = 0xC58;
    /// How many packages the current zone still waits for.
    pub const WAITING: u32 = 0xD98;
    /// How many of them were announced before the first zone.
    pub const SOON: u32 = 0xD9C;
    /// How many packages are being opened.
    pub const PENDING: u32 = 0xDA0;
}
const ZONE_COUNT: u32 = 20;
const LAST_ZONE: u32 = ZONE_COUNT - 1;
const NO_ZONE: u32 = 20;
const AREAS: u32 = 4;

/// The fields of a zone.
mod zone {
    pub const ID: u32 = 0x0;
    pub const AREA_COUNT: u32 = 0x4;
    pub const AREAS: u32 = 0x8;
    pub const SPAWN_PARENT: u32 = 0x18;
    /// Who gets the messages about the zone.
    pub const HANDLE: u32 = 0x1C;
    pub const ACTION_COUNT: u32 = 0x20;
    pub const ACTIONS: u32 = 0x24;
    pub const SIZE: u32 = 0x9C;
}
const ACTIONS: u32 = 10;

/// The fields of an action.
mod action {
    pub const PACKAGE: u32 = 0x0;
    pub const KIND: u32 = 0x4;
    /// A byte: the row of the slot table, or [`super::NO_SLOT`].
    pub const SLOT: u32 = 0x8;
    pub const SIZE: u32 = 0xC;
}

/// [`action::KIND`]. The first five are needed now.
mod kind {
    pub const NEEDED_0: u32 = 0;
    pub const NEEDED_1: u32 = 1;
    /// Needed, and announced: no reason for the loading screen.
    pub const SOON: u32 = 3;
    pub const NEEDED_4: u32 = 4;
    /// Waited for, but not opened.
    pub const CACHED: u32 = 5;
    /// For the next zone: opened when there is time.
    pub const NEXT: u32 = 2;
    /// The zone is told when it is there.
    pub const PREFETCH: u32 = 6;
    pub const NONE: u32 = 7;
    /// What to open for a zone, in this order.
    pub const OPENED: [u32; 4] = [NEEDED_1, NEEDED_0, SOON, NEEDED_4];
}

/// The packages the manager knows about: a [`state`], a package, a byte of flags.
mod slot {
    pub const TABLE: u32 = 0x30A9_9B88;
    pub const COUNT: u32 = 50;
    /// 16 bits. Compared with all 32 of an action's.
    pub const PACKAGE: u32 = 0x4;
    pub const FLAGS: u32 = 0x6;
    pub const SIZE: u32 = 0x8;
}
/// "None yet". It is also one row past the table, and the originals write there
/// when it is full, or when a package arrives that is not in it: that is the
/// first of [`ZONE_ENTITIES`], and it belongs to what they do.
const NO_SLOT: u8 = slot::COUNT as u8;
/// A word for each zone, right after the slots.
const ZONE_ENTITIES: u32 = slot::TABLE + slot::COUNT * slot::SIZE;

/// The first word of a slot.
mod state {
    pub const FREE: u32 = 0;
    pub const WANTED: u32 = 1;
    pub const PREFETCHING: u32 = 2;
    pub const CACHED: u32 = 3;
    pub const OPEN: u32 = 4;
}
/// [`slot::FLAGS`]: counted in [`manager::WAITING`].
const COUNTED: u8 = 0x1;
/// It came while the zone still waited for others.
const ARRIVED: u8 = 0x2;

/// All packages of the game. An ID of -1 ends the table.
mod package {
    pub const TABLE: u32 = 0x30A1_7640;
    pub const STATUS: u32 = 0xE8;
    pub const SIZE: u32 = 0x110;
    pub const END: u32 = 0xFFFF_FFFF;
    /// [`STATUS`]. Anything else is neither.
    pub const CACHED: u32 = 1;
    pub const OPEN: u32 = 2;
}
const PRIORITY: u32 = 2;
const PRIORITY_LATER: u32 = 3;

/// The fields of a checkpoint, in the table of the level's main control.
mod checkpoint {
    pub const ENTITY: u32 = 0x0;
    pub const AREA: u32 = 0x4;
    pub const ZONE: u32 = 0x8;
    /// The spawned area, or -1.
    pub const TRIGGER: u32 = 0xC;
    pub const FLAGS: u32 = 0x10;
    pub const SIZE: u32 = 0x14;
}
const NO_CHECKPOINT: u32 = 0xFF;
/// [`checkpoint::ZONE`]: a row that is only reached by a message.
const NEVER_A_TRIGGER: u32 = -2i32 as u32;

/// [`checkpoint::FLAGS`].
mod flag {
    pub const REACHED: u8 = 0x1;
    pub const TRIGGER_SPAWNED: u8 = 0x2;
    /// For deaths only: the level starts again at the one before.
    pub const TRANSIENT: u8 = 0x4;
    pub const FULL_HEALTH: u8 = 0x8;
}

/// The fields of something that is only there between two checkpoints.
mod range {
    pub const ENTITY: u32 = 0x0;
    pub const SELECTOR: u32 = 0x4;
    pub const FIRST: u32 = 0x3C;
    pub const END: u32 = 0x40;
    /// What to do when it gets into state 1, 2 and 3.
    pub const ACTIONS: u32 = 0x44;
    pub const STATE: u32 = 0x50;
    pub const SIZE: u32 = 0x54;
}

/// Variables at fixed addresses.
mod global {
    pub const LOADING_SCREEN: u32 = 0x30A1_763C;
    /// The manager's own handle.
    pub const MANAGER: u32 = 0x30A2_4DF8;
    pub const HUD_WIDGET_COUNT: u32 = 0x30A2_4E5C;
    pub const SAVED_LEVEL: u32 = 0x30A2_5940;
    pub const SAVED_CHECKPOINT: u32 = 0x30A2_5944;
    pub const SAVED_DIFFICULTY: u32 = 0x30A2_5948;
    pub const SOUNDS: [u32; 2] = [0x30A2_594C, 0x30A2_5950];
    pub const RESTART_SOUND: u32 = 0x30A2_5954;
    pub const LEVEL: u32 = 0x30A2_595C;
    pub const DIFFICULTY: u32 = 0x30A2_5960;
    pub const FADE: u32 = 0x30A2_596C;
    pub const SAVE_MANAGER: u32 = 0x30A2_AF28;
    /// Health to start with, -1 for all of it. The word after it is unknown.
    pub const SAVED_HEALTH: u32 = 0x30A2_AF3C;
    pub const HEALTH_MANAGER: u32 = 0x30A2_AF48;
    pub const HERO: u32 = 0x30A2_AF54;
    /// Who is told about checkpoints: the level's main control.
    pub const CONTROL: u32 = 0x30A2_B3A0;
    pub const ACTIVE: u32 = 0x30A2_B3A4;
    /// The last one that is not [`super::flag::TRANSIENT`].
    pub const RESTART: u32 = 0x30A2_B3A8;
    pub const HUD_OBJECT: u32 = 0x30A2_B3AC;
    pub const HUD_WIDGETS: u32 = 0x30AA_0404;
    /// Where the level starts next.
    pub const REQUESTED_ZONE: u32 = 0x30AA_6BB8;
    pub const DATA_PRESENT: u32 = 0x30AA_6BBC;
    /// A word and two bytes that belong together.
    pub const LEVEL_INFO: u32 = 0x30AA_6E1C;
    pub const PHASE: u32 = 0x30AA_6E40;
    /// Whether there was a real checkpoint since the level started.
    pub const RECORDED: u32 = 0x30AA_6EC8;
    /// The zone the level's control was last told about.
    pub const SECTION: u32 = 0x30AA_6ED8;
    pub const AUTOSAVE: u32 = 0x30AA_B1E8;
    pub const ESSENCE: u32 = 0x30AB_0424;
    pub const RESPAWN_POSITION: u32 = 0x30AB_042C;
    pub const RESPAWN_TRANSFORM: u32 = 0x30AB_0438;
    /// Two words and a single.
    pub const COUNTS: u32 = 0x30AB_05C8;
    pub const HUD_FLAG: u32 = 0x30AB_05DC;
    pub const RESTART_ZONE: u32 = 0x30AB_05E0;
}

/// What each level keeps for itself: now, at the checkpoint, at its start.
mod level_data {
    pub const LIVE: u32 = 0x30AA_6E48;
    pub const CHECKPOINT: u32 = 0x30AA_6E88;
    pub const START: u32 = 0x30AA_6BC0;
    pub const SIZE: u32 = 0x40;
}

const NO_HANDLE: u32 = 0xFFFF_FFFF;

fn zone_at(this: u32, zone: u32) -> u32 {
    this.wrapping_add(manager::ZONES).wrapping_add(zone.wrapping_mul(zone::SIZE))
}
fn action_at(zone: u32, index: u32) -> u32 {
    zone.wrapping_add(zone::ACTIONS).wrapping_add(index.wrapping_mul(action::SIZE))
}
fn area_handle_at(this: u32, zone: u32, area: u32) -> u32 {
    this.wrapping_add(manager::AREA_HANDLES).wrapping_add(zone.wrapping_mul(4 * AREAS)).wrapping_add(area.wrapping_mul(4))
}
fn slot_at(index: u8) -> u32 {
    slot::TABLE + u32::from(index) * slot::SIZE
}
fn checkpoint_at(table: u32, id: u32) -> u32 {
    table.wrapping_add(id.wrapping_mul(checkpoint::SIZE))
}

/// Clears bits of a byte, then sets others.
fn change_bits(memory: &impl GuestMemory, address: u32, clear: u8, set: u8) {
    memory.write_u8(address, memory.read_u8(address) & !clear | set);
}

// ---- statistics --------------------------------------------------------------

/// What the player did in the level. The copies have most of it in another order.
mod stats {
    pub const LIVE: u32 = 0x30AA_F9A0;
    pub const LEVEL_START: u32 = 0x30AA_FD2C;
    pub const CHECKPOINT: u32 = 0x30AB_00A8;
    pub const SNAPSHOT_SIZE: u32 = 0x37C;

    /// Words that are singles, and are loaded some time before they are stored.
    pub const SINGLES: [u32; 2] = [0x384, 0x388];

    /// Words by the hundred: where they are now, and in a copy.
    pub const LONG: [u32; 2] = [0xC, 0x8];
    pub const LONG_SIZE: u32 = 0x324;
    pub const BYTES: [u32; 2] = [0x330, 0x32C];
    pub const BYTE_COUNT: u32 = 25;
    /// Single words, in the same way. Not all of them go back when the hero dies.
    pub const AT_CHECKPOINTS: [[u32; 2]; 3] = [[0x34C, 0x348], [0x384, 0x358], [0x388, 0x35C]];
    pub const AT_LEVEL_STARTS: [[u32; 2]; 7] =
        [[0x37C, 0x34C], [0x380, 0x350], [0x350, 0x354], [0x368, 0x360], [0x36C, 0x364], [0x370, 0x368], [0x374, 0x36C]];
    /// The last three words of a copy are [`super::global::COUNTS`].
    pub const COUNTS: u32 = 0x370;
}

/// Copies words that do not overlap. If some of them are singles, they arrive bit
/// for bit.
fn copy_words(memory: &impl GuestMemory, to: u32, from: u32, bytes: u32) {
    for at in (0..bytes).step_by(4) {
        copy_single(memory, to.wrapping_add(at), from.wrapping_add(at));
    }
}

/// Copies a single that the original loads some time before it stores it. See
/// [`copy_single`] for the difference: a signalling NaN.
fn copy_single_late(memory: &impl GuestMemory, to: u32, from: u32) {
    write_single(memory, to, read_single(memory, from));
}

/// Takes statistics from the game into a copy, or back.
fn copy_stats(memory: &impl GuestMemory, words: &[[u32; 2]], back: bool) {
    let copy = |live: u32, snapshot: u32, size: u32| {
        let (to, from) = if back { (live, snapshot) } else { (snapshot, live) };
        match size {
            1 => memory.write_u8(to, memory.read_u8(from)),
            _ if stats::SINGLES.contains(&live.wrapping_sub(stats::LIVE)) => copy_single_late(memory, to, from),
            _ => copy_words(memory, to, from, size),
        }
    };
    copy(global::ESSENCE, stats::CHECKPOINT, 4);
    copy(global::SAVED_HEALTH, stats::CHECKPOINT + 4, 4);
    let [live, snapshot] = stats::BYTES;
    for i in 0..stats::BYTE_COUNT {
        copy(stats::LIVE + live + i, stats::CHECKPOINT + snapshot + i, 1);
    }
    for [live, snapshot] in words {
        copy(stats::LIVE + live, stats::CHECKPOINT + snapshot, 4);
    }
}
/// The rest of them: what a death does not undo.
fn copy_level_stats(memory: &impl GuestMemory, back: bool) {
    let [live, snapshot] = stats::LONG;
    let (live, snapshot) = (stats::LIVE + live, stats::CHECKPOINT + snapshot);
    let (live_counts, snapshot_counts) = (global::COUNTS, stats::CHECKPOINT + stats::COUNTS);
    if back {
        copy_words(memory, live, snapshot, stats::LONG_SIZE);
        copy_words(memory, live_counts, snapshot_counts, 8);
        copy_single_late(memory, live_counts + 8, snapshot_counts + 8);
    } else {
        copy_words(memory, snapshot, live, stats::LONG_SIZE);
        copy_words(memory, snapshot_counts, live_counts, 12);
    }
}

fn store_checkpoint(memory: &impl GuestMemory) {
    copy_stats(memory, &stats::AT_CHECKPOINTS, false);
    for [live, snapshot] in stats::AT_LEVEL_STARTS {
        copy_words(memory, stats::CHECKPOINT + snapshot, stats::LIVE + live, 4);
    }
    copy_level_stats(memory, false);
}
fn store_both(memory: &impl GuestMemory) {
    store_checkpoint(memory);
    copy_words(memory, stats::LEVEL_START, stats::CHECKPOINT, stats::SNAPSHOT_SIZE);
}
fn restore_checkpoint(memory: &impl GuestMemory) {
    copy_stats(memory, &stats::AT_CHECKPOINTS, true);
}
fn restore_level_start(memory: &impl GuestMemory) {
    copy_words(memory, stats::CHECKPOINT, stats::LEVEL_START, stats::SNAPSHOT_SIZE);
    restore_checkpoint(memory);
    for [live, snapshot] in stats::AT_LEVEL_STARTS {
        copy_words(memory, stats::LIVE + live, stats::CHECKPOINT + snapshot, 4);
    }
    copy_level_stats(memory, true);
}

/// `player` is 0 whoever calls. The original has an array of one of nearly
/// everything, and counts on with it.
fn clear(memory: &impl GuestMemory, player: u32) {
    let word = player.wrapping_mul(4);
    let long = (stats::LIVE + stats::LONG[0]).wrapping_add(player.wrapping_mul(stats::LONG_SIZE));
    for at in (0..stats::LONG_SIZE - 4).step_by(4) {
        memory.write_u32(long.wrapping_add(at), u32::MAX);
    }
    memory.write_u32(long.wrapping_add(stats::LONG_SIZE - 4), 0);
    let bytes = (stats::LIVE + stats::BYTES[0]).wrapping_add(player.wrapping_mul(stats::BYTE_COUNT));
    for i in 0..stats::BYTE_COUNT {
        memory.write_u8(bytes.wrapping_add(i), 0);
    }
    for at in [0x34C, 0x350, 0x354, 0x358, 0x35C, 0x368, 0x36C, 0x370, 0x374, 0x378, 0x37C, 0x380, 0x384, 0x388] {
        memory.write_u32((stats::LIVE + at).wrapping_add(word), 0);
    }
    for at in [stats::LIVE + 0x360, stats::LIVE + 0x364, global::COUNTS, global::COUNTS + 4, global::COUNTS + 8] {
        memory.write_u32(at, 0);
    }
    for at in [global::SAVED_HEALTH, global::SAVED_HEALTH + 4] {
        memory.write_u32(at.wrapping_add(word), u32::MAX);
    }
}

/// 0x3084D188: takes the statistics at a checkpoint.
pub fn store_checkpoint_stats(_: &mut PpuContext, memory: &impl GuestMemory) {
    store_checkpoint(memory);
}
/// 0x3084D8D4: the same, for the start of the level as well.
pub fn store_both_stats(_: &mut PpuContext, memory: &impl GuestMemory) {
    store_both(memory);
}
/// 0x3084D048: goes back to the checkpoint's, but for those a death leaves alone.
pub fn restore_checkpoint_stats(_: &mut PpuContext, memory: &impl GuestMemory) {
    restore_checkpoint(memory);
}
/// 0x3084CE6C: goes back to the start of the level, with all of them.
pub fn restore_level_stats(_: &mut PpuContext, memory: &impl GuestMemory) {
    restore_level_start(memory);
}
/// 0x3084C9D4: forgets the statistics, and the health to start with. r3 = 0.
pub fn clear_stats(c: &mut PpuContext, memory: &impl GuestMemory) {
    clear(memory, c.gpr[3] as u32);
}

// ---- small globals -----------------------------------------------------------

/// The checkpoint the hero starts from, or [`NO_CHECKPOINT`].
fn active_checkpoint(memory: &impl GuestMemory) -> u32 {
    match memory.read_u32(global::ACTIVE) {
        NO_CHECKPOINT => memory.read_u32(global::RESTART),
        active => active,
    }
}

/// 0x308BBED0: r3 = the checkpoint the hero starts from, or 255.
pub fn get_checkpoint(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = active_checkpoint(memory).into();
}
/// 0x308BC664: the same, but 0 for none.
pub fn get_checkpoint_or_zero(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = match active_checkpoint(memory) {
        NO_CHECKPOINT => 0,
        checkpoint => checkpoint.into(),
    };
}
/// 0x308BBEF8: r3 = whether there is one.
pub fn has_checkpoint(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = (active_checkpoint(memory) != NO_CHECKPOINT).into();
}

/// 0x308BBEB8: r3 = who is told about checkpoints.
pub fn set_main_control(c: &mut PpuContext, memory: &impl GuestMemory) {
    memory.write_u32(global::CONTROL, c.gpr[3] as u32);
}

/// The part of the display that says "checkpoint".
const CHECKPOINT_WIDGET: u32 = 10;
const WIDGET_SHOWN: u32 = 0xA4;

/// Without that part this is address 0, and the originals use what is there.
fn checkpoint_widget(memory: &impl GuestMemory) -> u32 {
    if memory.read_u32(global::HUD_WIDGET_COUNT) > CHECKPOINT_WIDGET {
        memory.read_u32(global::HUD_WIDGETS).wrapping_add(0xAC * CHECKPOINT_WIDGET)
    } else {
        0
    }
}

/// 0x308BBF44: r3 = whether to show checkpoints: its lowest byte.
pub fn set_hud_flag(c: &mut PpuContext, memory: &impl GuestMemory) {
    let on = c.gpr[3] as u8;
    memory.write_u8(global::HUD_FLAG, on);
    memory.write_u8(checkpoint_widget(memory).wrapping_add(WIDGET_SHOWN), on);
}

/// 0x3082FEFC: a word about the level, r3, and no flags with it.
pub fn set_level_info(c: &mut PpuContext, memory: &impl GuestMemory) {
    memory.write_u32(global::LEVEL_INFO, c.gpr[3] as u32);
    memory.write_u8(global::LEVEL_INFO + 4, 0);
    memory.write_u8(global::LEVEL_INFO + 5, 0);
}

// ---- zones, without calls ----------------------------------------------------

/// Whether everything the zone needs is there. A package without a slot does not
/// count: nobody waits for it.
fn is_ready(memory: &impl GuestMemory, this: u32, zone: u32) -> bool {
    let zone = zone_at(this, zone);
    (0..memory.read_u32(zone.wrapping_add(zone::ACTION_COUNT))).map(|i| action_at(zone, i)).all(|action| {
        let package = memory.read_u32(action);
        let prefetch = memory.read_u32(action.wrapping_add(action::KIND)) == kind::PREFETCH;
        let needed = if prefetch { state::CACHED } else { state::OPEN };
        for slot in (0..NO_SLOT).map(slot_at) {
            let state = memory.read_u32(slot);
            // Even a free row that still has the name.
            if u32::from(memory.read_u16(slot + slot::PACKAGE)) == package {
                return state == needed;
            }
            if state == state::FREE {
                break;
            }
        }
        true
    })
}

/// "This zone comes soon": nothing it needs is a reason for the loading screen.
fn announce(memory: &impl GuestMemory, this: u32, zone: u32) {
    let zone = zone_at(this, zone);
    let mut i = 0;
    while i < memory.read_u32(zone.wrapping_add(zone::ACTION_COUNT)) {
        let kind = action_at(zone, i).wrapping_add(action::KIND);
        if let kind::NEEDED_0 | kind::NEEDED_1 | kind::NEEDED_4 = memory.read_u32(kind) {
            memory.write_u32(kind, kind::SOON);
        }
        i += 1;
    }
}

fn clear_current(memory: &impl GuestMemory, this: u32) {
    memory.write_u32(this.wrapping_add(manager::PREVIOUS), NO_ZONE);
    memory.write_u32(this.wrapping_add(manager::CURRENT), NO_ZONE);
}

fn clear_slot_flags(memory: &impl GuestMemory, this: u32) {
    for slot in (0..NO_SLOT).map(slot_at) {
        memory.write_u8(slot + slot::FLAGS, 0);
    }
    memory.write_u32(this.wrapping_add(manager::SOON), 0);
    memory.write_u32(this.wrapping_add(manager::WAITING), 0);
}

/// Forgets everything, but for the slots' packages and the actions' slots.
fn reset(memory: &impl GuestMemory, this: u32) {
    for slot in (0..NO_SLOT).map(slot_at) {
        memory.write_u32(slot, state::FREE);
    }
    for index in 0..ZONE_COUNT {
        let zone = zone_at(this, index);
        let write = |offset: u32, value: u32| memory.write_u32(zone.wrapping_add(offset), value);
        write(zone::ID, NO_ZONE);
        write(zone::AREA_COUNT, AREAS);
        for area in 0..AREAS {
            write(zone::AREAS + 4 * area, NO_HANDLE);
            memory.write_u32(area_handle_at(this, index, area), NO_HANDLE);
        }
        write(zone::SPAWN_PARENT, NO_HANDLE);
        write(zone::HANDLE, NO_HANDLE);
        write(zone::ACTION_COUNT, 0);
        for action in (0..ACTIONS).map(|i| action_at(zone, i)) {
            memory.write_u32(action.wrapping_add(action::PACKAGE), NO_SLOT.into());
            memory.write_u32(action.wrapping_add(action::KIND), kind::NONE);
        }
        memory.write_u32(ZONE_ENTITIES + 4 * index, NO_HANDLE);
    }
    memory.write_u32(this.wrapping_add(manager::COUNT), 0);
    memory.write_u32(this.wrapping_add(manager::PENDING), 0);
    clear_current(memory, this);
    clear_slot_flags(memory, this);
}

/// A package's [`package::STATUS`], if there is such a package.
fn package_status(memory: &impl GuestMemory, package: u32) -> Option<u32> {
    let mut row = package::TABLE;
    loop {
        match memory.read_u32(row) {
            package::END => return None,
            id if id == package => return Some(memory.read_u32(row.wrapping_add(package::STATUS))),
            _ => row = row.wrapping_add(package::SIZE),
        }
    }
}

/// Finds a slot for an action: the first that is free or has the package, so a
/// package can get a second one. Returns [`NO_SLOT`] if there is none.
fn assign_slot(memory: &impl GuestMemory, action: u32, package: u32) -> u8 {
    for index in 0..NO_SLOT {
        let slot = slot_at(index);
        let free = memory.read_u32(slot) == state::FREE;
        if free {
            memory.write_u32(slot, state::WANTED);
            memory.write_u16(slot + slot::PACKAGE, package as u16);
        }
        if free || u32::from(memory.read_u16(slot + slot::PACKAGE)) == package {
            memory.write_u8(action.wrapping_add(action::SLOT), index);
            return index;
        }
    }
    NO_SLOT
}

// ---- calls -------------------------------------------------------------------

/// The engine's functions: a pointer to a table of descriptors, and the place in it.
mod engine {
    const MESSAGES: u32 = 0x30AA_5120;
    const WORLD: u32 = 0x30AA_515C;
    /// (to, selector, message, payload).
    pub const SEND: (u32, u32) = (MESSAGES, 0x00);
    /// (to, selector, message, payload, bytes, 0).
    pub const SEND_SIZED: (u32, u32) = (MESSAGES, 0x28);
    /// See `Streaming::send_delayed`.
    pub const SEND_DELAYED: (u32, u32) = (MESSAGES, 0x4C);
    /// (4) before the hero comes back. What it does is not known.
    pub const SYSTEM: (u32, u32) = (MESSAGES, 0x50);
    /// (to, from, bytes).
    pub const COPY: (u32, u32) = (0x30AA_5138, 0x18);
    /// (package, 0, 0) -> whether it is on its way, in the low byte.
    pub const QUERY_PACKAGE: (u32, u32) = (0x30AA_5144, 0x24);
    /// (handle, selector) -> a handle.
    pub const RESOLVE_ENTITY: (u32, u32) = (WORLD, 0x04);
    /// (entity, selector).
    pub const REMOVE: (u32, u32) = (WORLD, 0x18);
    /// (entity, 0, four vectors to fill).
    pub const GET_TRANSFORM: (u32, u32) = (WORLD, 0x3C);
    /// (entity, selector, whether).
    pub const ENABLE: (u32, u32) = (WORLD, 0x78);
    /// (type, hash of the name) -> a handle.
    pub const FIND_RESOURCE: (u32, u32) = (WORLD, 0xCC);
}

/// Functions of the same module, called directly.
mod function {
    /// (package, request).
    pub const OPEN_PACKAGE: u32 = 0x3072_FA30;
    pub const PREFETCH_PACKAGE: u32 = 0x3073_0EEC;
    /// (package).
    pub const RELEASE_PACKAGE: u32 = 0x3073_0370;
    /// (area, parent, 0, 1) -> a handle.
    pub const SPAWN: u32 = 0x3075_0204;
    /// The base class's message handler.
    pub const BASE_ON_MESSAGE: u32 = 0x3078_72C4;
    pub const STOP_SOUND: u32 = 0x3072_D758;
    /// (which) -> a handle.
    pub const START_SOUND: u32 = 0x3072_D810;
    pub const FADE: u32 = 0x3083_3F4C;
    // The challenges: see `progression`.
    pub const LOAD_PROGRESS: u32 = 0x308F_4EA8;
    pub const STORE_PROGRESS: u32 = 0x308F_4FE4;
    pub const SYNC_RECORDS: u32 = 0x308F_63E8;
    pub const RESET_LEVEL: u32 = 0x308F_6DC0;
    pub const COMMIT_RECORDS: u32 = 0x308F_7008;
    pub const REVERT_RECORDS: u32 = 0x308F_70C8;
}

/// The messages the manager answers. Most have a zone.
mod message {
    /// A whole zone's record.
    pub const ADD_ZONE: u32 = 0x3E8;
    pub const RESET: u32 = 0x3E9;
    pub const ENTER_ZONE: u32 = 0x3EA;
    pub const GET_CURRENT: u32 = 0x3EB;
    /// To itself: all packages are open.
    pub const ALL_OPEN: u32 = 0x3EC;
    /// To itself: {package} of the next zone is open.
    pub const NEXT_OPEN: u32 = 0x3ED;
    pub const ANNOUNCE_ZONE: u32 = 0x3EF;
    /// The zones after this one are not the next, but the first again.
    pub const CLEAR_CURRENT: u32 = 0x3F0;
    pub const REMOVE_AREAS: u32 = 0x3F1;
    pub const IS_READY: u32 = 0x3F2;
    /// {package}, when the request had a requester.
    pub const PACKAGE_OPENED: u32 = 0x6085_F2E6;
    /// {area}: the hero got there.
    pub const ZONE_ENTERED: u32 = 0x8484_95D5;
    /// {package}: it is in memory. Not "go to the next zone", as other documents
    /// have it.
    pub const PACKAGE_LOADED: u32 = 0x1E0C_D921;
}

/// The messages that are only sent from here.
mod sent {
    // To the zone's control object: {zone}, or {package}.
    pub const SECTION_CHANGE: u32 = 0x565C_2425;
    pub const SECTION_READY: u32 = 0x4F80_C570;
    pub const SECTION_FINISH: u32 = 0x0BFE_B9F4;
    /// {word of the zone's entity}
    pub const ZONE_ENTITY: u32 = 0x2A31_2297;
    pub const PREFETCHED: u32 = 0xF045_EB6E;
    pub const NEXT_OPENED: u32 = 0x0A6A_A731;

    /// {u8: on}
    pub const ACTIVATE: u32 = 0x0599_9555;
    pub const SHOW_WIDGET: u32 = 0xBF1F_CDA7;
    pub const SET_LISTENER: u32 = 0x6181_27E3;
    pub const REMOVE_LISTENER: u32 = 0x5466_033F;
    pub const REMOVE_OBJECT: u32 = 0xE6D9_252C;

    /// {checkpoint}
    pub const CHECKPOINT_REACHED: u32 = 0x089D_EC2E;
    pub const CHECKPOINT_SET: u32 = 0xC4AA_6DD1;
    /// {-1}, which becomes the answer.
    pub const GET_HEALTH: u32 = 0x96F2_DD1A;
    pub const AUTOSAVE: u32 = 0xD877_2E78;
    /// {u8: keep everything}
    pub const PRE_RESPAWN: u32 = 0xB2AF_8D77;
    pub const RESPAWN: u32 = 0x7165_6E97;
    pub const POST_RESPAWN: u32 = 0x10AD_F418;

    pub const ENTER_RANGE: [u32; 2] = [0x6FA5_A884, 0x9F74_5AB0];
    pub const LEAVE_RANGE: u32 = 0xABE4_7D47;
}

/// Handles that mean something else.
mod special {
    /// Whoever asks.
    pub const SELF: u32 = 0x8000_0001;
    /// Of a [`super::query`], for `RESOLVE_ENTITY`: one after the other.
    pub const FIRST: u32 = 0x8000_0002;
    pub const NEXT: u32 = 0x8000_0003;
    /// Of a query, to send to: all of them, or the one that is next.
    pub const ALL: u32 = 0x8000_0004;
    pub const FOUND: u32 = 0x8000_0006;
}

/// A question for all entities that have one of the bits in `mask`.
const fn query(mask: u32) -> [u32; 14] {
    [0x33A6_0000, 0x38, 0x21F, 0, 0, 0, 0, 0, mask, 0, 0, 0, 0, NO_HANDLE]
}
const QUERY_MASK: u32 = 0x20;

/// The functions with a stack frame: their address, for whoever reads a trace,
/// and the size of the original's.
type Frame = (u32, u64);
mod frame {
    use super::Frame;
    pub const ON_MESSAGE: Frame = (0x3073_55D4, 0x2D0);
    pub const ENTER_ZONE: Frame = (0x3073_41E8, 0x130);
    pub const START_LOADS: Frame = (0x3073_384C, 0x140);
    pub const ON_PACKAGE_LOADED: Frame = (0x3073_47EC, 0x140);
    pub const SET_CHECKPOINT: Frame = (0x308B_C77C, 0xF0);
    pub const CHECKPOINT_FOR_AREA: Frame = (0x308B_CE08, 0x80);
    pub const UPDATE_TRIGGERS: Frame = (0x308B_BFE4, 0xC0);
    pub const REMOVE_TRIGGERS: Frame = (0x308B_C1CC, 0xA0);
    pub const UPDATE_RANGE_OBJECTS: Frame = (0x308B_C29C, 0xC0);
    pub const SET_START: Frame = (0x3083_0D4C, 0x90);
    pub const RESTART_LEVEL: Frame = (0x308B_C594, 0x90);
    pub const RESET_CHECKPOINTS: Frame = (0x308B_C6A4, 0x80);
    pub const RELOAD_CHECKPOINT: Frame = (0x3083_428C, 0xF0);
    pub const SEND_CHECKPOINT_REACHED: Frame = (0x308B_BCF0, 0x80);
    pub const BROADCAST_CHECKPOINT: Frame = (0x308B_BD64, 0xE0);
    // Three that everybody in the module uses, and that stay as they are there.
    pub const REMOVE_OBJECT: Frame = (0x3074_E5B8, 0x80);
    pub const SET_LISTENER: Frame = (0x3074_E67C, 0xA0);
    pub const REMOVE_LISTENER: Frame = (0x3074_E758, 0x90);
}

/// Where frames have what calls point to: above what a callee may use. A call
/// with nine arguments has the last one there.
const NINTH: u32 = 0x70;
const SCRATCH: u32 = 0x70;
/// So this is for everything that is around during such a call.
const ABOVE_NINTH: u32 = 0x80;

/// One call of one of the functions.
struct Streaming<'a, M, G> {
    c: &'a mut PpuContext,
    memory: &'a M,
    calls: &'a G,
    /// Where calls say they come from. Nothing returns there.
    link: u32,
}

impl<M: GuestMemory, G: GuestCalls> Streaming<'_, M, G> {
    fn read(&self, address: u32) -> u32 {
        self.memory.read_u32(address)
    }
    fn write(&self, address: u32, value: u32) {
        self.memory.write_u32(address, value);
    }
    fn read_u8(&self, address: u32) -> u8 {
        self.memory.read_u8(address)
    }

    /// Runs `body` in a stack frame like the original's. The registers a caller
    /// counts on come back whatever the callees did.
    fn framed<R>(&mut self, (function, size): Frame, body: impl FnOnce(&mut Self) -> R) -> R {
        let (stack, link) = (self.c.gpr[1], self.c.lr);
        let mut kept = [0; 18];
        kept.copy_from_slice(&self.c.gpr[14..]);
        self.memory.write_u64((stack as u32).wrapping_add(0x10), link);
        self.c.gpr[1] = stack.wrapping_sub(size);
        self.memory.write_u64(self.c.gpr[1] as u32, stack);
        let caller = std::mem::replace(&mut self.link, function);
        let result = body(self);
        self.link = caller;
        self.c.gpr[14..].copy_from_slice(&kept);
        (self.c.gpr[1], self.c.lr) = (stack, link);
        result
    }

    /// Puts words into the frame, `offset` bytes up, for a call to point to.
    fn payload<const N: usize>(&self, offset: u32, words: [u32; N]) -> u32 {
        let payload = (self.c.gpr[1] as u32).wrapping_add(offset);
        for (at, word) in (0..).step_by(4).zip(words) {
            self.write(payload.wrapping_add(at), word);
        }
        payload
    }
    fn payload_byte(&self, offset: u32, byte: u8) -> u32 {
        let payload = self.payload(offset, []);
        self.memory.write_u8(payload, byte);
        payload
    }

    fn arguments<const N: usize>(&mut self, arguments: [u32; N]) {
        for (register, argument) in self.c.gpr[3..].iter_mut().zip(arguments) {
            *register = argument.into();
        }
    }

    /// Calls an engine function. Returns r3. It is looked up for every call: the
    /// cheats put themselves around some of them.
    fn call<const N: usize>(&mut self, (table, slot): (u32, u32), arguments: [u32; N]) -> u32 {
        let descriptor = self.read(self.read(table).wrapping_add(slot));
        self.arguments(arguments);
        self.c.lr = self.link.into();
        call_descriptor(self.c, self.memory, self.calls, descriptor);
        self.c.gpr[3] as u32
    }

    fn call_module<const N: usize>(&mut self, function: u32, arguments: [u32; N]) -> u32 {
        self.arguments(arguments);
        self.c.lr = self.link.into();
        self.calls.direct(self.c, function);
        self.c.gpr[3] as u32
    }

    /// Leaves a call to the original of a function here. Returns r3.
    fn original<const N: usize>(&mut self, (function, _): Frame, arguments: [u32; N]) -> u32 {
        self.arguments(arguments);
        self.calls.original(self.c, function);
        self.c.gpr[3] as u32
    }

    fn send(&mut self, to: u32, message: u32, payload: u32) {
        self.send_selected(to, 0, message, payload);
    }
    fn send_selected(&mut self, to: u32, selector: u32, message: u32, payload: u32) {
        self.call(engine::SEND, [to, selector, message, payload]);
    }
    fn send_sized(&mut self, to: u32, message: u32, payload: u32, bytes: u32) {
        self.call(engine::SEND_SIZED, [to, 0, message, payload, bytes, 0]);
    }
    /// (to, selector, message, payload, bytes, kind, 4, 0, `ninth`, seconds). The
    /// last three are in f1, not at all, and in the frame.
    fn send_delayed(&mut self, [to, selector, message, payload, bytes, kind]: [u32; 6], ninth: u64, seconds: f32) {
        self.memory.write_u64((self.c.gpr[1] as u32).wrapping_add(NINTH), ninth);
        self.c.fpr[1] = seconds.into();
        self.call(engine::SEND_DELAYED, [to, selector, message, payload, bytes, kind, 4]);
    }
    /// Sends as soon as everybody is done with what they are doing.
    fn send_later(&mut self, to: u32, message: u32, payload: u32, bytes: u32, kind: u32) {
        self.send_delayed([to, 0, message, payload, bytes, kind], 0, 0.0);
    }

    fn resolve(&mut self, handle: u32, selector: u32) -> u32 {
        self.call(engine::RESOLVE_ENTITY, [handle, selector])
    }
    fn copy_level_data(&mut self, to: u32, from: u32) {
        self.call(engine::COPY, [to, from, level_data::SIZE]);
    }

    // ---- what the module has for objects ----

    fn remove_object(&mut self, object: u32) {
        self.framed(frame::REMOVE_OBJECT, |m| m.send(object, sent::REMOVE_OBJECT, 0));
    }
    fn set_listener(&mut self, object: u32, listener: u32, delay: f32) {
        self.framed(frame::SET_LISTENER, |m| {
            let listener = if listener == special::SELF { m.resolve(special::SELF, 0) } else { listener };
            let payload = m.payload(SCRATCH, [listener, 0, delay.to_bits()]);
            m.send(object, sent::SET_LISTENER, payload);
        });
    }
    fn remove_listener(&mut self, object: u32, listener: u32) {
        self.framed(frame::REMOVE_LISTENER, |m| {
            let payload = m.payload(SCRATCH, [listener, 0]);
            m.send(object, sent::REMOVE_LISTENER, payload);
        });
    }

    // ---- packages ----

    /// Asks for a package, in the name of whoever this manager is.
    fn request(&mut self, function: u32, package: u32, priority: u32) {
        let requester = self.resolve(special::SELF, 0);
        self.request_for(requester, function, package, priority);
    }
    fn request_for(&mut self, requester: u32, function: u32, package: u32, priority: u32) {
        let request = self.payload(ABOVE_NINTH, [requester, 0, 0, 0, 0, NO_HANDLE, NO_HANDLE, priority]);
        self.call_module(function, [package, request]);
    }

    fn current(&self, this: u32) -> u32 {
        self.read(this.wrapping_add(manager::CURRENT))
    }
    /// Who is to hear about the current zone, now.
    fn zone_handle(&self, this: u32) -> u32 {
        self.read(zone_at(this, self.current(this)).wrapping_add(zone::HANDLE))
    }
    /// Adds to one of the manager's counters.
    fn count(&self, this: u32, counter: u32, by: u32) -> u32 {
        let counter = this.wrapping_add(counter);
        let count = self.read(counter).wrapping_add(by);
        self.write(counter, count);
        count
    }
    fn change_flags(&self, slot: u32, set: u8) {
        change_bits(self.memory, slot + slot::FLAGS, 0, set);
    }

    /// Finds slots for a zone's packages, and how far each of them is.
    fn prepare(&mut self, this: u32, zone: u32) {
        let zone = zone_at(this, zone);
        let mut i = 0;
        while i < self.read(zone.wrapping_add(zone::ACTION_COUNT)) {
            let action = action_at(zone, i);
            let package = self.read(action);
            let slot = match self.read_u8(action.wrapping_add(action::SLOT)) {
                NO_SLOT => assign_slot(self.memory, action, package),
                slot => slot,
            };
            let state = match package_status(self.memory, package) {
                Some(package::OPEN) => state::OPEN,
                Some(package::CACHED) => state::CACHED,
                _ if self.call(engine::QUERY_PACKAGE, [package, 0, 0]) as u8 != 0 => state::PREFETCHING,
                _ => state::WANTED,
            };
            self.write(slot_at(slot), state);
            i += 1;
        }
    }

    /// Opens a zone's packages of a kind, if they are not open. `arrived`: only
    /// those that came while the zone waited.
    fn open(&mut self, this: u32, zone: u32, kind: u32, arrived: bool) {
        let zone = zone_at(this, zone);
        let mut i = 0;
        while i < self.read(zone.wrapping_add(zone::ACTION_COUNT)) {
            let action = action_at(zone, i);
            i += 1;
            if self.read(action.wrapping_add(action::KIND)) != kind {
                continue;
            }
            let slot = slot_at(self.read_u8(action.wrapping_add(action::SLOT)));
            let package = self.read(action);
            if arrived && self.read_u8(slot + slot::FLAGS) & ARRIVED == 0
                || package_status(self.memory, package) == Some(package::OPEN)
            {
                continue;
            }
            if kind::OPENED.contains(&kind) {
                self.count(this, manager::PENDING, 1);
            }
            self.request(function::OPEN_PACKAGE, package, PRIORITY);
            self.write(slot, state::OPEN);
        }
    }
    /// All that the current zone needs. It may be another one after each kind.
    fn open_needed(&mut self, this: u32) {
        for kind in kind::OPENED {
            self.open(this, self.current(this), kind, false);
        }
    }

    /// Loads a zone's packages of a kind, whatever they are doing.
    fn prefetch(&mut self, this: u32, zone: u32, kind: u32) {
        let priority = if matches!(kind, kind::NEXT | kind::PREFETCH) { PRIORITY_LATER } else { PRIORITY };
        let zone = zone_at(this, zone);
        let mut i = 0;
        while i < self.read(zone.wrapping_add(zone::ACTION_COUNT)) {
            let action = action_at(zone, i);
            i += 1;
            if self.read(action.wrapping_add(action::KIND)) == kind {
                let slot = slot_at(self.read_u8(action.wrapping_add(action::SLOT)));
                self.request(function::PREFETCH_PACKAGE, self.read(action), priority);
                self.write(slot, state::PREFETCHING);
            }
        }
    }
    /// What comes after the current zone.
    fn prefetch_next(&mut self, this: u32) {
        for kind in [kind::NEXT, kind::PREFETCH] {
            self.prefetch(this, self.current(this), kind);
        }
    }

    /// Releases a slot's package.
    fn release(&mut self, slot: u32, becomes: u32) {
        self.call_module(function::RELEASE_PACKAGE, [self.memory.read_u16(slot + slot::PACKAGE).into()]);
        self.write(slot, becomes);
    }
    /// Whether a slot's package was asked for.
    fn is_loaded(&self, slot: u32) -> bool {
        self.read(slot) as i32 > state::WANTED as i32
    }
    /// Releases what the current zone does not have, but keeps the slots.
    fn release_unlisted(&mut self, this: u32) {
        for slot in (0..NO_SLOT).map(slot_at) {
            if !self.is_loaded(slot) {
                continue;
            }
            let package = u32::from(self.memory.read_u16(slot + slot::PACKAGE));
            let zone = zone_at(this, self.current(this));
            let actions = self.read(zone.wrapping_add(zone::ACTION_COUNT));
            if !(0..actions).any(|i| self.read(action_at(zone, i)) == package) {
                self.release(slot, state::WANTED);
            }
        }
    }
    fn release_all(&mut self) {
        for slot in (0..NO_SLOT).map(slot_at) {
            if self.is_loaded(slot) {
                self.release(slot, state::FREE);
            }
        }
    }

    /// If nothing is being opened, everything is open.
    fn check_all_open(&mut self, this: u32) {
        if self.read(this.wrapping_add(manager::PENDING)) == 0 {
            self.send_later(self.read(global::MANAGER), message::ALL_OPEN, 0, 0, 2);
        }
    }

    // ---- zones ----

    /// 0x307341E8.
    fn enter_zone(&mut self, this: u32, zone: u32) {
        let previous = self.current(this);
        if zone == previous {
            return;
        }
        if zone > LAST_ZONE {
            self.original(frame::ENTER_ZONE, [this, zone]);
            return;
        }
        self.framed(frame::ENTER_ZONE, |m| {
            m.write(this.wrapping_add(manager::PREVIOUS), previous);
            m.write(this.wrapping_add(manager::CURRENT), zone);
            clear_slot_flags(m.memory, this);
            m.release_unlisted(this);
            m.prepare(this, m.current(this));
            if m.start_loads(this) as u8 != 0 {
                m.prefetch_next(this);
            }
            // Even if nothing is there yet.
            m.send(m.zone_handle(this), sent::SECTION_CHANGE, this.wrapping_add(manager::CURRENT));
        });
    }

    /// 0x3073384C: gets the current zone what it needs. Returns 0 if it has to
    /// wait, otherwise 1.
    fn start_loads(&mut self, this: u32) -> u32 {
        if self.current(this) > LAST_ZONE {
            return self.original(frame::START_LOADS, [this]);
        }
        self.framed(frame::START_LOADS, |m| {
            let first = |m: &Self| m.read(this.wrapping_add(manager::PREVIOUS)) == NO_ZONE;
            m.write(this.wrapping_add(manager::SOON), 0);
            let mut needs = false;
            let mut i = 0;
            loop {
                let zone = zone_at(this, m.current(this));
                if i >= m.read(zone.wrapping_add(zone::ACTION_COUNT)) {
                    break;
                }
                let action = action_at(zone, i);
                i += 1;
                let kind = m.read(action.wrapping_add(action::KIND));
                if !kind::OPENED.contains(&kind) && kind != kind::CACHED {
                    continue;
                }
                needs = true;
                if kind == kind::SOON && first(m) {
                    m.count(this, manager::SOON, 1);
                }
                let slot = slot_at(m.read_u8(action.wrapping_add(action::SLOT)));
                let state = m.read(slot);
                if state == state::WANTED {
                    m.request(function::PREFETCH_PACKAGE, m.read(action), PRIORITY);
                    m.write(slot, state::PREFETCHING);
                }
                if let state::WANTED | state::PREFETCHING = state {
                    m.change_flags(slot, COUNTED);
                    m.count(this, manager::WAITING, 1);
                }
            }
            if !needs {
                return 1;
            }
            let waiting = m.read(this.wrapping_add(manager::WAITING));
            if waiting != 0 {
                // Quietly, if all of it was announced before the first zone.
                if m.read(this.wrapping_add(manager::SOON)) < waiting || !first(m) {
                    let on = m.payload_byte(ABOVE_NINTH, 1);
                    m.send(m.read(global::LOADING_SCREEN), sent::ACTIVATE, on);
                }
                return 0;
            }
            m.open_needed(this);
            m.check_all_open(this);
            1
        })
    }

    /// 0x307347EC: a package is in memory.
    fn on_package_loaded(&mut self, this: u32, package: u32) {
        /// Behind the request.
        const PACKAGE: u32 = ABOVE_NINTH + 0x20;
        if self.current(this) > LAST_ZONE {
            self.original(frame::ON_PACKAGE_LOADED, [this, package]);
            return;
        }
        self.framed(frame::ON_PACKAGE_LOADED, |m| {
            // Messages have this very word, so whoever gets one can change it.
            let loaded = m.payload(PACKAGE, [package]);
            let has_it = |&index: &u8| u32::from(m.memory.read_u16(slot_at(index) + slot::PACKAGE)) == package;
            let slot = slot_at((0..NO_SLOT).find(has_it).unwrap_or(NO_SLOT));
            m.write(slot, state::CACHED);

            let mut i = 0;
            loop {
                let zone = zone_at(this, m.current(this));
                if i >= m.read(zone.wrapping_add(zone::ACTION_COUNT)) {
                    break;
                }
                let action = action_at(zone, i);
                i += 1;
                let package = m.read(action);
                if package != m.read(loaded) {
                    continue;
                }
                match m.read(action.wrapping_add(action::KIND)) {
                    kind::PREFETCH => m.send(m.read(zone.wrapping_add(zone::HANDLE)), sent::PREFETCHED, loaded),
                    kind::NEXT if m.read(this.wrapping_add(manager::WAITING)) == 0 => {
                        // Nobody is told when it is open, so it is not pending.
                        m.request_for(NO_HANDLE, function::OPEN_PACKAGE, package, PRIORITY);
                        m.write(slot, state::OPEN);
                        m.send_later(m.read(global::MANAGER), message::NEXT_OPEN, loaded, 4, 2);
                    }
                    kind::NEXT => m.change_flags(slot, ARRIVED),
                    _ => {}
                }
            }

            let waited = m.read(this.wrapping_add(manager::WAITING)) != 0 && m.read_u8(slot + slot::FLAGS) & COUNTED != 0;
            if waited && m.count(this, manager::WAITING, u32::MAX) == 0 {
                m.open_needed(this);
                m.open(this, m.current(this), kind::NEXT, true);
                // Even what was just opened: that is what the original does.
                m.prefetch_next(this);
                m.check_all_open(this);
            }
            if is_ready(m.memory, this, m.current(this)) {
                m.send_later(m.zone_handle(this), sent::SECTION_FINISH, this.wrapping_add(manager::CURRENT), 4, 3);
            }
        });
    }

    /// Adds a zone. `record` is a copy that nobody else knows.
    fn add_zone(&mut self, this: u32, record: u32) {
        let count = this.wrapping_add(manager::COUNT);
        let zone = zone_at(this, self.read(count));
        for at in (0..zone::SIZE).step_by(4) {
            self.write(zone.wrapping_add(at), self.read(record.wrapping_add(at)));
        }
        let areas = self.read(record.wrapping_add(zone::AREA_COUNT));
        let parent = self.read(record.wrapping_add(zone::SPAWN_PARENT));
        for i in 0..areas {
            let area = self.read(record.wrapping_add(zone::AREAS).wrapping_add(i.wrapping_mul(4)));
            // The count can be another one by the time the area is there.
            let handle = area_handle_at(this, self.read(count), i);
            let spawned = self.call_module(function::SPAWN, [area, parent, 0, 1]);
            self.write(handle, spawned);
            let spawned = self.read(area_handle_at(this, self.read(count), i));
            let listener = self.resolve(special::SELF, 0);
            self.set_listener(spawned, listener, 0.001);
        }
        self.prepare(this, self.read(count));
        self.count(this, manager::COUNT, 1);
    }

    fn remove_areas(&mut self, this: u32, zone: u32) {
        for area in 0..AREAS {
            self.remove_object(self.read(area_handle_at(this, zone, area)));
        }
    }

    /// Everything is open: tells the zone, and then what its entity is. That is
    /// another zone's if the first message made it so.
    fn send_ready(&mut self, this: u32) {
        self.send(self.zone_handle(this), sent::SECTION_READY, this.wrapping_add(manager::CURRENT));
        let entity = ZONE_ENTITIES.wrapping_add(self.current(this).wrapping_mul(4));
        self.send(self.zone_handle(this), sent::ZONE_ENTITY, entity);
    }

    /// The hero is in an area. More than one zone can have it: each is entered.
    fn on_zone_entered(&mut self, this: u32, area: u32) {
        let mut index = 0;
        while index < self.read(this.wrapping_add(manager::COUNT)) {
            let zone = zone_at(this, index);
            let areas = self.read(zone.wrapping_add(zone::AREA_COUNT));
            if (0..areas).any(|i| self.read(zone.wrapping_add(zone::AREAS).wrapping_add(i.wrapping_mul(4))) == area) {
                self.enter_zone(this, index);
            }
            index += 1;
        }
    }

    /// Whether a message is about a zone that there cannot be. [`Self::enter_zone`]
    /// has its own check.
    fn is_out_of_range(&self, this: u32, id: u32, payload: u32) -> bool {
        match id {
            message::ADD_ZONE => self.read(this.wrapping_add(manager::COUNT)) > LAST_ZONE,
            message::ANNOUNCE_ZONE | message::REMOVE_AREAS | message::IS_READY => self.read(payload) > LAST_ZONE,
            _ => false,
        }
    }

    /// 0x307355D4. Returns the base class's answer, but for the two questions.
    fn on_message(&mut self, this: u32, id: u32, payload: u32) -> u32 {
        if self.is_out_of_range(this, id, payload) {
            return self.original(frame::ON_MESSAGE, [this, id, payload]);
        }
        self.framed(frame::ON_MESSAGE, |m| {
            match id {
                message::GET_CURRENT => return m.current(this),
                message::IS_READY => return is_ready(m.memory, this, m.read(payload)).into(),
                message::ADD_ZONE => {
                    /// Behind the requests.
                    const RECORD: u32 = ABOVE_NINTH + 0x20;
                    let record = m.payload(RECORD, []);
                    for at in (0..zone::SIZE).step_by(4) {
                        m.write(record.wrapping_add(at), m.read(payload.wrapping_add(at)));
                    }
                    m.add_zone(this, record);
                }
                message::RESET => {
                    (0..ZONE_COUNT).for_each(|zone| m.remove_areas(this, zone));
                    m.release_all();
                    reset(m.memory, this);
                }
                message::ENTER_ZONE => m.enter_zone(this, m.read(payload)),
                message::ALL_OPEN => m.send_ready(this),
                message::NEXT_OPEN => {
                    let package = m.payload(ABOVE_NINTH, [m.read(payload)]);
                    m.send(m.zone_handle(this), sent::NEXT_OPENED, package);
                }
                message::ANNOUNCE_ZONE => announce(m.memory, this, m.read(payload)),
                message::CLEAR_CURRENT => clear_current(m.memory, this),
                message::REMOVE_AREAS => m.remove_areas(this, m.read(payload)),
                message::PACKAGE_OPENED => {
                    // One too many makes it -1.
                    m.count(this, manager::PENDING, u32::MAX);
                    m.check_all_open(this);
                }
                message::ZONE_ENTERED => m.on_zone_entered(this, m.read(payload)),
                message::PACKAGE_LOADED => m.on_package_loaded(this, m.read(payload)),
                _ => {}
            }
            m.call_module(function::BASE_ON_MESSAGE, [this, id, payload])
        })
    }

    // ---- checkpoints ----

    /// 0x30830D4C: where the level starts next, and what the save file says.
    fn set_start(&mut self, zone: u32, checkpoint: u32) {
        self.framed(frame::SET_START, |m| {
            let saved = m.read(global::SAVED_LEVEL);
            if m.read(global::LEVEL) != saved {
                m.call_module(function::RESET_LEVEL, [saved]);
                m.call_module(function::COMMIT_RECORDS, []);
            }
            m.write(global::SAVED_LEVEL, m.read(global::LEVEL));
            m.write(global::SAVED_DIFFICULTY, m.read(global::DIFFICULTY));
            m.write(global::SAVED_CHECKPOINT, checkpoint);
            m.write(global::REQUESTED_ZONE, zone);
        });
    }

    /// Takes away the area that leads to a checkpoint.
    fn drop_trigger(&mut self, row: u32) {
        let trigger = row.wrapping_add(checkpoint::TRIGGER);
        self.remove_listener(self.read(trigger), special::SELF);
        self.remove_object(self.read(trigger));
        self.write(trigger, NO_HANDLE);
        change_bits(self.memory, row.wrapping_add(checkpoint::FLAGS), flag::TRIGGER_SPAWNED, 0);
    }

    /// 0x308BC77C: the hero reached a checkpoint. Rows are not checked: a number
    /// past the table is whatever is in memory there, as in the original.
    fn set_checkpoint(&mut self, id: u32, table: u32) {
        /// Where the frame has the number, the entity's transform, and the rest.
        const ID: u32 = SCRATCH;
        const TRANSFORM: u32 = 0x80;
        const ANSWER: u32 = 0xB0;
        self.framed(frame::SET_CHECKPOINT, |m| {
            let row = checkpoint_at(table, id);
            let flags = row.wrapping_add(checkpoint::FLAGS);
            if m.read_u8(flags) & flag::REACHED != 0 {
                return;
            }
            // Before the next test: one that was passed by never counts again.
            change_bits(m.memory, flags, 0, flag::REACHED);
            let old = active_checkpoint(m.memory);
            if old != NO_CHECKPOINT && id < old {
                return;
            }
            if m.read_u8(flags) & flag::TRIGGER_SPAWNED != 0 {
                m.drop_trigger(row);
            }

            let vectors = m.payload(TRANSFORM, [0; 12]);
            let [x, y, z, position] = [0, 0xC, 0x18, 0x24].map(|at| vectors.wrapping_add(at));
            m.call(engine::GET_TRANSFORM, [m.read(row.wrapping_add(checkpoint::ENTITY)), 0, x, y, z, position]);
            copy_words(m.memory, global::RESPAWN_TRANSFORM, vectors, 0x20);
            copy_single_late(m.memory, global::RESPAWN_TRANSFORM + 0x20, vectors.wrapping_add(0x20));
            for at in [0, 4] {
                copy_single_late(m.memory, global::RESPAWN_POSITION + at, position.wrapping_add(at));
            }
            copy_words(m.memory, global::RESPAWN_POSITION + 8, position.wrapping_add(8), 4);
            m.set_start(m.read(row.wrapping_add(checkpoint::ZONE)), id);

            let flags = m.read_u8(flags);
            let transient = flags & flag::TRANSIENT != 0;
            let new = old != NO_CHECKPOINT && old != id;
            let reached = m.payload(ID, [id]);
            m.send_sized(m.read(global::CONTROL), sent::CHECKPOINT_SET, reached, 4);
            if new {
                m.store_health(flags & flag::FULL_HEALTH != 0, ANSWER);
                if transient {
                    m.call_module(function::STORE_PROGRESS, []);
                    store_checkpoint(m.memory);
                    m.copy_level_data(level_data::CHECKPOINT, level_data::LIVE);
                } else {
                    m.show_checkpoint(ANSWER);
                    m.call_module(function::COMMIT_RECORDS, []);
                    m.store_level(ANSWER, true);
                }
            } else if m.read_u8(global::RECORDED) == 0 {
                // The first of a new game, or of one that goes on at a transient one.
                m.call_module(function::RESET_LEVEL, [m.read(global::LEVEL)]);
                m.call_module(function::COMMIT_RECORDS, []);
                clear(m.memory, 0);
                m.store_level(ANSWER, !transient);
            } else {
                m.load_checkpoint();
            }

            // Whoever heard of it may have made it another one.
            let id = m.read(reached);
            m.write(global::ACTIVE, id);
            if !transient {
                m.write(global::RESTART, id);
                m.write(global::RESTART_ZONE, m.read(checkpoint_at(table, id).wrapping_add(checkpoint::ZONE)));
            }
        });
    }

    /// The health to start with: all of it, or what the hero has now.
    fn store_health(&mut self, full: bool, scratch: u32) {
        let manager = self.read(global::HEALTH_MANAGER);
        if full {
            self.write(global::SAVED_HEALTH, NO_HANDLE);
        } else if manager != NO_HANDLE {
            let answer = self.payload(scratch, [NO_HANDLE]);
            self.send(manager, sent::GET_HEALTH, answer);
            self.write(global::SAVED_HEALTH, self.read(answer));
        }
    }

    fn show_checkpoint(&mut self, scratch: u32) {
        if self.read_u8(global::HUD_FLAG) != 0 {
            let widget = checkpoint_widget(self.memory);
            let on = self.payload_byte(scratch, 1);
            self.send_sized(self.read(widget), sent::SHOW_WIDGET, on, 1);
            self.memory.write_u8(widget.wrapping_add(WIDGET_SHOWN), self.read_u8(on));
        }
    }

    /// Makes how things are now the checkpoint, and the start of the level.
    /// `record`: that counts as a real checkpoint, and goes into the save file.
    fn store_level(&mut self, scratch: u32, record: bool) {
        store_both(self.memory);
        self.copy_level_data(level_data::CHECKPOINT, level_data::LIVE);
        self.copy_level_data(level_data::START, level_data::CHECKPOINT);
        if record {
            self.memory.write_u8(global::RECORDED, 1);
            if self.read_u8(global::AUTOSAVE) != 0 {
                let to = self.read(global::SAVE_MANAGER);
                let payload = self.payload(scratch, [to, 0, 3]);
                self.send(to, sent::AUTOSAVE, payload);
            }
        }
    }

    /// Goes back to how things were at the checkpoint.
    fn load_checkpoint(&mut self) {
        self.call_module(function::LOAD_PROGRESS, [1]);
        restore_checkpoint(self.memory);
        self.copy_level_data(level_data::LIVE, level_data::CHECKPOINT);
    }

    /// 0x308BCE08: the hero is in an area. Returns whether it led to a checkpoint.
    fn checkpoint_for_area(&mut self, area: u32, table: u32, count: u32) -> bool {
        self.framed(frame::CHECKPOINT_FOR_AREA, |m| {
            let leads_to = |&id: &u32| {
                let row = checkpoint_at(table, id);
                m.read_u8(row.wrapping_add(checkpoint::FLAGS)) & flag::TRIGGER_SPAWNED != 0
                    && m.read(row.wrapping_add(checkpoint::AREA)) == area
            };
            let id = (0..count).find(leads_to);
            if let Some(id) = id {
                m.set_checkpoint(id, table);
            }
            id.is_some()
        })
    }

    /// 0x308BBFE4: spawns the areas that lead to a zone's checkpoints, and takes
    /// away those of all others.
    fn update_triggers(&mut self, zone: u32, table: u32, count: u32) {
        self.framed(frame::UPDATE_TRIGGERS, |m| {
            for row in (0..count).map(|id| checkpoint_at(table, id)) {
                let of = m.read(row.wrapping_add(checkpoint::ZONE));
                let flags = m.read_u8(row.wrapping_add(checkpoint::FLAGS));
                let spawned = flags & flag::TRIGGER_SPAWNED != 0;
                if of == NEVER_A_TRIGGER || flags & flag::REACHED != 0 {
                    continue;
                }
                if of != zone {
                    if spawned {
                        m.drop_trigger(row);
                    }
                    continue;
                }
                let area = m.read(row.wrapping_add(checkpoint::AREA));
                if spawned || area == NO_HANDLE {
                    continue;
                }
                change_bits(m.memory, row.wrapping_add(checkpoint::FLAGS), 0, flag::TRIGGER_SPAWNED);
                let hero = m.hero();
                let trigger = m.call_module(function::SPAWN, [area, hero, 0, 1]);
                m.write(row.wrapping_add(checkpoint::TRIGGER), trigger);
                m.set_listener(trigger, special::SELF, 0.0);
            }
        });
    }

    /// The hero's handle, forgotten first if it is no longer the hero's.
    fn hero(&mut self) -> u32 {
        let hero = self.read(global::HERO);
        if hero != NO_HANDLE {
            let resolved = self.resolve(hero, 0);
            if self.read(global::HERO) != resolved {
                self.write(global::HERO, NO_HANDLE);
            }
        }
        self.read(global::HERO)
    }

    /// 0x308BC1CC: takes all of them away.
    fn remove_triggers(&mut self, table: u32, count: u32) {
        self.framed(frame::REMOVE_TRIGGERS, |m| {
            for row in (0..count).map(|id| checkpoint_at(table, id)) {
                if m.read_u8(row.wrapping_add(checkpoint::FLAGS)) & flag::TRIGGER_SPAWNED != 0 {
                    m.drop_trigger(row);
                }
            }
        });
    }

    /// 0x308BC29C: what comes and goes with the checkpoints.
    fn update_range_objects(&mut self, rows: u32, count: u32) {
        let checkpoint = active_checkpoint(self.memory);
        if checkpoint == NO_CHECKPOINT {
            return;
        }
        self.framed(frame::UPDATE_RANGE_OBJECTS, |m| {
            for row in (0..count).map(|i| rows.wrapping_add(i.wrapping_mul(range::SIZE))) {
                let field = |offset: u32| row.wrapping_add(offset);
                let state = if m.read(field(range::END)) <= checkpoint {
                    3
                } else if m.read(field(range::FIRST)) > checkpoint {
                    1
                } else {
                    2
                };
                if m.read(field(range::STATE)) == state {
                    continue;
                }
                m.write(field(range::STATE), state);
                let selector = field(range::SELECTOR);
                match m.read(field(range::ACTIONS + 4 * (state - 1))) {
                    1 => {
                        m.call(engine::ENABLE, [m.read(field(range::ENTITY)), selector, 1]);
                        for message in sent::ENTER_RANGE {
                            m.send_selected(m.read(field(range::ENTITY)), selector, message, 0);
                        }
                    }
                    action @ (2 | 3) => {
                        m.send_selected(m.read(field(range::ENTITY)), selector, sent::LEAVE_RANGE, 0);
                        m.call(engine::ENABLE, [m.read(field(range::ENTITY)), selector, 0]);
                        if action == 3 {
                            m.call(engine::REMOVE, [m.read(field(range::ENTITY)), selector]);
                        }
                    }
                    _ => {}
                }
            }
        });
    }

    // ---- starting again ----

    /// 0x308BC594: back to the start of the level, which is its last checkpoint
    /// that is not transient. The caller loads the zone.
    fn restart_level(&mut self) {
        self.framed(frame::RESTART_LEVEL, |m| {
            let (zone, checkpoint) = (m.read(global::RESTART_ZONE), m.read(global::RESTART));
            m.write(global::ACTIVE, NO_CHECKPOINT);
            m.set_start(zone, checkpoint);
            m.call_module(function::SYNC_RECORDS, []);
            m.call_module(function::REVERT_RECORDS, []);
            restore_level_start(m.memory);
            m.copy_level_data(level_data::CHECKPOINT, level_data::START);
            m.copy_level_data(level_data::LIVE, level_data::CHECKPOINT);
        });
    }

    /// 0x308BC6A4: no checkpoints, for a new level.
    fn reset_checkpoints(&mut self) {
        self.framed(frame::RESET_CHECKPOINTS, |m| {
            m.memory.write_u8(global::RECORDED, 0);
            m.memory.write_u8(global::DATA_PRESENT, 0);
            m.set_start(0, NO_CHECKPOINT);
            m.memory.write_u8(global::HUD_FLAG, 0);
            m.write(global::ACTIVE, NO_CHECKPOINT);
            m.write(global::RESTART, NO_CHECKPOINT);
            m.write(global::CONTROL, NO_HANDLE);
            m.write(global::RESTART_ZONE, 0);
            m.memory.write_u8(checkpoint_widget(m.memory).wrapping_add(WIDGET_SHOWN), 0);
            m.find_hud_object(0x160F_93BF);
        });
    }
    fn find_hud_object(&mut self, name: u32) {
        let object = self.call(engine::FIND_RESOURCE, [0x101, name]);
        self.write(global::HUD_OBJECT, object);
    }

    /// 0x3083428C: the hero died, or a level starts again. `who` is what the fade
    /// gets to know, and `fresh` means that there is nothing to go back to.
    fn reload_checkpoint(&mut self, who: u32, fresh: u8) {
        const QUERY: u32 = ABOVE_NINTH + 4;
        self.framed(frame::RELOAD_CHECKPOINT, |m| {
            m.call(engine::SYSTEM, [4]);
            for sound in global::SOUNDS {
                if m.read(sound) != NO_HANDLE {
                    m.call_module(function::STOP_SOUND, [m.read(sound)]);
                    m.write(sound, NO_HANDLE);
                }
            }
            if m.read(global::RESTART_SOUND) == NO_HANDLE {
                let sound = m.call_module(function::START_SOUND, [12]);
                m.write(global::RESTART_SOUND, sound);
            }
            if fresh == 0 {
                m.call_module(function::FADE, [0]);
            }

            // In another zone than the checkpoint's: that one first. Nothing else
            // happens here then, and its control does the rest.
            let zone = m.read(global::REQUESTED_ZONE);
            if zone != NO_HANDLE && zone != m.read(global::SECTION) {
                if zone <= LAST_ZONE {
                    m.go_to_zone(zone);
                }
                return;
            }

            m.write(global::PHASE, 1);
            if fresh == 0 {
                m.load_checkpoint();
            }
            let everybody = m.payload(QUERY, query(0x4000));
            let fresh = m.payload_byte(ABOVE_NINTH, fresh);
            m.send_delayed([special::ALL, everybody, sent::PRE_RESPAWN, fresh, 1, 2], 4, 0.1);
            let bytes = if who == 0 { 0 } else { 4 };
            m.send_delayed([m.read(global::FADE), 0, sent::RESPAWN, who, bytes, 4], 4, 0.15);
            m.write(everybody.wrapping_add(QUERY_MASK), 0x8000);
            m.send_delayed([special::ALL, everybody, sent::POST_RESPAWN, 0, 0, 6], 4, 0.2);
        });
    }

    /// Loads a zone quietly, as the first: nothing it needs shows the loading
    /// screen. The manager may be another one after each message.
    fn go_to_zone(&mut self, zone: u32) {
        self.send(self.read(global::MANAGER), message::CLEAR_CURRENT, 0);
        for message in [message::ANNOUNCE_ZONE, message::ENTER_ZONE] {
            let payload = self.payload(ABOVE_NINTH, [zone]);
            self.send(self.read(global::MANAGER), message, payload);
        }
    }

    // ---- telling others ----

    /// 0x308BBCF0.
    fn send_checkpoint_reached(&mut self, id: u32) {
        self.framed(frame::SEND_CHECKPOINT_REACHED, |m| {
            let control = m.read(global::CONTROL);
            if control != NO_HANDLE {
                let payload = m.payload(SCRATCH, [id]);
                m.send(control, sent::CHECKPOINT_REACHED, payload);
            }
        });
    }

    /// 0x308BBD64.
    fn broadcast_checkpoint(&mut self, id: u32) {
        self.framed(frame::BROADCAST_CHECKPOINT, |m| {
            let listeners = m.payload(SCRATCH, query(0x8_0000));
            let payload = m.payload(SCRATCH + 0x38, [id]);
            let mut listener = m.resolve(special::FIRST, listeners);
            while listener != NO_HANDLE {
                m.send_selected(special::FOUND, listeners, sent::CHECKPOINT_REACHED, payload);
                listener = m.resolve(special::NEXT, listeners);
            }
        });
    }
}

// ---- the functions -----------------------------------------------------------

fn streaming<'a, M: GuestMemory, G: GuestCalls>(c: &'a mut PpuContext, memory: &'a M, calls: &'a G) -> Streaming<'a, M, G> {
    Streaming { c, memory, calls, link: 0 }
}
/// The first arguments, of which the low 32 bits count.
fn arguments(c: &PpuContext) -> [u32; 3] {
    [3, 4, 5].map(|register| c.gpr[register] as u32)
}

/// 0x307355D4: r3 = the manager, r4 = a message, r5 = its payload. r3 = the answer.
pub fn on_message(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [this, id, payload] = arguments(c);
    let answer = streaming(c, memory, calls).on_message(this, id, payload);
    c.gpr[3] = answer.into();
}

/// 0x307341E8: r3 = the manager, r4 = the zone to enter.
pub fn enter_zone(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [this, zone, _] = arguments(c);
    streaming(c, memory, calls).enter_zone(this, zone);
}

/// 0x3073384C: r3 = the manager. r3 = 0 if the current zone has to wait, or 1.
pub fn start_loads(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [this, ..] = arguments(c);
    let done = streaming(c, memory, calls).start_loads(this);
    c.gpr[3] = done.into();
}

/// 0x307347EC: r3 = the manager, r4 = a package that is in memory.
pub fn on_package_loaded(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [this, package, _] = arguments(c);
    streaming(c, memory, calls).on_package_loaded(this, package);
}

/// 0x308BC77C: r3 = the checkpoint the hero reached, r4 = the level's table.
pub fn set_checkpoint(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [id, table, _] = arguments(c);
    streaming(c, memory, calls).set_checkpoint(id, table);
}

/// 0x308BCE08: r3 = the area the hero is in, r4 = the level's table, r5 = its
/// length. r3 = whether that led to a checkpoint.
pub fn checkpoint_for_area(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [area, table, count] = arguments(c);
    let found = streaming(c, memory, calls).checkpoint_for_area(area, table, count);
    c.gpr[3] = found.into();
}

/// 0x308BBFE4: r3 = a zone, r4 = the level's table, r5 = its length.
pub fn update_triggers(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [zone, table, count] = arguments(c);
    streaming(c, memory, calls).update_triggers(zone, table, count);
}

/// 0x308BC1CC: r3 = the level's table, r4 = its length.
pub fn remove_triggers(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [table, count, _] = arguments(c);
    streaming(c, memory, calls).remove_triggers(table, count);
}

/// 0x308BC29C: r3 = rows of [`range`], r4 = how many.
pub fn update_range_objects(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [rows, count, _] = arguments(c);
    streaming(c, memory, calls).update_range_objects(rows, count);
}

/// 0x30830D4C: r3 = the zone the level starts in next, r4 = the checkpoint.
pub fn set_start(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [zone, checkpoint, _] = arguments(c);
    streaming(c, memory, calls).set_start(zone, checkpoint);
}

/// 0x308BC594: back to the start of the level.
pub fn restart_level(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    streaming(c, memory, calls).restart_level();
}

/// 0x308BC6A4: no checkpoints.
pub fn reset_checkpoints(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    streaming(c, memory, calls).reset_checkpoints();
}

/// 0x3083428C: r3 = a word for the fade, or 0, r4 = whether there is nothing to go
/// back to: its lowest byte.
pub fn reload_checkpoint(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [who, fresh, _] = arguments(c);
    streaming(c, memory, calls).reload_checkpoint(who, fresh as u8);
}

/// 0x308BBCF0: tells the level's control that the hero reached checkpoint r3.
pub fn send_checkpoint_reached(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [id, ..] = arguments(c);
    streaming(c, memory, calls).send_checkpoint_reached(id);
}

/// 0x308BBD64: tells everybody who listens.
pub fn broadcast_checkpoint(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [id, ..] = arguments(c);
    streaming(c, memory, calls).broadcast_checkpoint(id);
}

/// Functions that nothing calls. The compiler put copies of them where they are
/// used, so they are the way to test the parts above one by one. The port does
/// not replace them.
pub mod unused {
    use super::*;

    /// 0x30732114: r3 = the manager.
    pub fn reset(c: &mut PpuContext, memory: &impl GuestMemory) {
        super::reset(memory, c.gpr[3] as u32);
    }
    /// 0x3073250C.
    pub fn clear_slot_flags(c: &mut PpuContext, memory: &impl GuestMemory) {
        super::clear_slot_flags(memory, c.gpr[3] as u32);
    }
    /// 0x307327B8.
    pub fn clear_current(c: &mut PpuContext, memory: &impl GuestMemory) {
        super::clear_current(memory, c.gpr[3] as u32);
    }
    /// 0x3073263C: r4 = a zone. r3 = whether it is ready.
    pub fn is_zone_ready(c: &mut PpuContext, memory: &impl GuestMemory) {
        let [this, zone, _] = arguments(c);
        c.gpr[3] = is_ready(memory, this, zone).into();
    }
    /// 0x30732740: r4 = a zone.
    pub fn promote_actions(c: &mut PpuContext, memory: &impl GuestMemory) {
        let [this, zone, _] = arguments(c);
        announce(memory, this, zone);
    }

    /// 0x30732294: r4 = a zone.
    pub fn prepare_zone(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        let [this, zone, _] = arguments(c);
        streaming(c, memory, calls).framed((0x3073_2294, 0xB0), |m| m.prepare(this, zone));
    }
    /// 0x3073254C.
    pub fn send_zone_ready(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        let [this, ..] = arguments(c);
        streaming(c, memory, calls).framed((0x3073_254C, 0xA0), |m| m.send_ready(this));
    }
    /// 0x307327C8.
    pub fn remove_all_areas(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        let [this, ..] = arguments(c);
        streaming(c, memory, calls).framed((0x3073_27C8, 0x90), |m| (0..ZONE_COUNT).for_each(|zone| m.remove_areas(this, zone)));
    }
    /// 0x30732848: r4 = a zone, r5 = a kind, r6 = only what arrived: a byte.
    pub fn open_actions(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        let ([this, zone, kind], arrived) = (arguments(c), c.gpr[6] as u8 != 0);
        streaming(c, memory, calls).framed((0x3073_2848, 0x100), |m| m.open(this, zone, kind, arrived));
    }
    /// 0x30732AB4: r4 = a zone, r5 = a kind.
    pub fn prefetch_actions(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        let [this, zone, kind] = arguments(c);
        streaming(c, memory, calls).framed((0x3073_2AB4, 0x110), |m| m.prefetch(this, zone, kind));
    }
    /// 0x30732C94.
    pub fn release_unlisted(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        let [this, ..] = arguments(c);
        streaming(c, memory, calls).framed((0x3073_2C94, 0xB0), |m| m.release_unlisted(this));
    }
    /// 0x30732D98.
    pub fn release_all(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        streaming(c, memory, calls).framed((0x3073_2D98, 0xA0), |m| m.release_all());
    }
    /// 0x308BBF88: r3 = the hash of a name.
    pub fn find_hud_object(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        let [name, ..] = arguments(c);
        streaming(c, memory, calls).framed((0x308B_BF88, 0x80), |m| m.find_hud_object(name));
    }
}
