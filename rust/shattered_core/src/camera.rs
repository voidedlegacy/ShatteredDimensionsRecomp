//! The game's cameras: angles, distances, following, aiming, and what they do
//! on every frame.
//!
//! A camera is an object in guest memory, and stays there: the port's mouse
//! writes yaw and pitch into it, and other classes read it. The functions at the
//! top call nothing. They take its address, for whoever calls them from Rust.
//! [`Caller`]'s methods here are the ones that use the engine, which can change a
//! camera in the middle of any call: nothing of it is kept across one. The entry
//! points at the end take their arguments from the registers.
//!
//! The port puts its mouse around the updates, in the function table. So a call
//! that is direct in the original is a plain call here, and one through a table
//! still goes through it: otherwise the mouse would count twice, or never.
//!
//! Scratch registers are not reproduced: no caller reads them.
//! Results and memory are the originals' to the last bit, NaNs included, so the
//! order of operands matters here, and so does every rounding. So does the way a
//! single is copied (see [`copy_single`]). Angles come from the game's own `sinf`
//! and the like, which differ from the host's.
//!
//! The rules: `docs/wave2_camera_input.md`.
#![allow(clippy::neg_cmp_op_on_partial_ord, reason = "a NaN has to go the original's way")]

use crate::caller::{Caller, Engine, Frame, NO_HANDLE};
use crate::float::{add, div, mul, mul_add, mul_sub, single, sqrt, sub};
use crate::gamelogic::{copy_single, read_single, write_single};
use crate::guest::{GuestCalls, GuestMemory, PpuContext};

/// All cameras.
mod base {
    pub const PREFAB: u32 = 0x4;
    /// The handle of whom it looks at.
    pub const TARGET: u32 = 0x40;
    pub const TARGET_OFFSET: u32 = 0x44;
    pub const FOCUS_OFFSET: u32 = 0x50;
    pub const BONE_OF_FIVE: u32 = 0x88;
    pub const BLEND_TIME: u32 = 0x90;
    /// The control points of the orientation's ease.
    pub const EASE_A: u32 = 0x94;
    pub const EASE_B: u32 = 0x98;
}

/// `Camera3rd` and the classes derived from it.
mod third {
    pub const TARGET_POSITION: u32 = 0x164;
    pub const TARGET_BASIS: u32 = 0x170;
    pub const TARGET_FORWARD: u32 = 0x188;
    pub const POSITION: u32 = 0x194;
    /// Right, up and forward.
    pub const BASIS: u32 = 0x1A0;
    pub const UP: u32 = 0x1AC;
    pub const FORWARD: u32 = 0x1B8;
    /// The target's, if `OWN_VELOCITY` says so.
    pub const VELOCITY: u32 = 0x1C4;
    pub const DISTANCE: u32 = 0x1D0;
    pub const HEIGHT: u32 = 0x1E8;
    /// Where the pitch goes by itself, downwards.
    pub const REST_PITCH: u32 = 0x1F0;
    pub const REST_ROLL: u32 = 0x1F4;
    pub const PITCH_MIN: u32 = 0x1F8;
    pub const PITCH_MAX: u32 = 0x1FC;
    /// How fast the stick turns it: yaw, then pitch.
    pub const SPEEDS: u32 = 0x200;
    /// How fast it gets there, 0 for at once.
    pub const ACCELERATIONS: u32 = 0x208;
    pub const YAW_FOLLOW: u32 = 0x214;
    pub const PITCH_FOLLOW: u32 = 0x218;
    pub const AIM_YAW: u32 = 0x21C;
    pub const FOLLOW_DELAY: u32 = 0x224;
    pub const ROLL_AMPLITUDE: u32 = 0x228;
    pub const ROLL_GAIN: u32 = 0x22C;
    pub const FLAGS: u32 = 0x230;
    pub const ORBIT_BASIS: u32 = 0x238;
    pub const ORBIT_UP: u32 = 0x244;
    pub const ORBIT_FORWARD: u32 = 0x250;
    /// Where the ease starts, where it goes, and where it is: yaw, pitch and
    /// roll, one after the other.
    pub const START: u32 = 0x25C;
    pub const TARGET: u32 = 0x268;
    pub const YAW: u32 = 0x274;
    pub const PITCH: u32 = 0x278;
    pub const YAW_VELOCITY: u32 = 0x280;
    pub const PITCH_VELOCITY: u32 = 0x284;
    pub const EASE_TIME: u32 = 0x288;
    pub const EASE_RATE: u32 = 0x28C;
    pub const ROLL: u32 = 0x294;
    /// Until then it does not turn by itself.
    pub const FOLLOW_WAIT: u32 = 0x298;
    /// How long the button to look ahead is down, or less than 0.
    pub const RECENTER_TIME: u32 = 0x29C;
    /// It looks at an object for a while: pitch, yaw, speed, time, handle, and
    /// whether the stick ends that.
    pub const TRACK_PITCH: u32 = 0x2A4;
    pub const TRACK_YAW: u32 = 0x2A8;
    pub const TRACK_SPEED: u32 = 0x2AC;
    pub const TRACK_TIME: u32 = 0x2B0;
    pub const TRACK_ENTITY: u32 = 0x2B4;
    pub const TRACK_STICK_ENDS: u32 = 0x2B8;
    /// The ease is running. With `ORIENT_LOCKED`, input does nothing meanwhile.
    pub const ORIENT_ACTIVE: u32 = 0x2BC;
    pub const KEEPS_PITCH: u32 = 0x2BD;
    pub const ORIENT_LOCKED: u32 = 0x2BE;
    pub const OWN_VELOCITY: u32 = 0x2C0;

    /// [`FLAGS`]: a target that stands still does not turn the camera.
    pub const STILL_KEEPS_YAW: u32 = 1 << 24;
    pub const STILL_KEEPS_PITCH: u32 = 1 << 23;
    /// The target's basis is made upright.
    pub const UPRIGHT: u32 = 1 << 25;
    /// Aiming at an enemy leaves the pitch alone.
    pub const AIM_KEEPS_PITCH: u32 = 1 << 29;
}

/// `Camera3rdCombat`.
mod combat {
    pub const DISTANCE_FAR: u32 = 0x2D0;
    /// How long the stick stops it from aiming, and from moving back.
    pub const AIM_WAIT: u32 = 0x2D8;
    pub const DISTANCE_WAIT: u32 = 0x2DC;
    pub const NEAR: u32 = 0x2E4;
    pub const FAR: u32 = 0x2E8;
    pub const MOVES_BACK: u32 = 0x2ED;
    pub const AIMS: u32 = 0x2EE;
    pub const AIMS_AT_HIDDEN: u32 = 0x2EF;
    pub const HERO: u32 = 0x2F4;
    pub const ENEMY: u32 = 0x300;
    pub const ENEMY_HANDLE: u32 = 0x30C;
    pub const NEAR_DISTANCE: u32 = 0x310;
    pub const DISTANCE_NEAR: u32 = 0x314;
    pub const HERO_BASIS: u32 = 0x328;
    /// What is left of the two times. The port's mouse starts them, too.
    pub const AIM_WAIT_LEFT: u32 = 0x330;
    pub const DISTANCE_WAIT_LEFT: u32 = 0x334;
}

/// `CameraRubberBand`.
mod rubber_band {
    pub const EASE_B: u32 = 0x2C4;
    pub const EASE_A: u32 = 0x2C8;
    pub const OUT_TIME: u32 = 0x2CC;
    pub const BACK_TIME: u32 = 0x2D0;
    pub const PEAK: u32 = 0x2D4;
    pub const START: u32 = 0x2D8;
    pub const END: u32 = 0x2DC;
    pub const TIME: u32 = 0x2E0;
}

/// `CameraWebSwing`, which is a `CameraRubberBand`.
mod web_swing {
    /// Points at a pointer to the configuration.
    pub const CONFIG: u32 = 0x2E4;
    pub const LIMIT_HOLD: u32 = 0x2F0;
    /// Bit 0: the camera tilts with the hero.
    pub const TILTS: u32 = 0x2F8;
}

/// `Camera3rdCrawl`.
mod third_crawl {
    pub const HERO_NORMAL: u32 = 0x17C;
    pub const NORMAL: u32 = 0x2C4;
}

/// `CameraFocus`, which the port calls Camera1st.
mod focus {
    pub const BASIS: u32 = 0x170;
    pub const LOOK_YAW: u32 = 0x254;
    pub const LOOK_PITCH: u32 = 0x258;
    pub const FIELD_OF_VIEW: u32 = 0x264;
}

/// `CameraCrawl`, which is not a `Camera3rd`.
mod crawl {
    pub const TARGET_NORMAL: u32 = 0x164;
    pub const NORMAL: u32 = 0x170;
    pub const RIGHT: u32 = 0x17C;
    pub const FORWARD: u32 = 0x188;
    pub const YAW: u32 = 0x194;
    pub const PITCH: u32 = 0x198;
    /// The same two again.
    pub const YAW_TARGET: u32 = 0x19C;
    pub const PITCH_TARGET: u32 = 0x1A0;
    /// Since the stick last moved.
    pub const IDLE_TIME: u32 = 0x1A8;
}

/// A distance that follows its target after a while.
mod damper {
    pub const TARGET: u32 = 0x0;
    pub const CURRENT: u32 = 0x4;
    pub const RATE: u32 = 0x8;
    pub const DELAY: u32 = 0xC;
    pub const PENDING: u32 = 0x10;
    pub const THRESHOLD: u32 = 0x14;
}

/// Two axes that never change, in memory, and nine zeros.
const X_AXIS: u32 = 0x30AA_5234;
const UP_AXIS: u32 = 0x30AA_5240;
const UNSET_BASIS: u32 = 0x30AA_51A4;
const ZERO_VECTOR: u32 = 0x30AA_521C;

const PI: f64 = f32::from_bits(0x4049_0FDB) as f64;
const TWO_PI: f64 = f32::from_bits(0x40C9_0FDB) as f64;
/// A vector that is not longer than this has no direction.
const SHORTEST: f64 = f32::from_bits(0x3586_37BD) as f64; // 1e-6
const HALF_PI: f64 = f32::from_bits(0x3FC9_0FDB) as f64;
/// "Off", for a time.
const NEVER: f64 = f32::MAX as f64;
/// The current camera, or everybody.
const CURRENT: u32 = 0x8000_0001;

/// Variables at fixed addresses.
mod global {
    pub const VISIBILITY: [u32; 2] = [0x30A2_AF4C, 0x30A2_AF50];
    pub const VIEW: u32 = 0x30A2_AF50;
    /// Bytes.
    pub const STICK_ENABLED: u32 = 0x30A2_AFA8;
    pub const INVERT_Y: u32 = 0x30AA_6E3C;
    pub const INVERT_X: u32 = 0x30AA_6E3D;
    pub const CAMERA_WORD: u32 = 0x30AA_F9A4;
}

/// The engine's functions.
mod engine {
    use super::Engine;
    pub const SEND: Engine = (0x30AA_5120, 0x00);
    pub const SEND_SIZED: Engine = (0x30AA_5120, 0x28);
    pub const CONFIG: Engine = (0x30AA_5120, 0x54);
    pub const TARGET_POSITIONS: Engine = (0x30AA_5124, 0xE8);
    pub const FRAME_TIME: Engine = (0x30AA_5140, 0x1C);
    pub const GET_TRANSFORM: Engine = (0x30AA_515C, 0x3C);
    pub const SET_TRANSFORM: Engine = (0x30AA_515C, 0x44);
    pub const INPUT_VALUE: Engine = (0x30AA_5168, 0x00);
    pub const INPUT_PRESSED: Engine = (0x30AA_5168, 0x04);
    pub const VELOCITY: Engine = (0x30AA_5174, 0xC8);
}
/// The clock the crawl cameras use, whatever the frame they are updated in.
const GAME_CLOCK: u32 = 2;

