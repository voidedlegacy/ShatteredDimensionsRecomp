//! What the game's audio computes before Sony's mixer plays it: gains, panning,
//! pitch, fades, curves, and which stream or voice is next.
//!
//! The objects stay in guest memory: `AudioMgr`, its cues, their streams and the
//! categories they belong to. Other code, on other threads too, uses them.
//!
//! A value that others are computed from has a revision beside it, a 16-bit
//! count. Whoever changes the value adds one to it ([`change`]), and whoever
//! computes something from it keeps the count it has seen. So a revision only may
//! go up when the value is another one, or everything is computed again.
//!
//! Some of what the original does looks like mistakes, and is kept: the envelopes
//! jump to their end instead of getting there ([`step_envelope`]), and the wet
//! gain is compared with something else than what is stored ([`stream_gain`]).
//!
//! Scratch registers are not reproduced: no caller reads them. Results and memory
//! are the originals' to the last bit, NaNs included, so the order of operands
//! matters here, and so does every rounding. Powers and sines are the game's own.
//!
//! The rules: `docs/wave3_audio.md`, step 3A.
#![allow(clippy::neg_cmp_op_on_partial_ord, reason = "a NaN has to go the original's way")]

use crate::caller::{Caller, Frame};
use crate::float::{add, div, mul, mul_add, mul_sub, select, single, sqrt, sub};
use crate::gamelogic::{copy_single, read_single, write_single};
use crate::guest::{GuestCalls, GuestMemory, PpuContext};

/// `AudioMgr`. There is one, at [`manager::ADDRESS`], but some functions are told.
mod manager {
    pub const ADDRESS: u32 = 0x0075_D260;
    /// Revision, then the volume of everything, of cues with
    /// [`cue::OWN_VOLUME`](super::cue::OWN_VOLUME), and of all others.
    pub const VOLUME: u32 = ADDRESS + 0x8;
    /// The same for the pitch.
    pub const PITCH: u32 = ADDRESS + 0x18;
    pub const CUE_BUCKETS: u32 = 0x38;
    pub const CUE_BUCKET_COUNT: u32 = 0x3C;
    /// The position in the first listener's matrix, 0x40 bytes each.
    pub const LISTENER_POSITIONS: u32 = 0x8C;
    pub const LISTENER_VELOCITIES: u32 = 0x19C;
    /// Seven directions for each listener.
    pub const SPEAKERS: u32 = 0x330;
    /// Four records of 0x14 bytes: a revision, and an ID at +4.
    pub const ENVIRONMENTS: u32 = 0x4E4;
    pub const SPEAKERS_OUTDATED: u32 = 0x740;
}

/// Something that plays: one or more streams.
mod cue {
    pub const FLAGS: u32 = 0x0;
    pub const STATE: u32 = 0x4;
    pub const STREAM_COUNT: u32 = 0x10;
    pub const STREAMS: u32 = 0x14;
    /// The next one in the same bucket.
    pub const NEXT: u32 = 0x1C;
    /// Whom it belongs to. Its direction is at [`OWNER_DIRECTION`].
    pub const OWNER: u32 = 0x24;
    pub const OWNER_DIRECTION: u32 = 0x40;
    pub const POSITION: u32 = 0x38;
    pub const LAST_POSITION: u32 = 0x68;
    pub const VELOCITY: u32 = 0x74;
    /// The revision, with factors from +4 on.
    pub const VOLUME: u32 = 0x8C;
    pub const VOLUME_SET: u32 = 0x90;
    pub const VOLUME_OF_VARIABLES: u32 = 0x94;
    pub const WET_REVISION: u32 = 0xCE;
    pub const WET: u32 = 0xE0;
    /// The revision, with octaves from +4 on.
    pub const PITCH: u32 = 0xE8;
    pub const PITCH_SET: u32 = 0xEC;
    pub const PITCH_OF_VARIABLES: u32 = 0xF0;
    pub const DOPPLER: u32 = 0xF8;
    pub const FADE_KIND: u32 = 0xFC;
    pub const FADE_START: u32 = 0x100;
    pub const FADE_END: u32 = 0x104;
    pub const ID: u32 = 0x10C;
    pub const CATEGORY_ID: u32 = 0x118;
    pub const SETTINGS: u32 = 0x11C;
    pub const CATEGORY_OWNER: u32 = 0x120;
    pub const TIME: u32 = 0x150;
    pub const VOLUME_ENVELOPE: u32 = 0x158;
    pub const PITCH_ENVELOPE: u32 = 0x178;
    pub const LISTENER: u32 = 0x198;
    /// Lists of variables: for the volume in dB, the pitch in octaves, and others.
    pub const VOLUME_VARIABLES: u32 = 0x1B8;
    pub const PITCH_VARIABLES: u32 = 0x1BC;
    pub const OTHER_VARIABLES: u32 = 0x1C0;
    /// How fast it goes where its owner looks.
    pub const SPEED: u32 = 0x1DC;
    /// An object whose category, at +8, goes before the usual one.
    pub const OVERRIDE: u32 = 0x1E0;

    // FLAGS
    pub const PLAYS: u32 = 0x1001;
    pub const VELOCITY_CHANGED: u32 = 0x2;
    pub const OTHERS_CHANGED: u32 = 0x40;
    pub const VOLUMES_CHANGED: u32 = 0x80;
    pub const PITCHES_CHANGED: u32 = 0x100;
    /// The volume of all cues, and of a category, is not for this one.
    pub const OWN_VOLUME: u32 = 0x200;
    pub const VELOCITY_GIVEN: u32 = 0x20_0000;
    pub const VELOCITY_ALONG_OWNER: u32 = 0x40_0000;
    pub const SILENT: u32 = 0x0100_0000;

    // STATE
    pub const FADES_IN: u32 = 4;
    pub const FADES_OUT: u32 = 8;
    pub const INAUDIBLE: u32 = 0xC00;
}

/// A number that a curve makes something of.
mod variable {
    pub const ID: u32 = 0x0;
    pub const VALUE: u32 = 0x4;
    pub const RESULT: u32 = 0x8;
    pub const CURSOR: u32 = 0xC;
    pub const CURVE: u32 = 0x14;
    pub const NEXT: u32 = 0x18;
}

mod curve {
    pub const FLAGS: u32 = 0x0;
    pub const COUNT: u32 = 0x4;
    pub const CUTOFF: u32 = 0x18;
    pub const XS: u32 = 0x1C;
    pub const YS: u32 = 0x20;
    /// In `FLAGS`: from `CUTOFF` on there is nothing to hear.
    pub const HAS_CUTOFF: u32 = 0x1000_0000;
}

mod envelope {
    pub const ACTIVE: u32 = 0x0;
    /// The stream it changes.
    pub const TARGET: u32 = 0x4;
    pub const START: u32 = 0x8;
    pub const END: u32 = 0xC;
    pub const COUNT: u32 = 0x10;
    pub const CURSOR: u32 = 0x14;
    pub const XS: u32 = 0x18;
    pub const YS: u32 = 0x1C;
}

/// One file that plays.
mod stream {
    pub const STATE: u32 = 0x4;
    pub const FLAGS: u32 = 0xC;
    pub const ASSET: u32 = 0x10;
    /// The revisions its gains and its frequency were computed from.
    pub const SEEN_MASTER_VOLUME: u32 = 0x1C;
    pub const SEEN_VOLUME: u32 = 0x1E;
    pub const SEEN_WET: u32 = 0x20;
    pub const SEEN_CUE_VOLUME: u32 = 0x22;
    pub const SEEN_CATEGORY_VOLUME: u32 = 0x26;
    pub const SEEN_PITCH: u32 = 0x28;
    pub const SEEN_CUE_PITCH: u32 = 0x2A;
    pub const SEEN_CATEGORY_PITCH: u32 = 0x2C;
    pub const SEEN_MASTER_PITCH: u32 = 0x2E;
    /// Seen, when nothing was ever computed.
    pub const NEVER: u16 = 0xFFFF;
    pub const DRY: u32 = 0x34;
    pub const WET: u32 = 0x38;
    pub const FREQUENCY: u32 = 0x3C;
    pub const CUE: u32 = 0x40;
    pub const PRIORITY: u32 = 0x48;
    pub const AGE: u32 = 0x50;
    pub const SYNC: u32 = 0x80;
    pub const REGION: u32 = 0x84;
    pub const REGION_INDEX: u32 = 0x88;
    /// The revision, with factors from +4 on.
    pub const VOLUME: u32 = 0x90;
    pub const VOLUME_OF_ENVELOPE: u32 = 0xA0;
    /// The revision, with octaves from +4 on.
    pub const PITCH: u32 = 0xB0;
    pub const PITCH_OF_ENVELOPE: u32 = 0xBC;
    pub const PLAY_POSITION: u32 = 0xC0;
    pub const PLAY_BUFFER: u32 = 0xC4;
}

