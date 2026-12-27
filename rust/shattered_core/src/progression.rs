//! Progression: GameLogic's `SkillsManager`, which the game calls the Web of
//! Destiny. Challenges and their rewards, upgrades, costumes and the gallery.
//!
//! The first half calls nothing: rows and records on one static object. The
//! second half is the manager. It talks to the engine, and whatever it calls can
//! change its state or call it again before it returns: the port's cheats
//! complete all challenges from inside any message. So all state stays in guest
//! memory, where many other classes use it as well, and is read again after
//! every call.
//!
//! A row number is taken as it comes, as in the originals: one that is out of
//! range is a guest address outside the table, never one outside guest memory.
//!
//! The rules, message by message: `docs/wave2_progression.md`.

use crate::float;
use crate::gamelogic::{read_single, write_single};
use crate::guest::{GuestCalls, GuestMemory, PpuContext, call_descriptor};

// ---- the state ---------------------------------------------------------------

/// The manager's state. Everything is at a fixed address: there is one.
mod state {
    const STATE: u32 = 0x30AB_4BB8;
    /// Record A of every challenge: what is being played.
    pub const RECORDS: u32 = STATE;
    pub const CHALLENGES: u32 = STATE + 0x870;
    /// Record B: the checkpoint, and what goes into the save file.
    pub const CHECKPOINT: u32 = STATE + 0x3570;
    pub const UPGRADES: u32 = STATE + 0x3DE0;
    /// For each category two words: how many upgrades the player has, of how many.
    pub const CATEGORIES: u32 = STATE + 0x49CC;
    pub const COMPLETED: u32 = STATE + 0x4A28;
    /// The number of completed challenges that reveals the next upgrade, or -1.
    pub const NEXT_UNLOCK: u32 = STATE + 0x4A2C;
    /// A byte that counts changes of state, and starts again after 255.
    pub const NEXT_ORDER: u32 = STATE + 0x4A30;
    pub const LAST_KIND: u32 = STATE + 0x4A34;
}
const CHALLENGE_COUNT: u32 = 180;
const LAST_CHALLENGE: u32 = CHALLENGE_COUNT - 1;
/// Upgrade 0 exists, but is not one.
const UPGRADE_COUNT: u32 = 109;
const LAST_UPGRADE: u32 = UPGRADE_COUNT - 1;
const CATEGORY_COUNT: u32 = 11;

/// The fields of a challenge's record.
mod record {
    pub const STATE: u32 = 0x0;
    pub const FLAGS: u32 = 0x2;
    pub const PROGRESS: u32 = 0x4;
    pub const TIMER: u32 = 0x8;
    pub const SIZE: u32 = 0xC;
}
const RECORDS_SIZE: u32 = CHALLENGE_COUNT * record::SIZE;

/// The fields of a challenge.
mod challenge {
    pub const KIND: u32 = 0x0;
    pub const FLAGS: u32 = 0x4;
    pub const STATE: u32 = 0x8;
    pub const LEVEL: u32 = 0x10;
    pub const NAME: u32 = 0x14;
    pub const DESCRIPTION: u32 = 0x18;
    pub const ICON: u32 = 0x20;
    pub const ORDER: u32 = 0x24;
    /// Essence, signed.
    pub const REWARD: u32 = 0x28;
    pub const SAVE_MODE: u32 = 0x2C;
    /// -1 in timed rows, which have none: never something to copy or to reach.
    pub const TARGET: u32 = 0x30;
    pub const PROGRESS: u32 = 0x34;
    pub const TIMER: u32 = 0x38;
    pub const LIMIT: u32 = 0x3C;
    pub const SIZE: u32 = 0x40;
}
const COUNTER: u32 = 0;
const TIMED: u32 = 1;

/// Signed: -1 is before all of them.
const NOT_STARTED: u32 = 0;
const ACTIVE: u32 = 1;
const COMPLETE: u32 = 2;

/// [`challenge::FLAGS`].
mod flag {
    pub const RUNNING: u8 = 0x01;
    /// Success is to last until the limit, not to beat it.
    pub const SURVIVE: u8 = 0x02;
    pub const BANNER_SHOWN: u8 = 0x04;
    pub const TRACKED: u8 = 0x10;
    pub const REVEALED: u8 = 0x20;
    pub const TOUCHED: u8 = 0x40;
}

/// [`challenge::SAVE_MODE`].
mod save_mode {
    /// Progress is recorded at once, so it survives a death.
    pub const AT_ONCE: u32 = 0;
    pub const AT_CHECKPOINTS: u32 = 1;
    pub const START_OVER: u32 = 2;
}

/// The fields of an upgrade.
mod upgrade {
    pub const CATEGORY: u32 = 0xC;
    /// 0: not for sale.
    pub const COST: u32 = 0x14;
    /// How many completed challenges reveal it.
    pub const REQUIRED: u32 = 0x16;
    pub const FLAGS: u32 = 0x18;
    pub const SIZE: u32 = 0x1C;
}
/// [`upgrade::FLAGS`].
const OWNED: u8 = 0x1;
/// By a tutorial, for a while.
const SUPPRESSED: u8 = 0x2;

/// Other classes' variables.
mod global {
    pub const HUD_WIDGET_COUNT: u32 = 0x30A2_4E5C;
    pub const LEVEL: u32 = 0x30A2_595C;
    pub const WEB: u32 = 0x30A2_5984;
    pub const SAVE_MANAGER: u32 = 0x30A2_AF28;
    pub const HEALTH_MANAGER: u32 = 0x30A2_AF48;
    pub const HERO: u32 = 0x30A2_AF54;
    pub const CATEGORIES_9_10_OWNER: u32 = 0x30A2_AF58;
    pub const CATEGORY_7_OWNER: u32 = 0x30A2_AF68;
    /// This manager's own handle.
    pub const SKILLS: u32 = 0x30A2_B3CC;
    pub const COUNTER_FORMAT: u32 = 0x30A2_B3D0;
    pub const TIME_FORMAT: u32 = 0x30A2_B3D4;
    /// What the next upgrade is: 1 for the character, 2 for anything else.
    pub const NEXT_KIND: u32 = 0x30A2_B3D8;
    pub const WEB_DIRTY: u32 = 0x30A2_B3DC;
    pub const HUD_WIDGETS: u32 = 0x30AA_0404;
    pub const LEVELS_DONE_EASY: u32 = 0x30AA_6AD0;
    pub const LEVELS_DONE_NORMAL: u32 = 0x30AA_6AD2;
    pub const LEVELS_DONE_HARD: u32 = 0x30AA_6AD4;
    /// Which boss rewards the player keeps, and which prompts were shown.
    pub const PROGRESS_BITS: u32 = 0x30AA_6C00;
    pub const GALLERY_C: u32 = 0x30AA_6C04;
    pub const GALLERY_A: u32 = 0x30AA_6C14;
    pub const VIDEOS: u32 = 0x30AA_6C24;
    pub const GALLERY_B: u32 = 0x30AA_6C34;
    pub const COSTUMES: u32 = 0x30AA_6C54;
    pub const AUTOSAVE: u32 = 0x30AA_B1E8;
    /// Essence now, at the checkpoint, and at the start of the level.
    pub const ESSENCE: [u32; 3] = [0x30AB_0424, 0x30AB_00A8, 0x30AA_FD2C];
}
/// [`global::PROGRESS_BITS`].
const WEB_PROMPT_SHOWN: u32 = 0x8000;
const UPGRADE_PROMPT_SHOWN: u32 = 0x1_0000;

const NO_HANDLE: u32 = 0xFFFF_FFFF;
const NO_CHALLENGE: u32 = 0xFFFF_FFFF;

