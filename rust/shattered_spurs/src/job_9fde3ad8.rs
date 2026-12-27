//! Job 9FDE3AD8DBE5FF8C: plays an animation clip up to a time, and makes a pose of it.
//!
//! Inputs: the settings, the clip unless there is none, the player, its last event, then
//! for joints and for single numbers ("curves") the tracks and what they move, if there
//! are any; then header, flags, transforms and floats of the pose; and what moves the
//! whole body, if something does.
//!
//! A clip is a list of records in the order of their times. A record has keys: a new
//! start and end for a part of a track, and how long it is on its way. The player keeps
//! its tracks and its place in the clip, so each job goes on where the last one ended.
//!
//! The counts in the player and in the header say which inputs there are and how large
//! each one is. Memory of a job that is over can disagree with them; such a job is
//! refused before anything outside has changed. The player is sent last, as the PPU
//! may take the pose as soon as it sees that.

use crate::fault::{Fault, on};
use crate::joint::{
    ADDRESSES, FIRST, FLAGS, HEADER, NO_TURN, Quaternion, TRANSFORM, Transform, VALID, product, slerp,
};
use crate::local_store::{LocalStore, a16};
use crate::math::{Lane, exact, gt};
use crate::single::{MINUS_ONE, ONE, Single, V3, div, each, neg, singly, sub, vector};
use crate::transfer::{Backend, Entry, Error, Transfer, Transfers, command, inputs};

// The settings: time, length of a frame, flags, and how much of the clip was loaded.
const SETTINGS: u32 = 0x20;
const NO_VECTORS: u32 = 1;
const NO_CLIP: u32 = 2;
const HIGH_ZERO: u32 = 4;

// The player.
const PLAYER: u32 = 0xB0;
/// Bits for what has happened, and the one that is always set.
const EVENTS: u32 = 0x04;
const PLAYED: u32 = 0x400;
const COUNTS: u32 = 0x08;
/// Seven vectors with their times.
const VECTORS: u32 = 0x0C;
/// The addresses of what else is the player's.
const EVENT_AT: u32 = 0x7C;
const TRACKS_AT: u32 = 0x80;
const CURVES_AT: u32 = 0x84;
const HEADER_AT: u32 = 0x90;
/// Its place in the clip.
const PLACE: u32 = 0x94;
const BODY_AT: u32 = 0xA0;

/// The last event.
const EVENT: u32 = 0x30;
/// What moves the body.
const BODY: u32 = 0x70;

const TRACK: u32 = 108;
const CURVE: u32 = 20;
/// A track that moves nothing.
const NOWHERE: u8 = 255;
/// The head of a record of the clip.
const RECORD: u32 = 12;
/// The largest transfer.
const LARGEST: u32 = 0x4000;

/// A part of a track: where it has its start, its end behind that, and their times.
#[derive(Clone, Copy)]
struct Channel {
    values: u32,
    times: u32,
    /// The track's flag for having an end.
    has_end: u32,
}
const POSITION: Channel = Channel { values: 0x00, times: 0x18, has_end: 2 };
const ROTATION: Channel = Channel { values: 0x20, times: 0x40, has_end: 8 };
const SCALE: Channel = Channel { values: 0x48, times: 0x60, has_end: 4 };
const TRACK_FLAGS: u32 = 0x68;
/// The track has had a key.
const IS_USED: u32 = 1;

// Bits of a key: what it has, and how it is written.
mod key {
    pub const POSITION: [u32; 3] = [0x1, 0x2, 0x4];
    pub const POSITION_HALFS: u32 = 0x8;
    pub const POSITION_BYTES: u32 = 0x2000;
    pub const SCALE: [u32; 3] = [0x10, 0x20, 0x40];
    pub const SCALE_HALFS: u32 = 0x80;
    /// The start is 1, and not in the clip.
    pub const SCALE_FROM_ONE: u32 = 0x100;
    pub const ROTATION: [u32; 3] = [0x200, 0x400, 0x800];
    /// The bits of short keys by the lowest two bits of their first byte. The others,
    /// from the third on, stand for these.
    pub const SHORT: [&[u32]; 4] =
        [&[], &[0x10, 0x20, 0x40, 0x80, 0x100], &[0x200, 0x400, 0x800], &[0x1, 0x2, 0x4, 0x8, 0x2000]];
}
/// Numbers of the clip: as they are, or integers times a factor.
#[derive(Clone, Copy)]
enum Format {
    Floats,
    Halfs(u32),
    Bytes(u32),
}

