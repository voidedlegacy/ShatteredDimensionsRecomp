//! GameLogic's input managers: which buttons and sticks do what, and how much
//! they do it on this frame.
//!
//! For each player there is an entry for each thing one can do, an ID. An entry
//! has groups of bindings, and a binding is a value of the pad with a dead zone,
//! a scale and so on. All bindings of all players are in one table, in the order
//! they were added in. Everything is in guest memory: the port's keyboard reads it
//! too, and adds its own to what the tick has found.
//!
//! The tick asks a method for the value of each binding, and that and the engine
//! can change anything. So all state is read again after every call.
//!
//! No ID and no group number is checked against a limit, as in the originals.
//! Scratch registers and the stack are not reproduced: no caller reads them.
//!
//! The rules: `docs/wave2_camera_input.md`.

use crate::caller::{Caller, Engine, Frame};
use crate::float;
use crate::gamelogic::{copy_single, read_single, write_single};
use crate::guest::{GuestCalls, GuestMemory, PpuContext};

/// The state all input managers share. There is one.
mod state {
    pub const STATE: u32 = 0x30A9_AA38;
    /// How many IDs there are.
    pub const ENTRY_COUNT: u32 = STATE;
    pub const PLAYER_COUNT: u32 = STATE + 0x4;
    /// Points at the players.
    pub const PLAYERS: u32 = STATE + 0x8;
    /// Where a group that is not there points to.
    pub const NO_BINDING: u32 = STATE + 0x18;
    pub const BINDING_COUNT: u32 = STATE + 0x34;
    pub const BINDINGS: u32 = STATE + 0x38;
    /// How many players the tick goes through.
    pub const ACTIVE_PLAYERS: u32 = STATE + 0x57B8;
    /// A byte: the first player's pad was taken.
    pub const FIRST_LOST: u32 = STATE + 0x57BC;
    /// How many bindings the menus have. They come first.
    pub const MENU_BINDING_COUNT: u32 = STATE + 0x57C0;
}

/// The table has room for one more, but the originals never use that.
const MOST_BINDINGS: u32 = 0x31F;

mod player {
    pub const PAD: u32 = 0x4;
    pub const FLAGS: u32 = 0x8;
    pub const ENTRIES: u32 = 0xC;
    pub const SIZE: u32 = 0x10;
    pub const NO_PAD: u32 = 0xFF;

    /// [`FLAGS`].
    pub const INVERTS: u32 = 1;
    pub const SKIPPED: u32 = 2;
}

mod entry {
    /// Groups of 8 bytes: where their first binding is, and a byte that says how
    /// many they have. There is room for four.
    pub const GROUP_SIZE: u32 = 0x8;
    pub const HELD: u32 = 0x20;
    /// How long a value that was sent is still forced, and how often.
    pub const TIME: u32 = 0x24;
    pub const MASK: u32 = 0x28;
    pub const FLAGS: u32 = 0x2C;
    pub const COUNT: u32 = 0x2E;
    pub const GROUP_COUNT: u32 = 0x2F;
    pub const SIZE: u32 = 0x30;

    /// [`FLAGS`]: the held value counts, whatever the pad does.
    pub const FORCED: u16 = 0x400;
    /// The same, once.
    pub const FORCED_ONCE: u16 = 0x800;
    /// Values are added up.
    pub const ADDS: u16 = 0x1000;
    /// Turned around if the player wants that.
    pub const INVERTIBLE: u16 = 0x2000;
    /// A forced value has a time.
    pub const TIMED: u16 = 0x4000;
    /// Keeps its value while its mask is off.
    pub const HOLDS: u16 = 0x8000;
}

mod binding {
    pub const KIND: u32 = 0x0;
    pub const INDEX: u32 = 0x4;
    pub const DEAD_ZONE: u32 = 0x8;
    pub const LOW: u32 = 0xC;
    pub const HIGH: u32 = 0x10;
    pub const SCALE: u32 = 0x14;
    pub const FLAGS: u32 = 0x18;
    pub const SIZE: u32 = 0x1C;

    /// [`FLAGS`]. The first five say when a value is taken for 0.
    pub const HAS_DEAD_ZONE: u16 = 0x20;
    pub const HAS_RANGE: u16 = 0x400;
    pub const ONLY_NEGATIVE: u16 = 0x4;
    pub const ONLY_POSITIVE: u16 = 0x8;
    /// Turns a value around: up is less on the pad, and more in the game.
    pub const NEGATE: u16 = 0x2;
    pub const HAS_SCALE: u16 = 0x100;
    /// Has no value of its own: while it is off, or on, the group has none.
    pub const UNLESS: u16 = 0x40;
    pub const WHILE: u16 = 0x80;
    pub const CLAMPED: u16 = 0x10;
    pub const ADDS: u16 = 0x200;
}

/// A binding to a value of the pad.
const PAD_VALUE: u32 = 1;
/// A binding to moving a stick for a while.
const FLICK: u32 = 2;
use binding::NEGATE;