fn challenge_at(id: u32) -> u32 {
    state::CHALLENGES.wrapping_add(id.wrapping_mul(challenge::SIZE))
}
/// A challenge's record among `records`.
fn record_at(records: u32, id: u32) -> u32 {
    records.wrapping_add(id.wrapping_mul(record::SIZE))
}
fn upgrade_at(id: u32) -> u32 {
    state::UPGRADES.wrapping_add(id.wrapping_mul(upgrade::SIZE))
}

/// Clears bits of a byte, then sets others.
fn change_bits(memory: &impl GuestMemory, address: u32, clear: u8, set: u8) {
    memory.write_u8(address, memory.read_u8(address) & !clear | set);
}
fn change_flags(memory: &impl GuestMemory, row: u32, clear: u8, set: u8) {
    change_bits(memory, row.wrapping_add(challenge::FLAGS), clear, set);
}
fn has_flag(memory: &impl GuestMemory, row: u32, flag: u8) -> bool {
    memory.read_u8(row.wrapping_add(challenge::FLAGS)) & flag != 0
}
fn change_upgrade(memory: &impl GuestMemory, id: u32, clear: u8, set: u8) {
    change_bits(memory, upgrade_at(id).wrapping_add(upgrade::FLAGS), clear, set);
}

/// Marks a challenge that something was asked about, if it is not yet.
fn touch(memory: &impl GuestMemory, id: u32) {
    let row = challenge_at(id);
    if id as i32 <= LAST_CHALLENGE as i32 && !has_flag(memory, row, flag::TOUCHED) {
        change_flags(memory, row, 0, flag::TOUCHED);
    }
}

/// Sets bit `index` of a collection. Returns whether it was clear.
fn collect(memory: &impl GuestMemory, collection: u32, index: u32) -> bool {
    let (address, bit) = (collection + index / 8, 1 << (index % 8));
    let old = memory.read_u8(address);
    memory.write_u8(address, old | bit);
    old & bit == 0
}

// ---- rows and records --------------------------------------------------------

fn load_progress(memory: &impl GuestMemory, row: u32, record: u32) {
    memory.write_u32(row.wrapping_add(challenge::PROGRESS), memory.read_u32(record.wrapping_add(record::PROGRESS)));
    write_single(memory, row.wrapping_add(challenge::TIMER), read_single(memory, record.wrapping_add(record::TIMER)));
}

/// A row's state as its record has it: -1 comes back as 65535.
fn load_state(memory: &impl GuestMemory, row: u32, record: u32) {
    memory.write_u32(row.wrapping_add(challenge::STATE), memory.read_u16(record.wrapping_add(record::STATE)).into());
}

/// Loads every row from record A, but for the flags other than "tracked".
fn load_rows(memory: &impl GuestMemory) {
    for id in 0..CHALLENGE_COUNT {
        let (row, record) = (challenge_at(id), record_at(state::RECORDS, id));
        load_state(memory, row, record);
        let tracked = memory.read_u16(record + record::FLAGS) as u8 & flag::TRACKED;
        change_flags(memory, row, flag::TRACKED, tracked);
        load_progress(memory, row, record);
    }
}

fn store_tracked(memory: &impl GuestMemory, row: u32, record: u32) {
    let tracked = memory.read_u8(row.wrapping_add(challenge::FLAGS)) & flag::TRACKED;
    memory.write_u16(record.wrapping_add(record::FLAGS), tracked.into());
}

/// Stores a row into a record.
fn store_row(memory: &impl GuestMemory, row: u32, record: u32) {
    memory.write_u16(record.wrapping_add(record::STATE), memory.read_u32(row.wrapping_add(challenge::STATE)) as u16);
    store_tracked(memory, row, record);
    memory.write_u32(record.wrapping_add(record::PROGRESS), memory.read_u32(row.wrapping_add(challenge::PROGRESS)));
    write_single(memory, record.wrapping_add(record::TIMER), read_single(memory, row.wrapping_add(challenge::TIMER)));
}

/// Stores a row into both records, whatever its save mode.
fn store_both(memory: &impl GuestMemory, id: u32) {
    for records in [state::RECORDS, state::CHECKPOINT] {
        store_row(memory, challenge_at(id), record_at(records, id));
    }
}

fn store_rows(memory: &impl GuestMemory) {
    for id in 0..CHALLENGE_COUNT {
        store_row(memory, challenge_at(id), record_at(state::RECORDS, id));
    }
}

/// 0x308F4EA8: loads all rows from record A. r3 = 0 for everything in it,
/// otherwise the flags stay, and the save mode says what becomes of the progress.
pub fn load_progress_records(c: &mut PpuContext, memory: &impl GuestMemory) {
    if c.gpr[3] as u32 == 0 {
        return load_rows(memory);
    }
    for id in 0..CHALLENGE_COUNT {
        let (row, record) = (challenge_at(id), record_at(state::RECORDS, id));
        load_state(memory, row, record);
        match memory.read_u32(row + challenge::SAVE_MODE) {
            save_mode::AT_CHECKPOINTS => load_progress(memory, row, record),
            save_mode::START_OVER => {
                memory.write_u32(row + challenge::PROGRESS, 0);
                memory.write_u32(row + challenge::TIMER, 0);
            }
            _ => {}
        }
    }
}

/// 0x308F4FE4: stores all rows into record A, and only there.
pub fn store_progress_records(_: &mut PpuContext, memory: &impl GuestMemory) {
    store_rows(memory);
}

/// 0x308F63E8: stores which rows are tracked into both records, and all of the
/// rows whose progress is recorded at once.
pub fn sync_all_records(_: &mut PpuContext, memory: &impl GuestMemory) {
    for id in 0..CHALLENGE_COUNT {
        let row = challenge_at(id);
        if memory.read_u32(row + challenge::SAVE_MODE) == save_mode::AT_ONCE {
            store_both(memory, id);
        } else {
            for records in [state::RECORDS, state::CHECKPOINT] {
                store_tracked(memory, row, record_at(records, id));
            }
        }
    }
}

/// 0x308F6C10: r3 = a challenge, r4 = whether to track it: all 32 bits count.
pub fn set_tracked(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (id, on) = (c.gpr[3] as u32, c.gpr[4] as u32 != 0);
    if id != NO_CHALLENGE {
        change_flags(memory, challenge_at(id), flag::TRACKED, if on { flag::TRACKED } else { 0 });
    }
}

fn tracked(memory: &impl GuestMemory, id: u32) -> bool {
    id != NO_CHALLENGE && has_flag(memory, challenge_at(id), flag::TRACKED)
}

/// 0x308F6C74: r3 = a challenge. r3 = whether it is tracked.
pub fn is_tracked(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = tracked(memory, c.gpr[3] as u32).into();
}

/// 0x308F6CAC: r3 = a challenge. r3 = whether it is tracked and of this level.
pub fn is_tracked_here(c: &mut PpuContext, memory: &impl GuestMemory) {
    let id = c.gpr[3] as u32;
    let here = || memory.read_u32(challenge_at(id).wrapping_add(challenge::LEVEL)) == memory.read_u32(global::LEVEL);
    c.gpr[3] = (tracked(memory, id) && here()).into();
}

/// 0x308F6DC0: starts level r3 again: its unfinished rows, but for those whose
/// progress is recorded at once, and the boss rewards that are not kept yet.
pub fn reset_level(c: &mut PpuContext, memory: &impl GuestMemory) {
    let level = c.gpr[3] as u32;
    for row in (0..CHALLENGE_COUNT).map(challenge_at) {
        if memory.read_u32(row + challenge::LEVEL) == level
            && memory.read_u32(row + challenge::STATE) != COMPLETE
            && memory.read_u32(row + challenge::SAVE_MODE) != save_mode::AT_ONCE
        {
            memory.write_u32(row + challenge::TIMER, 0);
            memory.write_u32(row + challenge::PROGRESS, 0);
            change_flags(memory, row, flag::RUNNING, 0);
        }
    }
    // The bits are not in the order of the levels.
    let (kept, rewards): (u32, &[u32]) = match level {
        1 => (1, &[10, 11, 14, 51]),
        2 => (4, &[106]),
        3 => (2, &[42]),
        _ => return,
    };
    if memory.read_u32(global::PROGRESS_BITS) & kept == 0 {
        for &id in rewards {
            change_upgrade(memory, id, OWNED, 0);
        }
    }
}