/// Cues of one kind, like music or voices. They are in a tree, and what one has
/// is for all below it.
mod category {
    pub const PARENT: u32 = 0x28;
    /// What the caches below were computed from: the revision, then its own number
    /// at +8 and the two products at +0x10 and +0x18.
    pub const VOLUME: u32 = 0x40;
    pub const VOLUME_REVISION: u32 = 0x42;
    /// Its two own factors, and the products of each up the tree.
    pub const FACTORS: [u32; 2] = [0x4C, 0x54];
    pub const PRODUCTS: [u32; 2] = [0x50, 0x58];
    pub const PITCH: u32 = 0x64;
    pub const PITCH_REVISION: u32 = 0x66;
    pub const OCTAVES: u32 = 0x68;
    pub const OCTAVES_SUM: u32 = 0x6C;
    pub const FLAGS: u32 = 0x70;
    /// In `FLAGS`: wants to know whether any of its streams is heard. The other
    /// flag says one is.
    pub const WATCHED: u32 = 0x1_0000;
    pub const HEARD: u32 = 0x4_0000;
}

/// A way sound takes, in a graph of 0x2C bytes a node.
mod portal {
    pub const POSITION: u32 = 0x0;
    pub const FLAGS: u32 = 0x18;
    pub const VISITED: u32 = 1;
    pub const OPEN: u32 = 0x1_0000;
    pub const DISTANCE: u32 = 0x1C;
    pub const GAIN: u32 = 0x20;
    /// The next one towards the listener.
    pub const PARENT: u32 = 0x24;
    pub const EDGES: u32 = 0x28;
    pub const SIZE: u32 = 0x2C;

    pub const EDGE_TO: u32 = 0x0;
    pub const EDGE_COST: u32 = 0x4;
    pub const EDGE_NEXT: u32 = 0xC;
}

/// The guest functions used here.
mod guest {
    /// Turns the speakers with the listeners: r3 = `AudioMgr`.
    pub const UPDATE_SPEAKERS: u32 = 0x0007_2C58;
    /// f1 to the power of f2.
    pub const POWER: u32 = 0x004A_B630;
    /// The sine of f1, r4 quarter turns on.
    pub const SINE: u32 = 0x004B_0AA0;
}

/// The stack frames of those that call something.
mod frame {
    use super::Frame;
    pub const SPEAKER_PAN: Frame = (0x0007_3218, 0xA0);
    pub const VOLUME_PRODUCT: Frame = (0x0007_D2D0, 0xB0);
    pub const FADE: Frame = (0x0007_7768, 0x80);
    pub const STREAM_PITCH: Frame = (0x0008_AAD8, 0xC0);
}

const NONE: u32 = u32::MAX;
/// Farther than anything.
const FAR: f64 = f32::MAX as f64;
/// The least that counts as sound, in dB.
const SILENCE: f64 = -100.0;

// ==== arithmetic ==============================================================

// Named after the PPU's instructions: each rounds to a single.
fn adds(a: f64, b: f64) -> f64 {
    single(add(a, b))
}
fn subs(a: f64, b: f64) -> f64 {
    single(sub(a, b))
}
fn muls(a: f64, b: f64) -> f64 {
    single(mul(a, b))
}
fn divs(a: f64, b: f64) -> f64 {
    single(div(a, b))
}
/// `a * c + b`, rounded once.
fn madds(a: f64, c: f64, b: f64) -> f64 {
    single(mul_add(a, c, b))
}
/// `b - a * c`, rounded once. A NaN keeps its sign.
fn nmsubs(a: f64, c: f64, b: f64) -> f64 {
    let difference = single(mul_sub(a, c, b));
    if difference.is_nan() { difference } else { -difference }
}

/// 0 to 1. A NaN becomes 0.
fn clamp01(x: f64) -> f64 {
    let (below, above) = (sub(1.0, x), x);
    select(above, select(below, x, 1.0), 0.0)
}

/// `a` to `b` for `t` from 0 to 1.
fn mix(a: f64, b: f64, t: f64) -> f64 {
    madds(subs(1.0, t), a, muls(b, t))
}

type Vector = [f64; 3];

fn vector(memory: &impl GuestMemory, address: u32) -> Vector {
    [0, 4, 8].map(|offset| read_single(memory, address.wrapping_add(offset)))
}
fn write_vector(memory: &impl GuestMemory, address: u32, v: Vector) {
    for (offset, x) in [0, 4, 8].into_iter().zip(v) {
        write_single(memory, address.wrapping_add(offset), x);
    }
}
fn difference(a: Vector, b: Vector) -> Vector {
    [0, 1, 2].map(|i| subs(a[i], b[i]))
}
fn scaled(v: Vector, factor: f64) -> Vector {
    v.map(|x| muls(x, factor))
}
fn length_squared([x, y, z]: Vector) -> f64 {
    madds(z, z, madds(x, x, muls(y, y)))
}
fn length(v: Vector) -> f64 {
    single(sqrt(length_squared(v)))
}
/// One over the length: an estimate, and three of Newton's steps. The recompiled
/// code starts from the exact number, where a PPU has some bits of it, and still
/// takes the steps, each with its rounding.
fn inverse_length(v: Vector) -> f64 {
    let squared = length_squared(v);
    let mut inverse = div(1.0, sqrt(squared));
    for _ in 0..3 {
        let error = nmsubs(muls(squared, inverse), inverse, 1.0);
        inverse = madds(error, muls(0.5, inverse), inverse);
    }
    inverse
}

// ==== memory ==================================================================

fn at(object: u32, offset: u32) -> u32 {
    object.wrapping_add(offset)
}
/// Element `index` of an array of words.
fn element(array: u32, index: u32) -> u32 {
    array.wrapping_add(index.wrapping_mul(4))
}
/// The objects of a list, linked at `next`. The link is read after the object was
/// used.
fn list(memory: &impl GuestMemory, first: u32, next: u32) -> impl Iterator<Item = u32> {
    std::iter::successors((first != 0).then_some(first), move |&object| {
        Some(memory.read_u32(at(object, next))).filter(|&object| object != 0)
    })
}
/// The bucket for `id` of a hash table.
fn bucket(id: u32, count: u32) -> u32 {
    id.checked_rem(count).unwrap_or(id) // the original divides by 0, too, and gets 0
}
/// Sets a value, and says so in its revision. A NaN is always another one.
fn change(memory: &impl GuestMemory, revision: u32, value: u32, new: f64) {
    if read_single(memory, value) == new {
        return;
    }
    let count = memory.read_u16(revision);
    write_single(memory, value, new);
    memory.write_u16(revision, count.wrapping_add(1));
}
fn set_flags(memory: &impl GuestMemory, address: u32, flags: u32) {
    memory.write_u32(address, memory.read_u32(address) | flags);
}
fn clear_flags(memory: &impl GuestMemory, address: u32, flags: u32) {
    memory.write_u32(address, memory.read_u32(address) & !flags);
}

/// The argument in this general register, from 3 on.
fn argument(c: &PpuContext, register: usize) -> u32 {
    c.gpr[register] as u32
}

// ==== gain and pan ============================================================

/// The channels a stream can have, as gains go: anything else gets none. One
/// channel goes to two speakers.
fn gains_for(channels: u32) -> u32 {
    match channels {
        1 | 2 => 2,
        6 | 8 => channels,
        _ => 0,
    }
}

/// 0x00094768: gives each of r4 channels its own speaker, with the gain f1, in the
/// matrix of 8 columns at r3. One channel goes to the first two.
pub fn dry_matrix_diagonal(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (matrix, channels) = (argument(c, 3), argument(c, 4));
    let step = if channels == 1 { 1 } else { 9 };
    for i in 0..gains_for(channels) {
        write_single(memory, element(matrix, step * i), c.fpr[1]);
    }
}

/// 0x000947E0: the gain f1 for each of r4 channels, at r3.
pub fn wet_vector_fill(c: &mut PpuContext, memory: &impl GuestMemory) {
    for i in 0..gains_for(argument(c, 4)) {
        write_single(memory, element(argument(c, 3), i), c.fpr[1]);
    }
}

/// 0x00073218: how loud something at position r5 is in each of r7 speakers, for
/// listener r6 of the `AudioMgr` at r3. Writes that to r4, where there has to be
/// room for seven. The height counts, but not for what is right above or below.
pub fn speaker_pan(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let [manager, gains, position, listener, channels] = [3, 4, 5, 6, 7].map(|register| argument(c, register));
    if listener == NONE {
        return;
    }
    if memory.read_u8(at(manager, manager::SPEAKERS_OUTDATED)) != 0 {
        Caller::new(c, memory, calls).framed(frame::SPEAKER_PAN, |m| m.call_module(guest::UPDATE_SPEAKERS, [manager]));
    }
    let to = vector(memory, position);
    let from = vector(memory, at(manager, manager::LISTENER_POSITIONS).wrapping_add(listener.wrapping_mul(0x40)));
    let away = difference(to, from);
    let near = f64::from(0.01f32);
    if !(away[0].abs() > near) && !(away[2].abs() > near) {
        for i in 0..channels {
            memory.write_u32(element(gains, i), 1f32.to_bits());
        }
        return;
    }

    let [x, y, z] = scaled(away, inverse_length(away));
    let speakers = at(manager, manager::SPEAKERS).wrapping_add(listener.wrapping_mul(0x54));
    let computed = channels.max(5);
    let mut loudest = 0.0;
    for i in 0..computed {
        let [speaker_x, speaker_y, speaker_z] = vector(memory, speakers.wrapping_add(i.wrapping_mul(0xC)));
        let gain = clamp01(madds(z, speaker_z, madds(x, speaker_x, muls(speaker_y, y))));
        write_single(memory, element(gains, i), gain);
        loudest = select(sub(gain, loudest), gain, loudest);
    }
    // Nothing is loudest if no speaker is on that side: then these are NaNs.
    let scale = divs(1.0, loudest);
    let gain = |i| read_single(memory, element(gains, i));
    for i in 0..computed {
        write_single(memory, element(gains, i), muls(gain(i), scale));
    }
    let silence = |speakers: std::ops::Range<u32>| speakers.for_each(|i| memory.write_u32(element(gains, i), 0));
    if channels == 2 {
        // The rear ones, and half of the center.
        let [left, right] = [(0, 3), (1, 4)].map(|(front, rear)| clamp01(madds(gain(2), 0.5, adds(gain(front), gain(rear)))));
        silence(2..7);
        write_single(memory, gains, left);
        write_single(memory, element(gains, 1), right);
    } else if channels == 5 {
        silence(5..7);
    }
}

