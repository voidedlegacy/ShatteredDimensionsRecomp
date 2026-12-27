//! The C ABI. Keep in step with `rust/include/shattered_rust.h`.

use crate::guest::{CallOps, ConditionalStore, GuestMemory, PpuContext, RuntimeMemory, SystemOps};
use crate::strings::{self, LOW_BITS};
use crate::audio_backend::{AudioOutput, Error, Pumped, RINGS};
use crate::{audio, audio_mgr, blocks, camera, clock, combat, gamelogic, health, input, messaging, pad, progression, streaming};
use std::cmp::Ordering;
use std::sync::atomic::{AtomicU64, Ordering as Atomic};

/// Replaces the recompiled function at guest address `0x4BDE18`: `strlen`.
///
/// r3 is the string on entry and its length on return. The original is
/// handwritten assembly, so a caller could depend on what it leaves in the
/// scratch registers; those are reproduced too, and the whole register file
/// comes out identical.
///
/// # Safety
/// Both pointers must be valid, `context` must not be in use elsewhere, and
/// `memory` must meet the conditions of [`RuntimeMemory::new`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_ppu_004bde18(
    context: *mut PpuContext,
    memory: *const RuntimeMemory,
) {
    // SAFETY: the caller's promise.
    let (context, memory) = unsafe { (&mut *context, &*memory) };
    strlen(context, memory);
}

fn strlen(c: &mut PpuContext, memory: &RuntimeMemory) {
    let start = c.gpr[3];
    let scan = strings::strlen(memory, start as u32);
    c.gpr[3] = scan.len.into();

    // Scratch registers, as the original leaves them.
    let head = (start as u32).wrapping_neg() % 8;
    c.gpr[4] = start.wrapping_add(scan.len.into());
    c.gpr[5] = 0;
    match scan.last_word {
        None => {
            c.gpr[0] = 0;
            c.ctr = (head - scan.len).into();
            c.set_cr0(Ordering::Equal);
        }
        Some(word) => {
            let scanned = scan.len - head;
            c.gpr[0] = (scanned % 8).into();
            c.gpr[6] = LOW_BITS;
            c.gpr[7] = word & LOW_BITS;
            c.gpr[8] = 16;
            c.gpr[9] = word | LOW_BITS;
            c.gpr[10] = c.gpr[7] + LOW_BITS;
            c.gpr[11] = strings::zero_bytes(word);
            // It counts words down in groups of 16.
            c.ctr = (16 - scanned / 8 % 16).into();
            c.set_cr0(Ordering::Less);
        }
    }
}

/// The address `offset` bytes into the object r3 points at. Guest addresses are
/// the low 32 bits of a register.
fn field(c: &PpuContext, offset: u32) -> u32 {
    (c.gpr[3] as u32).wrapping_add(offset)
}