/// Everything in the local store. Without a count its parts are 0.
#[derive(Clone, Copy)]
struct Parts {
    settings: u32,
    /// The clip from its first record on, and where the input ends.
    clip: Option<(u32, u32)>,
    player: u32,
    event: u32,
    tracks: u32,
    /// The joint of each track.
    joints: u32,
    curves: u32,
    /// The float of each curve.
    floats: u32,
    track_count: u32,
    curve_count: u32,
    header: u32,
    pose: [u32; 3],
    /// The bytes of the pose's three parts.
    pose_sizes: [u32; 3],
    body: u32,
    /// The addresses behind the list: of the clip, and of the player.
    clip_address: u32,
    player_address: u32,
}

impl Parts {
    /// Takes the inputs in the order that the counts ask for, and checks each size.
    fn find(ls: &LocalStore, entry: Entry) -> Result<Self, Error> {
        const MOST: usize = 13;
        let (list, count) = inputs::<MOST>(ls, entry)?;
        let mut taken = 0;
        let mut take = |size: u32| -> Result<u32, Error> {
            let (at, has) = *list[..count.min(MOST)].get(taken).ok_or(Error::NotSupported)?;
            taken += 1;
            if at % 16 != 0 || has != size && size != !0 { Err(Error::NotSupported) } else { Ok(at) }
        };
        let settings = take(SETTINGS)?;
        let has_clip = ls.word(settings + 8) & NO_CLIP == 0;
        let clip = if has_clip { Some(take(!0)?) } else { None };
        let player = take(PLAYER)?;
        let event = take(EVENT)?;
        let [track_count, curve_count] = [0, 1].map(|k| u32::from(ls.byte(player + COUNTS + k)));
        let mut both = |count: u32, size: u32| -> Result<[u32; 2], Error> {
            Ok(if count == 0 { [0; 2] } else { [take(a16(size * count))?, take(a16(count))?] })
        };
        let [tracks, joints] = both(track_count, TRACK)?;
        let [curves, floats] = both(curve_count, CURVE)?;
        let header = take(HEADER)?;
        let [joint_count, float_count] = [4, 8].map(|at| ls.word(header + at));
        if joint_count > LARGEST || float_count > LARGEST {
            return Err(Error::NotSupported);
        }
        let pose_sizes = [joint_count, TRANSFORM * joint_count, 4 * float_count].map(a16);
        let mut pose = [0; 3];
        for (at, size) in pose.iter_mut().zip(pose_sizes) {
            // Nobody looks at floats that are not there.
            *at = take(if size == 0 { !0 } else { size })?;
        }
        let body = if ls.word(player + BODY_AT) != 0 { take(BODY)? } else { 0 };
        if taken != count {
            return Err(Error::NotSupported);
        }
        let is_known = |to: u32, count: u32, limit: u32| {
            (0..count).map(|i| ls.byte(to + i)).all(|index| index == NOWHERE || u32::from(index) < limit)
        };
        if !is_known(joints, track_count, joint_count) || !is_known(floats, curve_count, float_count) {
            return Err(Error::NotSupported);
        }
        if body != 0 && ls.word(body + 0x10) >= joint_count {
            return Err(Error::NotSupported);
        }
        let behind = |i: usize| ls.word(entry.descriptor + 0x34 + 8 * (count + i) as u32);
        let clip_address = if has_clip { behind(0) } else { 0 };
        let clip = match clip {
            Some(at) => {
                let (start, end) = (at + clip_address % 16, at + a16(list[1].1));
                // Behind what was loaded there are other things.
                if clip_address % 4 != 0 || u64::from(start) + u64::from(ls.word(settings + 0xC)) > end.into() {
                    return Err(Error::NotSupported);
                }
                Some((start, end))
            }
            None => None,
        };
        Ok(Self {
            settings, clip, player, event, tracks, joints, curves, floats, track_count, curve_count, header, pose, pose_sizes, body,
            clip_address, player_address: behind(usize::from(has_clip)),
        })
    }