/// The value of the curve at `x`. `cursor` is the address of the point where it was
/// the last time, as that is likely to be near.
fn evaluate_curve(memory: &impl GuestMemory, curve: u32, cursor: u32, x: f64) -> f64 {
    if memory.read_u32(at(curve, curve::FLAGS)) & curve::HAS_CUTOFF != 0 && !(x < read_single(memory, at(curve, curve::CUTOFF))) {
        return -96.0;
    }
    let [xs, ys, count] = [curve::XS, curve::YS, curve::COUNT].map(|offset| memory.read_u32(at(curve, offset)));
    let x_of = |i| read_single(memory, element(xs, i));
    let y_of = |i| read_single(memory, element(ys, i));
    let between = |i, j| mix(y_of(i), y_of(j), divs(subs(x, x_of(i)), subs(x_of(j), x_of(i))));

    if !(x > x_of(0)) {
        memory.write_u32(cursor, 0);
        return y_of(0);
    }
    let last = count.wrapping_sub(1);
    if !(x < x_of(last)) {
        memory.write_u32(cursor, last);
        return y_of(last);
    }
    let here = memory.read_u32(cursor);
    let before = if (here as i32) <= 0 { 0 } else { here - 1 };
    let after = here.wrapping_add(1).min(last);
    if !(x < x_of(here)) && !(x > x_of(after)) {
        return between(here, after); // 0 / 0 if both are at the same x
    }
    if !(x < x_of(before)) && !(x > x_of(here)) {
        memory.write_u32(cursor, before);
        return between(before, here);
    }
    for i in 0..count {
        let next = i.wrapping_add(1);
        if x >= x_of(next) {
            continue;
        }
        memory.write_u32(cursor, i);
        return if x == x_of(i) || x_of(next) == x_of(i) { y_of(i) } else { between(i, next) };
    }
    y_of(0)
}

/// 0x000738B8: f1 = the value at f1 of the curve at r4. r5 points at its cursor.
pub fn curve_evaluate(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.fpr[1] = evaluate_curve(memory, argument(c, 4), argument(c, 5), c.fpr[1]);
}

/// 0x00073848: something heard from two positions, r3 with the gain f1 and r5 with
/// the gain f2, is heard from one between them. Writes that to r7, and its gain to
/// r8.
pub fn blend_paths(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (gain_a, gain_b) = (c.fpr[1], c.fpr[2]);
    let part_b = divs(gain_b, adds(gain_b, gain_a));
    let part_a = subs(1.0, part_b);
    let blend = |a, b| madds(b, part_b, muls(a, part_a));
    write_single(memory, argument(c, 8), blend(gain_a, gain_b));
    let (a, b) = (vector(memory, argument(c, 3)), vector(memory, argument(c, 5)));
    write_vector(memory, argument(c, 7), [0, 1, 2].map(|i| blend(a[i], b[i])));
}

/// 0x000720C0: the shortest way out of room r5 for a sound at r4, through one of
/// the nodes in the list at r6. Writes how far it is to r7, where it seems to come
/// from to r8, and its gain to r9. r3 = whether there is one.
///
/// The nodes are sorted by their distance to the listener ([`portal_distances`]).
pub fn nearest_portal(c: &mut PpuContext, memory: &impl GuestMemory) {
    let [from, room, nodes, distance, position, gain] = [4, 5, 6, 7, 8, 9].map(|register| argument(c, register));
    c.gpr[3] = 0;
    if room == NONE {
        return;
    }
    let (mut best, mut node) = (FAR, 0);
    write_single(memory, distance, best);
    for i in 0..memory.read_u32(at(nodes, 0x4)) {
        let row = memory.read_u32(at(nodes, 0x14)).wrapping_add(i.wrapping_mul(8));
        let candidate = memory.read_u32(at(row, 0x4));
        let rest = read_single(memory, at(candidate, portal::DISTANCE));
        if rest >= best {
            break;
        }
        let way = length(difference(vector(memory, from), vector(memory, at(candidate, portal::POSITION))));
        let whole = adds(way, rest);
        if !(whole >= best) {
            (best, node) = (whole, candidate);
            write_single(memory, distance, best);
        }
    }
    if best >= FAR {
        return;
    }
    // On to the listener. The last node before that is where it comes from.
    let mut left = 1.0;
    let mut last = 0;
    write_single(memory, gain, left);
    loop {
        let parent = memory.read_u32(at(node, portal::PARENT));
        if parent == 0 {
            break;
        }
        left = muls(left, read_single(memory, at(node, portal::GAIN)));
        write_single(memory, gain, left);
        (last, node) = (node, parent);
    }
    for offset in [0, 4, 8] {
        copy_single(memory, at(position, offset), at(last, portal::POSITION + offset));
    }
    c.gpr[3] = 1;
}

/// 0x00081AA4: how far each node of the graph at r3 is from the listener at r4, and
/// which way that is. This is Dijkstra's algorithm. The node behind the last one is
/// the listener.
pub fn portal_distances(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (graph, position) = (argument(c, 3), argument(c, 4));
    let (nodes, count) = (memory.read_u32(at(graph, 0x18)), memory.read_u32(at(graph, 0x24)));
    let node = |i: u32| nodes.wrapping_add(i.wrapping_mul(portal::SIZE));
    let edges = |node| list(memory, memory.read_u32(at(node, portal::EDGES)), portal::EDGE_NEXT);
    let flags = |node| memory.read_u32(at(node, portal::FLAGS));
    let distance = |node| read_single(memory, at(node, portal::DISTANCE));

    let listener = node(count);
    for offset in [0, 4] {
        copy_single(memory, at(listener, portal::POSITION + offset), at(position, offset));
    }
    // Loaded before something else is stored: a signalling NaN gets quiet here.
    write_single(memory, at(listener, portal::POSITION + 8), read_single(memory, at(position, 8)));
    write_single(memory, at(listener, portal::DISTANCE), 0.0);
    memory.write_u32(at(listener, portal::PARENT), 0);
    write_single(memory, at(listener, portal::GAIN), 1.0);
    for node in (0..count).map(node) {
        clear_flags(memory, at(node, portal::FLAGS), portal::VISITED);
        memory.write_u32(at(node, portal::PARENT), 0);
        write_single(memory, at(node, portal::DISTANCE), FAR);
    }
    // The listener moves, so what its edges cost does too.
    for edge in edges(listener) {
        let to = memory.read_u32(at(edge, portal::EDGE_TO));
        let cost = if flags(to) & portal::OPEN != 0 {
            length(difference(vector(memory, at(to, portal::POSITION)), vector(memory, position)))
        } else {
            FAR
        };
        write_single(memory, at(edge, portal::EDGE_COST), cost);
    }

    let mut current = listener;
    while current != 0 {
        for edge in edges(current) {
            let to = memory.read_u32(at(edge, portal::EDGE_TO));
            if flags(to) & portal::VISITED != 0 {
                continue;
            }
            let whole = adds(read_single(memory, at(edge, portal::EDGE_COST)), distance(current));
            if !(whole >= distance(to)) {
                write_single(memory, at(to, portal::DISTANCE), whole);
                memory.write_u32(at(to, portal::PARENT), current);
            }
        }
        set_flags(memory, at(current, portal::FLAGS), portal::VISITED);
        // The first of the nearest.
        (current, _) = (0..count).map(node).fold((0, FAR), |(nearest, least), node| {
            if flags(node) & portal::VISITED == 0 && !(distance(node) >= least) { (node, distance(node)) } else { (nearest, least) }
        });
    }
}

/// 0x00071F50: writes to r4 where the `AudioMgr` at r3 has the listener environment
/// with the ID r5, if there is one. r3 = whether its revision is another than r6.
pub fn find_listener_environment(c: &mut PpuContext, memory: &impl GuestMemory) {
    let [manager, found, id, revision] = [3, 4, 5, 6].map(|register| argument(c, register));
    let mut environments = (0..4).map(|i| at(manager, manager::ENVIRONMENTS + 0x14 * i));
    c.gpr[3] = match environments.find(|&environment| memory.read_u32(at(environment, 0x4)) == id) {
        Some(environment) => {
            memory.write_u32(found, environment);
            (u32::from(memory.read_u16(environment)) != revision).into()
        }
        None => 0,
    };
}