/// Declares the entry point of a replacement that works on registers and memory.
macro_rules! entry {
    ($(#[$doc:meta])* $name:ident => $body:path) => {
        $(#[$doc])*
        ///
        /// # Safety
        /// Both pointers must be valid, `context` must not be in use elsewhere, and
        /// `memory` must meet the conditions of [`RuntimeMemory::new`].
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(context: *mut PpuContext, memory: *const RuntimeMemory) {
            // SAFETY: the caller's promise.
            let (context, memory) = unsafe { (&mut *context, *memory) };
            $body(context, &memory);
        }
    };
}

entry! {
    /// Replaces GameLogic `0x3054ADD8`, see [`health::bar_subtract`].
    shattered_ppu_3054add8 => health::bar_subtract
}
entry! {
    /// Replaces GameLogic `0x3054AE14`, see [`health::bar_add`].
    shattered_ppu_3054ae14 => health::bar_add
}
entry! {
    /// Replaces GameLogic `0x3054AE4C`, see [`health::bar_set_current`].
    shattered_ppu_3054ae4c => health::bar_set_current
}
entry! {
    /// Replaces GameLogic `0x3054AE70`, see [`health::bar_drain`].
    shattered_ppu_3054ae70 => health::bar_drain
}
entry! {
    /// Replaces GameLogic `0x3054AF48`, see [`health::bar_update`].
    shattered_ppu_3054af48 => health::bar_update
}

/// Declares the entry point of a replacement that also calls guest code.
macro_rules! calling_entry {
    ($(#[$doc:meta])* $name:ident => $body:path) => {
        $(#[$doc])*
        ///
        /// # Safety
        /// All pointers must be valid, `memory` must meet the conditions of
        /// [`RuntimeMemory::new`], and `context` must be the calling thread's own
        /// and not be in use elsewhere. The guest code that `calls` runs gets it,
        /// and may enter this function again with it, or with another one.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(context: *mut PpuContext, memory: *const RuntimeMemory, calls: *const CallOps) {
            // SAFETY: the caller's promise.
            let (context, memory, calls) = unsafe { (&mut *context, *memory, *calls) };
            $body(context, &memory, &calls);
        }
    };
}

calling_entry! {
    /// Replaces GameLogic `0x3054C280`, see [`health::on_init`].
    shattered_ppu_3054c280 => health::on_init
}
calling_entry! {
    /// Replaces GameLogic `0x3054C528`, see [`health::heal`].
    shattered_ppu_3054c528 => health::heal
}
calling_entry! {
    /// Replaces GameLogic `0x3054C8E0`, see [`health::update`].
    shattered_ppu_3054c8e0 => health::update
}
calling_entry! {
    /// Replaces GameLogic `0x3054CEB0`, see [`health::apply_regen_upgrade`].
    shattered_ppu_3054ceb0 => health::apply_regen_upgrade
}
calling_entry! {
    /// Replaces GameLogic `0x3054D1BC`, see [`health::enter_state_1`].
    shattered_ppu_3054d1bc => health::enter_state_1
}
calling_entry! {
    /// Replaces GameLogic `0x3054D210`, see [`health::set_total_health`].
    shattered_ppu_3054d210 => health::set_total_health
}
calling_entry! {
    /// Replaces GameLogic `0x3054D5C4`, see [`health::damage`].
    shattered_ppu_3054d5c4 => health::damage
}
calling_entry! {
    /// Replaces GameLogic `0x3054DBE4`, see [`health::on_message`].
    shattered_ppu_3054dbe4 => health::on_message
}

entry! {
    /// Replaces GameLogic `0x30874D60`, see [`camera::camera3rd_step_orient`].
    shattered_ppu_30874d60 => camera::camera3rd_step_orient
}
entry! {
    /// Replaces GameLogic `0x30874EB0`, see [`camera::camera3rd_wrap_yaw`].
    shattered_ppu_30874eb0 => camera::camera3rd_wrap_yaw
}
entry! {
    /// Replaces GameLogic `0x30874EF4`, see [`camera::camera3rd_clamp_pitch`].
    shattered_ppu_30874ef4 => camera::camera3rd_clamp_pitch
}
entry! {
    /// Replaces GameLogic `0x30878E88`, see [`camera::combat_update_distance`].
    shattered_ppu_30878e88 => camera::combat_update_distance
}
entry! {
    /// Replaces GameLogic `0x30899F98`, see [`camera::rubber_band_step_distance`].
    shattered_ppu_30899f98 => camera::rubber_band_step_distance
}
entry! {
    /// Replaces GameLogic `0x3087D548`, see [`camera::crawl_on_set_normal`].
    shattered_ppu_3087d548 => camera::crawl_on_set_normal
}
entry! {
    /// Replaces GameLogic `0x308732D4`, see [`camera::base_load_config`].
    shattered_ppu_308732d4 => camera::base_load_config
}
entry! {
    /// Replaces GameLogic `0x30873388`, see [`camera::base_reset`].
    shattered_ppu_30873388 => camera::base_reset
}
entry! {
    /// Replaces GameLogic `0x308750F4`, see [`camera::camera3rd_reset`].
    shattered_ppu_308750f4 => camera::camera3rd_reset
}
entry! {
    /// Replaces GameLogic `0x30879FC0`, see [`camera::loose_reset`].
    shattered_ppu_30879fc0 => camera::loose_reset
}
entry! {
    /// Replaces GameLogic `0x3087A634`, see [`camera::transition_reset`].
    shattered_ppu_3087a634 => camera::transition_reset
}
entry! {
    /// Replaces GameLogic `0x30871F10`, see [`camera::base_focus_offset`].
    shattered_ppu_30871f10 => camera::base_focus_offset
}
entry! {
    /// Replaces GameLogic `0x308FC858`, see [`camera::camera3rd_crawl_focus_offset`].
    shattered_ppu_308fc858 => camera::camera3rd_crawl_focus_offset
}
entry! {
    /// Replaces GameLogic `0x30871860`, see [`camera::base_replace_five`].
    shattered_ppu_30871860 => camera::base_replace_five
}
entry! {
    /// Replaces GameLogic `0x30881F7C`, see [`camera::crawl_drop_start`].
    shattered_ppu_30881f7c => camera::crawl_drop_start
}
entry! {
    /// Replaces GameLogic `0x308FD7B8`, see [`camera::finisher_no`].
    shattered_ppu_308fd7b8 => camera::finisher_no
}
entry! {
    /// Replaces GameLogic `0x30753DB8`, see [`input::base_add_binding`].
    shattered_ppu_30753db8 => input::base_add_binding
}
entry! {
    /// Replaces GameLogic `0x307550C4`, see [`input::base_add_binding_group`].
    shattered_ppu_307550c4 => input::base_add_binding_group
}
entry! {
    /// Replaces GameLogic `0x30753E78`, see [`input::base_set_entry_mask`].
    shattered_ppu_30753e78 => input::base_set_entry_mask
}
entry! {
    /// Replaces GameLogic `0x30755830`, see [`input::base_clear_gameplay_bindings`].
    shattered_ppu_30755830 => input::base_clear_gameplay_bindings
}
entry! {
    /// Replaces GameLogic `0x30754C40`, see [`input::base_build_button_token`].
    shattered_ppu_30754c40 => input::base_build_button_token
}
entry! {
    /// Replaces GameLogic `0x30754BC0`, see [`input::base_release_pads`].
    shattered_ppu_30754bc0 => input::base_release_pads
}
entry! {
    /// Replaces GameLogic `0x30754C0C`, see [`input::base_binding_value`].
    shattered_ppu_30754c0c => input::base_binding_value
}
entry! {
    /// Replaces GameLogic `0x30752760`, see [`input::menu_button_token`].
    shattered_ppu_30752760 => input::menu_button_token
}
entry! {
    /// Replaces GameLogic `0x30844868`, see [`input::menu_button_token`].
    shattered_ppu_30844868 => input::menu_button_token
}
entry! {
    /// Replaces GameLogic `0x307527A4`, see [`input::menu_pad_has_input`].
    shattered_ppu_307527a4 => input::menu_pad_has_input
}
entry! {
    /// Replaces GameLogic `0x30751E58`, see [`input::main_set_entry_masks`].
    shattered_ppu_30751e58 => input::main_set_entry_masks
}
entry! {
    /// Replaces GameLogic `0x308433CC`, see [`input::game_set_entry_masks`].
    shattered_ppu_308433cc => input::game_set_entry_masks
}
entry! {
    /// Replaces GameLogic `0x30844A98`, see [`input::game_map_gameplay_input`].
    shattered_ppu_30844a98 => input::game_map_gameplay_input
}

entry! {
    /// Replaces GameLogic `0x308F4EA8`, see [`progression::load_progress_records`].
    shattered_ppu_308f4ea8 => progression::load_progress_records
}
entry! {
    /// Replaces GameLogic `0x308F4FE4`, see [`progression::store_progress_records`].
    shattered_ppu_308f4fe4 => progression::store_progress_records
}
entry! {
    /// Replaces GameLogic `0x308F63E8`, see [`progression::sync_all_records`].
    shattered_ppu_308f63e8 => progression::sync_all_records
}
entry! {
    /// Replaces GameLogic `0x308F6C10`, see [`progression::set_tracked`].
    shattered_ppu_308f6c10 => progression::set_tracked
}
entry! {
    /// Replaces GameLogic `0x308F6C74`, see [`progression::is_tracked`].
    shattered_ppu_308f6c74 => progression::is_tracked
}
entry! {
    /// Replaces GameLogic `0x308F6CAC`, see [`progression::is_tracked_here`].
    shattered_ppu_308f6cac => progression::is_tracked_here
}
entry! {
    /// Replaces GameLogic `0x308F6DC0`, see [`progression::reset_level`].
    shattered_ppu_308f6dc0 => progression::reset_level
}
entry! {
    /// Replaces GameLogic `0x308F62C0`, see [`progression::is_character_upgrade`].
    shattered_ppu_308f62c0 => progression::is_character_upgrade
}
entry! {
    /// Replaces GameLogic `0x308F69C4`, see [`progression::upgrade_tier`].
    shattered_ppu_308f69c4 => progression::upgrade_tier
}
calling_entry! {
    /// Replaces GameLogic `0x308F73D0`, see [`progression::set_challenge_state`].
    shattered_ppu_308f73d0 => progression::set_challenge_state
}
calling_entry! {
    /// Replaces GameLogic `0x308F88A4`, see [`progression::on_message`].
    shattered_ppu_308f88a4 => progression::on_message
}
calling_entry! {
    /// Replaces GameLogic `0x308F869C`, see [`progression::update`].
    shattered_ppu_308f869c => progression::update
}
calling_entry! {
    /// Replaces GameLogic `0x308F7008`, see [`progression::commit_records`].
    shattered_ppu_308f7008 => progression::commit_records
}
calling_entry! {
    /// Replaces GameLogic `0x308F70C8`, see [`progression::revert_records`].
    shattered_ppu_308f70c8 => progression::revert_records
}
calling_entry! {
    /// Replaces GameLogic `0x308F50D4`, see [`progression::export_records`].
    shattered_ppu_308f50d4 => progression::export_records
}
calling_entry! {
    /// Replaces GameLogic `0x308F7E1C`, see [`progression::load_save`].
    shattered_ppu_308f7e1c => progression::load_save
}
calling_entry! {
    /// Replaces GameLogic `0x308F71E0`, see [`progression::reset_all`].
    shattered_ppu_308f71e0 => progression::reset_all
}
calling_entry! {
    /// Replaces GameLogic `0x308F97E0`, see [`progression::award_gallery`].
    shattered_ppu_308f97e0 => progression::award_gallery
}
calling_entry! {
    /// Replaces GameLogic `0x30427608`, see [`progression::award_videos`].
    shattered_ppu_30427608 => progression::award_videos
}
calling_entry! {
    /// Replaces GameLogic `0x308F5430`, see [`progression::format_progress`].
    shattered_ppu_308f5430 => progression::format_progress
}
calling_entry! {
    /// Replaces GameLogic `0x308F4E40`, see [`progression::send_cancel_all_timers`].
    shattered_ppu_308f4e40 => progression::send_cancel_all_timers
}
calling_entry! {
    /// Replaces GameLogic `0x308F5174`, see [`progression::send_add_progress`].
    shattered_ppu_308f5174 => progression::send_add_progress
}
calling_entry! {
    /// Replaces GameLogic `0x308F5214`, see [`progression::send_reset_progress`].
    shattered_ppu_308f5214 => progression::send_reset_progress
}
calling_entry! {
    /// Replaces GameLogic `0x308F5310`, see [`progression::send_set_state`].
    shattered_ppu_308f5310 => progression::send_set_state
}
calling_entry! {
    /// Replaces GameLogic `0x308F53BC`, see [`progression::send_end_timer`].
    shattered_ppu_308f53bc => progression::send_end_timer
}
calling_entry! {
    /// Replaces GameLogic `0x308F6AB4`, see [`progression::send_pause_timer`].
    shattered_ppu_308f6ab4 => progression::send_pause_timer
}
calling_entry! {
    /// Replaces GameLogic `0x308F6B28`, see [`progression::send_reset_timer`].
    shattered_ppu_308f6b28 => progression::send_reset_timer
}
calling_entry! {
    /// Replaces GameLogic `0x308F6B9C`, see [`progression::send_cancel_timer`].
    shattered_ppu_308f6b9c => progression::send_cancel_timer
}
calling_entry! {
    /// Replaces GameLogic `0x308F6D20`, see [`progression::send_start_timer`].
    shattered_ppu_308f6d20 => progression::send_start_timer
}
calling_entry! {
    /// Replaces GameLogic `0x308F56A4`, see [`progression::send_set_upgrade`].
    shattered_ppu_308f56a4 => progression::send_set_upgrade
}

entry! {
    /// Replaces GameLogic `0x30861958`: f1 = the single at r3 + 0x70.
    shattered_ppu_30861958 => read_scalar
}

fn read_scalar(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.fpr[1] = f64::from_bits(gamelogic::widen_single(memory.read_u32(field(c, 0x70))));
}

entry! {
    /// Replaces GameLogic `0x3075D284`: r3 = bit 1 of the 16-bit word at r3 + 4.
    shattered_ppu_3075d284 => read_flag
}

fn read_flag(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = gamelogic::flag_bit_one(memory.read_u16(field(c, 0x4))).into();
}

entry! {
    /// Replaces GameLogic `0x3084EFC0`: adds one to the word at r3 + 0x350.
    ///
    /// An ordinary load and store, as in the original: not atomic. r9 is left
    /// with the sum before it is cut to 32 bits.
    shattered_ppu_3084efc0 => increment_word
}

fn increment_word(c: &mut PpuContext, memory: &impl GuestMemory) {
    let address = field(c, 0x350);
    let value = memory.read_u32(address);
    memory.write_u32(address, value.wrapping_add(1));
    c.gpr[9] = u64::from(value) + 1;
}

entry! {
    /// Replaces GameLogic `0x3087A820`: copies the single at r3 + 0x1D8 to
    /// r3 + 0x90, through f0, which keeps it.
    ///
    /// The word arrives bit for bit, a signalling NaN included: storing a single
    /// undoes loading it on a PPU, and the recompiled code's compiler removes the
    /// round trip. Only f0 shows the NaN made quiet (see
    /// [`gamelogic::widen_single`]).
    shattered_ppu_3087a820 => copy_scalar
}

fn copy_scalar(c: &mut PpuContext, memory: &impl GuestMemory) {
    let single = memory.read_u32(field(c, 0x1D8));
    c.fpr[0] = f64::from_bits(gamelogic::widen_single(single));
    memory.write_u32(field(c, 0x90), single);
}

/// The game's count of vertical blanks since its last flip.
pub const VBLANK_COUNT: u32 = 0x0070_71E4;

/// Replaces EBOOT `0x24C718`, the vblank handler: adds one to [`VBLANK_COUNT`]
/// with a reservation, and tries again until the store goes through.
///
/// Takes no arguments. On return r3 is 0, r4 the counter's address, r5 the new
/// count, XER's carry is clear, CR0 says "stored", and the reservation is gone
/// (`reserve_value` keeps the count that was read).
///
/// # Safety
/// Both pointers must be valid, and `memory` must meet the conditions of
/// [`RuntimeMemory::new`]. `context` must be the calling thread's own register
/// file. The runtime may look at it during the conditional store, and other
/// threads may clear its `reserve_addr` at any time to break the reservation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_ppu_0024c718(
    context: *mut PpuContext,
    memory: *const RuntimeMemory,
) {
    // SAFETY: the caller's promise.
    let memory = unsafe { &*memory };
    // No `&mut PpuContext` exists while the reservation is open: the compiler
    // could then keep `reserve_addr` in a register, where neither the runtime
    // nor a thread breaking the reservation would see or change it.
    // SAFETY: the pointers are valid, and the field is aligned for an atomic.
    let reserve_addr = unsafe { AtomicU64::from_ptr(&raw mut (*context).reserve_addr) };
    let reserve_value = unsafe { &raw mut (*context).reserve_value };
    let count = loop {
        let seen = memory.read_u32(VBLANK_COUNT);
        reserve_addr.store(VBLANK_COUNT.into(), Atomic::Relaxed);
        // SAFETY: valid, and only this thread writes this field.
        unsafe { reserve_value.write(seen.into()) };
        let count = seen.wrapping_add(1);
        let stored = reserve_addr.load(Atomic::Relaxed) == u64::from(VBLANK_COUNT)
            && memory.store_conditional_u32(VBLANK_COUNT, seen, count);
        reserve_addr.store(0, Atomic::Relaxed);
        if stored {
            break count;
        }
    };
    // SAFETY: the reservation is closed, so the registers are this thread's alone.
    let c = unsafe { &mut *context };
    c.gpr[3] = 0;
    c.gpr[4] = VBLANK_COUNT.into();
    c.gpr[5] = count.into();
    c.xer &= !(1 << 29); // neither addition carries
    c.set_cr0(Ordering::Equal);
}

entry! {
    /// Replaces GameLogic `0x308BBED0`, see [`streaming::get_checkpoint`].
    shattered_ppu_308bbed0 => streaming::get_checkpoint
}
entry! {
    /// Replaces GameLogic `0x308BC664`, see [`streaming::get_checkpoint_or_zero`].
    shattered_ppu_308bc664 => streaming::get_checkpoint_or_zero
}
entry! {
    /// Replaces GameLogic `0x308BBEF8`, see [`streaming::has_checkpoint`].
    shattered_ppu_308bbef8 => streaming::has_checkpoint
}
entry! {
    /// Replaces GameLogic `0x308BBEB8`, see [`streaming::set_main_control`].
    shattered_ppu_308bbeb8 => streaming::set_main_control
}
entry! {
    /// Replaces GameLogic `0x308BBF44`, see [`streaming::set_hud_flag`].
    shattered_ppu_308bbf44 => streaming::set_hud_flag
}
entry! {
    /// Replaces GameLogic `0x3082FEFC`, see [`streaming::set_level_info`].
    shattered_ppu_3082fefc => streaming::set_level_info
}
entry! {
    /// Replaces GameLogic `0x3084C9D4`, see [`streaming::clear_stats`].
    shattered_ppu_3084c9d4 => streaming::clear_stats
}
entry! {
    /// Replaces GameLogic `0x3084D188`, see [`streaming::store_checkpoint_stats`].
    shattered_ppu_3084d188 => streaming::store_checkpoint_stats
}
entry! {
    /// Replaces GameLogic `0x3084D8D4`, see [`streaming::store_both_stats`].
    shattered_ppu_3084d8d4 => streaming::store_both_stats
}
entry! {
    /// Replaces GameLogic `0x3084D048`, see [`streaming::restore_checkpoint_stats`].
    shattered_ppu_3084d048 => streaming::restore_checkpoint_stats
}
entry! {
    /// Replaces GameLogic `0x3084CE6C`, see [`streaming::restore_level_stats`].
    shattered_ppu_3084ce6c => streaming::restore_level_stats
}
calling_entry! {
    /// Replaces GameLogic `0x307355D4`, see [`streaming::on_message`].
    shattered_ppu_307355d4 => streaming::on_message
}
calling_entry! {
    /// Replaces GameLogic `0x307341E8`, see [`streaming::enter_zone`].
    shattered_ppu_307341e8 => streaming::enter_zone
}
calling_entry! {
    /// Replaces GameLogic `0x3073384C`, see [`streaming::start_loads`].
    shattered_ppu_3073384c => streaming::start_loads
}
calling_entry! {
    /// Replaces GameLogic `0x307347EC`, see [`streaming::on_package_loaded`].
    shattered_ppu_307347ec => streaming::on_package_loaded
}
calling_entry! {
    /// Replaces GameLogic `0x308BC77C`, see [`streaming::set_checkpoint`].
    shattered_ppu_308bc77c => streaming::set_checkpoint
}
calling_entry! {
    /// Replaces GameLogic `0x308BCE08`, see [`streaming::checkpoint_for_area`].
    shattered_ppu_308bce08 => streaming::checkpoint_for_area
}
calling_entry! {
    /// Replaces GameLogic `0x308BBFE4`, see [`streaming::update_triggers`].
    shattered_ppu_308bbfe4 => streaming::update_triggers
}
calling_entry! {
    /// Replaces GameLogic `0x308BC1CC`, see [`streaming::remove_triggers`].
    shattered_ppu_308bc1cc => streaming::remove_triggers
}
calling_entry! {
    /// Replaces GameLogic `0x308BC29C`, see [`streaming::update_range_objects`].
    shattered_ppu_308bc29c => streaming::update_range_objects
}
calling_entry! {
    /// Replaces GameLogic `0x30830D4C`, see [`streaming::set_start`].
    shattered_ppu_30830d4c => streaming::set_start
}
calling_entry! {
    /// Replaces GameLogic `0x308BC594`, see [`streaming::restart_level`].
    shattered_ppu_308bc594 => streaming::restart_level
}
calling_entry! {
    /// Replaces GameLogic `0x308BC6A4`, see [`streaming::reset_checkpoints`].
    shattered_ppu_308bc6a4 => streaming::reset_checkpoints
}
calling_entry! {
    /// Replaces GameLogic `0x3083428C`, see [`streaming::reload_checkpoint`].
    shattered_ppu_3083428c => streaming::reload_checkpoint
}
calling_entry! {
    /// Replaces GameLogic `0x308BBCF0`, see [`streaming::send_checkpoint_reached`].
    shattered_ppu_308bbcf0 => streaming::send_checkpoint_reached
}
calling_entry! {
    /// Replaces GameLogic `0x308BBD64`, see [`streaming::broadcast_checkpoint`].
    shattered_ppu_308bbd64 => streaming::broadcast_checkpoint
}

entry! {
    /// Replaces EBOOT `0x4BA4AC`, see [`blocks::memcpy`].
    shattered_ppu_004ba4ac => blocks::memcpy
}
entry! {
    /// Replaces EBOOT `0x4DECCC`, see [`blocks::memset`].
    shattered_ppu_004deccc => blocks::memset
}
entry! {
    /// Replaces EBOOT `0x4DEDA0`, see [`blocks::memcmp`].
    shattered_ppu_004deda0 => blocks::memcmp
}
entry! {
    /// Replaces EBOOT `0x4D522C`, see [`strings::strcpy`].
    shattered_ppu_004d522c => strings::strcpy
}
entry! {
    /// Replaces EBOOT `0x4D5640`, see [`strings::strncpy`].
    shattered_ppu_004d5640 => strings::strncpy
}
entry! {
    /// Replaces EBOOT `0x4D50D8`, see [`strings::strcmp`].
    shattered_ppu_004d50d8 => strings::strcmp
}
entry! {
    /// Replaces EBOOT `0x4D547C`, see [`strings::strncmp`].
    shattered_ppu_004d547c => strings::strncmp
}
entry! {
    /// Replaces EBOOT `0x4BF8EC`, see [`strings::wcslen`].
    shattered_ppu_004bf8ec => strings::wcslen
}
entry! {
    /// Replaces EBOOT `0x2ACB48`, see [`pad::convert_pad_data`].
    shattered_ppu_002acb48 => pad::convert_pad_data
}

/// Replaces EBOOT `0x474FF0`, see [`clock::measure_frame_time`].
///
/// # Safety
/// All pointers must be valid, `context` must be the calling thread's own and not
/// be in use elsewhere (but for the system call this makes, which gets it), and
/// `memory` must meet the conditions of [`RuntimeMemory::new`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_ppu_00474ff0(
    context: *mut PpuContext,
    memory: *const RuntimeMemory,
    system: *const SystemOps,
) {
    // SAFETY: the caller's promise.
    let (context, memory, system) = unsafe { (&mut *context, *memory, &*system) };
    clock::measure_frame_time(context, &memory, system);
}
calling_entry! {
    /// Replaces GameLogic `0x30871438`, see [`camera::read_stick`].
    shattered_ppu_30871438 => camera::read_stick
}
calling_entry! {
    /// Replaces GameLogic `0x30874FD0`, see [`camera::camera3rd_yaw_to`].
    shattered_ppu_30874fd0 => camera::camera3rd_yaw_to
}
calling_entry! {
    /// Replaces GameLogic `0x3087500C`, see [`camera::camera3rd_pitch_to`].
    shattered_ppu_3087500c => camera::camera3rd_pitch_to
}
calling_entry! {
    /// Replaces GameLogic `0x30877144`, see [`camera::camera3rd_orient_to`].
    shattered_ppu_30877144 => camera::camera3rd_orient_to
}
calling_entry! {
    /// Replaces GameLogic `0x30877364`, see [`camera::camera3rd_take_input`].
    shattered_ppu_30877364 => camera::camera3rd_take_input
}
calling_entry! {
    /// Replaces GameLogic `0x30877908`, see [`camera::camera3rd_set_orientation`].
    shattered_ppu_30877908 => camera::camera3rd_set_orientation
}
calling_entry! {
    /// Replaces GameLogic `0x30878130`, see [`camera::camera3rd_track`].
    shattered_ppu_30878130 => camera::camera3rd_track
}
calling_entry! {
    /// Replaces GameLogic `0x30876854`, see [`camera::camera3rd_follow_yaw`].
    shattered_ppu_30876854 => camera::camera3rd_follow_yaw
}
calling_entry! {
    /// Replaces GameLogic `0x30876A98`, see [`camera::camera3rd_follow_pitch`].
    shattered_ppu_30876a98 => camera::camera3rd_follow_pitch
}
calling_entry! {
    /// Replaces GameLogic `0x308764A8`, see [`camera::camera3rd_roll`].
    shattered_ppu_308764a8 => camera::camera3rd_roll
}
calling_entry! {
    /// Replaces GameLogic `0x30876C5C`, see [`camera::camera3rd_load_config`].
    shattered_ppu_30876c5c => camera::camera3rd_load_config
}
calling_entry! {
    /// Replaces GameLogic `0x30877C00`, see [`camera::camera3rd_on_message`].
    shattered_ppu_30877c00 => camera::camera3rd_on_message
}
calling_entry! {
    /// Replaces GameLogic `0x30878394`, see [`camera::camera3rd_update`].
    shattered_ppu_30878394 => camera::camera3rd_update
}
calling_entry! {
    /// Replaces GameLogic `0x30878D90`, see [`camera::combat_on_message`].
    shattered_ppu_30878d90 => camera::combat_on_message
}
calling_entry! {
    /// Replaces GameLogic `0x308793D8`, see [`camera::combat_update`].
    shattered_ppu_308793d8 => camera::combat_update
}
calling_entry! {
    /// Replaces GameLogic `0x3089A144`, see [`camera::rubber_band_on_message`].
    shattered_ppu_3089a144 => camera::rubber_band_on_message
}
calling_entry! {
    /// Replaces GameLogic `0x3089A1BC`, see [`camera::rubber_band_update`].
    shattered_ppu_3089a1bc => camera::rubber_band_update
}
calling_entry! {
    /// Replaces GameLogic `0x3089EB58`, see [`camera::web_swing_update_limits`].
    shattered_ppu_3089eb58 => camera::web_swing_update_limits
}
calling_entry! {
    /// Replaces GameLogic `0x3089F674`, see [`camera::web_swing_update`].
    shattered_ppu_3089f674 => camera::web_swing_update
}
calling_entry! {
    /// Replaces GameLogic `0x308FC568`, see [`camera::camera3rd_crawl_smooth_normal`].
    shattered_ppu_308fc568 => camera::camera3rd_crawl_smooth_normal
}
calling_entry! {
    /// Replaces GameLogic `0x3087DE98`, see [`camera::crawl_align`].
    shattered_ppu_3087de98 => camera::crawl_align
}
calling_entry! {
    /// Replaces GameLogic `0x3087E378`, see [`camera::crawl_start`].
    shattered_ppu_3087e378 => camera::crawl_start
}
calling_entry! {
    /// Replaces GameLogic `0x3087D2C0`, see [`camera::crawl_place`].
    shattered_ppu_3087d2c0 => camera::crawl_place
}
calling_entry! {
    /// Replaces GameLogic `0x3087DC5C`, see [`camera::crawl_aim`].
    shattered_ppu_3087dc5c => camera::crawl_aim
}
calling_entry! {
    /// Replaces GameLogic `0x3087E1D0`, see [`camera::crawl_update`].
    shattered_ppu_3087e1d0 => camera::crawl_update
}
calling_entry! {
    /// Replaces GameLogic `0x3088C6EC`, see [`camera::focus_update`].
    shattered_ppu_3088c6ec => camera::focus_update
}
calling_entry! {
    /// Replaces GameLogic `0x30754320`, see [`input::base_tick`].
    shattered_ppu_30754320 => input::base_tick
}
calling_entry! {
    /// Replaces GameLogic `0x30754CAC`, see [`input::base_on_message`].
    shattered_ppu_30754cac => input::base_on_message
}
calling_entry! {
    /// Replaces GameLogic `0x30753154`, see [`input::menu_on_message`].
    shattered_ppu_30753154 => input::menu_on_message
}
calling_entry! {
    /// Replaces GameLogic `0x30844414`, see [`input::game_on_message`].
    shattered_ppu_30844414 => input::game_on_message
}
calling_entry! {
    /// Replaces GameLogic `0x30753A00`, see [`input::menu_binding_value`].
    shattered_ppu_30753a00 => input::menu_binding_value
}
calling_entry! {
    /// Replaces GameLogic `0x30844890`, see [`input::game_binding_value`].
    shattered_ppu_30844890 => input::game_binding_value
}

entry! {
    /// Replaces EBOOT `0x00094768`, see [`audio::dry_matrix_diagonal`].
    shattered_ppu_00094768 => audio::dry_matrix_diagonal
}
entry! {
    /// Replaces EBOOT `0x000947E0`, see [`audio::wet_vector_fill`].
    shattered_ppu_000947e0 => audio::wet_vector_fill
}
calling_entry! {
    /// Replaces EBOOT `0x00073218`, see [`audio::speaker_pan`].
    shattered_ppu_00073218 => audio::speaker_pan
}
entry! {
    /// Replaces EBOOT `0x000738B8`, see [`audio::curve_evaluate`].
    shattered_ppu_000738b8 => audio::curve_evaluate
}
entry! {
    /// Replaces EBOOT `0x00073848`, see [`audio::blend_paths`].
    shattered_ppu_00073848 => audio::blend_paths
}
entry! {
    /// Replaces EBOOT `0x000720C0`, see [`audio::nearest_portal`].
    shattered_ppu_000720c0 => audio::nearest_portal
}
entry! {
    /// Replaces EBOOT `0x00081AA4`, see [`audio::portal_distances`].
    shattered_ppu_00081aa4 => audio::portal_distances
}
entry! {
    /// Replaces EBOOT `0x00071F50`, see [`audio::find_listener_environment`].
    shattered_ppu_00071f50 => audio::find_listener_environment
}
entry! {
    /// Replaces EBOOT `0x0007E868`, see [`audio::cue_audible_gain`].
    shattered_ppu_0007e868 => audio::cue_audible_gain
}
entry! {
    /// Replaces EBOOT `0x0008A7C0`, see [`audio::stream_gain`].
    shattered_ppu_0008a7c0 => audio::stream_gain
}
entry! {
    /// Replaces EBOOT `0x003E5130`, see [`audio::category_volume`].
    shattered_ppu_003e5130 => audio::category_volume
}
entry! {
    /// Replaces EBOOT `0x0007CD98`, see [`audio::cue_doppler`].
    shattered_ppu_0007cd98 => audio::cue_doppler
}
entry! {
    /// Replaces EBOOT `0x0007CF10`, see [`audio::cue_velocity`].
    shattered_ppu_0007cf10 => audio::cue_velocity
}
entry! {
    /// Replaces EBOOT `0x0007ECC8`, see [`audio::cue_set_velocity`].
    shattered_ppu_0007ecc8 => audio::cue_set_velocity
}
entry! {
    /// Replaces EBOOT `0x0007D238`, see [`audio::cue_pitch_sum`].
    shattered_ppu_0007d238 => audio::cue_pitch_sum
}
calling_entry! {
    /// Replaces EBOOT `0x0007D2D0`, see [`audio::cue_volume_product`].
    shattered_ppu_0007d2d0 => audio::cue_volume_product
}
entry! {
    /// Replaces EBOOT `0x0007D3C0`, see [`audio::envelope_evaluate`].
    shattered_ppu_0007d3c0 => audio::envelope_evaluate
}
entry! {
    /// Replaces EBOOT `0x0007D470`, see [`audio::envelope_pitch_step`].
    shattered_ppu_0007d470 => audio::envelope_pitch_step
}
entry! {
    /// Replaces EBOOT `0x0007D500`, see [`audio::envelope_volume_step`].
    shattered_ppu_0007d500 => audio::envelope_volume_step
}
calling_entry! {
    /// Replaces EBOOT `0x00077768`, see [`audio::cue_fade`].
    shattered_ppu_00077768 => audio::cue_fade
}
calling_entry! {
    /// Replaces EBOOT `0x0008AAD8`, see [`audio::stream_pitch`].
    shattered_ppu_0008aad8 => audio::stream_pitch
}
entry! {
    /// Replaces EBOOT `0x003E519C`, see [`audio::category_pitch`].
    shattered_ppu_003e519c => audio::category_pitch
}
entry! {
    /// Replaces EBOOT `0x0007E4D8`, see [`audio::cue_get_variable`].
    shattered_ppu_0007e4d8 => audio::cue_get_variable
}
entry! {
    /// Replaces EBOOT `0x0007E3B8`, see [`audio::cue_set_variable`].
    shattered_ppu_0007e3b8 => audio::cue_set_variable
}
entry! {
    /// Replaces EBOOT `0x0006F5D0`, see [`audio::find_cue`].
    shattered_ppu_0006f5d0 => audio::find_cue
}
entry! {
    /// Replaces EBOOT `0x0006F4B4`, see [`audio::set_all_volume`].
    shattered_ppu_0006f4b4 => audio::set_all_volume
}
entry! {
    /// Replaces EBOOT `0x0006F388`, see [`audio::set_category_volume`].
    shattered_ppu_0006f388 => audio::set_category_volume
}
entry! {
    /// Replaces EBOOT `0x000709E0`, see [`audio::set_cue_volume`].
    shattered_ppu_000709e0 => audio::set_cue_volume
}
entry! {
    /// Replaces EBOOT `0x00070968`, see [`audio::set_cue_pitch`].
    shattered_ppu_00070968 => audio::set_cue_pitch
}
entry! {
    /// Replaces EBOOT `0x00087A04`, see [`audio::push_volume_pitch`].
    shattered_ppu_00087a04 => audio::push_volume_pitch
}
entry! {
    /// Replaces EBOOT `0x00089C94`, see [`audio::stream_set_98`].
    shattered_ppu_00089c94 => audio::stream_set_98
}
entry! {
    /// Replaces EBOOT `0x00089CB4`, see [`audio::stream_set_9c`].
    shattered_ppu_00089cb4 => audio::stream_set_9c
}
entry! {
    /// Replaces EBOOT `0x00089CD4`, see [`audio::stream_set_a0`].
    shattered_ppu_00089cd4 => audio::stream_set_a0
}
entry! {
    /// Replaces EBOOT `0x00089CF4`, see [`audio::stream_set_b4`].
    shattered_ppu_00089cf4 => audio::stream_set_b4
}
entry! {
    /// Replaces EBOOT `0x00089D14`, see [`audio::stream_set_b8`].
    shattered_ppu_00089d14 => audio::stream_set_b8
}
entry! {
    /// Replaces EBOOT `0x00089D34`, see [`audio::stream_set_bc`].
    shattered_ppu_00089d34 => audio::stream_set_bc
}
entry! {
    /// Replaces EBOOT `0x00089E8C`, see [`audio::select_region`].
    shattered_ppu_00089e8c => audio::select_region
}
entry! {
    /// Replaces EBOOT `0x00096444`, see [`audio::play_position_delta`].
    shattered_ppu_00096444 => audio::play_position_delta
}
entry! {
    /// Replaces EBOOT `0x0008A02C`, see [`audio::next_sync_point`].
    shattered_ppu_0008a02c => audio::next_sync_point
}
entry! {
    /// Replaces EBOOT `0x00090868`, see [`audio::streams_in_step`].
    shattered_ppu_00090868 => audio::streams_in_step
}
entry! {
    /// Replaces EBOOT `0x0008DF60`, see [`audio::voice_priority`].
    shattered_ppu_0008df60 => audio::voice_priority
}
entry! {
    /// Replaces EBOOT `0x005036BC`, see [`audio::route_clear`].
    shattered_ppu_005036bc => audio::route_clear
}
entry! {
    /// Replaces EBOOT `0x00503808`, see [`audio::route_set`].
    shattered_ppu_00503808 => audio::route_set
}
entry! {
    /// Replaces EBOOT `0x0050A160`, see [`audio::spu_image_layout`].
    shattered_ppu_0050a160 => audio::spu_image_layout
}
entry! {
    /// Replaces EBOOT `0x00510644`, see [`audio::clamp_float`].
    shattered_ppu_00510644 => audio::clamp_float
}

/// Declares the entry point of a replacement that also makes system calls.
macro_rules! system_entry {
    ($(#[$doc:meta])* $name:ident => $body:path) => {
        $(#[$doc])*
        ///
        /// # Safety
        /// All pointers must be valid, `memory` must meet the conditions of
        /// [`RuntimeMemory::new`], and `context` must be the calling thread's own
        /// and not be in use elsewhere. The guest code that `calls` runs gets it,
        /// and so do system calls. They may enter this function again.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(
            context: *mut PpuContext, memory: *const RuntimeMemory, calls: *const CallOps, system: *const SystemOps,
        ) {
            // SAFETY: the caller's promise.
            let (context, memory, calls, system) = unsafe { (&mut *context, *memory, *calls, *system) };
            $body(context, &memory, &calls, &system);
        }
    };
}

calling_entry! {
    /// Replaces EBOOT `0x00090380`, see [`audio_mgr::initialize`].
    shattered_ppu_00090380 => audio_mgr::initialize
}
system_entry! {
    /// Replaces EBOOT `0x00090010`, see [`audio_mgr::mixer_thread_run`].
    shattered_ppu_00090010 => audio_mgr::mixer_thread_run
}
system_entry! {
    /// Replaces EBOOT `0x00090194`, see [`audio_mgr::destructor`].
    shattered_ppu_00090194 => audio_mgr::destructor
}
calling_entry! {
    /// Replaces EBOOT `0x00090314`, see [`audio_mgr::deleting_destructor`].
    shattered_ppu_00090314 => audio_mgr::deleting_destructor
}
calling_entry! {
    /// Replaces EBOOT `0x00090358`, see [`audio_mgr::destroy`].
    shattered_ppu_00090358 => audio_mgr::destroy
}
calling_entry! {
    /// Replaces EBOOT `0x00095CF0`, see [`audio_mgr::apply_stream_gains`].
    shattered_ppu_00095cf0 => audio_mgr::apply_stream_gains
}
calling_entry! {
    /// Replaces EBOOT `0x004FBA78`, see [`audio_mgr::configure_port`].
    shattered_ppu_004fba78 => audio_mgr::configure_port
}
calling_entry! {
    /// Replaces EBOOT `0x004FBC60`, see [`audio_mgr::needed_memory`].
    shattered_ppu_004fbc60 => audio_mgr::needed_memory
}
system_entry! {
    /// Replaces EBOOT `0x004FDA6C`, see [`audio_mgr::signal_spu`].
    shattered_ppu_004fda6c => audio_mgr::signal_spu
}
system_entry! {
    /// Replaces EBOOT `0x004FBF40`, see [`audio_mgr::generate_callbacks`].
    shattered_ppu_004fbf40 => audio_mgr::generate_callbacks
}

// ==== the audio device ========================================================

/// The game's `cellAudio` and the host's device meet here. There is one, as there
/// was one on the PS3.
static AUDIO: AudioOutput = AudioOutput::new(RINGS);

/// The library's result: 0, or one of its error codes.
fn code(result: Result<(), Error>) -> u32 {
    result.map_or_else(|error| error as u32, |()| 0)
}

/// `cellAudioInit`, see [`AudioOutput::init`].
#[unsafe(no_mangle)]
pub extern "C" fn shattered_audio_init() -> u32 {
    code(AUDIO.init())
}
/// `cellAudioQuit`, see [`AudioOutput::quit`].
#[unsafe(no_mangle)]
pub extern "C" fn shattered_audio_quit() -> u32 {
    code(AUDIO.quit())
}
/// `cellAudioPortOpen`, see [`AudioOutput::port_open`]. Both are guest addresses.
///
/// # Safety
/// `memory` must be valid and meet the conditions of [`RuntimeMemory::new`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_audio_port_open(memory: *const RuntimeMemory, parameters: u32, number: u32) -> u32 {
    // SAFETY: the caller's promise.
    code(AUDIO.port_open(unsafe { &*memory }, parameters, number))
}
/// `cellAudioGetPortConfig`, see [`AudioOutput::port_config`]. `config` is a guest
/// address.
///
/// # Safety
/// `memory` must be valid and meet the conditions of [`RuntimeMemory::new`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_audio_port_config(memory: *const RuntimeMemory, number: u32, config: u32) -> u32 {
    // SAFETY: the caller's promise.
    code(AUDIO.port_config(unsafe { &*memory }, number, config))
}
/// `cellAudioPortStart`, see [`AudioOutput::port_start`].
#[unsafe(no_mangle)]
pub extern "C" fn shattered_audio_port_start(number: u32) -> u32 {
    code(AUDIO.port_start(number))
}
/// `cellAudioPortStop`, see [`AudioOutput::port_stop`].
#[unsafe(no_mangle)]
pub extern "C" fn shattered_audio_port_stop(number: u32) -> u32 {
    code(AUDIO.port_stop(number))
}
/// `cellAudioPortClose`, see [`AudioOutput::port_close`].
#[unsafe(no_mangle)]
pub extern "C" fn shattered_audio_port_close(number: u32) -> u32 {
    code(AUDIO.port_close(number))
}

