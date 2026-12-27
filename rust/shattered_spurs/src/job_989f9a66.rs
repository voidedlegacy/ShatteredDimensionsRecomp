//! Job 989F9A6695EF5333: a sprite for each particle that is alive and not faded out.
//!
//! The particles are the ones of [`crate::particles`]. A sprite is not four corners:
//! the job writes a middle and two half axes, and the vertex program does the rest.
//! There are two arrays: 48 bytes for place, axes, age and fade, and 64 bytes with
//! texture coordinates and colors of the corners.
//!
//! After the lists the descriptor has the number of sprites to send, the number of
//! particles, and where the two arrays go.

use crate::fault::{Fault, on};
use crate::local_store::LocalStore;
use crate::math::{Arith, exact, gt};
use crate::particles::{PARTICLE, part};
use crate::transfer::{Backend, Entry, Error, Transfer, Transfers, command, fits, inputs};
use crate::vector::{
    HALF, ONE, TOO_SHORT, Work, bits, cross, div, dot, exactly, first, inverse, load, matrix, number, numbers, rotate, sqrt, unit,
    with_arithmetic,
};

/// Bytes of a sprite in each array.
const PLACE: u32 = 48;
const CORNERS: u32 = 64;
/// The largest transfer.
const MOST: u32 = 0x4000;

/// Bits of the flags at +0x90 of the parameters.
mod flag {
    /// All sprites have the axes of the parameters.
    pub const SHARED_AXES: u32 = 3;
    /// The axes follow the velocity.
    pub const ALONG_VELOCITY: u32 = 0x400;
}
/// In the word after them: position and velocity go through the matrix first.
const THROUGH_MATRIX: u32 = 0x40;

/// Runs the job that is set up in `ls`. Returns how many sprites it made.
/// `float_rz` is as in [`crate::transfer::Options`].
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T, backend: Backend, float_rz: bool) -> Result<u32, Error> {
    let Entry { context, descriptor, .. } = entry;
    let (inputs, input_count) = inputs::<1>(ls, entry)?;
    let parameters = ls.word(context + 4);
    if input_count == 0 || parameters == 0 {
        return Err(Error::MissingInput);
    }
    let user = descriptor + 0x30 + 8 * (input_count as u32 + ls.word(descriptor + 0x24) / 8);
    let [send, count, places_ea, corners_ea] = [4, 0xC, 0x14, 0x1C].map(|at| ls.word(user + at));
    let (output, room, tag) = (ls.word(context + 0x1C), ls.word(descriptor + 0x18), ls.word(context + 0x24));
    let (particles, particles_size) = inputs[0];
    fits(output, room)?;
    if u64::from(count) * u64::from(PARTICLE) > particles_size.into() || parameters % 16 != 0 {
        return Err(Error::BadMesh);
    }
    // One buffer for both arrays. The second one starts behind the sprites to send,
    // and there may be one for every particle.
    let needed = u64::from(PLACE) * u64::from(send) + u64::from(CORNERS) * u64::from(send.max(count));
    if needed > room.into() {
        return Err(Error::OutputTooSmall);
    }
    if (places_ea | corners_ea) % 16 != 0 || CORNERS * send > MOST || tag > 31 {
        return Err(Error::Halts);
    }
    let corners = output + PLACE * send;
    let made = with_arithmetic(backend, float_rz, Sprites { ls, parameters, particles, count, places: output, corners });
    for (local, address, size) in [(output, places_ea, PLACE * send), (corners, corners_ea, CORNERS * send)] {
        t.transfer(ls, Transfer { command: command::PUT, local, address, size, tag })?;
    }
    Ok(made)
}

struct Sprites<'a, 'b> {
    ls: &'a mut LocalStore<'b>,
    parameters: u32,
    particles: u32,
    count: u32,
    places: u32,
    corners: u32,
}

/// The parameters that are compared, or that choose.
#[derive(Clone, Copy)]
struct Parameters {
    at: u32,
    flags: u32,
    mode: u32,
    near: u32,
    far: u32,
}

/// One sprite.
struct Sprite {
    place: [[u32; 4]; 3],
    colors: [[u32; 4]; 2],
}