/// 0x0007E868: f1 = how loud the cue at r3 is by itself, or 0 if it is not heard.
pub fn cue_audible_gain(c: &mut PpuContext, memory: &impl GuestMemory) {
    let cue = argument(c, 3);
    let streams = memory.read_u32(at(cue, cue::STREAMS));
    c.fpr[1] = 0.0;
    if memory.read_u32(at(cue, cue::FLAGS)) & cue::SILENT != 0
        || streams == 0
        || memory.read_u32(at(cue, cue::STATE)) & cue::INAUDIBLE != 0
    {
        return;
    }
    let plays = |i| memory.read_u32(at(memory.read_u32(element(streams, i)), stream::STATE)) & 0x1100 == 0;
    if (0..memory.read_u32(at(cue, cue::STREAM_COUNT))).any(plays) {
        c.fpr[1] = product(memory, cue, [0x90, 0x94, 0x98, 0x9C, 0xA4]);
    }
}

/// The product of these fields, in this order.
fn product<const N: usize>(memory: &impl GuestMemory, object: u32, offsets: [u32; N]) -> f64 {
    offsets.map(|offset| read_single(memory, at(object, offset))).into_iter().reduce(muls).unwrap_or(1.0)
}

// ==== categories ==============================================================

/// The sum of a revision of a category and all above it. If one goes up, so does
/// this.
fn revision_up_the_tree(memory: &impl GuestMemory, category: u32, offset: u32) -> u16 {
    list(memory, category, category::PARENT).fold(0, |sum, category| sum.wrapping_add(memory.read_u16(at(category, offset))))
}
/// Combines a field of a category with those above it, from the top down.
fn up_the_tree(memory: &impl GuestMemory, category: u32, offset: u32, start: f64, combine: fn(f64, f64) -> f64) -> f64 {
    let own = read_single(memory, at(category, offset));
    match memory.read_u32(at(category, category::PARENT)) {
        0 => combine(own, start),
        parent => combine(own, up_the_tree(memory, parent, offset, start, combine)),
    }
}
/// Brings the volume of a category up to date. Returns where its revision is.
fn update_category_volume(memory: &impl GuestMemory, category: u32) -> u32 {
    let seen = at(category, category::VOLUME);
    let revision = revision_up_the_tree(memory, category, category::VOLUME_REVISION);
    if revision != memory.read_u16(seen) {
        memory.write_u16(seen, revision);
        for (factor, product) in category::FACTORS.into_iter().zip(category::PRODUCTS) {
            write_single(memory, at(category, product), up_the_tree(memory, category, factor, 1.0, muls));
        }
    }
    seen
}
/// The same for its pitch.
fn update_category_pitch(memory: &impl GuestMemory, category: u32) -> u32 {
    let seen = at(category, category::PITCH);
    let revision = revision_up_the_tree(memory, category, category::PITCH_REVISION);
    if revision != memory.read_u16(seen) {
        memory.write_u16(seen, revision);
        write_single(memory, at(category, category::OCTAVES_SUM), up_the_tree(memory, category, category::OCTAVES, 0.0, adds));
    }
    seen
}

/// 0x003E5130: brings the volume of the category at r3 up to date. r3 = where it is.
pub fn category_volume(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = update_category_volume(memory, argument(c, 3)).into();
}
/// 0x003E519C: the same for the pitch.
pub fn category_pitch(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = update_category_pitch(memory, argument(c, 3)).into();
}

/// The category of a cue, if it has one.
fn category_of(memory: &impl GuestMemory, cue: u32) -> Option<u32> {
    let of = |object, offset| match memory.read_u32(at(cue, object)) {
        0 => None,
        object => Some(memory.read_u32(at(object, offset))).filter(|&category| category != 0),
    };
    of(cue::OVERRIDE, 0x8).or_else(|| of(cue::CATEGORY_OWNER, 0x58))
}

// ==== streams =================================================================

/// A revision, and where a stream keeps the one it has seen.
type Watched = (u32, u32);

fn is_up_to_date(memory: &impl GuestMemory, stream: u32, mut watched: impl Iterator<Item = Watched>) -> bool {
    watched.all(|(revision, seen)| memory.read_u16(revision) == memory.read_u16(at(stream, seen)))
}
fn mark_as_seen(memory: &impl GuestMemory, stream: u32, watched: impl Iterator<Item = Watched>) {
    watched.for_each(|(revision, seen)| memory.write_u16(at(stream, seen), memory.read_u16(revision)));
}
/// What the options say for this cue, from one of the two master blocks: a number
/// for everything, and the one for its kind.
fn master_of(memory: &impl GuestMemory, block: u32, cue: u32) -> [f64; 2] {
    let own = memory.read_u32(at(cue, cue::FLAGS)) & cue::OWN_VOLUME != 0;
    [0x4, if own { 0x8 } else { 0xC }].map(|offset| read_single(memory, at(block, offset)))
}

/// 0x0008A7C0: computes the dry and the wet gain of the stream at r3, if anything
/// they depend on has changed. r3 = whether there are new ones.
pub fn stream_gain(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = update_stream_gain(memory, argument(c, 3)).into();
}
fn update_stream_gain(memory: &impl GuestMemory, stream: u32) -> bool {
    let cue = memory.read_u32(at(stream, stream::CUE));
    if cue == 0 {
        return false;
    }
    let category = category_of(memory, cue);
    let category_volume = category.map(|category| update_category_volume(memory, category));
    let first = memory.read_u16(at(stream, stream::SEEN_VOLUME)) == stream::NEVER;
    let old = [stream::DRY, stream::WET].map(|offset| read_single(memory, at(stream, offset)));
    if let Some(category) = category {
        let flags = at(category, category::FLAGS);
        if memory.read_u32(flags) & category::WATCHED != 0
            && !matches!(memory.read_u32(at(stream, stream::STATE)), 0x100 | 0x1000)
            && !(old[0] <= f64::from(0.02f32))
        {
            set_flags(memory, flags, category::HEARD);
        }
    }

    let watched = || {
        [
            (manager::VOLUME, stream::SEEN_MASTER_VOLUME),
            (at(cue, cue::VOLUME), stream::SEEN_CUE_VOLUME),
            (at(stream, stream::VOLUME), stream::SEEN_VOLUME),
            (at(cue, cue::WET_REVISION), stream::SEEN_WET),
        ].into_iter().chain(category_volume.map(|revision| (revision, stream::SEEN_CATEGORY_VOLUME)))
    };
    if !first && is_up_to_date(memory, stream, watched()) {
        return false;
    }
    let own = product(memory, stream, [0xA4, 0x9C, 0x98, 0xA0, 0x94]);
    let mut gain = muls(own, product(memory, cue, [0x90, 0xA8, 0x94, 0x9C, 0xA4]));
    if let Some(volume) = category_volume {
        gain = muls(product(memory, volume, [0x10, 0x8, 0x18]), gain);
    }
    let [all, kind] = master_of(memory, manager::VOLUME, cue);
    gain = muls(muls(all, kind), gain);
    mark_as_seen(memory, stream, watched());

    let dry = clamp01(muls(gain, read_single(memory, at(cue, 0x98))));
    let wet = read_single(memory, at(cue, cue::WET));
    // Not what is stored below, so that this is rarely the same.
    if !first && old == [dry, wet] {
        return false;
    }
    write_single(memory, at(stream, stream::DRY), dry);
    write_single(memory, at(stream, stream::WET), muls(wet, gain));
    true
}

/// 0x0008AAD8: computes the frequency to play the stream at r3 with, whose file has
/// r4 samples a second, if anything it depends on has changed. r3 = whether there
/// is a new one.
pub fn stream_pitch(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let (stream, rate) = (argument(c, 3), argument(c, 4));
    let changed = Caller::new(c, memory, calls).framed(frame::STREAM_PITCH, |m| update_stream_pitch(m, stream, rate));
    c.gpr[3] = changed.into();
}
fn update_stream_pitch<M: GuestMemory, G: GuestCalls>(m: &mut Caller<M, G>, stream: u32, rate: u32) -> bool {
    let memory = m.memory;
    let cue = memory.read_u32(at(stream, stream::CUE));
    if cue == 0 {
        return false;
    }
    let category_pitch = category_of(memory, cue).map(|category| update_category_pitch(memory, category));
    let watched = || {
        [
            (manager::PITCH, stream::SEEN_MASTER_PITCH),
            (at(cue, cue::PITCH), stream::SEEN_CUE_PITCH),
            (at(stream, stream::PITCH), stream::SEEN_PITCH),
        ].into_iter().chain(category_pitch.map(|revision| (revision, stream::SEEN_CATEGORY_PITCH)))
    };
    if is_up_to_date(memory, stream, watched()) {
        return false;
    }
    let sum = |object, offsets: [u32; 3]| {
        let [a, b, c] = offsets.map(|offset| read_single(memory, at(object, offset)));
        adds(adds(a, b), c)
    };
    let mut octaves = adds(sum(stream, [0xB8, 0xB4, 0xBC]), sum(cue, [0xEC, 0xF0, 0xF4]));
    if let Some(pitch) = category_pitch {
        octaves = adds(octaves, read_single(memory, at(pitch, 0x8)));
    }
    let [all, kind] = master_of(memory, manager::PITCH, cue);
    octaves = adds(adds(all, kind), octaves);
    // An octave up, and twelve down. A NaN is down.
    octaves = select(add(octaves, 12.0), select(sub(1.0, octaves), octaves, 1.0), -12.0);
    let factor = power_of_two(m, octaves);

    let first = memory.read_u16(at(stream, stream::SEEN_PITCH)) == stream::NEVER;
    mark_as_seen(memory, stream, watched());
    let rate = single(f64::from(rate));
    let frequency = madds(rate, read_single(memory, at(cue, cue::DOPPLER)), muls(rate, factor));
    if !first && read_single(memory, at(stream, stream::FREQUENCY)) == frequency {
        return false;
    }
    write_single(memory, at(stream, stream::FREQUENCY), frequency);
    true
}