/// What the cameras' own methods do, by their place in the table.
mod method {
    pub const PLACE_TARGET: u32 = 0x40;
    pub const AVOID_WALLS: u32 = 0x54;
    pub const UPDATE_ORBIT: u32 = 0x5C;
    pub const PLACE: u32 = 0x64;
    pub const FOLLOW_YAW: u32 = 0x68;
    pub const FOLLOW_PITCH: u32 = 0x6C;
    pub const AFTER_PLACE: u32 = 0x70;
    pub const ROLL: u32 = 0x74;
}

/// Functions of the module that stay as they are there.
mod module {
    /// The angle between two vectors, in f1.
    pub const ANGLE: u32 = 0x3077_6248;
    /// The same about an axis, with a sign.
    pub const SIGNED_ANGLE: u32 = 0x3077_7638;
    pub const ROTATE_BASIS: u32 = 0x3078_7904;
    pub const UPRIGHT_BASIS: u32 = 0x3078_8174;
    pub const ROTATE_BASIS_Y: u32 = 0x3078_8624;
    pub const LOOK_BASIS: u32 = 0x3078_887C;
    pub const ROTATE_VECTOR: u32 = 0x3078_9098;
    pub const SET_FIELD_OF_VIEW: u32 = 0x3072_9A24;
    pub const IS_HIDDEN: u32 = 0x3077_B24C;
    pub const BASE_UPDATE: u32 = 0x3087_1F2C;
    pub const BASE_ON_MESSAGE: u32 = 0x3087_3DE8;
    pub const FIND_ENEMY: u32 = 0x3087_88C8;
    pub const LIMIT_LOOK: u32 = 0x3088_B16C;
    pub const FOCUS_PARAMETERS: u32 = 0x3088_BF08;
    // What the first person view turns with. The names are guesses, from arguments.
    pub const TURN_STEP: u32 = 0x3089_93D8;
    pub const TURN_SPEED: u32 = 0x3089_9410;
    pub const TURN_TO_LOOK: u32 = 0x3089_9440;
    pub const TURN_SET: u32 = 0x3089_946C;
    pub const TURN_TO_EYE: u32 = 0x3089_9498;
    pub const TURN_APPLY: u32 = 0x3089_9B60;
    /// Two that end the frame of a `CameraWebSwing`.
    pub const AFTER_SWING: [u32; 2] = [0x3089_E9C0, 0x3089_ED3C];
    /// Takes +0x27C of a `CameraFocus` and the seconds that passed.
    pub const STEP_27C: u32 = 0x309F_A884;
}

/// Messages to a camera.
mod message {
    pub const ORIENT_AHEAD: u32 = 0x615E_14A1;
    pub const SET_DISTANCE: u32 = 0x9ADF_E152;
    pub const BREAK_ORIENTATION: u32 = 0xE655_DCCD;
    pub const LOOK_AT: u32 = 0x09A6_7DC8;
    pub const TRACK_OBJECT: u32 = 0x0AEE_429C;
    pub const SET_ORIENTATION: u32 = 0x7DE9_D3A9;
    pub const OWN_VELOCITY: u32 = 0xCCFD_0A79;
    pub const SET_2BF: u32 = 0x03F3_EF33;
    pub const KEEP_PITCH: u32 = 0x4C53_BC74;
    /// To the `CameraRubberBand`.
    pub const RESET: u32 = 0x6FA5_A884;
    /// To the hero, from a camera that has been loaded.
    pub const LOADED: u32 = 0x94F3_61E6;
    pub const FOCUS_ACTIVE: u32 = 0x3E8;
}

/// How [`Caller::orient_to`] turns.
mod orient {
    pub const KEEP_PITCH: u32 = 0x01;
    pub const KEEP_YAW: u32 = 0x02;
    /// Not at once.
    pub const EASE: u32 = 0x04;
    /// To the rest pitch, whatever [`KEEP_PITCH`] says.
    pub const REST_PITCH: u32 = 0x08;
    /// Input does nothing until it is there.
    pub const LOCK: u32 = 0x10;
}

type Vector = [f64; 3];

fn read_vector(memory: &impl GuestMemory, address: u32) -> Vector {
    [0, 4, 8].map(|offset| read_single(memory, address.wrapping_add(offset)))
}

fn write_vector(memory: &impl GuestMemory, address: u32, vector: Vector) {
    for (offset, x) in [0, 4, 8].into_iter().zip(vector) {
        write_single(memory, address.wrapping_add(offset), x);
    }
}

/// Copies a vector as most originals do: the first part at once, then the others.
fn copy_vector(memory: &impl GuestMemory, to: u32, from: u32) {
    copy_single(memory, to, from);
    let [y, z] = [4, 8].map(|offset| read_single(memory, from.wrapping_add(offset)));
    write_single(memory, to.wrapping_add(4), y);
    write_single(memory, to.wrapping_add(8), z);
}

/// Copies the nine singles of a basis, one by one.
fn copy_basis(memory: &impl GuestMemory, to: u32, from: u32) {
    for offset in (0..0x24).step_by(4) {
        copy_single(memory, to.wrapping_add(offset), from.wrapping_add(offset));
    }
}

// ---- the arithmetic ----------------------------------------------------------

/// Where `t` is on a cubic curve from 0 to 1 with the control points `a` and `b`.
pub fn ease(t: f64, a: f64, b: f64) -> f64 {
    let [a, b] = [a, b].map(|x| single(mul(x, 3.0)));
    let u = single(sub(1.0, t));
    let (t2, u2) = (single(mul(t, t)), single(mul(u, u)));
    let mut sum = single(mul(t, single(mul(u2, a))));
    sum = single(mul_add(single(mul(u, u2)), 0.0, sum)); // the curve's start; not nothing for an infinity
    sum = single(mul_add(t2, single(mul(u, b)), sum));
    single(mul_add(t, t2, sum))
}

/// `a` x `b`. The factors are in the original's order, which decides between two
/// NaNs.
fn cross(a: Vector, b: Vector) -> Vector {
    [
        single(mul_sub(a[1], b[2], single(mul(a[2], b[1])))),
        single(mul_sub(a[2], b[0], single(mul(b[2], a[0])))),
        single(mul_sub(b[1], a[0], single(mul(a[1], b[0])))),
    ]
}