/// Which button each value of the pad has in a text, 16 bits each.
const BUTTON_TOKENS: u32 = 0x30A0_0570;
/// The controls each player has chosen, a word each.
const LAYOUTS: u32 = 0x30AA_0204;

/// How flicks work: a pointer to a row for each ID, and then one for each player
/// to how far each of theirs is.
const FLICKS: u32 = 0x30A9_AA10;
/// A byte: what a menu answers when asked for [`message::IS_PAD_KEPT`].
const PAD_KEPT: u32 = 0x30A9_AA34;

/// A row of [`FLICKS`]. Limits of 0 are none.
mod flick {
    pub const THRESHOLD: u32 = 0x0;
    pub const MOST_MOVED: u32 = 0x4;
    pub const MOST_TIME: u32 = 0x8;
    pub const FLAGS: u32 = 0xC;
    pub const ROW_SIZE: u32 = 0x10;
    /// [`FLAGS`]: below the threshold, not above it.
    pub const BELOW: u32 = 1;
    pub const EITHER_WAY: u32 = 2;

    /// How far a player's is.
    pub const MOVED: u32 = 0x0;
    pub const TIME: u32 = 0x4;
    pub const STATE_SIZE: u32 = 0x8;
}

/// `BaseInputManagerGame`.
mod game {
    /// A byte that a message sets, and an object that is there while it is 0.
    pub const PAUSED: u32 = 0x25;
    pub const HANDLE: u32 = 0x98;
}

mod engine {
    use super::Engine;
    pub const SEND: Engine = (0x30AA_5120, 0x00);
    pub const FRAME_TIME: Engine = (0x30AA_5140, 0x1C);
    pub const ACTIVE_MASK: Engine = (0x30AA_5168, 0x28);
}
/// The clock that input uses.
const INPUT_CLOCK: u32 = 3;
/// Whoever wants to know.
const EVERYBODY: u32 = 0x8000_0001;

/// What an input manager's own methods do, by their place in the table.
mod method {
    pub const PREPARE_PLAYER: u32 = 0x18;
    pub const BINDING_VALUE: u32 = 0x1C;
    pub const PREPARE: u32 = 0x20;
    pub const BUTTON_TOKEN: u32 = 0x24;
    pub const AFTER_MAPPING: u32 = 0x34;
    pub const RELEASE_PADS: u32 = 0x38;
    pub const MAP_GAMEPLAY: u32 = 0x3C;
    pub const SET_MASKS: u32 = 0x40;
}

/// Functions of the module that stay as they are there.
mod module {
    pub const BASE_ON_MESSAGE: u32 = 0x3078_72C4;
    // These three with the object at [`super::game::HANDLE`].
    pub const DESTROY: u32 = 0x3072_D71C;
    pub const CREATE: u32 = 0x3072_D7D0;
    pub const PAUSE_CHANGED: u32 = 0x3083_4E7C;
}

mod message {
    pub const TICK: u32 = 0xE;
    pub const SET_PAUSED: u32 = 0x5C;
    pub const BUTTON_TOKEN: u32 = 0x3E8;
    pub const FORCE: u32 = 0x3E9;
    pub const MAP_GAMEPLAY: u32 = 0x3EA;
    pub const RELEASE_PADS: u32 = 0xBE0C_89D4;
    pub const IS_PAD_KEPT: u32 = 0x32E9_F74C;
}

/// The fields of the message [`message::TICK`].
mod tick {
    /// Points at the pads, each a pointer to its values.
    pub const PADS: u32 = 0x10;
    /// Points at the values of all IDs, player after player.
    pub const VALUES: u32 = 0x18;
}

/// What the game binds in every layout: an ID, a value of the pad, and flags.
const GAMEPLAY: [(u32, u32, u16); 40] = [
    (0x1D, 8, 0), (0x1E, 9, 0), (0x1F, 10, 0), (0x20, 11, 0), (0x21, 15, 0), (0x22, 3, 0), (0x2B, 0, 0), (0x30, 0, 0),
    (0x23, 2, 0), (0x25, 1, 0), (0x29, 4, 0), (0x24, 1, 0), (0x2E, 5, 0), (0x31, 8, 0), (0x2C, 3, 0), (0x2D, 5, 0),
    (0x32, 1, 0), (0x33, 4, 0), (0x34, 5, 0), (0x35, 6, 0), (0x36, 7, 0), (0x3B, 0, 0), (0x3C, 8, 0), (0x3D, 9, NEGATE),
    (0x3E, 10, 0), (0x3F, 11, NEGATE), (0x40, 19, 0), (0x27, 2, 0), (0x43, 0, 0), (0x44, 4, 0), (0x45, 15, 0), (0x46, 8, 0),
    (0x47, 9, 0), (0x48, 13, 0), (0x49, 5, 0), (0x49, 4, 0), (0x4A, 3, 0), (0x4B, 8, 0), (0x4C, 9, 0), (0x4D, 11, 0),
];