/// The game's `powf(2, exponent)`. The host's may have another last bit.
fn power_of_two<M: GuestMemory, G: GuestCalls>(m: &mut Caller<M, G>, exponent: f64) -> f64 {
    m.with([2.0, exponent]).call_module(guest::POWER, []);
    m.result()
}
/// The gain for a volume in dB: twice as much for every 10.
fn gain_of_decibels<M: GuestMemory, G: GuestCalls>(m: &mut Caller<M, G>, volume: f64) -> f64 {
    if volume <= SILENCE { 0.0 } else { power_of_two(m, muls(volume, f64::from(0.1f32))) }
}

// ==== movement ================================================================

/// 0x0007CD98: how much higher the cue at r3 sounds because it comes nearer, or its
/// listener does.
pub fn cue_doppler(c: &mut PpuContext, memory: &impl GuestMemory) {
    let cue = argument(c, 3);
    let listener = memory.read_u32(at(cue, cue::LISTENER));
    if listener == NONE || memory.read_u32(at(cue, cue::OVERRIDE)) != 0 {
        return;
    }
    let listeners = |offset, size| vector(memory, at(manager::ADDRESS, offset).wrapping_add(listener.wrapping_mul(size)));
    let to_listener = difference(listeners(manager::LISTENER_POSITIONS, 0x40), vector(memory, at(cue, cue::POSITION)));
    let velocity = difference(listeners(manager::LISTENER_VELOCITIES, 0xC), vector(memory, at(cue, cue::VELOCITY)));
    let [x, y, z] = scaled(to_listener, inverse_length(to_listener));
    let closing = madds(-z, velocity[2], madds(-x, velocity[0], -muls(y, velocity[1])));
    let factor = read_single(memory, at(memory.read_u32(at(cue, cue::SETTINGS)), 0x34));
    let per_speed_of_sound = f64::from(1.0f32 / 330.0);
    let doppler = muls(muls(closing, per_speed_of_sound), factor);
    if doppler.is_finite() {
        change(memory, at(cue, cue::PITCH), at(cue, cue::DOPPLER), doppler);
    }
}

/// Gives a cue another velocity. Returns the flag for that, or none if it is the
/// same.
fn change_velocity(memory: &impl GuestMemory, cue: u32, velocity: Vector) -> u32 {
    let address = at(cue, cue::VELOCITY);
    if vector(memory, address) == velocity {
        return 0;
    }
    write_vector(memory, address, velocity);
    cue::VELOCITY_CHANGED
}
fn owner_direction(memory: &impl GuestMemory, owner: u32) -> Vector {
    vector(memory, at(owner, cue::OWNER_DIRECTION))
}

/// 0x0007CF10: the velocity of the cue at r3, from where it went in the last f1
/// seconds.
pub fn cue_velocity(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (cue, seconds) = (argument(c, 3), c.fpr[1]);
    let flags = memory.read_u32(at(cue, cue::FLAGS));
    if flags & (cue::VELOCITY_GIVEN | cue::VELOCITY_CHANGED) != 0 || flags & cue::PLAYS == 0 || seconds == 0.0 {
        return;
    }
    let velocity = if flags & cue::VELOCITY_ALONG_OWNER != 0 {
        let owner = memory.read_u32(at(cue, cue::OWNER));
        if owner == 0 {
            return;
        }
        scaled(owner_direction(memory, owner), read_single(memory, at(cue, cue::SPEED)))
    } else {
        let way = difference(vector(memory, at(cue, cue::POSITION)), vector(memory, at(cue, cue::LAST_POSITION)));
        scaled(way, divs(1.0, seconds))
    };
    for offset in [0, 4, 8] {
        copy_single(memory, at(cue, cue::LAST_POSITION + offset), at(cue, cue::POSITION + offset));
    }
    let changed = change_velocity(memory, cue, velocity);
    if changed != 0 {
        set_flags(memory, at(cue, cue::FLAGS), changed);
    }
}

/// 0x0007ECC8: gives the cue at r3 the velocity f1, f2, f3. If the low byte of r7
/// is not 0 only its length counts, and the direction is the owner's.
pub fn cue_set_velocity(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (cue, along_owner) = (argument(c, 3), c.gpr[7] as u8 != 0);
    let given = [c.fpr[1], c.fpr[2], c.fpr[3]];
    let flags = memory.read_u32(at(cue, cue::FLAGS));
    let changes = if along_owner {
        let owner = memory.read_u32(at(cue, cue::OWNER));
        if owner == 0 {
            return;
        }
        // Forwards alone may be backwards.
        let speed = if given[0] == 0.0 && given[1] == 0.0 { given[2] } else { length(given) };
        let velocity = scaled(owner_direction(memory, owner), speed);
        write_single(memory, at(cue, cue::SPEED), speed);
        change_velocity(memory, cue, velocity) | cue::VELOCITY_ALONG_OWNER
    } else {
        change_velocity(memory, cue, given) | cue::VELOCITY_GIVEN
    };
    memory.write_u32(at(cue, cue::FLAGS), flags | changes);
}

// ==== variables ===============================================================

fn variables(memory: &impl GuestMemory, cue: u32, first: u32) -> impl Iterator<Item = u32> {
    list(memory, memory.read_u32(at(cue, first)), variable::NEXT)
}

/// 0x0007D238: the pitch of the cue at r3 that its variables make.
pub fn cue_pitch_sum(c: &mut PpuContext, memory: &impl GuestMemory) {
    let cue = argument(c, 3);
    if memory.read_u32(at(cue, cue::FLAGS)) & cue::PITCHES_CHANGED == 0 {
        return;
    }
    let sum = variables(memory, cue, cue::PITCH_VARIABLES)
        .fold(0.0, |sum, variable| adds(sum, read_single(memory, at(variable, variable::RESULT))));
    change(memory, at(cue, cue::PITCH), at(cue, cue::PITCH_OF_VARIABLES), sum);
    clear_flags(memory, at(cue, cue::FLAGS), cue::PITCHES_CHANGED);
}

/// 0x0007D2D0: the same for the volume.
pub fn cue_volume_product(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let cue = argument(c, 3);
    if memory.read_u32(at(cue, cue::FLAGS)) & cue::VOLUMES_CHANGED == 0 {
        return;
    }
    let product = Caller::new(c, memory, calls).framed(frame::VOLUME_PRODUCT, |m| {
        variables(memory, cue, cue::VOLUME_VARIABLES)
            .fold(1.0, |product, variable| muls(product, gain_of_decibels(m, read_single(memory, at(variable, variable::RESULT)))))
    });
    change(memory, at(cue, cue::VOLUME), at(cue, cue::VOLUME_OF_VARIABLES), product);
    clear_flags(memory, at(cue, cue::FLAGS), cue::VOLUMES_CHANGED);
}

/// 0x0007E4D8: f1 = the value of variable r4 of the cue at r3, or 0.
pub fn cue_get_variable(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (cue, id) = (argument(c, 3), argument(c, 4));
    c.fpr[1] = [cue::VOLUME_VARIABLES, cue::PITCH_VARIABLES, cue::OTHER_VARIABLES]
        .into_iter()
        .flat_map(|first| variables(memory, cue, first))
        .find(|&variable| memory.read_u32(at(variable, variable::ID)) == id)
        .map_or(0.0, |variable| read_single(memory, at(variable, variable::VALUE)));
}

/// 0x0007E3B8: sets variable r4 of the cue at r3 to f1, wherever it is used.
pub fn cue_set_variable(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (cue, id, value) = (argument(c, 3), argument(c, 4), c.fpr[1]);
    let mut changed = 0;
    for (first, flag) in [
        (cue::VOLUME_VARIABLES, cue::VOLUMES_CHANGED),
        (cue::PITCH_VARIABLES, cue::PITCHES_CHANGED),
        (cue::OTHER_VARIABLES, cue::OTHERS_CHANGED),
    ] {
        for variable in variables(memory, cue, first) {
            if memory.read_u32(at(variable, variable::ID)) != id {
                continue;
            }
            let curve = memory.read_u32(at(variable, variable::CURVE));
            let result = evaluate_curve(memory, curve, at(variable, variable::CURSOR), value);
            write_single(memory, at(variable, variable::RESULT), result);
            write_single(memory, at(variable, variable::VALUE), value);
            changed |= flag;
        }
    }
    set_flags(memory, at(cue, cue::FLAGS), changed);
}