/// Takes the next block out of the rings if it is due, see [`AudioOutput::pump`].
/// Returns how many nanoseconds to sleep before the next call: 0 for none.
///
/// # Safety
/// `memory` must be valid and meet the conditions of [`RuntimeMemory::new`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_audio_pump(memory: *const RuntimeMemory, now: u64) -> u64 {
    // SAFETY: the caller's promise.
    match AUDIO.pump(unsafe { &*memory }, now) {
        Pumped::Mixed | Pumped::LeftOut => 0,
        Pumped::SleepUntil(due) => due.saturating_sub(now),
    }
}
/// Fills `out` with `frames` pairs of samples, see [`AudioOutput::read`].
///
/// # Safety
/// `out` must be a buffer of `2 * frames` singles that nobody else uses meanwhile.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_audio_read(out: *mut f32, frames: u32) -> u32 {
    if frames == 0 {
        return 0;
    }
    // SAFETY: the caller's promise.
    AUDIO.read(unsafe { std::slice::from_raw_parts_mut(out, 2 * frames as usize) }) as u32
}
/// Says whether there is a device, see [`AudioOutput::set_device`].
#[unsafe(no_mangle)]
pub extern "C" fn shattered_audio_set_device(present: i32) {
    AUDIO.set_device(present != 0);
}
/// How many blocks came out of the rings, see [`AudioOutput::blocks`].
#[unsafe(no_mangle)]
pub extern "C" fn shattered_audio_blocks() -> u64 {
    AUDIO.blocks()
}
/// The loudest sample since the last call, see [`AudioOutput::take_peak`].
#[unsafe(no_mangle)]
pub extern "C" fn shattered_audio_take_peak() -> f32 {
    AUDIO.take_peak()
}