/// The masks of the menus' IDs, and of the game's.
const MENU_MASKS: [(u32, u32); 21] = [
    (0x12, 0xFFFF_FFFF), (0x00, 0xFFFF_FFFF), (0x01, 0xFFFF_FFFF), (0x03, 3), (0x05, 3), (0x0B, 3), (0x0C, 3), (0x02, 3),
    (0x06, 0x8006), (0x07, 0x8006), (0x08, 0x8006), (0x09, 0x8006), (0x0A, 0x8002), (0x0D, 0x8002), (0x0E, 0x8002), (0x0F, 0x8002),
    (0x10, 0x8006), (0x18, 2), (0x19, 2), (0x1A, 2), (0x1B, 2),
];

fn gameplay_mask(id: u32) -> Option<u32> {
    match id {
        0x1D..=0x41 | 0x43..=0x45 | 0x4E => Some(0x10),
        0x46 | 0x47 | 0x49..=0x4D => Some(2),
        0x48 => Some(7),
        _ => None,
    }
}

// ---- the tables in guest memory ----------------------------------------------

/// The address of a player.
fn player_at(memory: &impl GuestMemory, player: u32) -> u32 {
    memory.read_u32(state::PLAYERS).wrapping_add(player.wrapping_mul(player::SIZE))
}

/// The address of a player's entry.
fn entry_at(memory: &impl GuestMemory, player: u32, id: u32) -> u32 {
    let entries = memory.read_u32(player_at(memory, player).wrapping_add(player::ENTRIES));
    entries.wrapping_add(id.wrapping_mul(entry::SIZE))
}

fn has_player(memory: &impl GuestMemory, player: u32) -> bool {
    player < memory.read_u32(state::PLAYER_COUNT)
}

/// Gives an entry another group of `count` new bindings, if there is such a
/// player and room for them. `fill(memory, address)` writes the bindings, and
/// `flags` replace those of the entry.
///
/// A fifth group goes over what is behind the first four.
fn add_group<M: GuestMemory>(memory: &M, player: u32, id: u32, count: u8, flags: Option<u16>, fill: impl Fn(&M, u32)) {
    if !has_player(memory, player) {
        return;
    }
    let entry = entry_at(memory, player, id);
    let first = memory.read_u32(state::BINDING_COUNT);
    if first.wrapping_add(count.into()) > MOST_BINDINGS {
        return;
    }
    let bindings = state::BINDINGS.wrapping_add(first.wrapping_mul(binding::SIZE));
    let groups = entry.wrapping_add(entry::GROUP_COUNT);
    let group = entry.wrapping_add(entry::GROUP_SIZE * u32::from(memory.read_u8(groups)));
    memory.write_u8(group.wrapping_add(4), count);
    memory.write_u32(group, bindings);
    fill(memory, bindings);
    if let Some(flags) = flags {
        memory.write_u16(entry.wrapping_add(entry::FLAGS), flags);
    }
    memory.write_u8(groups, memory.read_u8(groups).wrapping_add(1));
    memory.write_u32(state::BINDING_COUNT, memory.read_u32(state::BINDING_COUNT).wrapping_add(count.into()));
}

/// What a new binding is given. Its range is only set where it is in a group.
#[derive(Clone, Copy, Default)]
struct Binding {
    kind: u32,
    index: u32,
    dead_zone: u32,
    scale: u32,
    flags: u16,
}

impl Binding {
    fn write(self, memory: &impl GuestMemory, address: u32) {
        let at = |offset| address.wrapping_add(offset);
        memory.write_u32(at(binding::SCALE), self.scale);
        memory.write_u32(at(binding::KIND), self.kind);
        memory.write_u32(at(binding::INDEX), self.index);
        memory.write_u32(at(binding::DEAD_ZONE), self.dead_zone);
        memory.write_u16(at(binding::FLAGS), self.flags);
    }
}

/// Gives an entry another group, with one binding. The binding's range is left
/// as it is in the table, from whatever was there before.
fn add_binding(memory: &impl GuestMemory, player: u32, id: u32, binding: Binding) {
    add_group(memory, player, id, 1, None, |memory, address| binding.write(memory, address));
}

/// Sets the mask of an entry, for all players.
fn set_entry_mask(memory: &impl GuestMemory, id: u32, mask: u32) {
    let mut player = 0;
    while has_player(memory, player) {
        memory.write_u32(entry_at(memory, player, id).wrapping_add(entry::MASK), mask);
        player += 1;
    }
}

/// Takes everything off the game's entries of a player, and the bindings of all
/// players but the menus' out of the table.
fn clear_gameplay_bindings(memory: &impl GuestMemory, player: u32) {
    if !has_player(memory, player) {
        return;
    }
    for id in 0x1D..=0x4E {
        if !has_player(memory, player) {
            continue;
        }
        let entry = entry_at(memory, player, id);
        let at = |offset| entry.wrapping_add(offset);
        let groups = memory.read_u8(at(entry::GROUP_COUNT));
        memory.write_u32(at(entry::MASK), 0);
        memory.write_u16(at(entry::FLAGS), 0);
        memory.write_u32(at(entry::HELD), 0);
        for group in 0..u32::from(groups) {
            memory.write_u8(at(group * entry::GROUP_SIZE + 4), 0);
            memory.write_u32(at(group * entry::GROUP_SIZE), 0);
        }
        memory.write_u8(at(entry::GROUP_COUNT), 0);
    }
    memory.write_u32(state::BINDING_COUNT, memory.read_u32(state::MENU_BINDING_COUNT));
}