// ---- upgrades ----------------------------------------------------------------

/// Whether a category is one of the three of the character's own upgrades.
const fn is_character_category(category: u32) -> bool {
    matches!(category, 0 | 2 | 4)
}

/// 0x308F62C0: r3 = an upgrade. r3 = 0 if it is a character upgrade, otherwise 1.
/// The name in the document asks the opposite; the value is the original's.
pub fn is_character_upgrade(c: &mut PpuContext, memory: &impl GuestMemory) {
    let id = c.gpr[3] as u32;
    let category = || memory.read_u32(upgrade_at(id) + upgrade::CATEGORY);
    c.gpr[3] = (!((1..=LAST_UPGRADE).contains(&id) && is_character_category(category()))).into();
}

/// 0x308F69C4: r3 = one of four things that come in tiers. r3 = the player's
/// tier: 0 without the first upgrade, otherwise 1 and one more for each other.
pub fn upgrade_tier(c: &mut PpuContext, memory: &impl GuestMemory) {
    let [base, extras @ ..] = match c.gpr[3] as u32 {
        1 => [58, 84, 86],
        2 => [55, 71, 73],
        3 => [57, 76, 80],
        4 => [56, 62, 65],
        _ => {
            c.gpr[3] = 0;
            return;
        }
    };
    let usable = |id| memory.read_u8(upgrade_at(id) + upgrade::FLAGS) & (OWNED | SUPPRESSED) == OWNED;
    c.gpr[3] = if usable(base) { extras.into_iter().fold(1, |tier, id| tier + u64::from(usable(id))) } else { 0 };
}

/// Finds the upgrade that is revealed next: the first of those that take the
/// fewest challenges, of all that do take more and that the player can still buy.
fn find_next_unlock(memory: &impl GuestMemory) {
    let completed = memory.read_u32(state::COMPLETED);
    let mut next = None;
    for upgrade in (1..UPGRADE_COUNT).map(upgrade_at) {
        if memory.read_u16(upgrade + upgrade::COST) == 0 || memory.read_u8(upgrade + upgrade::FLAGS) & OWNED != 0 {
            continue;
        }
        let required = u32::from(memory.read_u16(upgrade + upgrade::REQUIRED));
        if required > completed && next.is_none_or(|(fewest, _)| required < fewest) {
            next = Some((required, upgrade));
        }
    }
    if let Some((_, upgrade)) = next {
        let character = is_character_category(memory.read_u32(upgrade + upgrade::CATEGORY));
        memory.write_u32(global::NEXT_KIND, if character { 1 } else { 2 });
    }
    memory.write_u32(state::NEXT_UNLOCK, next.map_or(u32::MAX, |(required, _)| required));
}

/// Unlocks the costume that comes with an upgrade, if one does.
fn unlock_costume(memory: &impl GuestMemory, upgrade: u32) {
    let costume = match upgrade {
        59 => 5,
        61 => 7,
        64 => 8,
        67 => 16,
        69 => 19,
        72 => 18,
        74 => 1,
        75 => 3,
        78 => 2,
        81 => 11,
        83 => 13,
        85 => 12,
        _ => return,
    };
    collect(memory, global::COSTUMES, costume);
}

/// Essence after a reward. There is no limit, and too much starts again at 0. A
/// negative reward takes what there is.
const fn add_reward(essence: u32, reward: u32) -> u32 {
    if reward as i32 > 0 { essence.wrapping_add(reward) } else { essence.saturating_sub(reward.wrapping_neg()) }
}

// ---- the manager -------------------------------------------------------------

/// The engine's functions: a pointer to a table of descriptors, and the place in it.
mod engine {
    const MESSAGES: u32 = 0x30AA_5120;
    const RESOURCES: u32 = 0x30AA_5148;
    /// (to, 0, message, payload) -> the answer.
    pub const SEND: (u32, u32) = (MESSAGES, 0x00);
    /// (to, 0, message, payload, bytes, 2).
    pub const SEND_SIZED: (u32, u32) = (MESSAGES, 0x28);
    /// (to, from, bytes).
    pub const COPY: (u32, u32) = (0x30AA_5138, 0x18);
    /// (out, text).
    pub const TEXT: (u32, u32) = (0x30AA_513C, 0x40);
    pub const HASH_TO_ID: (u32, u32) = (RESOURCES, 0x18);
    pub const FIND_RESOURCE: (u32, u32) = (RESOURCES, 0x20);
    pub const RESOLVE_ENTITY: (u32, u32) = (0x30AA_515C, 0x04);
    /// (out, format, ...).
    pub const FORMAT: (u32, u32) = (0x30AA_5164, 0x3C);
    /// The resource that says what each level puts in the gallery.
    pub const GALLERY: [u32; 2] = [0x15, 0x7902_8B66];
}

/// Functions of the same module, called directly.
mod function {
    /// The base class's message handler.
    pub const BASE_ON_MESSAGE: u32 = 0x308D_3E00;
    pub const CHECK_CHALLENGE_TROPHIES: u32 = 0x3082_9CB0;
    pub const CHECK_UPGRADE_TROPHIES: u32 = 0x3082_9ACC;
    /// After a load or a reset.
    pub const REFRESH: u32 = 0x3083_867C;
    /// (style, text).
    pub const SHOW_BANNER: u32 = 0x3083_87E8;
    /// -> whether time stands still, in the low byte.
    pub const IS_FROZEN: u32 = 0x3072_CDE4;
}

/// The messages the manager answers.
mod message {
    /// {challenge, amount}
    pub const ADD_PROGRESS: u32 = 0x3E8;
    /// {challenge, u8: keep the records}
    pub const RESET_PROGRESS: u32 = 0x3E9;
    /// {challenge, u8: from zero}
    pub const START_TIMER: u32 = 0x3EA;
    /// {challenge}, like the next three
    pub const RESET_TIMER: u32 = 0x3EB;
    pub const PAUSE_TIMER: u32 = 0x3EC;
    pub const CANCEL_TIMER: u32 = 0x3ED;
    pub const END_TIMER: u32 = 0x3EE;
    /// {challenge, state, u8: see `change`}
    pub const SET_STATE: u32 = 0x3EF;
    /// {upgrade, u8: owned}
    pub const SET_UPGRADE: u32 = 0x3F0;
    pub const UNLOCK_ALL_UPGRADES: u32 = 0x3F1;
    pub const CANCEL_ALL_TIMERS: u32 = 0x3F2;
}

/// The messages it sends, but for its own.
mod sent {
    pub const TRACK: u32 = 0x4D82_90EF;
    pub const REVEAL_NEIGHBOURS: u32 = 0xB859_F4D0;
    pub const UPGRADE_CHANGED: u32 = 0x23B4_D9CB;
    pub const AUTOSAVE: u32 = 0xD877_2E78;
    /// To widget 26: the reward.
    pub const REWARD: u32 = 0x3EB;
    /// To widget 28: an upgrade was revealed.
    pub const UPGRADE_REVEALED: u32 = 0x3EC;
    /// To widgets 27 and 28: show a prompt, once in the game.
    pub const SHOW_PROMPT: u32 = 0x3ED;
}
/// The places of those widgets.
const REWARD_WIDGET: u32 = 26;
const WEB_WIDGET: u32 = 27;
const UPGRADE_WIDGET: u32 = 28;

/// How to change a challenge's state. There is no "quiet": that is
/// [`change::PERSIST`] without [`change::BANNER`].
mod change {
    pub const BANNER: u8 = 0x01;
    /// Write both records, and ask for an autosave.
    pub const PERSIST: u8 = 0x02;
    /// Even if the state is not a later one.
    pub const FORCE: u8 = 0x04;
    /// For the sender: even if no level is played.
    pub const ANYWHERE: u8 = 0x08;
    /// Write both records, and that is all.
    pub const RECORD: u8 = 0x10;
}