impl Work for Sprites<'_, '_> {
    type Output = u32;
    fn run<A: Arith>(self, a: &mut A) -> u32 {
        let Self { ls, parameters: at, particles, count, mut places, mut corners } = self;
        let [flags, mode, near, far] = [0x90, 0x94, 0x98, 0x9C].map(|k| ls.word(at + k));
        let p = Parameters { at, flags, mode, near, far };
        let mut made = 0;
        for i in 0..count {
            let particle = particles + PARTICLE * i;
            let (age, life) = (ls.word(particle + part::AGE), ls.word(particle + part::LIFE));
            if gt(0, age) || gt(age, life) && !on(Fault::DeadSpritesDrawn) {
                continue;
            }
            let Some(sprite) = exactly!(a, sprite, ls, p, particle) else { continue };
            let [place, s, t] = sprite.place;
            ls.set_words(places, &place);
            ls.set_words(places + 16, &s);
            ls.set_words(places + 32, &t[..3]); // the last word stays as it was
            // The corners go around, the texture coordinates do not.
            let order = if on(Fault::CornersInOrder) { [0, 1, 2, 3] } else { [0, 3, 2, 1] };
            for (k, corner) in order.into_iter().enumerate() {
                let to = corners + 16 * k as u32;
                for word in [0, 4] {
                    ls.set_raw_word(to + word, ls.raw_word(particle + part::PICTURE + 8 * corner + word));
                }
                let color = &sprite.colors[corner as usize / 2][corner as usize % 2 * 2..][..2];
                ls.set_words(to + 8, color);
            }
            places += PLACE;
            corners += CORNERS;
            made += 1;
        }
        made
    }
}

/// The sprite of a particle, if it is not faded out.
#[inline(always)]
fn sprite<A: Arith>(a: &mut A, ls: &LocalStore, p: Parameters, particle: u32) -> Option<Sprite> {
    let position = load(a, ls, particle + part::POSITION);
    let center = load(a, ls, p.at + 0x40);
    let away = a.fs(center, position);
    let square = dot(a, away, away);
    let distance = sqrt(a, square);
    let far_away = first(a, distance);
    let mut fade = ONE;
    if gt(p.far, far_away) && !on(Fault::NeverFaded) {
        if !gt(far_away, p.near) {
            return None;
        }
        let (near, far) = (number(a, p.near), number(a, p.far));
        let (past, width) = (a.fs(distance, near), a.fs(far, near));
        let part = div(a, past, width);
        fade = first(a, part);
        if exact::eq(fade, 0) {
            return None;
        }
    }

    // As they are in memory, unless they are computed.
    let own = p.flags & flag::SHARED_AXES == 0 && !on(Fault::OwnAxesIgnored);
    let raw = |at: u32| [0, 4, 8].map(|k| ls.word(at + k));
    let (mut s, mut t) =
        if own { (raw(particle + part::AXIS_S), raw(particle + part::AXIS_T)) } else { (raw(p.at + 0x64), raw(p.at + 0x58)) };
    if p.flags & flag::ALONG_VELOCITY != 0 {
        if let Some(axes) = along_velocity(a, ls, p, particle, position) {
            [s, t] = axes;
        }
    }

    let [age, life] = [part::AGE, part::LIFE].map(|at| number(a, ls.word(particle + at)));
    let progress = div(a, age, life);
    let progress = first(a, progress);
    let brightness = number(a, ls.word(particle + part::BRIGHTNESS));
    let colors = [0x70, 0x80].map(|at| {
        let color = numbers(a, ls.words4(p.at + at));
        let color = a.fm(color, brightness);
        bits(a, color)
    });
    let [x, y, z] = raw(particle + part::POSITION);
    Some(Sprite { place: [[x, y, z, progress], [s[0], s[1], s[2], fade], [t[0], t[1], t[2], 0]], colors })
}

/// Half axes of a sprite that points where the particle flies, and faces the eye.
#[inline(always)]
fn along_velocity<A: Arith>(a: &mut A, ls: &LocalStore, p: Parameters, particle: u32, position: A::F) -> Option<[[u32; 3]; 2]> {
    let mut velocity = load(a, ls, particle + part::VELOCITY);
    let square = dot(a, velocity, velocity);
    if !gt(first(a, square), TOO_SHORT) {
        velocity = numbers(a, [ONE, 0, 0, 0]);
    }
    let eye = load(a, ls, p.at + 0x4C);
    let view = if p.mode & THROUGH_MATRIX != 0 {
        let m = matrix(a, ls, p.at);
        let turned = rotate(a, &m, position);
        let moved = a.fa(m[3], turned);
        let w = a.lane::<3>(moved);
        let k = inverse(a, w);
        velocity = rotate(a, &m, velocity);
        a.fms(moved, k, eye)
    } else {
        a.fs(position, eye)
    };
    let along = unit(a, velocity);
    let square = dot(a, along, along);
    if exact::eq(first(a, square), 0) {
        return None;
    }
    let view = unit(a, view);
    let half = number(a, HALF);
    let s = a.fm(along, half);
    let mut t = cross(a, view, along);
    if !on(Fault::WholeSecondAxis) {
        t = a.fm(t, half);
    }
    Some([s, t].map(|v| {
        let [x, y, z, _] = bits(a, v);
        [x, y, z]
    }))
}