fn set_menu_masks(memory: &impl GuestMemory) {
    for (id, mask) in MENU_MASKS {
        set_entry_mask(memory, id, mask);
    }
}

/// Binds the game's controls for a player, in one of two layouts. In any other,
/// three things have no button.
fn map_gameplay_input(memory: &impl GuestMemory, player: u32, layout: u32) {
    let pad = |index, flags| Binding { kind: PAD_VALUE, index, flags, ..Binding::default() };
    // Both at once. The range is written too: it is copied from a full binding.
    let chord = |id, indices: [u32; 2]| {
        add_group(memory, player, id, 2, Some(0), |memory, address| {
            for (address, index) in [address, address.wrapping_add(binding::SIZE)].into_iter().zip(indices) {
                memory.write_u32(address.wrapping_add(binding::LOW), 0);
                memory.write_u32(address.wrapping_add(binding::HIGH), 0);
                pad(index, 0).write(memory, address);
            }
        });
    };
    let choose = || memory.write_u32(LAYOUTS.wrapping_add(player.wrapping_mul(4)), layout);

    clear_gameplay_bindings(memory, player);
    for (id, index, flags) in GAMEPLAY {
        add_binding(memory, player, id, pad(index, flags));
    }
    match layout {
        0 => {
            choose();
            chord(0x2A, [4, 0]);
            add_binding(memory, player, 0x2F, pad(7, 0));
            add_binding(memory, player, 0x41, pad(6, 0));
        }
        1 => {
            choose();
            add_binding(memory, player, 0x2A, pad(7, 0));
            add_binding(memory, player, 0x2F, pad(6, 0));
            chord(0x41, [14, 15]);
        }
        _ => {}
    }
}

// ---- the tick ----------------------------------------------------------------

/// The originals' stack frames.
mod frame {
    use super::Frame;
    pub const TICK: Frame = (0x3075_4320, 0x140);
    pub const BASE_ON_MESSAGE: Frame = (0x3075_4CAC, 0xA0);
    pub const MENU_ON_MESSAGE: Frame = (0x3075_3154, 0x80);
    pub const GAME_ON_MESSAGE: Frame = (0x3084_4414, 0xA0);
    pub const MENU_BINDING_VALUE: Frame = (0x3075_3A00, 0x90);
    pub const GAME_BINDING_VALUE: Frame = (0x3084_4890, 0x80);
}

/// `x` without its sign, but a NaN keeps it.
fn magnitude(x: f64) -> f64 {
    if x < 0.0 { -x } else { x }
}

/// What a binding makes of its value.
enum Part {
    /// A value.
    Of(f64),
    /// Nothing: go on with the next one.
    Nothing,
    /// The whole group has no value.
    Off,
}

/// Works out what the binding at `address`, with `flags`, makes of `value`.
fn shape(memory: &impl GuestMemory, address: u32, flags: u16, mut value: f64) -> Part {
    let has = |flag| flags & flag != 0;
    let read = |offset| read_single(memory, address.wrapping_add(offset));
    if has(binding::HAS_DEAD_ZONE) && read(binding::DEAD_ZONE) > magnitude(value)
        || has(binding::HAS_RANGE) && (read(binding::LOW) > value || read(binding::HIGH) < value)
        || has(binding::ONLY_NEGATIVE) && value > 0.0
        || has(binding::ONLY_POSITIVE) && value < 0.0
    {
        value = 0.0;
    } else if has(binding::NEGATE) {
        value = -value;
    }
    if has(binding::HAS_SCALE) {
        value = float::single(float::mul(value, read(binding::SCALE)));
    }
    const PRESSED: f64 = 0.01f32 as f64;
    if has(binding::UNLESS) {
        return if magnitude(value) > PRESSED { Part::Off } else { Part::Nothing };
    }
    if has(binding::WHILE) {
        return if magnitude(value) < PRESSED { Part::Off } else { Part::Nothing };
    }
    if has(binding::CLAMPED) {
        value = value.clamp(-1.0, 1.0);
    }
    Part::Of(value)
}

/// Which value the tick is working on.
#[derive(Clone, Copy)]
struct Place {
    manager: u32,
    payload: u32,
    player: u32,
    id: u32,
    entry: u32,
}