/// `v` with length 1, or the Z axis if it has no direction (or a NaN).
fn normalized([x, y, z]: Vector) -> Vector {
    let square = single(mul_add(z, z, single(mul_add(x, x, single(mul(y, y))))));
    let length = single(sqrt(square));
    if length > SHORTEST {
        let scale = single(div(1.0, length));
        [x, y, z].map(|part| single(mul(part, scale)))
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// `current` after one step towards `target`, which it does not pass. The step is
/// the product of `factors`: their order decides between two NaNs.
fn step(current: f64, target: f64, [a, b]: [f64; 2]) -> f64 {
    if current == target {
        current // whichever zero it is
    } else if current < target {
        let next = single(mul_add(a, b, current));
        if target < next { target } else { next }
    } else {
        let next = single(sub(current, single(mul(a, b))));
        if target > next { target } else { next }
    }
}

/// `value` between two limits, of which the upper one goes first. A NaN stays.
fn limited(value: f64, max: f64, min: f64) -> f64 {
    if value > max {
        max
    } else if value < min {
        min
    } else {
        value
    }
}

/// `x` without its sign, but a NaN keeps it. (`f64::abs` takes it from that, too.)
fn magnitude(x: f64) -> f64 {
    if x < 0.0 { -x } else { x }
}

/// Degrees times `half_turn` / 180.
fn radians(degrees: f64, half_turn: f64) -> f64 {
    single(mul(single(div(degrees, 180.0)), half_turn))
}

// ---- cameras in guest memory -------------------------------------------------

/// Brings the yaw back between -pi and pi, by one turn at most: 10 rad stays
/// above pi. (`CameraCrawl` repeats it, this one does not.)
pub fn wrap_yaw(memory: &impl GuestMemory, camera: u32) {
    let address = camera.wrapping_add(third::YAW);
    let mut yaw = read_single(memory, address);
    if yaw < -PI {
        yaw = single(add(yaw, TWO_PI));
        write_single(memory, address, yaw);
    }
    if yaw > PI {
        write_single(memory, address, single(sub(yaw, TWO_PI)));
    }
}

/// Keeps the pitch between its limits, and stops it there. The upper limit goes
/// first, should they be the wrong way round. One that is a NaN does nothing; a
/// pitch that is a NaN stops, too.
pub fn clamp_pitch(memory: &impl GuestMemory, camera: u32) {
    let at = |offset| camera.wrapping_add(offset);
    let pitch = read_single(memory, at(third::PITCH));
    let max = read_single(memory, at(third::PITCH_MAX));
    let min = read_single(memory, at(third::PITCH_MIN));
    let stopped = if pitch > max {
        max
    } else if pitch < min {
        min
    } else if pitch.is_nan() {
        pitch
    } else {
        return;
    };
    memory.write_u32(at(third::PITCH_VELOCITY), 0);
    write_single(memory, at(third::PITCH), stopped);
}

/// `seconds` pass for a camera that turns to a given orientation. Yaw is wrapped
/// either way; pitch is not clamped.
///
/// The camera arrives when the time is 1, but the flags that lock it are only
/// cleared once the time is past that: a frame later, if it was exactly 1.
pub fn step_orient(memory: &impl GuestMemory, camera: u32, seconds: f64) {
    let at = |offset| camera.wrapping_add(offset);
    if memory.read_u8(at(third::ORIENT_ACTIVE)) == 0 {
        return wrap_yaw(memory, camera);
    }
    let time = read_single(memory, at(third::EASE_TIME));
    let time = single(mul_add(seconds, read_single(memory, at(third::EASE_RATE)), time));
    write_single(memory, at(third::EASE_TIME), time);
    if time > 1.0 {
        memory.write_u8(at(third::ORIENT_LOCKED), 0);
        memory.write_u8(at(third::ORIENT_ACTIVE), 0);
        write_vector(memory, at(third::YAW), read_vector(memory, at(third::TARGET)));
        return wrap_yaw(memory, camera);
    }
    let eased = ease(time, read_single(memory, at(base::EASE_A)), read_single(memory, at(base::EASE_B)));
    let eased = if eased < 1.0 { eased } else { 1.0 }; // a NaN is at the end
    for angle in [0, 4, 8] {
        let target = read_single(memory, at(third::TARGET + angle));
        if read_single(memory, at(third::YAW + angle)) != target {
            let start = read_single(memory, at(third::START + angle));
            let now = mul_add(single(sub(1.0, eased)), start, single(mul(eased, target)));
            write_single(memory, at(third::YAW + angle), single(now));
        }
    }
    wrap_yaw(memory, camera);
}

/// Gives the damper at `damper` a new target, if that is far enough from the one
/// it has. One without a delay takes none, nor does any take a NaN.
pub fn set_target(memory: &impl GuestMemory, damper: u32, value: f64) {
    let at = |offset| damper.wrapping_add(offset);
    let read = |offset| read_single(memory, at(offset));
    if read(damper::DELAY) > 0.0 {
        let change = single(sub(read(damper::TARGET), value));
        let change = if change < 0.0 { -change } else { change };
        if read(damper::THRESHOLD) <= change {
            if read(damper::PENDING) == 0.0 {
                write_single(memory, at(damper::PENDING), value);
            }
            if read(damper::RATE) <= 0.0 {
                write_single(memory, at(damper::CURRENT), value);
            }
            write_single(memory, at(damper::TARGET), value);
        }
    }
}

/// `Camera3rdCombat`: moves back the farther the enemy is from the hero. Height
/// does not count.
pub fn update_combat_distance(memory: &impl GuestMemory, camera: u32) {
    let read = |offset| read_single(memory, camera.wrapping_add(offset));
    let x = single(sub(read(combat::HERO), read(combat::ENEMY)));
    let y = single(sub(read(combat::HERO + 4), read(combat::ENEMY + 4)));
    let apart = single(sqrt(single(mul_add(x, x, single(mul(y, y))))));
    let (near, far) = (read(combat::NEAR), read(combat::FAR));
    let distance = if apart <= near {
        read(combat::DISTANCE_NEAR)
    } else if apart >= far {
        read(combat::DISTANCE_FAR)
    } else {
        let part = single(div(single(sub(apart, near)), single(sub(far, near))));
        let low = read(combat::DISTANCE_NEAR);
        single(mul_add(part, single(sub(read(combat::DISTANCE_FAR), low)), low))
    };
    set_target(memory, camera.wrapping_add(third::DISTANCE), distance);
}

/// `CameraRubberBand`: `seconds` pass on the way out to the peak and back.
pub fn step_rubber_band(memory: &impl GuestMemory, camera: u32, seconds: f64) {
    let at = |offset| camera.wrapping_add(offset);
    let read = |offset| read_single(memory, at(offset));
    let mut time = single(add(seconds, read(rubber_band::TIME)));
    let (out, back) = (read(rubber_band::OUT_TIME), read(rubber_band::BACK_TIME));
    let end = single(add(out, back));
    write_single(memory, at(rubber_band::TIME), time);
    if end < time {
        time = end;
        write_single(memory, at(rubber_band::TIME), time);
    }
    let (a, b) = (read(rubber_band::EASE_A), read(rubber_band::EASE_B));
    let (eased, from, to) = if time < out {
        (ease(single(div(time, out)), a, b), read(rubber_band::START), read(rubber_band::PEAK))
    } else {
        // The same curve, backwards.
        let part = single(div(single(sub(time, out)), back));
        (ease(part, single(sub(1.0, b)), single(sub(1.0, a))), read(rubber_band::PEAK), read(rubber_band::END))
    };
    let distance = single(mul_add(eased, single(sub(to, from)), from));
    set_target(memory, at(third::DISTANCE), distance);
}

/// `CameraCrawl`: takes the normal of the surface at `normal` as the target. The
/// first one also becomes the current one, and gives the directions on it.
pub fn set_crawl_normal(memory: &impl GuestMemory, camera: u32, normal: u32) {
    let at = |offset| camera.wrapping_add(offset);
    let target = read_vector(memory, normal);
    write_single(memory, at(crawl::TARGET_NORMAL), target[0]);
    write_single(memory, at(crawl::TARGET_NORMAL + 4), target[1]);
    copy_single(memory, at(crawl::TARGET_NORMAL + 8), normal.wrapping_add(8));
    let [x, y, z] = read_vector(memory, at(crawl::NORMAL));
    let square = single(mul_add(z, z, single(mul_add(x, x, single(mul(y, y))))));
    if square != 0.0 {
        return;
    }
    write_vector(memory, at(crawl::NORMAL), target);
    let axis = read_vector(memory, if target[1] > target[0] { X_AXIS } else { UP_AXIS });
    let right = normalized(cross(target, axis));
    write_vector(memory, at(crawl::RIGHT), right);
    write_vector(memory, at(crawl::FORWARD), cross(right, target));
}

/// `BaseCamera`: goes back to what its prefab says.
pub fn reset(memory: &impl GuestMemory, camera: u32) {
    let at = |offset| camera.wrapping_add(offset);
    // Asked for again each time, as in the original.
    let prefab = |offset| memory.read_u32(at(base::PREFAB)).wrapping_add(offset);
    let same = prefab(0x18);
    copy_single(memory, at(0xB8), same);
    let value = read_single(memory, same);
    write_single(memory, at(0xBC), value);
    write_single(memory, at(0xC0), value);
    copy_vector(memory, at(0xC4), prefab(0x1C));
    copy_vector(memory, at(0xD0), prefab(0x28));
    memory.write_u32(at(0xDC), 0);
    write_single(memory, at(0xE0), f32::MAX.into());
}

/// `Camera3rd`: the same, and it has no orbit.
pub fn reset_third(memory: &impl GuestMemory, camera: u32) {
    let at = |offset| camera.wrapping_add(offset);
    memory.write_u8(at(third::KEEPS_PITCH), 0);
    reset(memory, camera);
    copy_basis(memory, at(third::ORBIT_BASIS), UNSET_BASIS);
}

/// `seconds` pass for a damper. It takes its pending target when the delay is
/// over, and stops waiting once it is there.
fn step_damper(memory: &impl GuestMemory, damper: u32, seconds: f64) {
    let at = |offset| damper.wrapping_add(offset);
    let read = |offset| read_single(memory, at(offset));
    let write = |offset, value| write_single(memory, at(offset), value);
    let delay = read(damper::DELAY);
    if delay == 0.0 {
        if read(damper::CURRENT) == read(damper::PENDING) {
            write(damper::DELAY, NEVER);
        }
    } else if delay != NEVER {
        let delay = single(sub(delay, seconds));
        write(damper::DELAY, delay);
        if delay <= 0.0 {
            let (rate, pending) = (read(damper::RATE), read(damper::PENDING));
            write(damper::DELAY, 0.0);
            write(damper::TARGET, pending);
            write(damper::RATE, if rate <= 0.01 { 3.0 } else { rate });
        }
    }
    let (current, target) = (read(damper::CURRENT), read(damper::TARGET));
    if current == target {
        return;
    }
    let rate = read(damper::RATE);
    let next = if !(rate > 0.0) {
        target
    } else if current < target {
        let next = single(mul_add(seconds, rate, current));
        if target < next { target } else if current > next { current } else { next }
    } else {
        let next = single(sub(current, single(mul(seconds, rate))));
        if current < next { current } else if target > next { target } else { next }
    };
    write(damper::CURRENT, next);
}

/// Whether a `Camera3rd` has no orbit yet.
fn has_no_orbit(memory: &impl GuestMemory, camera: u32) -> bool {
    let orbit = camera.wrapping_add(third::ORBIT_BASIS);
    (0..0x24).step_by(4).all(|i| read_single(memory, orbit.wrapping_add(i)) == read_single(memory, UNSET_BASIS + i))
}

/// Keeps the yaw of a `CameraCrawl` between -pi and pi, and its pitch between -80
/// and 65 degrees. Unlike [`wrap_yaw`] it takes as many turns as it needs. Each
/// one is rounded, so they are really made.
///
/// A yaw that a turn does not change keeps the original here for good. That would
/// be 21 million turns.
fn limit_crawl(memory: &impl GuestMemory, camera: u32) {
    let at = |offset| camera.wrapping_add(offset);
    let turned = |mut yaw: f64, by: f64, go_on: fn(f64) -> bool| {
        while go_on(yaw) {
            let next = single(add(yaw, by));
            if next == yaw {
                break;
            }
            yaw = next;
        }
        yaw
    };
    let mut yaw = read_single(memory, at(crawl::YAW));
    if yaw < -PI {
        yaw = turned(yaw, TWO_PI, |yaw| yaw < -PI);
        write_single(memory, at(crawl::YAW), yaw);
    }
    if yaw > PI {
        write_single(memory, at(crawl::YAW), turned(yaw, -TWO_PI, |yaw| yaw > PI));
    }
    const UP: f64 = f32::from_bits(0x3F91_361E) as f64; // 65 degrees
    const DOWN: f64 = STEEPEST_CRAWL;
    let pitch = read_single(memory, at(crawl::PITCH));
    write_single(memory, at(crawl::PITCH), limited(pitch, UP, DOWN));
}
const STEEPEST_CRAWL: f64 = f32::from_bits(0xBFB2_B8C3) as f64; // -80 degrees

/// `CameraRubberBand`: goes out and back from where it is now.
fn restart_rubber_band(memory: &impl GuestMemory, camera: u32) {
    let at = |offset| camera.wrapping_add(offset);
    let distance = at(third::DISTANCE + damper::CURRENT);
    copy_single(memory, at(rubber_band::START), distance);
    let value = read_single(memory, distance);
    memory.write_u32(at(rubber_band::TIME), 0);
    write_single(memory, at(rubber_band::END), value);
}

/// `BaseCamera`: resets it, and takes how it blends from its prefab.
fn load_base_config(memory: &impl GuestMemory, camera: u32) {
    reset(memory, camera);
    for (to, from) in [(base::BLEND_TIME, 0x4), (base::EASE_A, 0x8), (base::EASE_B, 0xC)] {
        let prefab = memory.read_u32(camera.wrapping_add(base::PREFAB));
        copy_single(memory, camera.wrapping_add(to), prefab.wrapping_add(from));
    }
}

/// Takes what a `Camera3rd` has from the configuration at `config`. Angles are in
/// degrees there.
fn load_third_config(memory: &impl GuestMemory, camera: u32, config: u32) {
    let at = |offset| camera.wrapping_add(offset);
    let read = |offset| read_single(memory, config.wrapping_add(offset));
    let copy = |to, from| copy_single(memory, at(to), config.wrapping_add(from));
    let write = |offset, value| write_single(memory, at(offset), value);

    set_target(memory, at(third::DISTANCE), read(0x34));
    copy(third::HEIGHT, 0x38);
    write(third::REST_PITCH, radians(read(0x40), PI));
    write(third::REST_ROLL, radians(read(0x78), PI));
    copy(0x1EC, 0x3C);
    let speeds = [radians(read(0x4C), PI), radians(read(0x50), PI)];
    write(third::SPEEDS, speeds[0]);
    write(third::SPEEDS + 4, speeds[1]);
    for (offset, speed) in [0, 4].into_iter().zip(speeds) {
        let seconds = read(0x64);
        write(third::ACCELERATIONS + offset, if seconds > 0.0 { single(div(speed, seconds)) } else { 0.0 });
    }
    write(third::PITCH_MIN, radians(read(0x48), -PI));
    write(third::PITCH_MAX, radians(read(0x44), -PI));
    copy(0x210, 0x54);
    write(third::YAW_FOLLOW, radians(read(0x58), PI).abs());
    write(third::PITCH_FOLLOW, magnitude(radians(read(0x60), PI)));
    write(third::AIM_YAW, radians(read(0x80), PI));
    copy(0x220, 0x8C);
    copy(third::FOLLOW_DELAY, 0x9C);
    write(third::ROLL_AMPLITUDE, radians(read(0xA0), PI));
    let gain = read(0xA4);
    write(0x290, read_single(memory, at(0x1EC)));
    write(third::ROLL_GAIN, radians(gain, PI));

    // The highest nine bits, from the highest on: whether these words are not 0.
    let flags = [0x90, 0x5C, 0x68, 0x74, 0x7C, 0x84, 0x88, 0x94, 0x98].into_iter()
        .fold(0, |flags, offset| flags << 1 | u32::from(memory.read_u32(config.wrapping_add(offset)) != 0));
    memory.write_u32(at(third::FLAGS), memory.read_u32(at(third::FLAGS)) & 0x007F_FFFF | flags << 23);
}

/// `Camera3rd`: turns no more, and looks at nothing.
fn stop_orienting(memory: &impl GuestMemory, camera: u32) {
    let at = |offset| camera.wrapping_add(offset);
    for offset in [third::TRACK_PITCH, third::TRACK_YAW, third::TRACK_SPEED] {
        memory.write_u32(at(offset), 0);
    }
    write_single(memory, at(third::TRACK_TIME), NEVER);
    memory.write_u32(at(third::TRACK_ENTITY), NO_HANDLE);
    memory.write_u8(at(third::TRACK_STICK_ENDS), 1);
    write_single(memory, at(third::RECENTER_TIME), -NEVER);
    write_vector(memory, at(third::TARGET), read_vector(memory, at(third::YAW)));
    memory.write_u8(at(third::ORIENT_LOCKED), 0);
    memory.write_u8(at(third::ORIENT_ACTIVE), 0);
}

/// `Camera3rd`: stays at the angles it has now, of the three that `which` says. If
/// one of the others is not there yet the camera turns on, or begins to.
fn break_orientation(memory: &impl GuestMemory, camera: u32, which: u32) {
    let at = |offset| camera.wrapping_add(offset);
    for (offset, stays) in [4, 0, 8].into_iter().zip([1, 0, 2]) {
        if memory.read_u8(which.wrapping_add(stays)) != 0 {
            copy_single(memory, at(third::TARGET + offset), at(third::YAW + offset));
        }
    }
    let turns = [0, 4, 8].into_iter()
        .any(|offset| read_single(memory, at(third::YAW + offset)) != read_single(memory, at(third::TARGET + offset)));
    memory.write_u8(at(third::ORIENT_ACTIVE), turns.into());
    memory.write_u8(at(third::ORIENT_LOCKED), memory.read_u8(at(third::ORIENT_LOCKED)) & u8::from(turns));
}

/// Gives the damper at `damper` the rate and the delay at `config`.
fn set_damper_times(memory: &impl GuestMemory, damper: u32, config: u32) {
    copy_single(memory, damper.wrapping_add(damper::RATE), config);
    copy_single(memory, damper.wrapping_add(damper::DELAY), config.wrapping_add(4));
}

// ---- cameras that use the engine ---------------------------------------------

/// The originals' stack frames.
mod frame {
    use super::Frame;
    pub const READ_STICK: Frame = (0x3087_1438, 0xA0);
    pub const YAW_TO: Frame = (0x3087_4FD0, 0x80);
    pub const PITCH_TO: Frame = (0x3087_500C, 0x90);
    pub const ORIENT_TO: Frame = (0x3087_7144, 0xA0);
    pub const TAKE_INPUT: Frame = (0x3087_7364, 0xD0);
    pub const SET_ORIENTATION: Frame = (0x3087_7908, 0xE0);
    pub const TRACK: Frame = (0x3087_8130, 0xB0);
    pub const FOLLOW_YAW: Frame = (0x3087_6854, 0xA0);
    pub const FOLLOW_PITCH: Frame = (0x3087_6A98, 0xA0);
    pub const ROLL: Frame = (0x3087_64A8, 0xC0);
    pub const LOAD_THIRD: Frame = (0x3087_6C5C, 0xC0);
    pub const THIRD_ON_MESSAGE: Frame = (0x3087_7C00, 0xD0);
    pub const UPDATE_THIRD: Frame = (0x3087_8394, 0xB0);
    pub const COMBAT_ON_MESSAGE: Frame = (0x3087_8D90, 0x80);
    pub const UPDATE_COMBAT: Frame = (0x3087_93D8, 0xD0);
    pub const RUBBER_BAND_ON_MESSAGE: Frame = (0x3089_A144, 0x80);
    pub const UPDATE_RUBBER_BAND: Frame = (0x3089_A1BC, 0x90);
    pub const SWING_LIMITS: Frame = (0x3089_EB58, 0xA0);
    pub const UPDATE_WEB_SWING: Frame = (0x3089_F674, 0xB0);
    pub const SMOOTH_NORMAL: Frame = (0x308F_C568, 0x90);
    pub const ALIGN_CRAWL: Frame = (0x3087_DE98, 0xE0);
    pub const START_CRAWL: Frame = (0x3087_E378, 0xA0);
    pub const PLACE_CRAWL: Frame = (0x3087_D2C0, 0xF0);
    pub const AIM_CRAWL: Frame = (0x3087_DC5C, 0xE0);
    pub const UPDATE_CRAWL: Frame = (0x3087_E1D0, 0xB0);
    pub const UPDATE_FOCUS: Frame = (0x3088_C6EC, 0x1A0);
}

// `local` addresses are where the originals have them, so that the engine sees
// the same pointers.
impl<M: GuestMemory, G: GuestCalls> Caller<'_, M, G> {
    fn vector(&self, address: u32) -> Vector {
        read_vector(self.memory, address)
    }
    fn set_vector(&self, address: u32, vector: Vector) {
        write_vector(self.memory, address, vector);
    }

    // ---- the game's vector arithmetic ----

    fn angle(&mut self, a: u32, b: u32) -> f64 {
        self.call_module(module::ANGLE, [a, b]);
        self.result()
    }
    fn signed_angle(&mut self, a: u32, b: u32, axis: u32) -> f64 {
        self.call_module(module::SIGNED_ANGLE, [a, b, axis]);
        self.result()
    }
    /// Turns the vector at `vector`, by way of `scratch`.
    fn rotate(&mut self, vector: u32, axis: u32, angle: f64, scratch: u32) {
        self.with([angle]).call_module(module::ROTATE_VECTOR, [scratch, vector, axis]);
        self.set_vector(vector, self.vector(scratch));
    }

    // ---- the engine ----

    fn input_value(&mut self, id: u32) -> f64 {
        self.call(engine::INPUT_VALUE, [id, 0x10]);
        self.result()
    }
    /// Puts the current camera where `position` says, looking as `up` and `forward`
    /// say. 0 leaves one as it is.
    fn set_transform(&mut self, up: u32, forward: u32, position: u32) {
        self.call(engine::SET_TRANSFORM, [CURRENT, 0, up, forward, position]);
    }

    /// Where the right stick is, to `x` and `y`, turned around as the player wants
    /// it. Returns whether it is anywhere but in the middle. (The port turns its
    /// mouse around itself.)
    fn read_stick(&mut self, x: u32, y: u32) -> bool {
        self.framed(frame::READ_STICK, |m| {
            if m.read_u8(global::STICK_ENABLED) == 0 {
                m.write(x, 0);
                m.write(y, 0);
                return false;
            }
            let signs = [global::INVERT_X, global::INVERT_Y].map(|inverted| if m.read_u8(inverted) != 0 { -1.0 } else { 1.0 });
            let value = m.input_value(0x1F);
            m.set(x, single(mul(signs[0], value)));
            let value = m.input_value(0x20);
            let value = single(mul(signs[1], value));
            m.set(y, value);
            m.single(x) != 0.0 || value != 0.0
        })
    }

    // ---- where a Camera3rd looks ----

    /// The yaw that looks along the vector at `direction`.
    fn yaw_to(&mut self, camera: u32, direction: u32) -> f64 {
        self.signed_angle(direction, camera.wrapping_add(third::ORBIT_FORWARD), camera.wrapping_add(third::ORBIT_UP))
    }
    /// The same for the pitch, between its limits.
    fn pitch_to(&mut self, camera: u32, direction: u32) -> f64 {
        let from_up = self.angle(direction, camera.wrapping_add(third::ORBIT_UP));
        let pitch = -single(sub(from_up, HALF_PI));
        let [max, min] = [third::PITCH_MAX, third::PITCH_MIN].map(|offset| self.single(camera.wrapping_add(offset)));
        limited(pitch, max, min)
    }

    /// Turns the camera along the vector at `direction`, as `flags` say: see
    /// [`orient`]. `speed` is in radians a second.
    fn orient_to(&mut self, camera: u32, direction: u32, flags: u32, speed: f64) {
        let at = |offset| camera.wrapping_add(offset);
        const PITCH_TARGET: u32 = third::TARGET + 4;
        self.framed(frame::ORIENT_TO, |m| {
            if flags & orient::KEEP_YAW != 0 {
                copy_single(m.memory, at(third::TARGET), at(third::YAW));
            } else {
                let yaw = m.yaw_to(camera, direction);
                m.set(at(third::TARGET), yaw);
            }
            if flags & orient::REST_PITCH != 0 {
                m.set(at(PITCH_TARGET), -m.single(at(third::REST_PITCH)));
            } else if flags & orient::KEEP_PITCH != 0 {
                copy_single(m.memory, at(PITCH_TARGET), at(third::PITCH));
            } else {
                let pitch = m.pitch_to(camera, direction);
                m.set(at(PITCH_TARGET), pitch);
            }
            if flags & orient::EASE == 0 {
                let [yaw, pitch] = [third::TARGET, PITCH_TARGET].map(|offset| m.single(at(offset)));
                m.set(at(third::YAW), yaw);
                m.set(at(third::PITCH), pitch);
                return;
            }

            // The short way round.
            let (yaw, mut target) = (m.single(at(third::YAW)), m.single(at(third::TARGET)));
            let back = single(sub(yaw, target));
            if back > PI {
                target = single(add(yaw, single(sub(TWO_PI, back))));
                m.set(at(third::TARGET), target);
            } else if back < -PI {
                target = single(sub(yaw, single(add(back, TWO_PI))));
                m.set(at(third::TARGET), target);
            }
            // The longer of the two ways sets the time.
            let mut way = 0.0;
            if target != yaw {
                way = single(sub(target, yaw)).abs();
                m.set(at(third::START), yaw);
            }
            let (target, pitch) = (m.single(at(PITCH_TARGET)), m.single(at(third::PITCH)));
            if target != pitch {
                let other = single(sub(target, pitch)).abs();
                if other > way {
                    way = other;
                }
                copy_single(m.memory, at(third::START + 4), at(third::PITCH));
            }
            if way < f64::from(0.001f32) {
                return;
            }
            let rate = single(div(speed, way));
            m.write_u8(at(third::ORIENT_ACTIVE), 1);
            m.write_u8(at(third::ORIENT_LOCKED), (flags & orient::LOCK != 0).into());
            m.write(at(third::EASE_TIME), 0);
            m.set(at(third::EASE_RATE), rate);
        });
    }

    /// Turns the camera along the vector at `direction`, turned by `yaw` and
    /// `pitch` first. A negative one says to leave that angle alone, and a speed of
    /// 0 to be there at once.
    fn set_orientation(&mut self, camera: u32, direction: u32, [pitch, yaw, speed]: [f64; 3]) {
        self.framed(frame::SET_ORIENTATION, |m| {
            let towards = m.vector(direction);
            if towards == m.vector(ZERO_VECTOR) || has_no_orbit(m.memory, camera) {
                return;
            }
            let turned = m.local(0x7C);
            m.set_vector(turned, towards);
            let mut flags = if speed <= 0.0 { 0 } else { orient::EASE };
            if yaw > 0.0 {
                m.rotate(turned, UP_AXIS, yaw, m.local(0x88));
            } else if yaw != 0.0 {
                flags |= orient::KEEP_YAW;
            }
            if pitch >= 0.0 {
                let down = single(sub(pitch, HALF_PI));
                if down != 0.0 {
                    let axis = m.local(0xA0);
                    m.set_vector(axis, normalized(cross(m.vector(UP_AXIS), m.vector(turned))));
                    m.rotate(turned, axis, down, m.local(0x94));
                }
            } else if pitch < 0.0 {
                flags |= orient::KEEP_PITCH; // a NaN does neither
            }
            let towards = m.local(0x70);
            m.set_vector(towards, m.vector(turned));
            m.orient_to(camera, towards, flags, speed);
        });
    }

    /// Keeps the camera on the object it tracks, for `seconds`.
    fn track(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::TRACK, |m| {
            let left = m.single(at(third::TRACK_TIME));
            let object = m.read(at(third::TRACK_ENTITY));
            if left == NEVER || object == NO_HANDLE || has_no_orbit(m.memory, camera) {
                return;
            }
            if left != 0.0 {
                m.set(at(third::TRACK_TIME), if left <= seconds { NEVER } else { single(sub(left, seconds)) });
            }
            // Both ways at once: one alone does not end it.
            if m.read_u8(at(third::TRACK_STICK_ENDS)) != 0 && m.single(at(third::YAW_VELOCITY)) != 0.0 && m.single(at(third::PITCH_VELOCITY)) != 0.0 {
                m.set(at(third::TRACK_TIME), NEVER);
            }
            let towards = m.cleared(0x70, 3);
            m.call(engine::GET_TRANSFORM, [object, 0, 0, 0, 0, towards]);
            let (position, focus) = (m.vector(towards), m.vector(at(base::FOCUS_OFFSET)));
            m.set_vector(towards, normalized(std::array::from_fn(|i| single(sub(position[i], focus[i])))));
            let how = [third::TRACK_PITCH, third::TRACK_YAW, third::TRACK_SPEED].map(|offset| m.single(at(offset)));
            m.set_orientation(camera, towards, how);
        });
    }

    /// `seconds` pass for the stick, and the camera turns with it. Returns whether
    /// the player turns the camera or it turns by itself, so that nothing else
    /// should: not 0 then.
    fn take_input(&mut self, camera: u32, seconds: f64) -> u8 {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::TAKE_INPUT, |m| {
            let time = m.single(at(third::RECENTER_TIME));
            if time >= 0.0 {
                m.set(at(third::RECENTER_TIME), single(add(time, seconds)));
            }
            if m.call(engine::INPUT_PRESSED, [0x21, 0x10]) as u8 != 0 {
                m.set(at(third::RECENTER_TIME), 0.0);
            }
            if m.input_value(0x41) != 0.0 || m.input_value(0x42) != 0.0 {
                m.set(at(third::RECENTER_TIME), -NEVER);
            } else if m.single(at(third::RECENTER_TIME)) >= 0.25 {
                let ahead = m.local(0x78);
                m.set_vector(ahead, m.vector(at(third::TARGET_FORWARD)));
                m.orient_to(camera, ahead, orient::EASE | orient::REST_PITCH | orient::LOCK, PI);
                m.set(at(third::RECENTER_TIME), -NEVER);
            }
            if m.read_u8(at(third::ORIENT_ACTIVE)) != 0 && m.read_u8(at(third::ORIENT_LOCKED)) != 0 {
                return 0; // it still turns with its target
            }

            let stick = [m.local(0x70), m.local(0x74)];
            m.read_stick(stick[0], stick[1]);
            let velocities = [third::YAW_VELOCITY, third::PITCH_VELOCITY].map(at);
            for (i, (stick, velocity)) in (0..).zip(stick.into_iter().zip(velocities)) {
                let acceleration = m.single(at(third::ACCELERATIONS + 4 * i));
                let goal = single(mul(-m.single(stick), m.single(at(third::SPEEDS + 4 * i))));
                let next = if acceleration == 0.0 { goal } else { step(m.single(velocity), goal, [acceleration, seconds]) };
                m.set(velocity, next);
            }
            m.set(at(third::FOLLOW_WAIT), single(sub(m.single(at(third::FOLLOW_WAIT)), seconds)));
            let velocities = velocities.map(|velocity| m.single(velocity));
            if velocities == [0.0, 0.0] {
                return m.read_u8(at(third::ORIENT_ACTIVE));
            }
            let angles = [third::YAW, third::PITCH].map(|offset| m.single(at(offset)));
            let delay = m.single(at(third::FOLLOW_DELAY));
            m.write_u8(at(third::ORIENT_ACTIVE), 0);
            m.set(at(third::FOLLOW_WAIT), delay);
            m.set(at(third::YAW), single(mul_add(seconds, velocities[0], angles[0])));
            m.set(at(third::PITCH), single(mul_add(seconds, velocities[1], angles[1])));
            wrap_yaw(m.memory, camera);
            clamp_pitch(m.memory, camera);
            1
        })
    }

    // ---- what a Camera3rd does by itself ----

    /// Where the target goes, to 0x70 in the frame.
    fn target_velocity(&mut self, camera: u32) -> u32 {
        let velocity = self.cleared(0x70, 3);
        if self.read_u8(camera.wrapping_add(third::OWN_VELOCITY)) == 0 {
            let target = self.read(camera.wrapping_add(base::TARGET));
            self.call(engine::VELOCITY, [target, 0, velocity]);
        } else {
            self.set_vector(velocity, self.vector(camera.wrapping_add(third::VELOCITY)));
        }
        velocity
    }

    /// Turns behind the target, or in front of it if that is nearer.
    fn follow_yaw(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::FOLLOW_YAW, |m| {
            if m.single(at(third::YAW_FOLLOW)) == 0.0 || m.single(at(third::FOLLOW_WAIT)) > 0.0 {
                return;
            }
            let direction = m.target_velocity(camera);
            let [x, _, z] = m.vector(direction);
            m.set(direction.wrapping_add(4), 0.0);
            if single(mul_add(z, z, single(mul_add(x, x, 0.0)))) < SLOW {
                if m.read(at(third::FLAGS)) & third::STILL_KEEPS_YAW != 0 {
                    return;
                }
                let [x, _, z] = m.vector(at(third::TARGET_FORWARD));
                m.set_vector(direction, [x, 0.0, z]);
            }
            let mut goal = m.yaw_to(camera, direction);
            let yaw = m.single(at(third::YAW));
            if single(sub(yaw, PI)) > goal {
                goal = single(add(goal, TWO_PI));
            } else if single(add(yaw, PI)) < goal {
                goal = single(sub(goal, TWO_PI));
            }
            if single(add(yaw, HALF_PI)) < goal {
                goal = single(sub(single(add(single(add(yaw, yaw)), PI)), goal));
            } else if single(sub(yaw, HALF_PI)) > goal {
                goal = single(sub(single(sub(single(add(yaw, yaw)), PI)), goal));
            }
            let speed = single(mul(single(sub(goal, yaw)).abs(), m.single(at(third::YAW_FOLLOW))));
            m.set(at(third::YAW), step(yaw, goal, [seconds, speed]));
            wrap_yaw(m.memory, camera);
        });
    }

    /// Goes back to the rest pitch while the target moves.
    fn follow_pitch(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::FOLLOW_PITCH, |m| {
            if m.single(at(third::PITCH_FOLLOW)) == 0.0 || m.single(at(third::FOLLOW_WAIT)) > 0.0 {
                return;
            }
            let velocity = m.target_velocity(camera);
            let [x, y, z] = m.vector(velocity);
            let square = single(mul_add(z, z, single(mul_add(x, x, single(mul(y, y))))));
            if square < SLOW && m.read(at(third::FLAGS)) & third::STILL_KEEPS_PITCH != 0 {
                return;
            }
            let gain = magnitude(m.single(at(third::PITCH_FOLLOW)));
            let (goal, pitch) = (-m.single(at(third::REST_PITCH)), m.single(at(third::PITCH)));
            let speed = single(mul(gain, single(sub(goal, pitch)).abs()));
            m.set(at(third::PITCH), step(pitch, goal, [seconds, speed]));
            clamp_pitch(m.memory, camera);
        });
    }

    /// Leans into a turn, and back.
    fn roll(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::ROLL, |m| {
            let gain = m.single(at(third::ROLL_GAIN));
            if !(gain > 0.0) {
                return;
            }
            let velocity = m.single(at(third::YAW_VELOCITY));
            let part = single(div(velocity, m.single(at(third::SPEEDS))));
            let part = if part < 1.0 { single(mul(part, part)) } else { 1.0 }; // no limit to the left
            let (roll, rest) = (m.single(at(third::ROLL)), m.single(at(third::REST_ROLL)));
            let (goal, speed) = if part > 0.0 {
                let side = if velocity > 0.0 { 1.0 } else { -1.0 };
                let lean = single(mul(part, m.single(at(third::ROLL_AMPLITUDE))));
                let goal = single(mul_add(side, lean, rest));
                (goal, single(mul(single(sub(goal, roll)).abs(), gain)))
            } else {
                (rest, single(mul(magnitude(single(sub(rest, roll))), single(add(gain, gain)))))
            };
            let next = step(roll, goal, [seconds, speed]);
            if next == roll {
                return;
            }
            let (rolled, basis) = (m.local(0x70), at(third::BASIS));
            m.with([single(sub(rest, next))]).call_module(module::ROTATE_BASIS, [rolled, basis, at(third::FORWARD)]);
            copy_basis(m.memory, basis, rolled);
            m.set(at(third::ROLL), next);
        });
    }

    /// Loads a `Camera3rd`'s configuration, and looks at the hero.
    fn load_third(&mut self, camera: u32) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::LOAD_THIRD, |m| {
            load_base_config(m.memory, camera);
            let config = m.call(engine::CONFIG, [CURRENT, 0]);
            load_third_config(m.memory, camera, config);
            let hero = m.resolve_hero();
            m.write(at(base::TARGET), hero);
            m.write(at(0x5C), m.read(global::CAMERA_WORD));
            m.set_vector(at(base::TARGET_OFFSET), [0.0, single(add(m.single(at(third::HEIGHT)), 1.0)), 0.0]);
            m.write(at(0x234), NO_HANDLE);
            m.call(engine::SEND, [hero, 0, message::LOADED, at(0x234)]);
            stop_orienting(m.memory, camera);
        });
    }

    // ---- messages ----

    /// Returns r3.
    fn third_on_message(&mut self, camera: u32, id: u32, payload: u32) -> u32 {
        let at = |offset| camera.wrapping_add(offset);
        let sent = |offset| payload.wrapping_add(offset);
        self.framed(frame::THIRD_ON_MESSAGE, |m| {
            match id {
                message::ORIENT_AHEAD => {
                    let speed = if payload == 0 { PI } else { m.single(payload) };
                    let ease = if speed > 0.0 { orient::EASE } else { 0 };
                    m.call_method(camera, method::PLACE_TARGET, [at(third::TARGET_POSITION), at(third::TARGET_BASIS)]);
                    let ahead = m.local(0x70);
                    m.set_vector(ahead, m.vector(at(third::TARGET_FORWARD)));
                    m.orient_to(camera, ahead, ease | orient::REST_PITCH | orient::LOCK, speed);
                }
                message::SET_DISTANCE => {
                    // The times first: a new delay of 0 leaves the distance as it is.
                    set_damper_times(m.memory, at(third::DISTANCE), sent(0xC));
                    set_target(m.memory, at(third::DISTANCE), m.single(sent(8)));
                }
                message::BREAK_ORIENTATION => break_orientation(m.memory, camera, payload),
                message::LOOK_AT => {
                    if !has_no_orbit(m.memory, camera) {
                        let (to, from) = (m.vector(payload), m.vector(at(third::TARGET_POSITION)));
                        let towards = m.local(0x7C);
                        m.set_vector(towards, normalized(std::array::from_fn(|i| single(sub(to[i], from[i])))));
                        m.orient_to(camera, towards, orient::EASE, PI);
                    }
                }
                message::TRACK_OBJECT => {
                    for offset in (0..0x14).step_by(4) {
                        m.write(at(third::TRACK_PITCH + offset), m.read(sent(8 + offset)));
                    }
                    m.write_u8(at(third::TRACK_STICK_ENDS), m.read_u8(sent(0x1C)));
                }
                message::SET_ORIENTATION => {
                    let towards = m.cleared(0x88, 3);
                    let direction = match m.read(sent(0x14)) {
                        0 => [0.0, 0.0, 1.0],
                        1 => {
                            let [x, _, z] = m.vector(at(third::TARGET_FORWARD));
                            [x, 0.0, z]
                        }
                        2 => m.vector(at(third::FORWARD)),
                        _ => [0.0; 3],
                    };
                    m.set_vector(towards, direction);
                    let how = [8, 0xC, 0x10].map(|offset| m.single(sent(offset)));
                    m.set_orientation(camera, towards, how);
                }
                message::OWN_VELOCITY => m.write_u8(at(third::OWN_VELOCITY), m.read_u8(payload)),
                message::SET_2BF => m.write_u8(at(0x2BF), m.read_u8(payload)),
                _ => {
                    if id == message::KEEP_PITCH {
                        m.write_u8(at(third::KEEPS_PITCH), 1);
                    }
                    return m.call_module(module::BASE_ON_MESSAGE, [camera, id, payload]);
                }
            }
            1
        })
    }

    fn combat_on_message(&mut self, camera: u32, id: u32, payload: u32) -> u32 {
        self.framed(frame::COMBAT_ON_MESSAGE, |m| {
            if id != message::SET_DISTANCE {
                return m.third_on_message(camera, id, payload);
            }
            // The other way round than above: the old delay counts.
            let damper = camera.wrapping_add(combat::NEAR_DISTANCE);
            set_target(m.memory, damper, m.single(payload.wrapping_add(8)));
            set_damper_times(m.memory, damper, payload.wrapping_add(0xC));
            1
        })
    }

    fn rubber_band_on_message(&mut self, camera: u32, id: u32, payload: u32) -> u32 {
        self.framed(frame::RUBBER_BAND_ON_MESSAGE, |m| {
            if id != message::RESET {
                return m.third_on_message(camera, id, payload);
            }
            restart_rubber_band(m.memory, camera);
            0
        })
    }

    // ---- frames ----

    /// Calls a method with the seconds that passed.
    fn pass(&mut self, camera: u32, method: u32, seconds: f64) {
        self.with([seconds]).call_method(camera, method, []);
    }
    fn place_target(&mut self, camera: u32) {
        let [position, basis] = [third::TARGET_POSITION, third::TARGET_BASIS].map(|offset| camera.wrapping_add(offset));
        self.call_method(camera, method::PLACE_TARGET, [position, basis]);
    }
    fn follow(&mut self, camera: u32, seconds: f64) {
        self.pass(camera, method::FOLLOW_YAW, seconds);
        self.pass(camera, method::FOLLOW_PITCH, seconds);
    }
    fn show(&mut self, camera: u32) {
        let [up, forward, position] = [third::UP, third::FORWARD, third::POSITION].map(|offset| camera.wrapping_add(offset));
        self.set_transform(up, forward, position);
    }

    fn update_third(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::UPDATE_THIRD, |m| {
            m.with([seconds]).call_module(module::BASE_UPDATE, [camera]);
            step_damper(m.memory, at(third::DISTANCE), seconds);
            // The velocity is where the target was, for now.
            if m.read_u8(at(third::OWN_VELOCITY)) != 0 {
                let (to, from) = (at(third::VELOCITY), at(third::TARGET_POSITION));
                copy_single(m.memory, to, from);
                let y = m.single(from.wrapping_add(4));
                copy_single(m.memory, to.wrapping_add(8), from.wrapping_add(8));
                m.set(to.wrapping_add(4), y);
            }
            m.place_target(camera);
            if m.read_u8(at(third::OWN_VELOCITY)) != 0 {
                let velocity = if seconds > 0.0 {
                    let frequency = single(div(1.0, seconds));
                    let (now, before) = (m.vector(at(third::TARGET_POSITION)), m.vector(at(third::VELOCITY)));
                    std::array::from_fn(|i| single(mul(single(sub(now[i], before[i])), frequency)))
                } else {
                    m.vector(ZERO_VECTOR)
                };
                m.set_vector(at(third::VELOCITY), velocity);
            }
            m.call_method(camera, method::UPDATE_ORBIT, []);
            if m.read(at(third::FLAGS)) & third::UPRIGHT != 0 {
                m.call_module(module::UPRIGHT_BASIS, [at(third::TARGET_BASIS), UP_AXIS, at(third::TARGET_FORWARD)]);
            }
            if m.take_input(camera, seconds) == 0 {
                m.follow(camera, seconds);
            }
            step_orient(m.memory, camera, seconds);
            m.track(camera, seconds);
            m.call_method(camera, method::PLACE, []);
            m.pass(camera, method::AFTER_PLACE, seconds);
            m.pass(camera, method::ROLL, seconds);
            m.show(camera);
        });
    }

    /// Looks from the hero to the enemy. The pitch has no limits here.
    fn aim(&mut self, camera: u32) {
        let at = |offset| camera.wrapping_add(offset);
        let (hero, enemy) = (self.vector(at(combat::HERO)), self.vector(at(combat::ENEMY)));
        let way: Vector = std::array::from_fn(|i| single(sub(enemy[i], hero[i])));
        let direction = self.local(0x7C);
        self.set_vector(direction, way);
        if self.read(at(third::FLAGS)) & third::AIM_KEEPS_PITCH == 0 && self.read_u8(at(third::KEEPS_PITCH)) == 0 {
            let (up, height) = (self.vector(at(third::ORBIT_UP)), self.single(at(third::HEIGHT)));
            let lower = self.local(0x70);
            self.set_vector(lower, std::array::from_fn(|i| single(sub(way[i], single(mul(single(add(up[i], up[i])), height))))));
            let from_up = self.angle(lower, at(third::ORBIT_UP));
            self.set(at(third::PITCH), single(sub(HALF_PI, from_up)));
        }
        let yaw = self.yaw_to(camera, direction);
        self.set(at(third::YAW), single(add(yaw, self.single(at(third::AIM_YAW)))));
    }

    fn update_combat(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::UPDATE_COMBAT, |m| {
            m.with([seconds]).call_module(module::BASE_UPDATE, [camera]);
            step_damper(m.memory, at(third::DISTANCE), seconds);
            step_damper(m.memory, at(combat::NEAR_DISTANCE), seconds);
            m.place_target(camera);
            m.call_method(camera, method::UPDATE_ORBIT, []);
            let target = m.read(at(base::TARGET));
            m.call(engine::TARGET_POSITIONS, [target, 0, at(combat::HERO), at(combat::HERO_BASIS)]);
            if m.take_input(camera, seconds) == 0 {
                m.follow(camera, seconds);
            } else {
                let [aim, distance] = [combat::AIM_WAIT, combat::DISTANCE_WAIT].map(|offset| m.single(at(offset)));
                m.set(at(combat::AIM_WAIT_LEFT), aim);
                m.set(at(combat::DISTANCE_WAIT_LEFT), distance);
            }
            m.with([seconds]).call_module(module::FIND_ENEMY, [camera]);
            let acts = |m: &Self, how, wait| {
                m.read_u8(at(how)) != 0 && m.read(at(combat::ENEMY_HANDLE)) != NO_HANDLE && m.single(at(wait)) <= 0.0
            };
            if acts(m, combat::MOVES_BACK, combat::DISTANCE_WAIT_LEFT) {
                update_combat_distance(m.memory, camera);
            }
            if acts(m, combat::AIMS, combat::AIM_WAIT_LEFT) {
                let hidden = m.read_u8(at(combat::AIMS_AT_HIDDEN)) == 0 && {
                    let [a, b] = global::VISIBILITY.map(|address| m.read(address));
                    m.call_module(module::IS_HIDDEN, [a, b, at(combat::ENEMY)]) as u8 != 0
                };
                if !hidden {
                    m.aim(camera);
                }
            }
            step_orient(m.memory, camera, seconds);
            m.track(camera, seconds);
            m.call_method(camera, method::PLACE, []);
            m.pass(camera, method::AFTER_PLACE, seconds);
            m.show(camera);
            for wait in [combat::DISTANCE_WAIT_LEFT, combat::AIM_WAIT_LEFT].map(at) {
                let left = m.single(wait);
                if left > 0.0 {
                    m.set(wait, single(sub(left, seconds)));
                }
            }
        });
    }

    fn update_rubber_band(&mut self, camera: u32, seconds: f64) {
        self.framed(frame::UPDATE_RUBBER_BAND, |m| {
            step_rubber_band(m.memory, camera, seconds);
            m.update_third(camera, seconds);
        });
    }

    /// `CameraWebSwing`: how far one can look up and down. Farther while the stick
    /// is down, and for some time after that.
    fn update_swing_limits(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::SWING_LIMITS, |m| {
            let stick = m.cleared(0x70, 2);
            m.read_stick(stick, stick.wrapping_add(4));
            let pointer = m.read(at(web_swing::CONFIG));
            // Asked for again each time, as in the original.
            let config = |offset| m.read(pointer).wrapping_add(offset);
            let [low, high] = [0x44, 0x48].map(|offset| m.single(config(offset)));
            let low = if m.read_u8(at(web_swing::TILTS)) & 1 != 0 { radians(low, PI) } else { -f64::from(f32::from_bits(0x3F91_361E)) };
            if m.single(stick.wrapping_add(4)) > f64::from(0.1f32) {
                m.set(at(third::PITCH_MIN), radians(m.single(config(0xC8)), PI));
                m.set(at(third::PITCH_MAX), radians(m.single(config(0xC4)), PI));
                copy_single(m.memory, at(web_swing::LIMIT_HOLD), config(0xCC));
                return;
            }
            let hold = m.single(at(web_swing::LIMIT_HOLD));
            if !(hold <= 0.0) {
                m.set(at(web_swing::LIMIT_HOLD), single(sub(hold, seconds)));
                return;
            }
            let speed = m.single(at(third::PITCH_FOLLOW));
            for (limit, goal) in [(third::PITCH_MIN, low), (third::PITCH_MAX, radians(high, PI))] {
                m.set(at(limit), step(m.single(at(limit)), goal, [seconds, speed]));
            }
        });
    }

    /// `CameraWebSwing`: goes up when the hero falls, and down when they climb.
    fn update_web_swing(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::UPDATE_WEB_SWING, |m| {
            // Looked up before the hero is.
            let get_velocity = m.descriptor(engine::VELOCITY);
            let velocity = m.cleared(0x70, 3);
            let hero = m.resolve_hero();
            m.call_descriptor(get_velocity, [hero, 0, velocity]);
            let up = m.single(velocity.wrapping_add(4));
            let tilts = m.read_u8(at(web_swing::TILTS)) & 1 != 0;
            let pointer = m.read(at(web_swing::CONFIG));
            let config = |offset| m.single(m.read(pointer).wrapping_add(offset));
            let height = m.single(at(third::HEIGHT));
            let next = if !tilts && up > 0.0 {
                step(height, config(0x38), [seconds, 0.8f32.into()])
            } else {
                let gain = config(if up < 0.0 { 0xD8 } else { 0xD4 });
                let next = single(sub(height, single(mul(seconds, single(mul(gain, up))))));
                m.set(at(third::HEIGHT), next);
                limited(next, config(0xE0), -config(0xDC))
            };
            m.set(at(third::HEIGHT), next);
            m.update_swing_limits(camera, seconds);
            m.update_rubber_band(camera, seconds);
            for function in module::AFTER_SWING {
                m.with([seconds]).call_module(function, [camera]);
            }
        });
    }

    // ---- cameras on walls ----

    /// `Camera3rdCrawl`: its normal follows the hero's, by its own clock.
    fn smooth_normal(&mut self, camera: u32) {
        self.framed(frame::SMOOTH_NORMAL, |m| {
            m.call(engine::FRAME_TIME, [GAME_CLOCK]);
            let part = single(mul(m.result(), 4.0));
            let address = camera.wrapping_add(third_crawl::NORMAL);
            let (goal, normal) = (m.vector(camera.wrapping_add(third_crawl::HERO_NORMAL)), m.vector(address));
            m.set_vector(address, normalized(std::array::from_fn(|i| single(mul_add(part, single(sub(goal[i], normal[i])), normal[i])))));
        });
    }

    /// `CameraCrawl`: turns to the surface the hero is on now, half a turn a second.
    fn align_crawl(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::ALIGN_CRAWL, |m| {
            let apart = m.angle(at(crawl::TARGET_NORMAL), at(crawl::NORMAL));
            if !(apart > f64::from(0.001f32)) {
                return;
            }
            let axis = m.local(0x94);
            m.set_vector(axis, normalized(cross(m.vector(at(crawl::TARGET_NORMAL)), m.vector(at(crawl::NORMAL)))));
            let most = single(mul(seconds, PI));
            let angle = if apart > most { most } else { apart };
            for (vector, scratch) in [(crawl::NORMAL, 0x88), (crawl::FORWARD, 0x7C), (crawl::RIGHT, 0x70)] {
                m.rotate(at(vector), axis, angle, m.local(scratch));
            }
        });
    }

    /// `CameraCrawl`: looks along the surface to start with.
    fn start_crawl(&mut self, camera: u32) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::START_CRAWL, |m| {
            let [x, y, z] = m.vector(at(crawl::NORMAL));
            if single(mul_add(z, z, single(mul_add(x, x, single(mul(y, y)))))) == 0.0 {
                return;
            }
            // Not down onto a floor.
            let [x, y, z] = if magnitude(y) < f64::from(0.99f32) { [x, y, z] } else { m.vector(at(crawl::FORWARD)).map(|part| -part) };
            let direction = m.local(0x70);
            m.set_vector(direction, [x, single(sub(y, 1.0)), z]);
            let yaw = m.signed_angle(at(crawl::FORWARD), direction, at(crawl::NORMAL));
            m.set(at(crawl::YAW_TARGET), yaw);
            m.set(at(crawl::YAW), yaw);
            let from_normal = m.angle(at(crawl::NORMAL), direction);
            let pitch = -single(sub(from_normal, HALF_PI));
            m.set(at(crawl::PITCH_TARGET), pitch);
            m.set(at(crawl::PITCH), pitch);
            limit_crawl(m.memory, camera);
        });
    }

    /// `CameraCrawl`: goes behind the hero, but not into a wall.
    fn place_crawl(&mut self, camera: u32) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::PLACE_CRAWL, |m| {
            let position = m.cleared(0x88, 6);
            let eye = m.local(0x94);
            for (angle, from, axis, scratch) in
                [(crawl::PITCH, at(crawl::FORWARD), crawl::RIGHT, 0x7C), (crawl::YAW, eye, crawl::NORMAL, 0x70)]
            {
                let angle = m.single(at(angle));
                let turned = m.local(scratch);
                m.with([angle]).call_module(module::ROTATE_VECTOR, [turned, from, at(axis)]);
                m.set_vector(eye, m.vector(turned));
            }
            m.set_vector(eye, m.vector(eye).map(|part| single(mul(part, 3.0))));

            let get_transform = m.descriptor(engine::GET_TRANSFORM); // before the hero is
            let hero = m.resolve_hero();
            m.call_descriptor(get_transform, [hero, 0, 0, 0, 0, position]);
            let (normal, hero, back) = (m.vector(at(crawl::NORMAL)), m.vector(position), m.vector(eye));
            let above: Vector = std::array::from_fn(|i| single(mul_add(normal[i], 3.0, hero[i])));
            m.set_vector(position, above);
            m.set_vector(eye, std::array::from_fn(|i| single(add(back[i], above[i]))));

            let avoid_walls = m.read(m.read(camera).wrapping_add(method::AVOID_WALLS)); // before the time is
            m.call(engine::FRAME_TIME, [GAME_CLOCK]);
            let seconds = m.result();
            m.with([seconds, 1.0]).call_descriptor(avoid_walls, [camera, 0, 0, position, eye]);
            m.set_transform(0, 0, eye);
        });
    }

    /// `CameraCrawl`: looks at a point above the hero, a higher one from below.
    fn aim_crawl(&mut self, camera: u32) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::AIM_CRAWL, |m| {
            let eye = m.cleared(0x70, 6);
            let look = m.local(0x7C);
            m.call(engine::GET_TRANSFORM, [CURRENT, 0, 0, 0, 0, eye]);
            let get_transform = m.descriptor(engine::GET_TRANSFORM);
            let hero = m.resolve_hero();
            m.call_descriptor(get_transform, [hero, 0, 0, 0, 0, look]);
            let pitch = m.single(at(crawl::PITCH));
            let height = if pitch > 0.0 {
                1.5
            } else {
                single(mul_add(magnitude(single(div(pitch, STEEPEST_CRAWL))), (-0.7f32).into(), 1.5))
            };
            let (normal, hero, from) = (m.vector(at(crawl::NORMAL)), m.vector(look), m.vector(eye));
            m.set_vector(look, std::array::from_fn(|i| single(sub(single(mul_add(height, normal[i], hero[i])), from[i]))));
            let basis = m.cleared(0x88, 9);
            m.call_module(module::LOOK_BASIS, [basis, look, at(crawl::NORMAL)]);
            m.set_transform(basis.wrapping_add(0xC), basis.wrapping_add(0x18), 0);
        });
    }

    /// `CameraCrawl`. Its pitch goes the other way than a `Camera3rd`'s.
    fn update_crawl(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        self.framed(frame::UPDATE_CRAWL, |m| {
            m.align_crawl(camera, seconds);
            m.set(at(crawl::IDLE_TIME), single(add(seconds, m.single(at(crawl::IDLE_TIME)))));
            let stick = m.cleared(0x70, 2);
            if m.read_stick(stick, stick.wrapping_add(4)) {
                m.write(at(crawl::IDLE_TIME), 0);
                let speeds = [-m.single(stick), m.single(stick.wrapping_add(4))].map(|part| single(mul(part, PI)));
                let angles = [crawl::YAW, crawl::PITCH].map(|offset| m.single(at(offset)));
                for (i, both) in [[crawl::YAW, crawl::YAW_TARGET], [crawl::PITCH, crawl::PITCH_TARGET]].into_iter().enumerate() {
                    let angle = single(mul_add(seconds, speeds[i], angles[i]));
                    both.into_iter().for_each(|offset| m.set(at(offset), angle));
                }
            }
            limit_crawl(m.memory, camera);
            m.place_crawl(camera);
            m.aim_crawl(camera);
        });
    }

    // ---- first person ----

    /// `CameraFocus`. The port's mouse adds to the look angles before this, with no
    /// limits: those are here.
    fn update_focus(&mut self, camera: u32, seconds: f64) {
        let at = |offset| camera.wrapping_add(offset);
        /// 0.4 pi: how fast one looks back to the middle, for each radian away.
        const BACK: f64 = f32::from_bits(0x3FA0_D97C) as f64;
        self.framed(frame::UPDATE_FOCUS, |m| {
            m.with([seconds]).call_module(module::BASE_UPDATE, [camera]);
            m.call(engine::SEND_SIZED, [CURRENT, 0, message::FOCUS_ACTIVE, 0, 0, 0]);
            m.with([seconds]).call_module(module::STEP_27C, [at(0x27C)]);

            let parameters = m.local(0x108);
            m.cleared(0x10C, 6);
            let direction = m.cleared(0x78, 6);
            let eye = direction.wrapping_add(0xC);
            m.with([seconds]).call_module(module::FOCUS_PARAMETERS, [camera, eye, direction, parameters]);
            let [turn_speed, most_yaw, most_pitch, field_of_view] = [0x24, 0x28, 0x2C, 0x30].map(|offset| parameters.wrapping_add(offset));

            let position = m.cleared(0x90, 3);
            let target = m.read(at(base::TARGET));
            m.call(engine::GET_TRANSFORM, [target, 0, 0, 0, 0, position]);
            let (from, offset) = (m.vector(position), m.vector(at(base::TARGET_OFFSET)));
            m.set_vector(position, std::array::from_fn(|i| single(add(from[i], offset[i]))));
            m.with([seconds, 2.0]).call_method(camera, method::AVOID_WALLS, [0, 0, position, eye]);

            let basis = at(focus::BASIS);
            m.call_module(module::TURN_TO_LOOK, [basis, direction, UP_AXIS]);
            m.call_module(module::TURN_TO_EYE, [basis, eye]);
            let speed = m.single(turn_speed);
            m.with([speed]).call_module(module::TURN_SPEED, [basis]);
            m.with([seconds]).call_module(module::TURN_APPLY, [basis, 0, CURRENT]);
            m.with([seconds]).call_module(module::TURN_STEP, [basis, 0, CURRENT]);

            let config = m.read(at(base::PREFAB));
            if m.read_u8(at(0xB6)) == 0 {
                let angle = m.single(field_of_view);
                if m.single(at(focus::FIELD_OF_VIEW)) != angle {
                    let word = m.read(at(0x168));
                    m.set(at(focus::FIELD_OF_VIEW), angle);
                    m.write(at(0x268), word);
                    let blend = m.single(config.wrapping_add(0x78));
                    let view = m.read(global::VIEW);
                    m.with([angle, blend, blend, NEVER]).call_module(module::SET_FIELD_OF_VIEW, [view, 0, 0, word]);
                }
            }
            if m.read(config.wrapping_add(0x48)) == 0 {
                return; // one cannot look around
            }

            let look = [focus::LOOK_YAW, focus::LOOK_PITCH].map(at);
            let basis_now = m.cleared(0x9C, 9);
            m.cleared(0x90, 3);
            let stick = [m.local(0x74), m.local(0x70)];
            if m.read_stick(stick[0], stick[1]) {
                let (stick, speed, angles) = (stick.map(|part| m.single(part)), m.single(turn_speed), look.map(|angle| m.single(angle)));
                for i in 0..2 {
                    m.set(look[i], single(mul_add(seconds, single(mul(-stick[i], speed)), angles[i])));
                }
            } else {
                for angle in look {
                    let away = m.single(angle);
                    let speed = single(mul(magnitude(single(sub(0.0, away))), BACK));
                    m.set(angle, step(away, 0.0, [seconds, speed]));
                }
            }
            let [up, forward] = [0xC, 0x18].map(|offset| basis_now.wrapping_add(offset));
            m.call(engine::GET_TRANSFORM, [CURRENT, 0, basis_now, up, forward, position]);
            if m.read(config.wrapping_add(0x64)) != 0 {
                for (angle, most) in look.into_iter().zip([most_yaw, most_pitch]) {
                    let most = m.single(most);
                    m.set(angle, limited(m.single(angle), most, -most));
                }
            } else {
                m.call_module(module::LIMIT_LOOK, [camera, look[0], basis_now, position]);
            }

            let turned = m.local(0xE4);
            let yaw = m.single(look[0]);
            m.with([yaw]).call_module(module::ROTATE_BASIS_Y, [turned, basis_now]);
            copy_basis(m.memory, basis_now, turned);
            let turned = m.local(0xC0);
            let pitch = m.single(look[1]);
            m.with([pitch]).call_module(module::ROTATE_BASIS, [turned, basis_now, basis_now]);
            copy_basis(m.memory, basis_now, turned);
            m.call_module(module::TURN_SET, [basis, basis_now]);
            m.with([seconds]).call_module(module::TURN_STEP, [basis, 0, CURRENT]);
        });
    }
}
/// The square of a speed below which a target stands still.
const SLOW: f64 = 0.1f32 as f64;