/// What to tell the tracker on the display.
mod track {
    pub const START: u32 = 1;
    pub const STOP: u32 = 2;
    pub const PROGRESS: u32 = 5;
    /// Its answers.
    pub const STOPPED: u32 = 1;
    pub const STARTED: u32 = 2;
}
/// Where the manager's object has the tracker's handle.
const TRACKER: u32 = 0x50;

/// No word of [`sent::REVEAL_NEIGHBOURS`]'s answer.
const NOBODY: u32 = 0xFF;

/// Where calls say they come from, for whoever reads a trace: the message
/// handler. Nothing returns there.
const LINK: u64 = 0x308F_88A4;

/// Where frames have what calls point to: above what a callee may use.
const SCRATCH: u32 = 0x70;

/// One call of one of the manager's functions.
struct Skills<'a, M, G> {
    c: &'a mut PpuContext,
    memory: &'a M,
    calls: &'a G,
}

impl<M: GuestMemory, G: GuestCalls> Skills<'_, M, G> {
    fn read(&self, address: u32) -> u32 {
        self.memory.read_u32(address)
    }
    fn write(&self, address: u32, value: u32) {
        self.memory.write_u32(address, value);
    }

    // ---- calls ----

    /// Runs `body` in a stack frame of `size` bytes, the original's size. The
    /// registers a caller counts on come back whatever the callees did.
    fn framed<R>(&mut self, size: u64, body: impl FnOnce(&mut Self) -> R) -> R {
        let (stack, link) = (self.c.gpr[1], self.c.lr);
        let mut kept = [0; 18];
        kept.copy_from_slice(&self.c.gpr[14..]);
        self.memory.write_u64((stack as u32).wrapping_add(0x10), link);
        self.c.gpr[1] = stack.wrapping_sub(size);
        self.memory.write_u64(self.c.gpr[1] as u32, stack);
        let result = body(self);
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

    fn arguments<const N: usize>(&mut self, arguments: [u32; N]) {
        for (register, argument) in self.c.gpr[3..].iter_mut().zip(arguments) {
            *register = argument.into();
        }
    }

    /// The descriptor of an engine function. Looked up for every call: the
    /// cheats put themselves around some of them.
    fn engine_function(&self, (table, slot): (u32, u32)) -> u32 {
        self.read(self.read(table).wrapping_add(slot))
    }

    /// Calls an engine function. Returns r3.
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

    fn send(&mut self, to: u32, message: u32, payload: u32) {
        self.call(self.engine_function(engine::SEND), [to, 0, message, payload]);
    }
    /// Sends to the manager itself, but through the engine.
    fn send_to_self(&mut self, message: u32, payload: u32, bytes: u32) {
        self.call(self.engine_function(engine::SEND_SIZED), [self.read(global::SKILLS), 0, message, payload, bytes, 2]);
    }
    fn copy_records(&mut self, to: u32, from: u32) {
        self.call(self.engine_function(engine::COPY), [to, from, RECORDS_SIZE]);
    }

    /// The handle of a part of the display. Without one the original reads
    /// address 0, too, and sends to what is there.
    fn hud_widget(&self, place: u32) -> u32 {
        let there = self.read(global::HUD_WIDGET_COUNT) > place;
        self.read(if there { self.read(global::HUD_WIDGETS).wrapping_add(0xAC * place) } else { 0 })
    }
    /// Sends one byte, a 1.
    fn send_yes(&mut self, widget: u32, message: u32) {
        let payload = self.payload(SCRATCH, []);
        self.memory.write_u8(payload, 1);
        self.send(self.hud_widget(widget), message, payload);
    }

    // ---- the tracker ----

    /// Tells the tracker about a challenge, if there is a reason to. Returns
    /// what it wrote into the message, which is where its answer is.
    fn track(&mut self, this: u32, id: u32, kind: u32) -> Option<u32> {
        if id > LAST_CHALLENGE {
            return None;
        }
        let row = challenge_at(id);
        if kind != track::STOP {
            match self.read(row + challenge::STATE) {
                COMPLETE => return None,
                NOT_STARTED if !has_flag(self.memory, row, flag::REVEALED) => return None,
                _ => {}
            }
        }
        let payload = self.payload(SCRATCH, [id, 0, kind, 0]);
        self.send(self.read(this.wrapping_add(TRACKER)), sent::TRACK, payload);
        Some(self.read(payload.wrapping_add(4)))
    }
    fn start_tracking(&mut self, this: u32, id: u32) {
        if self.track(this, id, track::START) == Some(track::STARTED) {
            change_flags(self.memory, challenge_at(id), 0, flag::TRACKED);
        }
    }
    fn stop_tracking(&mut self, this: u32, id: u32) {
        if self.track(this, id, track::STOP) == Some(track::STOPPED) {
            change_flags(self.memory, challenge_at(id), flag::TRACKED, 0);
        }
    }

    // ---- challenges ----

    /// 0x308F73D0. Does nothing at all unless the state is a later one or
    /// `flags` say so: that is what makes a second completion harmless.
    fn set_challenge_state(&mut self, id: u32, new: u32, flags: u8) {
        let row = challenge_at(id);
        let old = self.read(row.wrapping_add(challenge::STATE));
        if new as i32 <= old as i32 && flags & change::FORCE == 0 {
            return;
        }
        self.framed(0x100, |m| {
            m.write(row.wrapping_add(challenge::STATE), new);
            let order = m.memory.read_u8(state::NEXT_ORDER);
            m.memory.write_u8(state::NEXT_ORDER, order.wrapping_add(1));
            m.memory.write_u8(row.wrapping_add(challenge::ORDER), order);
            if new == COMPLETE {
                m.complete(id, flags & change::BANNER != 0);
            }
            m.call_module(function::CHECK_CHALLENGE_TROPHIES, []);
            if flags & (change::PERSIST | change::RECORD) != 0 {
                store_both(m.memory, id);
            }
            if flags & change::PERSIST != 0 && m.memory.read_u8(global::AUTOSAVE) != 0 {
                let to = m.read(global::SAVE_MANAGER);
                let payload = m.payload(SCRATCH + 4, [to, 0, 2]);
                m.send(to, sent::AUTOSAVE, payload);
            }
        });
    }

    /// What completing a challenge brings.
    fn complete(&mut self, id: u32, banner: bool) {
        let row = challenge_at(id);
        self.write(state::COMPLETED, self.read(state::COMPLETED).wrapping_add(1));
        change_flags(self.memory, row, flag::TRACKED, 0);
        if banner {
            let icon = self.read(row.wrapping_add(challenge::ICON));
            let style = self.payload(SCRATCH + 4, [icon, 0xFFAE_00FF, 4f32.to_bits(), 0xFFFF_FFFF, 0]);
            self.call_module(function::SHOW_BANNER, [style, self.read(row.wrapping_add(challenge::NAME))]);
            change_flags(self.memory, row, 0, flag::BANNER_SHOWN);
        }

        // The web answers with this row's neighbours. If nobody does, the row
        // itself is still there.
        let mut revealed = [NOBODY; 8];
        revealed[0] = id;
        let payload = self.payload(SCRATCH + 0x18, revealed);
        self.send(self.read(global::WEB), sent::REVEAL_NEIGHBOURS, payload);
        for at in (0..32).step_by(4) {
            let neighbour = self.read(payload.wrapping_add(at));
            if neighbour != NOBODY {
                change_flags(self.memory, challenge_at(neighbour), 0, flag::REVEALED);
            }
        }

        let reward = row.wrapping_add(challenge::REWARD);
        let payload = self.payload(SCRATCH, [self.read(reward)]);
        self.send(self.hud_widget(REWARD_WIDGET), sent::REWARD, payload);
        let reward = self.read(reward); // whoever changed it
        for essence in global::ESSENCE {
            self.write(essence, add_reward(self.read(essence), reward));
        }

        if self.read(state::COMPLETED) == self.read(state::NEXT_UNLOCK) {
            self.write(state::LAST_KIND, self.read(global::NEXT_KIND));
            find_next_unlock(self.memory);
            self.send_yes(UPGRADE_WIDGET, sent::UPGRADE_REVEALED);
            if self.prompt_is_due(UPGRADE_PROMPT_SHOWN) {
                self.send_yes(UPGRADE_WIDGET, sent::SHOW_PROMPT);
                self.prompt_shown(UPGRADE_PROMPT_SHOWN);
            }
        }
        if self.prompt_is_due(WEB_PROMPT_SHOWN) {
            self.prompt_shown(WEB_PROMPT_SHOWN); // before, unlike the other one
            self.send_yes(WEB_WIDGET, sent::SHOW_PROMPT);
        }
    }

    /// The prompts belong to the first level.
    fn prompt_is_due(&self, prompt: u32) -> bool {
        self.read(global::LEVEL) == 1 && self.read(global::PROGRESS_BITS) & prompt == 0
    }
    fn prompt_shown(&self, prompt: u32) {
        self.write(global::PROGRESS_BITS, self.read(global::PROGRESS_BITS) | prompt);
    }

    fn add_progress(&mut self, this: u32, id: u32, amount: u32) {
        let row = challenge_at(id);
        if self.read(row.wrapping_add(challenge::STATE)) == COMPLETE {
            return;
        }
        let (target, progress) = (row.wrapping_add(challenge::TARGET), row.wrapping_add(challenge::PROGRESS));
        // Unsigned: a timed row has room for any amount, and so has a counter
        // that is above its target.
        let now = self.read(progress);
        let room = self.read(target).wrapping_sub(now);
        self.write(progress, now.wrapping_add(amount.min(room)));
        if self.read(row.wrapping_add(challenge::SAVE_MODE)) == save_mode::AT_ONCE {
            for records in [state::RECORDS, state::CHECKPOINT] {
                self.write(record_at(records, id).wrapping_add(record::PROGRESS), self.read(progress));
            }
        }
        if self.read(progress) >= self.read(target) {
            self.set_challenge_state(id, COMPLETE, change::BANNER | change::PERSIST);
        } else {
            self.track(this, id, track::PROGRESS);
        }
    }

    fn reset_progress(&self, id: u32, keep_records: bool) {
        let row = challenge_at(id);
        if self.read(row.wrapping_add(challenge::STATE)) as i32 > ACTIVE as i32 {
            return;
        }
        self.write(row.wrapping_add(challenge::PROGRESS), 0);
        if !keep_records {
            for records in [state::RECORDS, state::CHECKPOINT] {
                self.write(record_at(records, id).wrapping_add(record::PROGRESS), 0);
            }
        }
    }

    fn start_timer(&mut self, this: u32, id: u32, from_zero: bool) {
        let row = challenge_at(id);
        if self.read(row.wrapping_add(challenge::STATE)) == COMPLETE {
            return;
        }
        change_flags(self.memory, row, 0, flag::RUNNING);
        if from_zero {
            self.reset_timer(row);
        }
        self.start_tracking(this, id);
    }

    fn reset_timer(&self, row: u32) {
        self.write(row.wrapping_add(challenge::TIMER), 0);
    }

    /// Stops a timer and forgets it.
    fn cancel_timer(&mut self, this: u32, id: u32) {
        let row = challenge_at(id);
        change_flags(self.memory, row, flag::RUNNING, 0);
        self.reset_timer(row);
        self.stop_tracking(this, id);
    }

    /// The player is done, in time or not.
    fn end_timer(&mut self, this: u32, id: u32, payload: u32) {
        let row = challenge_at(id);
        let mut id = id;
        if has_flag(self.memory, row, flag::RUNNING) {
            let timer = read_single(self.memory, row.wrapping_add(challenge::TIMER));
            // Exactly the limit is in time, and so is a NaN.
            let over = timer > read_single(self.memory, row.wrapping_add(challenge::LIMIT));
            if over == has_flag(self.memory, row, flag::SURVIVE) {
                // The records get the time, which is only then forgotten.
                self.set_challenge_state(id, COMPLETE, change::BANNER | change::PERSIST);
            }
            self.reset_timer(row);
            change_flags(self.memory, row, flag::RUNNING, 0);
            id = self.read(payload);
        }
        self.stop_tracking(this, id);
    }

    /// 0x308F869C: a frame of `seconds`.
    fn update(&mut self, this: u32, seconds: f64) {
        self.framed(0xE0, |m| {
            for id in 0..CHALLENGE_COUNT {
                let row = challenge_at(id);
                if m.read(row + challenge::KIND) != TIMED || !has_flag(m.memory, row, flag::RUNNING) {
                    continue;
                }
                if m.call_module(function::IS_FROZEN, []) as u8 != 0 {
                    continue;
                }
                let timer = float::single(float::add(seconds, read_single(m.memory, row + challenge::TIMER)));
                write_single(m.memory, row + challenge::TIMER, timer);
                let over = read_single(m.memory, row + challenge::LIMIT) < timer; // not if either is a NaN
                if !over {
                    continue;
                }
                if has_flag(m.memory, row, flag::SURVIVE) && m.read(global::LEVEL) != 0 {
                    m.send_state(id, COMPLETE, change::BANNER | change::PERSIST);
                }
                change_flags(m.memory, row, flag::RUNNING, 0);
                m.stop_tracking(this, id);
            }
        });
    }

    // ---- upgrades ----

    /// What a new upgrade brings, but for its flag.
    fn award_upgrade(&mut self, id: u32) {
        if id == 0 || id as i32 > LAST_UPGRADE as i32 {
            return;
        }
        let category = upgrade_at(id).wrapping_add(upgrade::CATEGORY);
        if self.read(category) as i32 >= CATEGORY_COUNT as i32 {
            return;
        }
        let owned = state::CATEGORIES.wrapping_add(self.read(category).wrapping_mul(8));
        if self.read(owned.wrapping_add(4)) > self.read(owned) {
            self.write(owned, self.read(owned).wrapping_add(1));
        }
        let category = self.read(category);
        let payload = self.payload(SCRATCH, [category, id]);
        let owner = match category {
            1 | 3 => self.read(global::HEALTH_MANAGER),
            5 | 6 => self.hero(),
            7 => self.read(global::CATEGORY_7_OWNER),
            9 | 10 => self.read(global::CATEGORIES_9_10_OWNER),
            8 => {
                unlock_costume(self.memory, id);
                NO_HANDLE
            }
            _ => NO_HANDLE,
        };
        if owner != NO_HANDLE {
            self.send(owner, sent::UPGRADE_CHANGED, payload);
        }
        self.call_module(function::CHECK_UPGRADE_TROPHIES, []);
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

    /// Gives or takes an upgrade. The original does not check `id`, and neither
    /// does this: a negative one changes the byte its row would have, before the
    /// table. Nothing in the game sends one.
    fn set_upgrade(&mut self, id: u32, owned: bool) {
        let flags = upgrade_at(id).wrapping_add(upgrade::FLAGS);
        let old = self.memory.read_u8(flags);
        self.memory.write_u8(flags, old | OWNED);
        if !owned {
            // The category keeps its count.
            change_bits(self.memory, flags, OWNED, 0);
        } else if old & OWNED == 0 {
            self.award_upgrade(id);
        }
    }

    // ---- messages ----

    /// The challenge a message is about, which is marked.
    fn touched(&self, payload: u32) -> u32 {
        let id = self.read(payload);
        touch(self.memory, id);
        id
    }

    /// 0x308F88A4. Returns the base class's answer.
    fn on_message(&mut self, this: u32, id: u32, payload: u32) -> u32 {
        self.framed(0xD0, |m| {
            let second = payload.wrapping_add(4);
            let flag = |m: &Self| m.memory.read_u8(second) != 0;
            match id {
                message::ADD_PROGRESS => {
                    let challenge = m.touched(payload);
                    m.add_progress(this, challenge, m.read(second));
                }
                message::RESET_PROGRESS => m.reset_progress(m.touched(payload), flag(m)),
                message::START_TIMER => m.start_timer(this, m.touched(payload), flag(m)),
                message::RESET_TIMER => m.reset_timer(challenge_at(m.touched(payload))),
                message::PAUSE_TIMER => change_flags(m.memory, challenge_at(m.touched(payload)), flag::RUNNING, 0),
                message::CANCEL_TIMER => m.cancel_timer(this, m.touched(payload)),
                message::END_TIMER => m.end_timer(this, m.touched(payload), payload),
                message::SET_STATE => {
                    let flags = m.memory.read_u8(payload.wrapping_add(8));
                    m.set_challenge_state(m.read(payload), m.read(second), flags);
                }
                message::SET_UPGRADE => m.set_upgrade(m.read(payload), flag(m)),
                message::UNLOCK_ALL_UPGRADES => (0..UPGRADE_COUNT).for_each(|upgrade| m.set_upgrade(upgrade, true)),
                message::CANCEL_ALL_TIMERS => {
                    for challenge in 0..CHALLENGE_COUNT {
                        if m.read(challenge_at(challenge) + challenge::KIND) == TIMED {
                            m.cancel_timer(this, challenge);
                        }
                    }
                    return 0; // the one message the base class does not get
                }
                _ => {}
            }
            m.call_module(function::BASE_ON_MESSAGE, [this, id, payload])
        })
    }

    // ---- the save file ----

    /// 0x308F7008: makes the rows the checkpoint.
    fn commit_records(&mut self) {
        self.framed(0x80, |m| {
            store_rows(m.memory);
            m.copy_records(state::CHECKPOINT, state::RECORDS);
        });
    }

    /// 0x308F70C8: goes back to the checkpoint.
    fn revert_records(&mut self) {
        self.framed(0x90, |m| {
            m.copy_records(state::RECORDS, state::CHECKPOINT);
            load_rows(m.memory);
        });
    }

    /// 0x308F50D4: writes the checkpoint and the upgrades' flags out.
    fn export_records(&mut self, records: u32, flags: u32) {
        self.framed(0x90, |m| {
            m.copy_records(records, state::CHECKPOINT);
            for id in 0..UPGRADE_COUNT {
                m.memory.write_u8(flags.wrapping_add(id), m.memory.read_u8(upgrade_at(id) + upgrade::FLAGS));
            }
        });
    }

    /// 0x308F7E1C: takes them in again. The completed challenges are added to the
    /// count there is: the game resets everything first.
    fn load_save(&mut self, records: u32, flags: u32) {
        self.framed(0xE0, |m| {
            m.copy_records(state::CHECKPOINT, records);
            m.copy_records(state::RECORDS, state::CHECKPOINT);
            load_rows(m.memory);
            let mut completed = m.read(state::COMPLETED);
            for row in (0..CHALLENGE_COUNT).map(challenge_at) {
                change_flags(m.memory, row, flag::RUNNING | flag::BANNER_SHOWN, 0);
                completed = completed.wrapping_add((m.read(row + challenge::STATE) == COMPLETE).into());
            }
            m.write(state::COMPLETED, completed);
            for id in 0..UPGRADE_COUNT {
                let (saved, now) = (flags.wrapping_add(id), upgrade_at(id) + upgrade::FLAGS);
                m.memory.write_u8(now, 0);
                if id != 0 && m.memory.read_u8(saved) & OWNED != 0 {
                    m.send_upgrade(id, 1);
                }
                m.memory.write_u8(now, m.memory.read_u8(saved));
            }
            m.call_module(function::REFRESH, []);
            find_next_unlock(m.memory);
        });
    }

    /// 0x308F71E0: a new game, but for the records, the essence and the costumes.
    fn reset_all(&mut self) {
        self.framed(0x80, |m| {
            for row in (0..CHALLENGE_COUNT).map(challenge_at) {
                m.reset_timer(row);
                m.write(row + challenge::STATE, NOT_STARTED);
                m.write(row + challenge::PROGRESS, 0);
                change_flags(m.memory, row, flag::RUNNING | flag::BANNER_SHOWN | flag::TRACKED, 0);
            }
            for id in 0..UPGRADE_COUNT {
                // What costs nothing came with the game, so it stays.
                let for_sale = m.memory.read_u16(upgrade_at(id) + upgrade::COST) != 0;
                change_upgrade(m.memory, id, if for_sale { 0xFF } else { SUPPRESSED }, 0);
            }
            for boss_reward in [10, 11, 14, 42, 51, 106] {
                change_upgrade(m.memory, boss_reward, OWNED, 0);
            }
            m.write(state::COMPLETED, 0);
            for category in 0..CATEGORY_COUNT {
                m.write(state::CATEGORIES + 8 * category, 0);
            }
            m.call_module(function::REFRESH, []);
            find_next_unlock(m.memory);
            m.memory.write_u8(global::WEB_DIRTY, 1);
        });
    }

    // ---- the gallery ----

    /// The gallery's resource, or 0.
    fn find_gallery(&mut self) -> u32 {
        // Both functions are looked up before the first call.
        let [hash_to_id, find] = [engine::HASH_TO_ID, engine::FIND_RESOURCE].map(|f| self.engine_function(f));
        let id = self.call(hash_to_id, engine::GALLERY);
        match self.call(find, [id, 0]) {
            0 => 0,
            found => self.read(found),
        }
    }

    /// 0x308F97E0: adds what a level is worth at a difficulty. Returns which of
    /// the three lists had anything new: 1, 2 and 4.
    fn award_gallery(&mut self, level: u32, difficulty: u32) -> u32 {
        self.framed(0x90, |m| {
            if level as i32 > 13 {
                return 0;
            }
            let gallery = m.find_gallery();
            if gallery == 0 {
                return 0;
            }
            // A table of levels, which are as long as its first word says.
            let table = gallery.wrapping_add(4);
            let table = table.wrapping_add(m.memory.read_u16(table).into());
            let entry = table.wrapping_add(level.wrapping_mul(m.read(table)));
            let mut new = 0;
            for (least, list, collection, last, bit) in
                [(0, 0x8, global::GALLERY_A, 63, 1), (1, 0xC, global::GALLERY_B, 127, 2), (2, 0x4, global::GALLERY_C, 63, 4)]
            {
                if difficulty as i32 >= least && m.collect_list(entry.wrapping_add(list), collection, last) {
                    new |= bit;
                }
            }
            new
        })
    }

    /// Adds a list to a collection: the list's place and length, 16 bits each.
    /// Returns whether anything was new. An item there is no room for always is.
    fn collect_list(&self, list: u32, collection: u32, last: u32) -> bool {
        let mut new = false;
        let mut i = 0;
        while i < u32::from(self.memory.read_u16(list.wrapping_add(2))) {
            let items = list.wrapping_add(self.memory.read_u16(list).into());
            let item = self.read(items.wrapping_add(4 * i));
            new |= item > last || collect(self.memory, collection, item);
            i += 1;
        }
        new
    }

    /// 0x30427608: adds what all completed levels are worth, and their videos.
    fn award_videos(&mut self) {
        self.framed(0x100, |m| {
            if m.find_gallery() == 0 {
                return;
            }
            let done = |m: &Self, levels: u32, level: u32| m.memory.read_u16(levels) >> level & 1 != 0;
            for (level, video) in (0..).zip([12, 7, 9, 0, 3, 6, 10, 1, 4, 8, 11, 2, 5, 16]) {
                let difficulty = if done(m, global::LEVELS_DONE_HARD, level) {
                    2
                } else if done(m, global::LEVELS_DONE_NORMAL, level) {
                    1
                } else if done(m, global::LEVELS_DONE_EASY, level) {
                    0
                } else {
                    continue;
                };
                m.award_gallery(level, difficulty);
                collect(m.memory, global::VIDEOS, video);
            }
            let levels = [global::LEVELS_DONE_EASY, global::LEVELS_DONE_NORMAL, global::LEVELS_DONE_HARD];
            let done = levels.into_iter().fold(0, |done, levels| done | m.memory.read_u16(levels));
            // 13 looks as if it should need all of them. It never did.
            for (video, needed) in [
                (13, 1),
                (14, 1 << 1 | 1 << 2 | 1 << 3 | 1 << 8),
                (15, 1 << 4 | 1 << 6 | 1 << 7 | 1 << 9),
                (16, 1 << 5 | 1 << 10 | 1 << 11 | 1 << 12),
                (17, 1 << 13),
                (18, 1 << 13),
            ] {
                if done & needed == needed {
                    collect(m.memory, global::VIDEOS, video);
                }
            }
        });
    }

    // ---- what others call to send the manager a message ----

    fn send_challenge(&mut self, message: u32, id: u32) {
        let payload = self.payload(SCRATCH, [id]);
        self.send_to_self(message, payload, 4);
    }
    fn send_challenge_flag(&mut self, message: u32, id: u32, flag: u8) {
        let payload = self.payload(SCRATCH, [id]);
        self.memory.write_u8(payload.wrapping_add(4), flag);
        self.send_to_self(message, payload, 8);
    }
    fn send_state(&mut self, id: u32, state: u32, flags: u8) {
        let payload = self.payload(SCRATCH, [id, state]);
        self.memory.write_u8(payload.wrapping_add(8), flags);
        self.send_to_self(message::SET_STATE, payload, 12);
    }
    /// The one that does not say how long its message is.
    fn send_upgrade(&mut self, id: u32, owned: u8) {
        let payload = self.payload(SCRATCH, [id]);
        self.memory.write_u8(payload.wrapping_add(4), owned);
        self.send(self.read(global::SKILLS), message::SET_UPGRADE, payload);
    }

    /// 0x308F5430: writes how far a challenge is.
    fn format_progress(&mut self, id: u32, out: u32) {
        let row = challenge_at(id);
        self.framed(0x1B0, |m| {
            let description = row.wrapping_add(challenge::DESCRIPTION);
            let kind = m.read(row.wrapping_add(challenge::KIND));
            if kind != COUNTER && kind != TIMED {
                m.call(m.engine_function(engine::FORMAT), [out, m.read(description)]);
                return;
            }
            let text = m.payload(SCRATCH, []);
            m.call(m.engine_function(engine::TEXT), [text, m.read(description)]);
            let [format, first, second] = if kind == COUNTER {
                let target = m.read(row.wrapping_add(challenge::TARGET));
                let complete = m.read(row.wrapping_add(challenge::STATE)) == COMPLETE;
                let progress = if complete { target } else { m.read(row.wrapping_add(challenge::PROGRESS)) };
                [global::COUNTER_FORMAT, progress, target]
            } else {
                let limit = read_single(m.memory, row.wrapping_add(challenge::LIMIT));
                let timer = read_single(m.memory, row.wrapping_add(challenge::TIMER));
                let seconds = seconds_left(float::single(float::sub(limit, timer)));
                [global::TIME_FORMAT, seconds / 60, seconds % 60]
            };
            m.call(m.engine_function(engine::FORMAT), [out, m.read(format), first, second, text]);
        });
    }
}

/// Time as the display shows it: a second that has begun counts. Nothing below
/// 0, and a NaN is the largest number there is.
fn seconds_left(left: f64) -> u32 {
    if left < 0.0 {
        return 0;
    }
    let whole = float::to_i32(left);
    let whole = if float::single(whole.into()) == left { whole } else { float::to_i32(float::single(float::add(left, 1.0))) };
    whole as u32
}

// ---- the functions -----------------------------------------------------------

fn skills<'a, M: GuestMemory, G: GuestCalls>(c: &'a mut PpuContext, memory: &'a M, calls: &'a G) -> Skills<'a, M, G> {
    Skills { c, memory, calls }
}
/// The first arguments, of which the low 32 bits count.
fn arguments(c: &PpuContext) -> [u32; 4] {
    [3, 4, 5, 6].map(|register| c.gpr[register] as u32)
}