    /// What to send, in order: command, local store, address, size.
    fn puts(&self, ls: &LocalStore) -> Result<Vec<(u32, u32, u32, u32)>, Error> {
        let (player, header) = (self.player, self.header);
        let mut puts = vec![];
        let mut put = |local, address, size| puts.push((command::PUT, local, address, size));
        if self.clip.is_some() {
            put(self.event, ls.word(player + EVENT_AT), EVENT);
            put(self.tracks, ls.word(player + TRACKS_AT), a16(TRACK * self.track_count));
            put(self.curves, ls.word(player + CURVES_AT), a16(CURVE * self.curve_count));
        }
        if self.body != 0 {
            put(self.body, ls.word(player + BODY_AT), BODY);
        }
        for (k, (local, size)) in self.pose.into_iter().zip(self.pose_sizes).enumerate() {
            put(local, ls.word(header + ADDRESSES + 4 * k as u32), size);
        }
        put(header, ls.word(player + HEADER_AT), HEADER);
        puts.push((command::PUTF, player, self.player_address, PLAYER));
        if puts.iter().any(|&(_, local, address, size)| (local | address) % 16 != 0 || size > LARGEST) {
            return Err(Error::Halts);
        }
        if puts.iter().any(|&(_, _, address, size)| address == 0 && size != 0) {
            return Err(Error::BadDescriptor);
        }
        Ok(puts)
    }
}

/// Runs the job that is set up in `ls`. `float_rz` is as in [`crate::transfer::Options`].
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T, backend: Backend, float_rz: bool) -> Result<(), Error> {
    let tag = ls.word(entry.context + 0x24) & 31;
    let parts = Parts::find(ls, entry)?;
    let puts = parts.puts(ls)?;
    singly(backend, float_rz, Play { ls: &mut *ls, parts })?;

    // From here on others see it.
    for (command, local, address, size) in puts {
        t.transfer(ls, Transfer { command, local, address, size, tag })?;
    }
    Ok(())
}

struct Play<'a, 'b> {
    ls: &'a mut LocalStore<'b>,
    parts: Parts,
}
impl Single for Play<'_, '_> {
    type Output = Result<(), Error>;
    fn run<M: Lane>(mut self) -> Result<(), Error> {
        let Parts { player, body, clip, .. } = self.parts;
        if let Some((start, end)) = clip {
            let place = self.records::<M>(start, end)?;
            self.ls.set_word(player + PLACE, (place - start).wrapping_add(self.parts.clip_address));
        }
        self.sample::<M>();
        self.set_bits(player + EVENTS, PLAYED);
        if body != 0 {
            self.move_body::<M>(body);
        }
        Ok(())
    }
}

/// Reads the keys of one record.
struct Reader {
    at: u32,
    /// Behind the clip.
    end: u32,
    time: u32,
    frame: u32,
}
impl Reader {
    fn byte(&mut self, ls: &LocalStore) -> u8 {
        self.at += 1;
        ls.byte(self.at - 1)
    }
    fn align(&mut self, to: u32) {
        self.at = self.at.next_multiple_of(to);
    }
    fn numbers<M: Lane, const N: usize>(&mut self, ls: &LocalStore, format: Format) -> [u32; N] {
        self.align(match format { Format::Floats => 4, Format::Halfs(_) => 2, Format::Bytes(_) => 1 });
        [(); N].map(|()| {
            let (size, value) = match format {
                Format::Floats => (4, ls.word(self.at)),
                Format::Halfs(factor) => (2, M::fm(exact::from_i32((ls.half(self.at) as i16).into()), factor)),
                Format::Bytes(factor) => (1, M::fm(exact::from_i32((ls.byte(self.at) as i8).into()), factor)),
            };
            self.at += size;
            value
        })
    }
    /// The time so many frames after the record's.
    fn later<M: Lane>(&self, frames: u8) -> u32 {
        M::fma(exact::from_u32(frames.into()), self.frame, self.time)
    }
    /// Start and end of a channel, if the key has any of them. A track that is not used
    /// still has to be read, to find what is behind its key.
    fn channel<M: Lane, const N: usize>(
        &mut self, ls: &mut LocalStore, track: Option<u32>, channel: Channel, [has_start, has_end, has_frames]: [bool; 3], format: Format,
        fixed_start: Option<[u32; N]>,
    ) {
        if !has_start && !has_end {
            return;
        }
        let first = has_start.then(|| fixed_start.unwrap_or_else(|| self.numbers::<M, N>(ls, format)));
        let second = has_end.then(|| self.numbers::<M, N>(ls, format));
        let until = if has_frames { let frames = self.byte(ls); self.later::<M>(frames) } else { M::fa(self.time, self.frame) };
        let Some(track) = track else { return };
        let (from, to) = (track + channel.values, track + channel.values + 4 * N as u32);
        let flags = ls.word(track + TRACK_FLAGS);
        if let Some(first) = first {
            ls.set_words(from, &first);
        } else if flags & channel.has_end != 0 && !on(Fault::OldKeyForgotten) {
            // It goes on from where it was going to.
            let before: [u32; N] = std::array::from_fn(|k| ls.word(to + 4 * k as u32));
            ls.set_words(from, &before);
        }
        if let Some(second) = second {
            ls.set_words(to, &second);
        }
        ls.set_word(track + TRACK_FLAGS, if second.is_some() { flags | channel.has_end } else { flags & !channel.has_end });
        ls.set_words(track + channel.times, &[self.time, until]);
    }
}