// ---- entry points ------------------------------------------------------------

/// The addresses in r3 and r4, of which the low 32 bits count.
fn arguments(c: &PpuContext) -> (u32, u32) {
    (c.gpr[3] as u32, c.gpr[4] as u32)
}

/// 0x30874D60: `Camera3rd` at r3 turns for f1 seconds.
pub fn camera3rd_step_orient(c: &mut PpuContext, memory: &impl GuestMemory) {
    step_orient(memory, arguments(c).0, c.fpr[1]);
}

/// 0x30874EB0: wraps the yaw of the `Camera3rd` at r3.
pub fn camera3rd_wrap_yaw(c: &mut PpuContext, memory: &impl GuestMemory) {
    wrap_yaw(memory, arguments(c).0);
}

/// 0x30874EF4: clamps the pitch of the `Camera3rd` at r3.
pub fn camera3rd_clamp_pitch(c: &mut PpuContext, memory: &impl GuestMemory) {
    clamp_pitch(memory, arguments(c).0);
}

/// 0x30878E88: the distance of the `Camera3rdCombat` at r3.
pub fn combat_update_distance(c: &mut PpuContext, memory: &impl GuestMemory) {
    update_combat_distance(memory, arguments(c).0);
}

/// 0x30899F98: the distance of the `CameraRubberBand` at r3, f1 seconds later.
pub fn rubber_band_step_distance(c: &mut PpuContext, memory: &impl GuestMemory) {
    step_rubber_band(memory, arguments(c).0, c.fpr[1]);
}