impl<M: GuestMemory, G: GuestCalls> Caller<'_, M, G> {
    fn flags_of(&self, entry: u32) -> u16 {
        self.memory.read_u16(entry.wrapping_add(entry::FLAGS))
    }
    fn player_flags(&self, player: u32) -> u32 {
        self.read(player_at(self.memory, player).wrapping_add(player::FLAGS))
    }
    /// Where the game finds the value of an ID.
    fn value_at(&self, at: Place) -> u32 {
        let index = at.player.wrapping_mul(self.read(state::ENTRY_COUNT)).wrapping_add(at.id);
        self.read(at.payload.wrapping_add(tick::VALUES)).wrapping_add(index.wrapping_mul(4))
    }
    /// The seconds since the last frame.
    fn input_seconds(&mut self) -> f64 {
        self.call(engine::FRAME_TIME, [INPUT_CLOCK]);
        self.result()
    }

    /// Message [`message::TICK`]: finds the values of all IDs of all players.
    fn tick(&mut self, manager: u32, payload: u32) {
        self.framed(frame::TICK, |m| {
            m.call_method(manager, method::PREPARE, [payload]);
            let players = m.read(state::ACTIVE_PLAYERS);
            let active = m.call(engine::ACTIVE_MASK, []);
            for player in 0..players {
                m.call_method(manager, method::PREPARE_PLAYER, [player, payload]);
                if m.player_flags(player) & player::SKIPPED != 0 {
                    continue;
                }
                let mut id = 0;
                while id < m.read(state::ENTRY_COUNT) {
                    let entry = entry_at(m.memory, player, id);
                    m.tick_entry(Place { manager, payload, player, id, entry }, active);
                    id += 1;
                }
                if m.call(engine::SEND, [EVERYBODY, 0, message::IS_PAD_KEPT, 0]) == 0 {
                    m.write(player_at(m.memory, player).wrapping_add(player::PAD), player::NO_PAD);
                    if player == 0 {
                        m.write_u8(state::FIRST_LOST, 1);
                    }
                }
            }
        });
    }

    /// Finds one value. `active` is what is going on: a menu, the game and so on.
    fn tick_entry(&mut self, place: Place, active: u32) {
        let at = |offset| place.entry.wrapping_add(offset);
        let (held, flags) = (at(entry::HELD), self.flags_of(place.entry));
        if flags & entry::FORCED_ONCE != 0 {
            self.set(self.value_at(place), self.single(held));
            let flags = self.flags_of(place.entry);
            self.set(held, 0.0);
            self.memory.write_u16(at(entry::FLAGS), flags & !entry::FORCED_ONCE);
        } else if flags & entry::FORCED != 0 {
            self.set(self.value_at(place), self.single(held));
            if self.flags_of(place.entry) & entry::TIMED != 0 {
                self.pass_forced_time(place.entry);
            }
        } else if self.read(at(entry::MASK)) & active != 0 {
            let value = self.combine_bindings(place);
            self.set(self.value_at(place), value);
            if self.flags_of(place.entry) & entry::HOLDS != 0 {
                copy_single(self.memory, held, self.value_at(place));
            }
        } else if flags & entry::HOLDS != 0 {
            self.set(self.value_at(place), self.single(held));
        } // else the value stays what it was
    }

    /// Counts down how long a value is forced. It is still forced after that.
    fn pass_forced_time(&mut self, entry: u32) {
        let (time, count) = (entry.wrapping_add(entry::TIME), entry.wrapping_add(entry::COUNT));
        let seconds = self.input_seconds();
        let left = self.single(time);
        let seconds = if seconds < left { seconds } else { left };
        self.set(time, float::single(float::sub(left, seconds)));
        let times = self.read_u8(count);
        if times != 0 {
            self.write_u8(count, times - 1);
        }
    }

    /// The value of an entry from its groups of bindings: the first group's that has
    /// one, or for one that adds, the largest sum so far, and no less than 0.
    fn combine_bindings(&mut self, place: Place) -> f64 {
        const SMALLEST: f64 = 0.001f32 as f64;
        let (mut value, mut largest) = (0.0, 0.0);
        let mut index = 0;
        while index < u32::from(self.read_u8(place.entry.wrapping_add(entry::GROUP_COUNT))) {
            let group = place.entry.wrapping_add(entry::GROUP_SIZE * index);
            let first = self.read(group);
            if first == state::NO_BINDING || self.read(first) == 0 {
                break;
            }
            index += 1;
            let mut too_small = false;
            let mut number = 0;
            while number < u32::from(self.read_u8(group.wrapping_add(4))) {
                let binding = self.read(group).wrapping_add(binding::SIZE * number);
                if self.read(binding) == 0 {
                    break;
                }
                number += 1;
                self.call_method(place.manager, method::BINDING_VALUE, [place.player, place.payload, binding, place.id]);
                let flags = self.memory.read_u16(binding.wrapping_add(binding::FLAGS));
                let mut part = match shape(self.memory, binding, flags, self.result()) {
                    Part::Of(part) => part,
                    Part::Nothing => continue,
                    Part::Off => {
                        value = 0.0;
                        break;
                    }
                };
                let entry_flags = self.flags_of(place.entry);
                if self.player_flags(place.player) & player::INVERTS != 0 && entry_flags & entry::INVERTIBLE != 0 {
                    part = -part;
                }
                if entry_flags & entry::ADDS != 0 || flags & binding::ADDS != 0 {
                    value = float::single(float::add(value, part));
                } else if part < SMALLEST && part > -SMALLEST {
                    // Whatever the others in the group have.
                    value = 0.0;
                    too_small = true;
                    break;
                } else if magnitude(part) > magnitude(value) {
                    value = part;
                }
            }
            if too_small {
                continue;
            }
            if self.flags_of(place.entry) & entry::ADDS == 0 {
                if value != 0.0 {
                    break;
                }
            } else if value > largest {
                largest = value;
            }
        }
        // Only if it does nothing else.
        if self.flags_of(place.entry) == entry::ADDS { largest } else { value }
    }

    // ---- values of bindings ----

    fn menu_binding_value(&mut self, player: u32, payload: u32, binding: u32, id: u32) -> f64 {
        self.framed(frame::MENU_BINDING_VALUE, |m| {
            let kind = m.read(binding.wrapping_add(binding::KIND));
            if kind != PAD_VALUE && kind != FLICK || m.read(state::PLAYERS) == 0 {
                return 0.0;
            }
            let pad = m.read(player_at(m.memory, player).wrapping_add(player::PAD));
            if pad == player::NO_PAD {
                return 0.0;
            }
            let values = m.read(m.read(payload.wrapping_add(tick::PADS)).wrapping_add(pad.wrapping_mul(4)));
            let index = m.read(binding.wrapping_add(binding::INDEX));
            let value = m.single(values.wrapping_add(index.wrapping_mul(4)));
            if kind == PAD_VALUE { value } else { m.flick(player, id, value) }
        })
    }

    /// How far or how long a stick has been moved past a threshold, once that is
    /// enough: 0 before. `value` goes from 0 to 1.
    fn flick(&mut self, player: u32, id: u32, value: f64) -> f64 {
        let row = self.read(FLICKS).wrapping_add(id.wrapping_mul(flick::ROW_SIZE));
        let states = self.read(FLICKS.wrapping_add(player.wrapping_mul(4)).wrapping_add(4));
        let state = states.wrapping_add(id.wrapping_mul(flick::STATE_SIZE));
        let at = |offset| state.wrapping_add(offset);
        let flags = self.read(row.wrapping_add(flick::FLAGS));
        let mut x = float::single(float::sub(float::single(float::add(value, value)), 1.0));
        if flags & flick::EITHER_WAY != 0 {
            x = x.abs();
        }
        let threshold = self.single(row.wrapping_add(flick::THRESHOLD));
        let past = if flags & flick::BELOW != 0 { threshold >= x } else { threshold <= x };
        if past {
            let (moved, time) = (self.single(at(flick::MOVED)), self.single(at(flick::TIME)));
            let by = magnitude(float::single(float::sub(x, threshold)));
            self.set(at(flick::MOVED), float::single(float::add(by, moved)));
            let seconds = self.input_seconds();
            self.set(at(flick::TIME), float::single(float::add(time, seconds)));
        } else {
            self.write(at(flick::TIME), 0);
            self.write(at(flick::MOVED), 0);
        }
        for (limit, so_far) in [(flick::MOST_MOVED, flick::MOVED), (flick::MOST_TIME, flick::TIME)] {
            let limit = self.single(row.wrapping_add(limit));
            let so_far = self.single(at(so_far));
            if limit != 0.0 && limit < so_far {
                return so_far;
            }
        }
        0.0
    }

    // ---- messages ----

    /// Returns r3.
    fn base_on_message(&mut self, manager: u32, id: u32, payload: u32) -> u32 {
        let sent = |offset| payload.wrapping_add(offset);
        self.framed(frame::BASE_ON_MESSAGE, |m| {
            match id {
                message::TICK => m.tick(manager, payload),
                message::BUTTON_TOKEN => return m.call_method(manager, method::BUTTON_TOKEN, [payload]),
                message::FORCE => {
                    let entry = entry_at(m.memory, m.read(sent(4)), m.read(sent(0)));
                    let at = |offset| entry.wrapping_add(offset);
                    let (which, flags) = (m.read(sent(8)) as u16, m.flags_of(entry));
                    let flags = if m.read_u8(sent(0x14)) != 0 { flags | which } else { flags & !which };
                    m.memory.write_u16(at(entry::FLAGS), flags);
                    copy_single(m.memory, at(entry::HELD), sent(0xC));
                    m.write_u8(at(entry::COUNT), m.read_u8(sent(0x15)));
                    copy_single(m.memory, at(entry::TIME), sent(0x10));
                }
                message::MAP_GAMEPLAY => {
                    let [player, layout] = [0, 4].map(|offset| m.read(sent(offset)));
                    m.call_method(manager, method::MAP_GAMEPLAY, [player, layout]);
                    m.call_method(manager, method::SET_MASKS, []);
                    m.call_method(manager, method::AFTER_MAPPING, []);
                }
                message::RELEASE_PADS => {
                    m.call_method(manager, method::RELEASE_PADS, []);
                }
                _ => {}
            }
            m.call_module(module::BASE_ON_MESSAGE, [manager, id, payload])
        })
    }

    fn menu_on_message(&mut self, manager: u32, id: u32, payload: u32) -> u32 {
        self.framed(frame::MENU_ON_MESSAGE, |m| {
            if id == message::IS_PAD_KEPT { (m.read_u8(PAD_KEPT) != 0).into() } else { m.base_on_message(manager, id, payload) }
        })
    }

    fn game_on_message(&mut self, manager: u32, id: u32, payload: u32) -> u32 {
        let at = |offset| manager.wrapping_add(offset);
        self.framed(frame::GAME_ON_MESSAGE, |m| {
            if id == message::SET_PAUSED {
                let (now, before) = (m.read_u8(payload), m.read_u8(at(game::PAUSED)));
                m.write_u8(at(game::PAUSED), now);
                let object = m.read(at(game::HANDLE));
                if now == 0 && before != 0 {
                    m.call_module(module::DESTROY, [object]);
                    let paused = m.read_u8(at(game::PAUSED));
                    m.write(at(game::HANDLE), 0);
                    m.call_module(module::PAUSE_CHANGED, [paused.into()]);
                } else if now != 0 && before == 0 && object == 0 {
                    let object = m.call_module(module::CREATE, [7]);
                    m.write(at(game::HANDLE), object);
                    let paused = m.read_u8(at(game::PAUSED));
                    m.call_module(module::PAUSE_CHANGED, [paused.into()]);
                }
            }
            m.menu_on_message(manager, id, payload)
        })
    }
}