impl Play<'_, '_> {
    fn set_bits(&mut self, at: u32, bits: u32) {
        let before = self.ls.word(at);
        self.ls.set_word(at, before | bits);
    }

    /// Plays the records that are due. Returns the first one that is not.
    fn records<M: Lane>(&mut self, start: u32, end: u32) -> Result<u32, Error> {
        let [now, frame, _, loaded] = self.ls.words4(self.parts.settings);
        let mut record = start;
        loop {
            let ls = &mut *self.ls;
            let time = ls.word(record);
            let [events, curves] = [6, 7].map(|at| ls.byte(record + at));
            if gt(time, now) || curves == 255 {
                return Ok(record);
            }
            let keys = ls.half(record + 4);
            let mut reader = Reader { at: record + RECORD, end, time, frame };
            if events & 1 != 0 {
                self.event(&mut reader);
            }
            if events & 2 != 0 {
                self.vectors(&mut reader);
            }
            for _ in 0..keys {
                self.key::<M>(&mut reader);
                if reader.at > reader.end {
                    return Err(Error::NotSupported);
                }
            }
            reader.align(4);
            self.curve_keys::<M>(&mut reader, curves);
            record = reader.at;
            if record > end {
                return Err(Error::NotSupported);
            }
            if record + RECORD - start > loaded && !on(Fault::ClipEndIgnored) {
                return Ok(record);
            }
        }
    }
    fn event(&mut self, reader: &mut Reader) {
        let event = self.parts.event;
        for k in 0..8 {
            let word = self.ls.word(reader.at + 4 * k);
            self.ls.set_word(event + 4 * k, word);
        }
        let last = self.ls.word(reader.at + 0x20);
        self.ls.set_words(event + 0x20, &[reader.time, last]);
        self.set_bits(event + 0x28, 3);
        reader.at += 0x24;
    }
    fn vectors(&mut self, reader: &mut Reader) {
        /// The bits that say which vector has come.
        const BITS: [u32; 7] = [64, 1, 2, 4, 8, 16, 32];
        let Parts { settings, player, .. } = self.parts;
        let mask = self.ls.word(reader.at);
        reader.at += 4;
        let is_wanted = self.ls.word(settings + 8) & NO_VECTORS == 0;
        for (k, bit) in BITS.into_iter().enumerate().filter(|(k, _)| mask >> k & 1 != 0) {
            if is_wanted {
                let [x, y, z] = vector(self.ls, reader.at);
                self.set_bits(player + EVENTS, bit);
                self.ls.set_words(player + VECTORS + 16 * k as u32, &[x, y, reader.time, z]);
            }
            reader.at += 12;
        }
    }
    /// One key of a track.
    fn key<M: Lane>(&mut self, reader: &mut Reader) {
        let ls = &mut *self.ls;
        let (head, index) = (reader.byte(ls), u32::from(reader.byte(ls)));
        let Parts { tracks, joints, track_count, .. } = self.parts;
        let track = (index < track_count && ls.byte(joints + index) != NOWHERE).then_some(tracks + TRACK * index);
        if let Some(track) = track {
            let flags = ls.word(track + TRACK_FLAGS);
            ls.set_word(track + TRACK_FLAGS, flags | IS_USED);
        }
        let mask = if head == 0 {
            reader.align(2);
            reader.at += 2;
            u32::from(ls.half(reader.at - 2))
        } else {
            let bits = key::SHORT[usize::from(head & 3)].iter().enumerate();
            bits.filter(|(k, _)| head >> (k + 2) & 1 != 0).fold(0, |mask, (_, bit)| mask | bit)
        };
        let track = if on(Fault::UnusedKeySkipped) && track.is_none() { return } else { track };
        let format = if mask & key::SCALE_HALFS != 0 { Format::Halfs(0x3880_0200) } else { Format::Floats };
        let has = |bits: [u32; 3]| bits.map(|bit| mask & bit != 0);
        let from_one = (mask & key::SCALE_FROM_ONE != 0).then_some([ONE; 3]);
        reader.channel::<M, 3>(ls, track, SCALE, has(key::SCALE), format, from_one);
        let format = if mask & key::POSITION_BYTES != 0 {
            Format::Bytes(0x3B00_8080)
        } else if mask & key::POSITION_HALFS != 0 {
            Format::Halfs(0x39A0_0140)
        } else {
            Format::Floats
        };
        reader.channel::<M, 3>(ls, track, POSITION, has(key::POSITION), format, None);
        reader.channel::<M, 4>(ls, track, ROTATION, has(key::ROTATION), Format::Halfs(0x3800_0100), None);
    }
    fn curve_keys<M: Lane>(&mut self, reader: &mut Reader, count: u8) {
        let Parts { settings, curves, floats, curve_count, .. } = self.parts;
        let ls = &mut *self.ls;
        let zero = if ls.word(settings + 8) & HIGH_ZERO != 0 && !on(Fault::CurveZeroFixed) { 100 } else { 55 };
        for at in (reader.at..).step_by(4).take(count.into()) {
            let [index, frames, from, to] = [0, 1, 2, 3].map(|k| ls.byte(at + k));
            if u32::from(index) >= curve_count || ls.byte(floats + u32::from(index)) == NOWHERE {
                continue;
            }
            let [from, to] = [from, to].map(|v| M::fm(exact::from_i32(i32::from(v) - zero), 0x3C23_D70A));
            ls.set_words(curves + CURVE * u32::from(index), &[from, to, reader.time, reader.later::<M>(frames), 3]);
        }
        reader.at += 4 * u32::from(count);
    }