// Combat, its messages, and what the level counts of it.
entry! {
    /// Replaces GameLogic `0x3050E1B4`, see [`combat::apply_modifier`].
    shattered_ppu_3050e1b4 => combat::apply_modifier
}
entry! {
    /// Replaces GameLogic `0x304DAD04`, see [`combat::scale_damage`].
    shattered_ppu_304dad04 => combat::scale_damage
}
entry! {
    /// Replaces GameLogic `0x307CD558`, see [`combat::begin_round`].
    shattered_ppu_307cd558 => combat::begin_round
}
entry! {
    /// Replaces GameLogic `0x304DAD34`, see [`combat::round_value`].
    shattered_ppu_304dad34 => combat::round_value
}
entry! {
    /// Replaces GameLogic `0x307CCF04`, see [`combat::one_shot_value`].
    shattered_ppu_307ccf04 => combat::one_shot_value
}
entry! {
    /// Replaces GameLogic `0x307CCEC8`, see [`combat::pick_attack`].
    shattered_ppu_307ccec8 => combat::pick_attack
}
entry! {
    /// Replaces GameLogic `0x3084CAF8`, see [`messaging::best_rank`].
    shattered_ppu_3084caf8 => messaging::best_rank
}
entry! {
    /// Replaces GameLogic `0x3084CAD4`, see [`messaging::set_combo_handle`].
    shattered_ppu_3084cad4 => messaging::set_combo_handle
}
entry! {
    /// Replaces GameLogic `0x3084CD18`, see [`combat::clear_block`].
    shattered_ppu_3084cd18 => combat::clear_block
}
entry! {
    /// Replaces GameLogic `0x3084DAC8`, see [`combat::reset_stats`].
    shattered_ppu_3084dac8 => combat::reset_stats
}
entry! {
    /// Replaces GameLogic `0x3084D350`, see [`combat::store_essence`].
    shattered_ppu_3084d350 => combat::store_essence
}
entry! {
    /// Replaces GameLogic `0x30787458`, see [`messaging::current_state`].
    shattered_ppu_30787458 => messaging::current_state
}
entry! {
    /// Replaces GameLogic `0x30787450`, see [`messaging::requested_state`].
    shattered_ppu_30787450 => messaging::requested_state
}
entry! {
    /// Replaces GameLogic `0x307874E0`, see [`messaging::requested_state`].
    shattered_ppu_307874e0 => messaging::requested_state
}
calling_entry! {
    /// Replaces GameLogic `0x307CF3C8`, see [`combat::scorpion_on_hit`].
    shattered_ppu_307cf3c8 => combat::scorpion_on_hit
}
calling_entry! {
    /// Replaces GameLogic `0x307CD3F0`, see [`combat::count_damage`].
    shattered_ppu_307cd3f0 => combat::count_damage
}
calling_entry! {
    /// Replaces GameLogic `0x304E8268`, see [`combat::scorpion_base_on_hit`].
    shattered_ppu_304e8268 => combat::scorpion_base_on_hit
}
calling_entry! {
    /// Replaces GameLogic `0x304DAEE4`, see [`combat::send_around`].
    shattered_ppu_304daee4 => combat::send_around
}
calling_entry! {
    /// Replaces GameLogic `0x304679A0`, see [`messaging::scorer_on_message`].
    shattered_ppu_304679a0 => messaging::scorer_on_message
}
calling_entry! {
    /// Replaces GameLogic `0x304678B4`, see [`messaging::finish_sequence`].
    shattered_ppu_304678b4 => messaging::finish_sequence
}
calling_entry! {
    /// Replaces GameLogic `0x30466F08`, see [`messaging::push_move`].
    shattered_ppu_30466f08 => messaging::push_move
}
calling_entry! {
    /// Replaces GameLogic `0x30466F74`, see [`messaging::clear_sequence`].
    shattered_ppu_30466f74 => messaging::clear_sequence
}
calling_entry! {
    /// Replaces GameLogic `0x30466FDC`, see [`messaging::score_sequence`].
    shattered_ppu_30466fdc => messaging::score_sequence
}
calling_entry! {
    /// Replaces GameLogic `0x30467044`, see [`messaging::reset_weights`].
    shattered_ppu_30467044 => messaging::reset_weights
}
calling_entry! {
    /// Replaces GameLogic `0x30467294`, see [`messaging::mark_landed`].
    shattered_ppu_30467294 => messaging::mark_landed
}
calling_entry! {
    /// Replaces GameLogic `0x30463DB0`, see [`messaging::end_combo`].
    shattered_ppu_30463db0 => messaging::end_combo
}
calling_entry! {
    /// Replaces GameLogic `0x30464284`, see [`messaging::refresh_combo`].
    shattered_ppu_30464284 => messaging::refresh_combo
}
calling_entry! {
    /// Replaces GameLogic `0x304651E8`, see [`messaging::meter_on_message`].
    shattered_ppu_304651e8 => messaging::meter_on_message
}
calling_entry! {
    /// Replaces GameLogic `0x3046455C`, see [`messaging::is_move_blocked`].
    shattered_ppu_3046455c => messaging::is_move_blocked
}
calling_entry! {
    /// Replaces GameLogic `0x3084CB28`, see [`messaging::update_rank`].
    shattered_ppu_3084cb28 => messaging::update_rank
}
calling_entry! {
    /// Replaces GameLogic `0x3084DDCC`, see [`messaging::land_hit`].
    shattered_ppu_3084ddcc => messaging::land_hit
}
calling_entry! {
    /// Replaces GameLogic `0x3084D370`, see [`combat::collect_emblem`].
    shattered_ppu_3084d370 => combat::collect_emblem
}
calling_entry! {
    /// Replaces GameLogic `0x306B20C0`, see [`combat::damage_metro`].
    shattered_ppu_306b20c0 => combat::damage_metro
}
calling_entry! {
    /// Replaces GameLogic `0x3018C620`, see [`combat::is_attacker_allowed`].
    shattered_ppu_3018c620 => combat::is_attacker_allowed
}
calling_entry! {
    /// Replaces GameLogic `0x30244F50`, see [`combat::sand_on_hit`].
    shattered_ppu_30244f50 => combat::sand_on_hit
}
calling_entry! {
    /// Replaces GameLogic `0x30244B70`, see [`combat::refresh_sand`].
    shattered_ppu_30244b70 => combat::refresh_sand
}
calling_entry! {
    /// Replaces GameLogic `0x3024ADD4`, see [`combat::heavy_sand_on_hit`].
    shattered_ppu_3024add4 => combat::heavy_sand_on_hit
}
calling_entry! {
    /// Replaces GameLogic `0x309569F0`, see [`combat::hero_on_hit`].
    shattered_ppu_309569f0 => combat::hero_on_hit
}
calling_entry! {
    /// Replaces GameLogic `0x30207618`, see [`combat::worker_on_hit`].
    shattered_ppu_30207618 => combat::worker_on_hit
}
calling_entry! {
    /// Replaces GameLogic `0x304F8364`, see [`combat::survivor_on_hit`].
    shattered_ppu_304f8364 => combat::survivor_on_hit
}
calling_entry! {
    /// Replaces GameLogic `0x307873F4`, see [`messaging::set_state`].
    shattered_ppu_307873f4 => messaging::set_state
}
calling_entry! {
    /// Replaces GameLogic `0x307872C4`, see [`messaging::state_on_message`].
    shattered_ppu_307872c4 => messaging::state_on_message
}