// ---- entry points ------------------------------------------------------------

/// 0x30753DB8: gives the entry r4 of player r3 a group with one binding: kind
/// r5, index r6, flags r7, dead zone f1 and scale f2.
pub fn base_add_binding(c: &mut PpuContext, memory: &impl GuestMemory) {
    let [player, id, kind, index] = [3, 4, 5, 6].map(|r: usize| c.gpr[r] as u32);
    let (dead_zone, scale) = (float::narrow(c.fpr[1]), float::narrow(c.fpr[2]));
    add_binding(memory, player, id, Binding { kind, index, dead_zone, scale, flags: c.gpr[7] as u16 });
}

/// 0x307550C4: gives the entry r4 of player r3 a group with copies of the
/// bindings at r5, as many as the low byte of r6 says, and the flags r7.
pub fn base_add_binding_group(c: &mut PpuContext, memory: &impl GuestMemory) {
    let [player, id, source] = [3, 4, 5].map(|r: usize| c.gpr[r] as u32);
    let count = c.gpr[6] as u8;
    add_group(memory, player, id, count, Some(c.gpr[7] as u16), |memory, first| {
        for offset in (0..u32::from(count)).map(|i| i * binding::SIZE) {
            let (to, from) = (first.wrapping_add(offset), source.wrapping_add(offset));
            copy_single(memory, to.wrapping_add(binding::LOW), from.wrapping_add(binding::LOW));
            for field in [binding::SCALE, binding::DEAD_ZONE, binding::HIGH] {
                write_single(memory, to.wrapping_add(field), read_single(memory, from.wrapping_add(field)));
            }
            for field in [binding::KIND, binding::INDEX] {
                memory.write_u32(to.wrapping_add(field), memory.read_u32(from.wrapping_add(field)));
            }
            memory.write_u16(to.wrapping_add(binding::FLAGS), memory.read_u16(from.wrapping_add(binding::FLAGS)));
        }
    });
}