    /// Puts the tracks into the pose, as they are at the player's time.
    fn sample<M: Lane>(&mut self) {
        let Parts { player, tracks, joints, curves, floats, track_count, curve_count, header, pose, .. } = self.parts;
        let [flags, transforms, values] = pose;
        let time = self.ls.word(player);
        if track_count + curve_count != 0 {
            let before = self.ls.half(header + FLAGS);
            self.ls.set_half(header + FLAGS, before | VALID);
        }
        if track_count != 0 {
            let (mut first, mut last) = (track_count, 0);
            for i in 0..track_count {
                let joint = self.ls.byte(joints + i);
                if joint == NOWHERE {
                    continue;
                }
                let joint = u32::from(joint);
                let flag = self.ls.byte(flags + joint);
                let transform = transform_at::<M>(self.ls, tracks + TRACK * i, time);
                self.ls.0[(flags + joint) as usize] = match &transform {
                    Some(transform) => {
                        transform.store(self.ls, transforms + TRANSFORM * joint);
                        (first, last) = (first.min(joint), last.max(joint));
                        flag | 1
                    }
                    None if on(Fault::OldFlagStays) => flag,
                    None => flag & !1,
                };
            }
            self.ls.set_words(header + FIRST, &[first, last]);
        }
        for i in 0..curve_count {
            let float = self.ls.byte(floats + i);
            if float != NOWHERE {
                let value = curve_at::<M>(self.ls, curves + CURVE * i, time);
                self.ls.set_word(values + 4 * u32::from(float), value);
            }
        }
    }

    /// How a joint has moved and turned since the last job, for the whole body to follow.
    fn move_body<M: Lane>(&mut self, body: u32) {
        let Parts { pose: [flags, transforms, _], .. } = self.parts;
        let ls = &mut *self.ls;
        let (factor, joint) = (ls.word(body + 8), ls.word(body + 0x10));
        let transform = transforms + TRANSFORM * joint;
        let place = vector(ls, transform);
        let turn = if ls.byte(flags + joint) & 1 != 0 { ls.words4(transform + 12) } else { NO_TURN };
        let (last_place, last_turn) = (vector(ls, body + 0x20), ls.words4(body + 0x3C));
        let moved = turned_back::<M>(last_turn, sub::<M>(place, last_place));
        let turned = if ls.byte(body + 0xC) != 0 {
            let [x, y, z, w] = last_turn;
            let [x, y, z] = [x, y, z].map(|v| M::fm(v, MINUS_ONE));
            product::<M>([x, y, z, w], turn)
        } else {
            [0; 4]
        };
        // Not from no turn at all: only w is that.
        let from = if on(Fault::BodyFromNoTurn) { NO_TURN } else { [turned[0], turned[1], turned[2], ONE] };
        let turned = slerp::<M>(from, turned, factor);
        ls.set_words(body + 0x14, &place);
        ls.set_words(body + 0x20, &place);
        ls.set_words(body + 0x2C, &turn);
        ls.set_words(body + 0x3C, &turn);
        ls.set_words(body + 0x4C, &moved.map(|x| M::fm(x, factor)));
        ls.set_words(body + 0x58, &turned);
    }
}