/// 0x3087D548: gives the `CameraCrawl` at r3 the normal at r4.
pub fn crawl_on_set_normal(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (camera, normal) = arguments(c);
    set_crawl_normal(memory, camera, normal);
}

/// 0x308732D4, slot +0x18: loads the configuration of the camera at r3.
pub fn base_load_config(c: &mut PpuContext, memory: &impl GuestMemory) {
    load_base_config(memory, arguments(c).0);
}

/// 0x30873388, slot +0x28: resets the camera at r3.
pub fn base_reset(c: &mut PpuContext, memory: &impl GuestMemory) {
    reset(memory, arguments(c).0);
}

/// 0x308750F4, slot +0x28: resets the `Camera3rd` at r3.
pub fn camera3rd_reset(c: &mut PpuContext, memory: &impl GuestMemory) {
    reset_third(memory, arguments(c).0);
}

/// 0x30879FC0, slot +0x28: resets the `Camera3rdLoose` at r3.
pub fn loose_reset(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (camera, _) = arguments(c);
    for offset in [0x2D8, 0x2D0, 0x2D4] {
        memory.write_u32(camera.wrapping_add(offset), 0);
    }
    reset_third(memory, camera);
}

/// 0x3087A634, slot +0x28: resets the `Camera3rdTransition` at r3.
pub fn transition_reset(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (camera, _) = arguments(c);
    memory.write_u32(camera.wrapping_add(0x2C8), 0xFFFF_FFFF);
    reset_third(memory, camera);
}