/// 0x30753E78: sets the mask of the entry r3 to r4, for all players.
pub fn base_set_entry_mask(c: &mut PpuContext, memory: &impl GuestMemory) {
    set_entry_mask(memory, c.gpr[3] as u32, c.gpr[4] as u32);
}

/// 0x30755830: takes the game's bindings from player r3.
pub fn base_clear_gameplay_bindings(c: &mut PpuContext, memory: &impl GuestMemory) {
    clear_gameplay_bindings(memory, c.gpr[3] as u32);
}

/// 0x30754C40: writes a text of up to five characters for one or two buttons to
/// r4: icon r5, and if there is a second one, r6, the separator r8 between them,
/// with spaces around it if r7 says so. r3 = r4.
pub fn base_build_button_token(c: &mut PpuContext, memory: &impl GuestMemory) {
    const SPACE: u16 = 0x20;
    let out = c.gpr[4] as u32;
    let write = |text: &[u16]| {
        for (offset, &character) in (0..).step_by(2).zip(text) {
            memory.write_u16(out.wrapping_add(offset), character);
        }
    };
    let [icon, second, separator] = [5, 6, 8].map(|r: usize| c.gpr[r] as u16);
    if c.gpr[5] != 0 { // all 64 bits, though 16 are used
        match (second, c.gpr[7] as u8) {
            (0, _) => write(&[icon, 0]),
            (_, 0) => write(&[icon, separator, second, 0]),
            _ => write(&[icon, SPACE, separator, SPACE, second, 0]),
        }
    }
    c.gpr[3] = out.into();
}

/// 0x30754BC0, slot +0x38: takes the pads from all players.
pub fn base_release_pads(_: &mut PpuContext, memory: &impl GuestMemory) {
    let mut player = 0;
    while has_player(memory, player) {
        memory.write_u32(player_at(memory, player).wrapping_add(player::PAD), player::NO_PAD);
        player += 1;
    }
}