/// 0x308F73D0: r3 = the manager, r4 = a challenge, r5 = its new state, r6 = how.
pub fn set_challenge_state(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [_, id, new, flags] = arguments(c);
    skills(c, memory, calls).set_challenge_state(id, new, flags as u8);
}

/// 0x308F88A4: r3 = the manager, r4 = a message, r5 = its payload. r3 = the base
/// class's answer.
pub fn on_message(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [this, id, payload, _] = arguments(c);
    let answer = skills(c, memory, calls).on_message(this, id, payload);
    c.gpr[3] = answer.into();
}

/// 0x308F869C: r3 = the manager, f1 = the seconds since the last time.
pub fn update(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let ([this, ..], seconds) = (arguments(c), c.fpr[1]);
    skills(c, memory, calls).update(this, seconds);
}

/// 0x308F7008: makes the rows the checkpoint.
pub fn commit_records(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    skills(c, memory, calls).commit_records();
}

/// 0x308F70C8: goes back to the checkpoint.
pub fn revert_records(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    skills(c, memory, calls).revert_records();
}

/// 0x308F50D4: writes the save file's records to r3, the upgrades' flags to r4.
pub fn export_records(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [records, flags, ..] = arguments(c);
    skills(c, memory, calls).export_records(records, flags);
}