/// How far `time` is between the two at `times`. `None` at the end, and behind it.
fn part_at<M: Lane>(ls: &LocalStore, times: u32, time: u32) -> Option<u32> {
    let (start, end) = (ls.word(times), ls.word(times + 4));
    let length = M::fs(end, start);
    if !gt(length, 0) {
        return None;
    }
    let part = div::<M>(M::fs(time, start), length);
    gt(ONE, part).then_some(part)
}
/// A joint's transform, if its track has had a key.
fn transform_at<M: Lane>(ls: &LocalStore, track: u32, time: u32) -> Option<Transform> {
    let flags = ls.word(track + TRACK_FLAGS);
    if flags & IS_USED == 0 {
        return None;
    }
    let vector_at = |channel: Channel| -> V3 {
        let start = vector(ls, track + channel.values);
        if flags & channel.has_end == 0 {
            return start;
        }
        let end = vector(ls, track + channel.values + 12);
        let Some(part) = part_at::<M>(ls, track + channel.times, time) else { return end };
        each(|k| {
            let way = M::fs(end[k], start[k]);
            if on(Fault::VectorCutOnce) { M::fma(way, part, start[k]) } else { M::fa(M::fm(way, part), start[k]) }
        })
    };
    let [start, end]: [Quaternion; 2] = [0, 16].map(|at| ls.words4(track + ROTATION.values + at));
    let rotation = if flags & ROTATION.has_end == 0 {
        start
    } else {
        part_at::<M>(ls, track + ROTATION.times, time).map_or(end, |part| slerp::<M>(start, end, part))
    };
    Some(Transform { position: vector_at(POSITION), rotation, scale: vector_at(SCALE) })
}
/// A single number. Unlike a joint, it asks whether its end has come, not how far it is.
fn curve_at<M: Lane>(ls: &LocalStore, curve: u32, time: u32) -> u32 {
    let [from, to, start, end] = ls.words4(curve);
    if ls.word(curve + 0x10) & 2 == 0 {
        return from;
    }
    let length = M::fs(end, start);
    if !gt(length, 0) || !gt(end, time) {
        return to;
    }
    M::fma(div::<M>(M::fs(time, start), length), M::fs(to, from), from)
}
/// A vector in the space of `turn`: times the matrix of the opposite turn.
fn turned_back<M: Lane>([x, y, z, w]: Quaternion, v: V3) -> V3 {
    let square = M::fma(z, z, M::fma(y, y, M::fma(x, x, M::fm(w, w))));
    let inverse = div::<M>(ONE, square);
    let [x, y, z] = [x, y, z].map(|a| M::fm(a, neg(inverse)));
    let w = M::fm(w, inverse);
    let twice = |a: u32| M::fa(a, a);
    let diagonal = |a: u32, b: u32| M::fma(M::fa(a, b), 0xC000_0000, ONE); // 1 − 2·(a + b)
    let (xx, yy, zz) = (M::fm(x, x), M::fm(y, y), M::fm(z, z));
    let (xy, xz, yz) = (M::fm(x, y), M::fm(x, z), M::fm(y, z));
    let (xw, yw, zw) = (M::fm(x, w), M::fm(y, w), M::fm(z, w));
    [
        M::fma(twice(M::fa(xz, yw)), v[2], M::fma(diagonal(yy, zz), v[0], M::fm(twice(M::fs(xy, zw)), v[1]))),
        M::fma(twice(M::fs(yz, xw)), v[2], M::fma(twice(M::fa(xy, zw)), v[0], M::fm(diagonal(xx, zz), v[1]))),
        M::fma(diagonal(xx, yy), v[2], M::fma(twice(M::fs(xz, yw)), v[0], M::fm(twice(M::fa(xw, yz)), v[1]))),
    ]
}