/// 0x30871F10, slot +0x44: the focus offset of the camera at r3, to r4.
pub fn base_focus_offset(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (camera, out) = arguments(c);
    let offset = read_vector(memory, camera.wrapping_add(base::FOCUS_OFFSET));
    write_vector(memory, out, offset);
}

/// 0x308FC858, slot +0x44: the same for a `Camera3rdCrawl`, from its target.
pub fn camera3rd_crawl_focus_offset(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (camera, out) = arguments(c);
    let focus = read_vector(memory, camera.wrapping_add(base::FOCUS_OFFSET));
    let target = read_vector(memory, camera.wrapping_add(base::TARGET_OFFSET));
    write_vector(memory, out, std::array::from_fn(|i| single(add(focus[i], target[i]))));
}

/// 0x30871860, slot +0x58: replaces a 5 at r4 by a word of the camera at r3.
pub fn base_replace_five(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (camera, word) = arguments(c);
    if memory.read_u32(word) == 5 {
        memory.write_u32(word, memory.read_u32(camera.wrapping_add(base::BONE_OF_FIVE)));
    }
}

/// 0x30881F7C, slot +0x30: starts the `CameraCrawlDrop` at r3 from the vector at
/// r4 + 4 and the basis at r4 + 0x10.
pub fn crawl_drop_start(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (camera, data) = arguments(c);
    let (at, from) = (|offset| camera.wrapping_add(offset), |offset| data.wrapping_add(offset));
    memory.write_u32(at(0x9C), 0);
    write_single(memory, at(base::BLEND_TIME), 0.2f32.into());
    copy_vector(memory, at(0x2E8), from(0x4));
    copy_basis(memory, at(0x2C4), from(0x10));
}