/// 0x308F7E1C: loads them from there.
pub fn load_save(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [records, flags, ..] = arguments(c);
    skills(c, memory, calls).load_save(records, flags);
}

/// 0x308F71E0: a new game.
pub fn reset_all(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    skills(c, memory, calls).reset_all();
}

/// 0x308F97E0: r3 = a level from 0, r4 = a difficulty. r3 = which lists had
/// anything new.
pub fn award_gallery(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [level, difficulty, ..] = arguments(c);
    let new = skills(c, memory, calls).award_gallery(level, difficulty);
    c.gpr[3] = new.into();
}

/// 0x30427608: the gallery and the videos of all completed levels.
pub fn award_videos(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    skills(c, memory, calls).award_videos();
}

/// 0x308F5430: r3 = a challenge, r4 = where to write how far it is.
pub fn format_progress(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [id, out, ..] = arguments(c);
    skills(c, memory, calls).format_progress(id, out);
}

/// 0x308F4E40: sends [`message::CANCEL_ALL_TIMERS`].
pub fn send_cancel_all_timers(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    skills(c, memory, calls).framed(0x80, |m| m.send_to_self(message::CANCEL_ALL_TIMERS, 0, 0));
}

/// Sends about the challenge in r3, if it is one and `when` holds.
fn sender<M: GuestMemory, G: GuestCalls>(c: &mut PpuContext, memory: &M, calls: &G, when: bool, send: impl FnOnce(&mut Skills<M, G>, u32)) {
    let id = c.gpr[3] as u32;
    if id != NO_CHALLENGE && when {
        skills(c, memory, calls).framed(0x90, |m| send(m, id));
    }
}
fn in_a_level(memory: &impl GuestMemory) -> bool {
    memory.read_u32(global::LEVEL) != 0
}