// ==== envelopes and fades =====================================================

/// How loud or high an envelope is now. It looks for the first point at or after
/// the time, and then goes back from there along the segment that follows, where it
/// should be the one before.
fn evaluate_envelope(memory: &impl GuestMemory, cue: u32, envelope: u32) -> f64 {
    let time = subs(read_single(memory, at(cue, cue::TIME)), read_single(memory, at(envelope, envelope::START)));
    let [mut i, xs, ys] = [envelope::CURSOR, envelope::XS, envelope::YS].map(|offset| memory.read_u32(at(envelope, offset)));
    let x_of = |i| read_single(memory, element(xs, i));
    if !(time <= x_of(i)) {
        let next = |i: u32| {
            memory.write_u32(at(envelope, envelope::CURSOR), i.wrapping_add(1));
            i.wrapping_add(1)
        };
        // Two at a time, each with its own way to treat a NaN.
        loop {
            i = next(i);
            if time <= x_of(i) {
                break;
            }
            i = next(i);
            if !(time > x_of(i)) {
                break;
            }
        }
    }
    let after = i.wrapping_add(1);
    let part = divs(subs(time, x_of(i)), subs(x_of(after), x_of(i)));
    let y_of = |i| read_single(memory, element(ys, i));
    madds(y_of(after), part, muls(subs(1.0, part), y_of(i)))
}

/// One step of an envelope of a cue, for a value of the stream it is for.
///
/// While the time is not at the end yet, this sets the last value and turns the
/// envelope off. So it is over with the first step, and does not get to
/// [`evaluate_envelope`] in the game. The comparison looks like it was meant the
/// other way round.
fn step_envelope(memory: &impl GuestMemory, cue: u32, envelope: u32, (revision, value): (u32, u32)) {
    let envelope = at(cue, envelope);
    let set = |stream, new| change(memory, at(stream, revision), at(stream, value), new);
    if !(read_single(memory, at(envelope, envelope::END)) <= read_single(memory, at(cue, cue::TIME))) {
        let last = memory.read_u32(at(envelope, envelope::COUNT)).wrapping_sub(1);
        let level = read_single(memory, element(memory.read_u32(at(envelope, envelope::YS)), last));
        set(memory.read_u32(at(envelope, envelope::TARGET)), level);
        memory.write_u8(at(envelope, envelope::ACTIVE), 0);
    } else {
        // Of the volume's envelope, for the pitch too.
        let stream = memory.read_u32(at(cue, cue::VOLUME_ENVELOPE + envelope::TARGET));
        set(stream, evaluate_envelope(memory, cue, envelope));
    }
}

/// 0x0007D3C0: f1 = the value of the envelope at r4 of the cue at r3.
pub fn envelope_evaluate(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.fpr[1] = evaluate_envelope(memory, argument(c, 3), argument(c, 4));
}
/// 0x0007D470: a step of the pitch envelope of the cue at r3.
pub fn envelope_pitch_step(c: &mut PpuContext, memory: &impl GuestMemory) {
    step_envelope(memory, argument(c, 3), cue::PITCH_ENVELOPE, (stream::PITCH, stream::PITCH_OF_ENVELOPE));
}
/// 0x0007D500: a step of its volume envelope.
pub fn envelope_volume_step(c: &mut PpuContext, memory: &impl GuestMemory) {
    step_envelope(memory, argument(c, 3), cue::VOLUME_ENVELOPE, (stream::VOLUME, stream::VOLUME_OF_ENVELOPE));
}

/// 0x00077768: writes how loud the cue at r3 is in its fade to r4. r3 = whether that
/// is over.
pub fn cue_fade(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let (cue, gain) = (argument(c, 3), argument(c, 4));
    let [now, end, start] = [cue::TIME, cue::FADE_END, cue::FADE_START].map(|offset| read_single(memory, at(cue, offset)));
    let state = memory.read_u32(at(cue, cue::STATE));
    let fades_in = state == cue::FADES_IN;
    if now >= end || start == end {
        if fades_in || state == cue::FADES_OUT {
            write_single(memory, gain, fades_in.into());
        }
        c.gpr[3] = 1;
        return;
    }
    let (passed, duration) = (subs(now, start), subs(end, start));
    let level = Caller::new(c, memory, calls).framed(frame::FADE, |m| match memory.read_u32(at(cue, cue::FADE_KIND)) {
        0 => {
            let volume = if fades_in {
                muls(subs(1.0, divs(passed, duration)), SILENCE)
            } else {
                divs(muls(passed, SILENCE), duration)
            };
            Some(gain_of_decibels(m, volume))
        }
        1 => {
            let part = divs(passed, duration);
            Some(if fades_in { part } else { subs(1.0, part) })
        }
        2 => {
            let angle = divs(muls(passed, f64::from(std::f32::consts::FRAC_PI_2)), duration);
            m.with([angle]).call_module(guest::SINE, [0, (!fades_in).into()]);
            Some(m.result())
        }
        _ => None,
    });
    if let Some(level) = level {
        write_single(memory, gain, level);
    }
    c.gpr[3] = 0;
}

// ==== volume commands =========================================================

/// The cue with this ID, or 0.
fn cue_with_id(memory: &impl GuestMemory, manager: u32, id: u32) -> u32 {
    let row = bucket(id, memory.read_u32(at(manager, manager::CUE_BUCKET_COUNT)));
    let first = memory.read_u32(element(memory.read_u32(at(manager, manager::CUE_BUCKETS)), row));
    list(memory, first, cue::NEXT).find(|&cue| memory.read_u32(at(cue, cue::ID)) == id).unwrap_or(0)
}

/// 0x0006F5D0: r3 = the cue with the ID r4 of the `AudioMgr` at r3, or 0.
pub fn find_cue(c: &mut PpuContext, memory: &impl GuestMemory) {
    c.gpr[3] = cue_with_id(memory, argument(c, 3), argument(c, 4)).into();
}

/// Sets the volume of all cues that are for it, but not of those that have their
/// own.
fn set_volumes(memory: &impl GuestMemory, manager: u32, volume: f64, is_for: impl Fn(u32) -> bool) {
    let buckets = || memory.read_u32(at(manager, manager::CUE_BUCKETS));
    for row in 0..memory.read_u32(at(manager, manager::CUE_BUCKET_COUNT)) {
        for cue in list(memory, memory.read_u32(element(buckets(), row)), cue::NEXT) {
            if memory.read_u32(at(cue, cue::FLAGS)) & cue::OWN_VOLUME == 0
                && memory.read_u32(at(cue, cue::OVERRIDE)) == 0
                && is_for(cue)
            {
                change(memory, at(cue, cue::VOLUME), at(cue, cue::VOLUME_SET), volume);
            }
        }
    }
}

/// 0x0006F4B4: sets the volume of all cues of the `AudioMgr` at r3 to the one at r4.
pub fn set_all_volume(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (manager, message) = (argument(c, 3), argument(c, 4));
    set_volumes(memory, manager, read_single(memory, message), |_| true);
}
/// 0x0006F388: the same for one category. r4 points at its ID, and the volume is
/// behind that.
pub fn set_category_volume(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (manager, message) = (argument(c, 3), argument(c, 4));
    let category = memory.read_u32(message);
    set_volumes(memory, manager, read_single(memory, at(message, 0x4)), |cue| {
        memory.read_u32(at(cue, cue::CATEGORY_ID)) == category
    });
}

/// Sets a value of the cue whose ID is at r4 + 4 to the one at r5.
fn set_on_cue(c: &PpuContext, memory: &impl GuestMemory, revision: u32, value: u32) {
    let cue = cue_with_id(memory, argument(c, 3), memory.read_u32(at(argument(c, 4), 0x4)));
    if cue != 0 {
        change(memory, at(cue, revision), at(cue, value), read_single(memory, argument(c, 5)));
    }
}
/// 0x000709E0: sets the volume of the cue whose ID is at r4 + 4 to the one at r5.
/// r3 = `AudioMgr`.
pub fn set_cue_volume(c: &mut PpuContext, memory: &impl GuestMemory) {
    set_on_cue(c, memory, cue::VOLUME, cue::VOLUME_SET);
}
/// 0x00070968: the same for its pitch.
pub fn set_cue_pitch(c: &mut PpuContext, memory: &impl GuestMemory) {
    set_on_cue(c, memory, cue::PITCH, cue::PITCH_SET);
}

/// 0x00087A04: passes the volume and the pitch at r4 on to its cues, up to two, if
/// they are not what was passed on last.
pub fn push_volume_pitch(c: &mut PpuContext, memory: &impl GuestMemory) {
    let source = argument(c, 4);
    for (new, last, revision, value) in [(0x20, 0x18, cue::VOLUME, cue::VOLUME_SET), (0x24, 0x14, cue::PITCH, cue::PITCH_SET)] {
        let new = read_single(memory, at(source, new));
        if read_single(memory, at(source, last)) == new {
            continue;
        }
        for cue in [0xC, 0x10].map(|offset| at(source, offset)) {
            let cue = memory.read_u32(cue);
            if cue != 0 {
                change(memory, at(cue, revision), at(cue, value), new);
            }
        }
        write_single(memory, at(source, last), new);
    }
}