/// 0x308FD7B8, slot +0x78 of `Camera3rdFinisher`: r3 = 0.
pub fn finisher_no(c: &mut PpuContext, _: &impl GuestMemory) {
    c.gpr[3] = 0;
}

/// 0x30871438: writes where the right stick is to r3 and r4. r3 = 1 unless that is
/// the middle.
pub fn read_stick(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let (x, y) = arguments(c);
    c.gpr[3] = Caller::new(c, memory, calls).read_stick(x, y).into();
}

/// 0x30874FD0: f1 = the yaw with which the `Camera3rd` at r3 looks along the
/// vector at r4.
pub fn camera3rd_yaw_to(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let (camera, direction) = arguments(c);
    c.fpr[1] = Caller::new(c, memory, calls).framed(frame::YAW_TO, |m| m.yaw_to(camera, direction));
}

/// 0x3087500C: the same for the pitch.
pub fn camera3rd_pitch_to(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let (camera, direction) = arguments(c);
    c.fpr[1] = Caller::new(c, memory, calls).framed(frame::PITCH_TO, |m| m.pitch_to(camera, direction));
}

/// 0x30877144: turns the `Camera3rd` at r3 along the vector at r4, with the flags
/// r5 and the speed f1.
pub fn camera3rd_orient_to(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let ((camera, direction), flags, speed) = (arguments(c), c.gpr[5] as u32, c.fpr[1]);
    Caller::new(c, memory, calls).orient_to(camera, direction, flags, speed);
}