/// 0x30754C0C, slot +0x1C: the value of any binding, f1 = 0.
pub fn base_binding_value(c: &mut PpuContext, _: &impl GuestMemory) {
    c.fpr[1] = 0.0;
}

/// 0x30752760, slot +0x24: r3 = the button of a binding, or 0 if it is not one
/// to a value of the pad. r4 is 4 bytes before the binding.
pub fn menu_button_token(c: &mut PpuContext, memory: &impl GuestMemory) {
    let binding = (c.gpr[4] as u32).wrapping_add(4);
    let token = if memory.read_u32(binding.wrapping_add(binding::KIND)) == PAD_VALUE {
        let index = memory.read_u32(binding.wrapping_add(binding::INDEX));
        memory.read_u16(BUTTON_TOKENS.wrapping_add(index.wrapping_mul(2)))
    } else {
        0
    };
    c.gpr[3] = token.into();
}

/// 0x307527A4, slot +0x28: r3 = whether pad r5 of the message at r4 has any
/// value but 0.
pub fn menu_pad_has_input(c: &mut PpuContext, memory: &impl GuestMemory) {
    let pads = memory.read_u32((c.gpr[4] as u32).wrapping_add(0x10));
    let values = memory.read_u32(pads.wrapping_add((c.gpr[5] as u32).wrapping_mul(4)));
    let any = (0..20).any(|i| read_single(memory, values.wrapping_add(4 * i)) != 0.0); // a NaN is one
    c.gpr[3] = any.into();
}

/// 0x30751E58, slot +0x40: when the menus' IDs work.
pub fn main_set_entry_masks(_: &mut PpuContext, memory: &impl GuestMemory) {
    set_menu_masks(memory);
}

/// 0x308433CC, slot +0x40: when the menus' and the game's IDs work.
pub fn game_set_entry_masks(_: &mut PpuContext, memory: &impl GuestMemory) {
    set_menu_masks(memory);
    for (id, mask) in (0x1D..=0x4E).filter_map(|id| Some((id, gameplay_mask(id)?))) {
        set_entry_mask(memory, id, mask);
    }
}

/// 0x30844A98, slot +0x3C: binds the controls of player r4 in layout r5.
pub fn game_map_gameplay_input(c: &mut PpuContext, memory: &impl GuestMemory) {
    map_gameplay_input(memory, c.gpr[4] as u32, c.gpr[5] as u32);
}

/// 0x30754320: the input manager at r3 finds all values for the message at r4.
pub fn base_tick(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [manager, payload] = [3, 4].map(|r: usize| c.gpr[r] as u32);
    Caller::new(c, memory, calls).tick(manager, payload);
}

/// Declares entry points for message handlers: an input manager (r3) gets the
/// message r4 with what is at r5. r3 = its answer.
macro_rules! receiving {
    ($($(#[$doc:meta])* $name:ident => $method:ident;)*) => {$(
        $(#[$doc])*
        pub fn $name(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
            let [manager, id, payload] = [3, 4, 5].map(|r: usize| c.gpr[r] as u32);
            c.gpr[3] = Caller::new(c, memory, calls).$method(manager, id, payload).into();
        }
    )*};
}
receiving! {
    /// 0x30754CAC: `BaseInputManager`.
    base_on_message => base_on_message;
    /// 0x30753154: `BaseInputManagerMenu`.
    menu_on_message => menu_on_message;
    /// 0x30844414: `BaseInputManagerGame`. The port's keyboard is around this one.
    game_on_message => game_on_message;
}

/// 0x30753A00, slot +0x1C: f1 = the value of the binding at r6, for player r4 and
/// ID r7. The message at r5 has the pads.
pub fn menu_binding_value(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [player, payload, binding, id] = [4, 5, 6, 7].map(|r: usize| c.gpr[r] as u32);
    c.fpr[1] = Caller::new(c, memory, calls).menu_binding_value(player, payload, binding, id);
}

/// 0x30844890, slot +0x1C: the same.
pub fn game_binding_value(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [player, payload, binding, id] = [4, 5, 6, 7].map(|r: usize| c.gpr[r] as u32);
    c.fpr[1] = Caller::new(c, memory, calls).framed(frame::GAME_BINDING_VALUE, |m| m.menu_binding_value(player, payload, binding, id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_the_game_binds_has_a_mask() {
        for id in GAMEPLAY.map(|(id, ..)| id).into_iter().chain([0x2A, 0x2F, 0x41]) {
            assert!(gameplay_mask(id).is_some(), "{id:#x}");
        }
        assert_eq!((0..0x100).filter_map(gameplay_mask).count(), 49);
        assert!(MENU_MASKS.iter().all(|&(id, _)| gameplay_mask(id).is_none()));
    }

    #[test]
    fn the_sticks_vertical_values_are_turned_around() {
        // The port's keyboard writes these two negated: see `input_map.mm`.
        let negated: Vec<_> = GAMEPLAY.iter().filter(|(_, _, flags)| *flags != 0).map(|&(id, ..)| id).collect();
        assert_eq!(negated, [0x3D, 0x3F]);
    }
}