/// 0x308F5174: sends [`message::ADD_PROGRESS`]. r3 = a challenge, r4 = an amount.
pub fn send_add_progress(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let amount = c.gpr[4] as u32;
    sender(c, memory, calls, in_a_level(memory), |m, id| {
        let payload = m.payload(SCRATCH, [id, amount]);
        m.send_to_self(message::ADD_PROGRESS, payload, 8);
    });
}

/// 0x308F5214: sends [`message::RESET_PROGRESS`]. r3 = a challenge, r4 = whether
/// to keep the records.
pub fn send_reset_progress(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let keep = c.gpr[4] as u8;
    sender(c, memory, calls, true, |m, id| m.send_challenge_flag(message::RESET_PROGRESS, id, keep));
}

/// 0x308F5310: sends [`message::SET_STATE`]. r3 = a challenge, r4 = a state, r5 =
/// how. Outside a level nothing is completed, unless r5 says so.
pub fn send_set_state(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [_, state, flags, _] = arguments(c);
    let flags = flags as u8;
    let when = state != COMPLETE || flags & change::ANYWHERE != 0 || in_a_level(memory);
    sender(c, memory, calls, when, |m, id| m.send_state(id, state, flags));
}

/// 0x308F53BC: sends [`message::END_TIMER`]. r3 = a challenge.
pub fn send_end_timer(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    sender(c, memory, calls, true, |m, id| m.send_challenge(message::END_TIMER, id));
}