/// 0x30877908: the same, turned by the pitch f1 and the yaw f2 first. The speed is
/// f3.
pub fn camera3rd_set_orientation(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let ((camera, direction), how) = (arguments(c), [c.fpr[1], c.fpr[2], c.fpr[3]]);
    Caller::new(c, memory, calls).set_orientation(camera, direction, how);
}

/// 0x30877364: takes the stick for the `Camera3rd` at r3. r3 = 0 if it may also
/// turn by itself.
pub fn camera3rd_take_input(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let (camera, seconds) = (arguments(c).0, c.fpr[1]);
    c.gpr[3] = Caller::new(c, memory, calls).take_input(camera, seconds).into();
}

/// Declares entry points for what a camera (r3) does in some seconds (f1).
macro_rules! passing {
    ($($(#[$doc:meta])* $name:ident => $method:ident;)*) => {$(
        $(#[$doc])*
        pub fn $name(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
            let (camera, seconds) = (arguments(c).0, c.fpr[1]);
            Caller::new(c, memory, calls).$method(camera, seconds);
        }
    )*};
}
passing! {
    /// 0x30878130: the `Camera3rd` at r3 follows the object it tracks.
    camera3rd_track => track;
    /// 0x30876854, slot +0x68: it turns behind its target.
    camera3rd_follow_yaw => follow_yaw;
    /// 0x30876A98, slot +0x6C: it goes back to its rest pitch.
    camera3rd_follow_pitch => follow_pitch;
    /// 0x308764A8, slot +0x74: it leans.
    camera3rd_roll => roll;
    /// 0x30878394, slot +0x20: a frame of the `Camera3rd` at r3.
    camera3rd_update => update_third;
    /// 0x308793D8, slot +0x20: a frame of the `Camera3rdCombat` at r3.
    combat_update => update_combat;
    /// 0x3089A1BC, slot +0x20: a frame of the `CameraRubberBand` at r3.
    rubber_band_update => update_rubber_band;
    /// 0x3089EB58: how far one can look with the `CameraWebSwing` at r3.
    web_swing_update_limits => update_swing_limits;
    /// 0x3089F674, slot +0x20: a frame of the `CameraWebSwing` at r3.
    web_swing_update => update_web_swing;
    /// 0x3087DE98: the `CameraCrawl` at r3 turns to its new normal.
    crawl_align => align_crawl;
    /// 0x3087E1D0, slot +0x20: a frame of the `CameraCrawl` at r3.
    crawl_update => update_crawl;
    /// 0x3088C6EC, slot +0x20: a frame of the `CameraFocus` at r3.
    focus_update => update_focus;
}

/// Declares entry points for what a camera (r3) does at once.
macro_rules! acting {
    ($($(#[$doc:meta])* $name:ident => $method:ident;)*) => {$(
        $(#[$doc])*
        pub fn $name(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
            let (camera, _) = arguments(c);
            Caller::new(c, memory, calls).$method(camera);
        }
    )*};
}
acting! {
    /// 0x30876C5C, slot +0x18: loads the configuration of the `Camera3rd` at r3.
    camera3rd_load_config => load_third;
    /// 0x308FC568: the normal of the `Camera3rdCrawl` at r3 follows the hero's.
    camera3rd_crawl_smooth_normal => smooth_normal;
    /// 0x3087E378, slot +0x1C: where the `CameraCrawl` at r3 looks at first.
    crawl_start => start_crawl;
    /// 0x3087D2C0: puts the `CameraCrawl` at r3 behind the hero.
    crawl_place => place_crawl;
    /// 0x3087DC5C: points it at the hero.
    crawl_aim => aim_crawl;
}

/// Declares entry points for message handlers: a camera (r3) gets the message r4
/// with what is at r5. r3 = its answer.
macro_rules! receiving {
    ($($(#[$doc:meta])* $name:ident => $method:ident;)*) => {$(
        $(#[$doc])*
        pub fn $name(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
            let [camera, id, payload] = [3, 4, 5].map(|r: usize| c.gpr[r] as u32);
            c.gpr[3] = Caller::new(c, memory, calls).$method(camera, id, payload).into();
        }
    )*};
}
receiving! {
    /// 0x30877C00, slot +0x0C: `Camera3rd`.
    camera3rd_on_message => third_on_message;
    /// 0x30878D90, slot +0x0C: `Camera3rdCombat`.
    combat_on_message => combat_on_message;
    /// 0x3089A144, slot +0x0C: `CameraRubberBand`.
    rubber_band_on_message => rubber_band_on_message;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::Ram;

    const CAMERA: u32 = 0x100;

    fn camera(fields: &[(u32, f32)]) -> Ram {
        let ram = Ram::new(vec![0; 0x500]);
        for &(offset, value) in fields {
            ram.write_u32(CAMERA + offset, value.to_bits());
        }
        ram
    }
    fn field(ram: &Ram, offset: u32) -> f32 {
        f32::from_bits(ram.read_u32(CAMERA + offset))
    }

    #[test]
    fn an_ease_goes_from_0_to_1() {
        for (a, b) in [(0.25, 0.75), (0.0, 1.0), (2.0, 2.0)] {
            assert_eq!((ease(0.0, a, b), ease(1.0, a, b)), (0.0, 1.0));
        }
        assert_eq!(ease(0.5, 0.25, 0.75), 0.5);
        assert!(ease(f64::INFINITY, 0.25, 0.75).is_nan()); // an infinity times 0
    }

    #[test]
    fn yaw_wraps_once() {
        for (yaw, wrapped) in [(3.0, 3.0), (5.0, 5.0 - 6.283_185_5), (10.0, 10.0 - 6.283_185_5), (-10.0, -10.0 + 6.283_185_5)] {
            let ram = camera(&[(third::YAW, yaw)]);
            wrap_yaw(&ram, CAMERA);
            assert_eq!(field(&ram, third::YAW), wrapped);
        }
    }

    #[test]
    fn a_locked_camera_is_free_a_step_after_it_arrives() {
        let ram = camera(&[(third::EASE_RATE, 4.0), (third::TARGET, 1.0), (base::EASE_A, 0.25), (base::EASE_B, 0.75)]);
        ram.write_u8(CAMERA + third::ORIENT_ACTIVE, 1);
        ram.write_u8(CAMERA + third::ORIENT_LOCKED, 1);
        let mut seen = vec![];
        for _ in 0..5 {
            step_orient(&ram, CAMERA, 0.0625);
            seen.push((field(&ram, third::YAW), ram.read_u8(CAMERA + third::ORIENT_LOCKED)));
        }
        assert_eq!(seen, [(0.226_562_5, 1), (0.5, 1), (0.773_437_5, 1), (1.0, 1), (1.0, 0)]);
    }

    #[test]
    fn a_damper_takes_only_a_target_that_is_far_enough() {
        for (value, taken) in [(3.0, 3.0), (3.4, 3.0), (3.5, 3.5), (2.5, 2.5), (f64::NAN, 3.0)] {
            let at = |offset| third::DISTANCE + offset;
            let ram = camera(&[(at(damper::TARGET), 3.0), (at(damper::RATE), 1.0), (at(damper::DELAY), 0.5), (at(damper::THRESHOLD), 0.5)]);
            set_target(&ram, CAMERA + third::DISTANCE, value);
            assert_eq!(field(&ram, third::DISTANCE), taken);
        }
    }

    #[test]
    fn a_vector_without_a_direction_becomes_the_z_axis() {
        assert_eq!(normalized([0.0, 4.0, 0.0]), [0.0, 1.0, 0.0]);
        assert_eq!(normalized([1e-7, 0.0, 0.0]), [0.0, 0.0, 1.0]);
        assert_eq!(normalized([f64::NAN, 1.0, 0.0]), [0.0, 0.0, 1.0]);
        assert_eq!(cross([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]);
    }
}