/// Declares the setters of a stream's own factors and octaves.
macro_rules! stream_setters {
    ($($(#[$doc:meta])* $name:ident => $revision:expr, $value:literal;)*) => {$(
        $(#[$doc])*
        pub fn $name(c: &mut PpuContext, memory: &impl GuestMemory) {
            let stream = argument(c, 3);
            change(memory, at(stream, $revision), at(stream, $value), c.fpr[1]);
        }
    )*};
}
stream_setters! {
    /// 0x00089C94: one factor of the volume of the stream at r3 = f1.
    stream_set_98 => stream::VOLUME, 0x98;
    /// 0x00089CB4: another one.
    stream_set_9c => stream::VOLUME, 0x9C;
    /// 0x00089CD4: the one for the envelope.
    stream_set_a0 => stream::VOLUME, 0xA0;
    /// 0x00089CF4: one part of its pitch, in octaves.
    stream_set_b4 => stream::PITCH, 0xB4;
    /// 0x00089D14: another one.
    stream_set_b8 => stream::PITCH, 0xB8;
    /// 0x00089D34: the one for the envelope.
    stream_set_bc => stream::PITCH, 0xBC;
}

// ==== positions and layout ====================================================

/// 0x00089E8C: the stream at r3 goes on with region r4, from f1 to f2, if there is
/// one.
pub fn select_region(c: &mut PpuContext, memory: &impl GuestMemory) {
    let (stream, index) = (argument(c, 3), argument(c, 4));
    let asset = memory.read_u32(at(stream, stream::ASSET));
    if asset != 0 && index >= memory.read_u32(at(asset, 0x4)) {
        return;
    }
    memory.write_u32(at(stream, stream::REGION_INDEX), index);
    let region = || memory.read_u32(at(stream, stream::REGION));
    if region() != 0 {
        write_single(memory, at(region(), 0x20), c.fpr[1]);
        write_single(memory, at(region(), 0x24), c.fpr[2]);
    }
}

/// 0x00096444: the stream at r3 plays at position r6 of the buffer r5, a ring of r7
/// bytes. r3 = how many bytes that is since the last time.
pub fn play_position_delta(c: &mut PpuContext, memory: &impl GuestMemory) {
    let [stream, buffer, position, size] = [3, 5, 6, 7].map(|register| argument(c, register));
    let mut bytes = position.wrapping_sub(memory.read_u32(at(stream, stream::PLAY_POSITION))) as i32;
    if bytes < 0 {
        bytes = bytes.wrapping_add(size as i32);
    }
    memory.write_u32(at(stream, stream::PLAY_POSITION), position);
    memory.write_u32(at(stream, stream::PLAY_BUFFER), buffer);
    c.gpr[3] = i64::from(bytes) as u64;
}

/// 0x0008A02C: r3 = the next of the r4 points where the stream at r3 may change to
/// another, after position r7 and before r6. After the last one comes the first.
///
/// Exactly at the point it looks at first it stays there.
pub fn next_sync_point(c: &mut PpuContext, memory: &impl GuestMemory) {
    let [stream, count, end, position] = [3, 4, 6, 7].map(|register| argument(c, register));
    let points = [stream::SYNC, 0xC, 0x10].into_iter().fold(stream, |object, offset| memory.read_u32(at(object, offset)));
    let mut best = memory.read_u32(points);
    for point in (1..count).map(|i| memory.read_u32(element(points, i))).filter(|&point| point < end) {
        let (is_after, has_passed_best) = (point > position, best < position);
        if is_after && has_passed_best || point < best && (is_after || has_passed_best) {
            best = point;
        }
    }
    c.gpr[3] = best.into();
}

/// A wave of a bank.
mod wave {
    pub const NEXT: u32 = 0xC;
    pub const IS_LOADED: u32 = 0x24;
    pub const CHANNELS: u32 = 0x30;
    pub const RATE: u32 = 0x38;
    pub const BYTES: u32 = 0x3C;
}

/// How long the shortest and the longest wave of a group are, in seconds, if all of
/// them are there and have the same channels and rate.
fn group_lengths(memory: &impl GuestMemory, group: u32, first: u32, tables: u32) -> Option<(f64, f64)> {
    let [count, ids] = [0x4, 0x8].map(|offset| memory.read_u32(at(group, offset)));
    let table = memory.read_u32(element(tables, first));
    let [buckets, bucket_count] = [0x0, 0x4].map(|offset| memory.read_u32(at(table, offset)));
    let wave = |i| {
        let id = memory.read_u32(element(ids, i));
        let first = memory.read_u32(element(buckets, bucket(id, bucket_count)));
        list(memory, first, wave::NEXT).find(|&wave| memory.read_u32(wave) == id)
    };
    let field = |wave, offset| memory.read_u32(at(wave, offset));

    let model = wave(first)?;
    let (rate, channels) = (field(model, wave::RATE), field(model, wave::CHANNELS));
    memory.write_u32(at(group, 0x18), rate);
    memory.write_u32(at(group, 0x14), channels);
    let (mut shortest, mut longest) = (FAR, 0.0);
    for i in 0..count {
        let wave = wave(i)?;
        if field(wave, wave::RATE) != rate || field(wave, wave::CHANNELS) != channels || field(wave, wave::IS_LOADED) == 0 {
            return None;
        }
        // ADPCM: 28 samples in 16 bytes.
        let samples = field(wave, wave::BYTES).wrapping_mul(28).checked_div(channels.wrapping_mul(16)).unwrap_or(0);
        let seconds = divs(single(samples.into()), single(rate.into()));
        longest = select(sub(longest, seconds), longest, seconds);
        shortest = select(sub(seconds, shortest), shortest, seconds);
    }
    Some((shortest, longest))
}

/// 0x00090868: r3 = whether the waves of the group at r3 can play side by side: all
/// are alike, and as long as each other but for a millisecond. Writes to the group
/// what they are like: wave r4 says it, from table r4 at r5.
pub fn streams_in_step(c: &mut PpuContext, memory: &impl GuestMemory) {
    let [group, first, tables] = [3, 4, 5].map(|register| argument(c, register));
    c.gpr[3] = 0;
    memory.write_u32(at(group, 0x18), 0);
    memory.write_u32(at(group, 0x14), 0);
    if memory.read_u32(at(group, 0x4)) == 0 {
        return;
    }
    let lengths = group_lengths(memory, group, first, tables);
    if lengths.is_some_and(|(shortest, longest)| subs(longest, shortest) <= f64::from(0.001f32)) {
        set_flags(memory, at(group, 0xC), 1);
        c.gpr[3] = 1;
    }
}

/// 0x0008DF60: which of the streams at r5 and r6 is more important by rule r4.
/// r3 = 0 for the first, 1 for neither, and 2 for the second, or without an answer.
pub fn voice_priority(c: &mut PpuContext, memory: &impl GuestMemory) {
    /// Not from a file, or not ready.
    const NO_RATE: u32 = 0x801;
    let streams = [argument(c, 5), argument(c, 6)];
    let words = |offset| streams.map(|stream| f64::from(memory.read_u32(at(stream, offset))));
    let has_no_rate = streams.map(|stream| memory.read_u32(at(stream, stream::FLAGS)) & NO_RATE != 0);
    let importance = match argument(c, 4) {
        0 => words(stream::PRIORITY),
        1 => streams.map(|stream| read_single(memory, at(stream, stream::DRY))),
        2 => streams.map(|stream| match memory.read_u32(at(stream, stream::CUE)) {
            0 => 0.0,
            cue => read_single(memory, at(cue, 0x98)),
        }),
        // The lower rate.
        3 => [0, 1].map(|i| match memory.read_u32(at(streams[i], stream::ASSET)) {
            asset if asset != 0 && !has_no_rate[i] => -f64::from(memory.read_u32(at(asset, 0x38))),
            _ => 0.0,
        }),
        4 => words(stream::AGE),
        5 => has_no_rate.map(f64::from),
        _ => [f64::NAN; 2],
    };
    c.gpr[3] = match importance[0].partial_cmp(&importance[1]) {
        Some(std::cmp::Ordering::Greater) => 0,
        Some(std::cmp::Ordering::Equal) => 1,
        _ => 2,
    };
}

/// Sets or clears bit r3 of row r4 in the mixer's table of what goes where, and
/// counts how many of the row are set.
fn route(c: &PpuContext, memory: &impl GuestMemory, on: bool) {
    /// Points at the table: rows of 0x40 bytes, and a count for each behind them.
    const TABLE: u32 = 0x0083_4298;
    let (bit, row) = (argument(c, 3), argument(c, 4));
    let table = memory.read_u32(TABLE);
    let byte = table.wrapping_add(row.wrapping_mul(0x40)).wrapping_add_signed(bit as i32 >> 3);
    let mask = 1 << (bit % 8);
    let bits = memory.read_u8(byte);
    if (bits & mask != 0) == on {
        return;
    }
    memory.write_u8(byte, bits ^ mask);
    let count = element(at(table, 0x800), row);
    memory.write_u32(count, memory.read_u32(count).wrapping_add_signed(if on { 1 } else { -1 }));
}
/// 0x005036BC: clears bit r3 of row r4.
pub fn route_clear(c: &mut PpuContext, memory: &impl GuestMemory) {
    route(c, memory, false);
}
/// 0x00503808: sets it.
pub fn route_set(c: &mut PpuContext, memory: &impl GuestMemory) {
    route(c, memory, true);
}

/// 0x0050A160: finds out what of the SPU program at r3, an ELF file, has to be
/// loaded, and writes that to r4. r3 = 0, or what is wrong with the file.
pub fn spu_image_layout(c: &mut PpuContext, memory: &impl GuestMemory) {
    const NOT_AN_ELF: i64 = -11;
    const NOT_FOR_SPU: i64 = -2;
    const MACHINE_SPU: u16 = 0x17;
    /// A section's flag: it is in memory while the program runs.
    const ALLOCATED: u32 = 2;
    /// In a section's type: it is empty, and not in the file.
    const NO_BITS: u32 = 8;
    let (file, layout) = (argument(c, 3), argument(c, 4));
    if [1, 2].map(|offset| memory.read_u8(at(file, offset))) != *b"EL" {
        c.gpr[3] = NOT_AN_ELF as u64;
        return;
    }
    if memory.read_u16(at(file, 0x12)) != MACHINE_SPU {
        c.gpr[3] = NOT_FOR_SPU as u64;
        return;
    }
    let count = u32::from(memory.read_u16(at(file, 0x30)));
    let sections = file.wrapping_add(memory.read_u32(at(file, 0x20)));
    memory.write_u32(at(layout, 0x18), 0);
    memory.write_u32(at(layout, 0x14), 0);
    let (mut start, mut end, mut address) = (NONE, 0, NONE);
    for section in (0..count).map(|i| sections.wrapping_add(0x28 * i)) {
        let field = |offset| memory.read_u32(at(section, offset));
        let size = field(0x14);
        if field(0x8) & ALLOCATED == 0 || size == 0 {
            continue;
        }
        let offset = field(0x10);
        start = start.min(offset);
        if field(0x4) & NO_BITS != 0 {
            memory.write_u32(at(layout, 0x14), offset);
            memory.write_u32(at(layout, 0x18), size);
        }
        end = end.max(offset.wrapping_add(size));
        address = address.min(field(0xC));
    }
    let size = if count == 0 { 0x10 } else { end.wrapping_sub(start).wrapping_add(0xF) & !0xF };
    memory.write_u32(at(layout, 0xC), size);
    memory.write_u32(at(layout, 0x4), file.wrapping_add(start));
    memory.write_u32(layout, file);
    memory.write_u32(at(layout, 0x8), address);
    memory.write_u32(at(layout, 0x10), memory.read_u32(at(file, 0x18)));
    c.gpr[3] = 0;
}

/// 0x00510644: f1 = f1, but not below f2, and then not above f3. A NaN stays.
pub fn clamp_float(c: &mut PpuContext, _: &impl GuestMemory) {
    let [mut x, low, high] = [c.fpr[1], c.fpr[2], c.fpr[3]];
    if x < low {
        x = low;
    }
    if x > high {
        x = high;
    }
    c.fpr[1] = x;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::Ram;

    const CUE: u32 = 0x100;
    const STREAM: u32 = 0x300;
    const POINTS: u32 = 0x400;

    fn ram(words: &[(u32, u32)]) -> Ram {
        let ram = Ram::new(vec![0; 0x800]);
        words.iter().for_each(|&(address, word)| ram.write_u32(address, word));
        ram
    }
    fn put(ram: &Ram, address: u32, numbers: &[f32]) {
        (address..).step_by(4).zip(numbers).for_each(|(at, x)| ram.write_u32(at, x.to_bits()));
    }
    fn get(ram: &Ram, address: u32) -> f32 {
        f32::from_bits(ram.read_u32(address))
    }
    fn with(words: &[(usize, u32)], f1: f64) -> PpuContext {
        let mut c = PpuContext::default();
        words.iter().for_each(|&(register, word)| c.gpr[register] = word.into());
        c.fpr[1] = f1;
        c
    }

    #[test]
    fn a_revision_goes_up_when_the_value_is_another() {
        let ram = ram(&[]);
        let set = |x| change(&ram, STREAM, STREAM + 4, x);
        ram.write_u16(STREAM, 0xFFFE);
        for (x, count) in [(1.0, 0xFFFF), (1.0, 0xFFFF), (2.0, 0), (f64::NAN, 1), (f64::NAN, 2)] {
            set(x);
            assert_eq!(ram.read_u16(STREAM), count, "{x}");
        }
        // The same number with another sign is the same: what is there stays.
        put(&ram, STREAM + 4, &[0.0]);
        set(-0.0);
        assert_eq!((ram.read_u16(STREAM), ram.read_u32(STREAM + 4)), (2, 0));
    }

    #[test]
    fn a_length_and_its_inverse() {
        assert_eq!(length([3.0, 0.0, 4.0]), 5.0);
        assert!((inverse_length([3.0, 0.0, 4.0]) - 0.2).abs() < 1e-7);
        assert!(inverse_length([0.0; 3]).is_nan()); // 0 times an infinity
        assert_eq!([-1.0, 0.25, 2.0, f64::NAN].map(clamp01), [0.0, 0.25, 1.0, 0.0]);
    }

    #[test]
    fn a_curve_from_any_cursor() {
        let ram = ram(&[(CUE + curve::COUNT, 3), (CUE + curve::XS, POINTS), (CUE + curve::YS, POINTS + 0x10)]);
        put(&ram, POINTS, &[0.0, 1.0, 3.0]);
        put(&ram, POINTS + 0x10, &[0.0, 10.0, -6.0]);
        for cursor in 0..3 {
            for (x, y) in [(-1.0, 0.0), (0.25, 2.5), (2.0, 2.0), (9.0, -6.0)] {
                ram.write_u32(STREAM, cursor);
                assert_eq!(evaluate_curve(&ram, CUE, STREAM, x), y, "{x} from {cursor}");
            }
        }
    }

    /// So no volume and no pitch ramps, in the original too.
    #[test]
    fn an_envelope_is_over_with_its_first_step() {
        let envelope = CUE + cue::VOLUME_ENVELOPE;
        let ram = ram(&[(envelope + envelope::TARGET, STREAM), (envelope + envelope::COUNT, 3), (envelope + envelope::YS, POINTS)]);
        put(&ram, POINTS, &[1.0, 0.5, 0.25]);
        put(&ram, envelope + envelope::END, &[2.0]);
        ram.write_u8(envelope, 1);
        envelope_volume_step(&mut with(&[(3, CUE)], 0.0), &ram);
        assert_eq!(get(&ram, STREAM + stream::VOLUME_OF_ENVELOPE), 0.25);
        assert_eq!((ram.read_u16(STREAM + stream::VOLUME), ram.read_u8(envelope)), (1, 0));
    }

    #[test]
    fn a_category_has_what_is_above_it() {
        let (child, parent) = (0x100, 0x200);
        let ram = ram(&[(child + category::PARENT, parent)]);
        put(&ram, child + category::FACTORS[0], &[0.5]);
        put(&ram, parent + category::FACTORS[0], &[0.5]);
        ram.write_u16(parent + category::VOLUME_REVISION, 3);
        let mut c = with(&[(3, child)], 0.0);
        category_volume(&mut c, &ram);
        assert_eq!((c.gpr[3] as u32, get(&ram, child + category::PRODUCTS[0])), (child + category::VOLUME, 0.25));
        // Nothing is computed again until a revision changes.
        put(&ram, parent + category::FACTORS[0], &[1.0]);
        category_volume(&mut with(&[(3, child)], 0.0), &ram);
        assert_eq!(get(&ram, child + category::PRODUCTS[0]), 0.25);
        ram.write_u16(parent + category::VOLUME_REVISION, 4);
        category_volume(&mut with(&[(3, child)], 0.0), &ram);
        assert_eq!(get(&ram, child + category::PRODUCTS[0]), 0.5);
    }

    #[test]
    fn played_bytes_wrap_around_the_buffer() {
        for (old, new, bytes) in [(0, 0x800, 0x800), (0x3F00, 0x100, 0x200), (0x100, 0x100, 0)] {
            let ram = ram(&[(STREAM + stream::PLAY_POSITION, old)]);
            let mut c = with(&[(3, STREAM), (5, 7), (6, new), (7, 0x4000)], 0.0);
            play_position_delta(&mut c, &ram);
            assert_eq!((c.gpr[3], ram.read_u32(STREAM + stream::PLAY_BUFFER)), (bytes, 7));
        }
    }

    #[test]
    fn a_clamped_nan_stays() {
        for (x, clamped) in [(-1.0, 0.0), (0.5, 0.5), (3.0, 1.0)] {
            let mut c = with(&[], x);
            c.fpr[3] = 1.0;
            clamp_float(&mut c, &ram(&[]));
            assert_eq!(c.fpr[1], clamped);
        }
        let mut c = with(&[], f64::NAN);
        clamp_float(&mut c, &ram(&[]));
        assert!(c.fpr[1].is_nan());
    }
}