/// 0x308F6AB4: sends [`message::PAUSE_TIMER`]. r3 = a challenge.
pub fn send_pause_timer(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    sender(c, memory, calls, true, |m, id| m.send_challenge(message::PAUSE_TIMER, id));
}

/// 0x308F6B28: sends [`message::RESET_TIMER`]. r3 = a challenge.
pub fn send_reset_timer(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    sender(c, memory, calls, true, |m, id| m.send_challenge(message::RESET_TIMER, id));
}

/// 0x308F6B9C: sends [`message::CANCEL_TIMER`]. r3 = a challenge.
pub fn send_cancel_timer(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    sender(c, memory, calls, true, |m, id| m.send_challenge(message::CANCEL_TIMER, id));
}

/// 0x308F6D20: sends [`message::START_TIMER`]. r3 = a challenge, r4 = whether to
/// start from zero.
pub fn send_start_timer(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let from_zero = c.gpr[4] as u8;
    sender(c, memory, calls, in_a_level(memory), |m, id| m.send_challenge_flag(message::START_TIMER, id, from_zero));
}

/// 0x308F56A4: sends [`message::SET_UPGRADE`]. r3 = an upgrade, r4 = whether the
/// player has it. A negative one goes through, as in the original: see
/// `Skills::set_upgrade`.
pub fn send_set_upgrade(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [id, owned, ..] = arguments(c);
    if id != 0 && id as i32 <= LAST_UPGRADE as i32 {
        skills(c, memory, calls).framed(0x90, |m| m.send_upgrade(id, owned as u8));
    }
}

/// Functions that nothing calls. The compiler put copies of them where they are
/// used, so they are the way to test the parts above one by one. The port does
/// not replace them.
pub mod unused {
    use super::*;

    /// 0x308F505C: stores the row of challenge r3 into both records.
    pub fn sync_row(c: &mut PpuContext, memory: &impl GuestMemory) {
        store_both(memory, c.gpr[3] as u32);
    }

    /// Marks challenge r3, and gives a word of its row, or `none` if it is -1.
    fn touch_and_read(c: &mut PpuContext, memory: &impl GuestMemory, offset: u32, none: u32) {
        let id = c.gpr[3] as u32;
        let mut value = none;
        if id != NO_CHALLENGE {
            touch(memory, id);
            value = memory.read_u32(challenge_at(id).wrapping_add(offset));
        }
        c.gpr[3] = value.into();
    }
    /// 0x308F5290: r3 = a challenge. r3 = its progress.
    pub fn get_progress(c: &mut PpuContext, memory: &impl GuestMemory) {
        touch_and_read(c, memory, challenge::PROGRESS, 0);
    }
    /// 0x308F6F24: r3 = a challenge. r3 = its target.
    pub fn get_target(c: &mut PpuContext, memory: &impl GuestMemory) {
        touch_and_read(c, memory, challenge::TARGET, u32::MAX);
    }

    /// 0x308F5F40: r4 = an upgrade, whose costume is unlocked.
    pub fn award_costume(c: &mut PpuContext, memory: &impl GuestMemory) {
        unlock_costume(memory, c.gpr[4] as u32);
    }
    /// 0x308F6330: finds the upgrade that is revealed next.
    pub fn compute_next_unlock(_: &mut PpuContext, memory: &impl GuestMemory) {
        find_next_unlock(memory);
    }

    /// 0x308F6088: r3 = the manager, r4 = a challenge, r5 = whether it is tracked
    /// already, and only its progress is new.
    pub fn track(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        let [this, id, already, _] = arguments(c);
        skills(c, memory, calls).framed(0x90, |m| {
            if already != 0 {
                m.track(this, id, track::PROGRESS);
            } else {
                m.start_tracking(this, id);
            }
        });
    }
    /// 0x308F61E8: r3 = the manager, r4 = a challenge that is not tracked any more.
    pub fn untrack(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        let [this, id, ..] = arguments(c);
        skills(c, memory, calls).framed(0x90, |m| m.stop_tracking(this, id));
    }
    /// 0x308F6538: r4 = an upgrade the player has now.
    pub fn award_upgrade(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
        let id = c.gpr[4] as u32;
        skills(c, memory, calls).framed(0x90, |m| m.award_upgrade(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn essence_wraps_and_is_never_negative() {
        assert_eq!(add_reward(1000, 100), 1100);
        assert_eq!(add_reward(0xFFFF_FFF0, 100), 84);
        assert_eq!(add_reward(99_999, 1), 100_000);
        assert_eq!(add_reward(1000, 0), 1000);
        assert_eq!(add_reward(1000, -700i32 as u32), 300);
        assert_eq!(add_reward(600, -700i32 as u32), 0);
        assert_eq!(add_reward(700, -700i32 as u32), 0);
        assert_eq!(add_reward(0x8000_0001, 0x8000_0000), 1);
    }

    #[test]
    fn a_second_that_has_begun_counts() {
        for (left, shown) in [
            (0.0, 0), (-0.0, 0), (0.25, 1), (1.0, 1), (27.5, 28), (59.999, 60), (-0.5, 0), (f64::NEG_INFINITY, 0),
            (f64::INFINITY, 0x7FFF_FFFF), (3e37, 0x7FFF_FFFF), (f64::NAN, 0x8000_0000),
        ] {
            assert_eq!(seconds_left(left), shown, "{left}");
        }
    }

    /// The costumes the web unlocks are the ones the cheat does.
    #[test]
    fn costumes_of_the_web() {
        let memory = OneByteEach::default();
        (0..=255).for_each(|upgrade| unlock_costume(&memory, upgrade));
        unlock_costume(&memory, u32::MAX);
        let bytes: Vec<_> = memory.0.take().into_iter().collect();
        assert_eq!(bytes, [(global::COSTUMES, 0xAE), (global::COSTUMES + 1, 0x39), (global::COSTUMES + 2, 0x0D)]);
    }

    /// Bytes by address, zero until written.
    #[derive(Default)]
    struct OneByteEach(std::cell::RefCell<std::collections::BTreeMap<u32, u8>>);
    impl GuestMemory for OneByteEach {
        fn read_u8(&self, a: u32) -> u8 { self.0.borrow().get(&a).copied().unwrap_or(0) }
        fn read_u16(&self, _: u32) -> u16 { unreachable!() }
        fn read_u32(&self, _: u32) -> u32 { unreachable!() }
        fn read_u64(&self, _: u32) -> u64 { unreachable!() }
        fn write_u8(&self, a: u32, v: u8) { self.0.borrow_mut().insert(a, v); }
        fn write_u16(&self, _: u32, _: u16) { unreachable!() }
        fn write_u32(&self, _: u32, _: u32) { unreachable!() }
        fn write_u64(&self, _: u32, _: u64) { unreachable!() }
    }
}
