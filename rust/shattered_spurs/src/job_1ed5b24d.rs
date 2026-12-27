//! Job 1ED5B24DFAC008C2: finds where shapes touch triangles, for the game's physics.
//!
//! Inputs: a head, shapes, and triangles. Every shape is tested against every triangle
//! that it can meet. The contacts go into a ring that the PPU reads, one for each SPU
//! number: first they, and then the new write position.
//!
//! All contacts are known before the job looks at the ring. So wherever it is not known
//! what the original does, it can still run instead.

use crate::capsule::capsule;
use crate::collision::{Contact, Matrix, Triangle, sphere};
use crate::cuboid::cuboid;
use crate::fault::{Fault, on};
use crate::host::Host;
use crate::hull::{Hull, hull};
use crate::local_store::{LocalStore, a16};
use crate::math::Lane;
use crate::ring::{CHUNK, SPU_NUMBER};
use crate::single::{Single, singly, vector};
use crate::transfer::{Backend, Entry, Error, Transfer, command, inputs};

/// Bytes of the head, and in it: the address of the ring lines, how close a contact is,
/// and three words that go into the result.
const HEAD: u32 = 0x18;
const LINES: u32 = 4;
const FAR: u32 = 8;
const OWN: u32 = 0x0C;
/// Bytes of a triangle, and in it.
const TRIANGLE: u32 = 0x34;
const FLAGS: u32 = 0x24;
const MASK: u32 = 0x28;
const SKIP: u32 = 0x2C;
const TRIANGLE_ID: u32 = 0x30;
/// Bytes of the first part of a shape, and in it.
const SHAPE_MASK: u32 = 4;
const USER_WORD: u32 = 8;
const SHAPE_ID: u32 = 0x0C;
const SHAPE: u32 = 0x10;
/// Where a convex body has its data, and the least bytes of a shape by its kind.
const BODY: u32 = 0x50;
const SIZES: [u32; 4] = [0x20, 0x2C, 0x5C, 0x98];

/// Bytes of a contact in the result.
const CONTACT: usize = 36;
/// Bytes in a ring, and of its line.
const RING: u32 = 0x4_0000;
const LINE: u32 = 0x20;
/// Where the job image keeps the new positions and its copy of the line. Behind that is
/// where the read position is read to; the original has a place in its stack for it.
const NEW_POSITIONS: u32 = 0x1_0E80;
const RING_LINE: u32 = 0x1_0F00;
const POLL: u32 = RING_LINE + LINE;
const RING_TAG: u32 = 20;
const TAG: u32 = 7;

enum Shape {
    Sphere,
    Capsule,
    Box,
    Hull(Hull),
}

/// Runs the job that is set up in `ls`. `float_rz` is as in [`crate::transfer::Options`].
pub fn run<T: Host>(ls: &mut LocalStore, entry: Entry, t: &mut T, backend: Backend, float_rz: bool) -> Result<(), Error> {
    let (inputs, count) = inputs::<3>(ls, entry)?;
    if count < 3 {
        return Err(Error::MissingInput);
    }
    let [(head, head_size), (shapes_at, shapes_size), (triangles, triangles_size)] = inputs;
    let [shape_count, triangle_count] = [0, 2].map(|at| u32::from(ls.half(head + at)));
    if head_size < HEAD || a16(triangles_size) < TRIANGLE * triangle_count || inputs.iter().any(|(at, _)| at % 16 != 0) {
        return Err(Error::BadMesh);
    }
    let (mut at, end) = (shapes_at, shapes_at + a16(shapes_size));
    let mut shapes = vec![];
    for i in 0..shape_count {
        if at + SHAPE > end {
            return Err(Error::BadMesh);
        }
        let kind = ls.word(at);
        let size = *SIZES.get(kind as usize).ok_or(Error::NotSupported)?;
        if at + size > end {
            return Err(Error::BadMesh);
        }
        let shape = match kind {
            0 => Shape::Sphere,
            1 => Shape::Capsule,
            2 => Shape::Box,
            // The original does not count its data: it would take that for the next shape.
            _ if i + 1 != shape_count => return Err(Error::NotSupported),
            _ => Shape::Hull(Hull::read(ls, at + BODY, end).ok_or(Error::NotSupported)?),
        };
        shapes.push((at, shape));
        at += size;
    }

    let ring = Ring::find(ls, head, t)?;
    let scratch = ls.word(entry.context + 0x20);
    let work = Tests { ls: &*ls, shapes, triangles: (triangles, triangle_count), far: ls.word(head + FAR) };
    let result = singly(backend, float_rz, work)?;

    let count = (result.len() / CONTACT) as u32;
    let size = (if on(Fault::ContactsNotRounded) { 0x7F } else { 0x8F } + CONTACT as u32 * count) & !0x7F;
    let room = 16 * u32::from(ls.half(entry.descriptor + 0x1E));
    if size > room || count > 0xFFFF {
        return Err(Error::OutputTooSmall);
    }
    let own = [0, 4, 8].map(|k| ls.word(head + OWN + k));
    ls.set_words(scratch, &[count << 16, own[0], own[1], own[2]]);
    ls.0.get_mut(scratch as usize + 16..).and_then(|to| to.get_mut(..result.len())).ok_or(Error::LocalStoreFull)?.copy_from_slice(&result);
    ring.send(ls, t, scratch, size)
}

struct Tests<'a, 'b> {
    ls: &'a LocalStore<'b>,
    /// Where each one is, and what it is.
    shapes: Vec<(u32, Shape)>,
    triangles: (u32, u32),
    far: u32,
}
impl Single for Tests<'_, '_> {
    /// All contacts as they go into the result.
    type Output = Result<Vec<u8>, Error>;

    fn run<M: Lane>(self) -> Self::Output {
        let (ls, far) = (self.ls, self.far);
        let (first, count) = self.triangles;
        let triangles: Vec<_> = (0..count)
            .map(|i| first + TRIANGLE * i)
            .filter(|&at| ls.word(at + SKIP) & 0x1_0000 == 0 || on(Fault::SkippedTriangleTested))
            .map(|at| (at, Triangle::new::<M>([0, 12, 24].map(|k| vector(ls, at + k)), ls.word(at + FLAGS))))
            .collect();
        let mut result = vec![];
        for (shape_at, shape) in &self.shapes {
            let shape_at = *shape_at;
            let word = |k: u32| ls.word(shape_at + SHAPE + k);
            let place = vector(ls, shape_at + SHAPE);
            let matrix = |k: u32| -> Matrix { std::array::from_fn(|i| word(k + 4 * i as u32)) };
            for (triangle_at, t) in &triangles {
                if ls.word(shape_at + SHAPE_MASK) & ls.word(triangle_at + MASK) == 0 && !on(Fault::MaskIgnored) {
                    continue;
                }
                let contacts = match shape {
                    Shape::Sphere => sphere::<M>(place, word(12), t, far).into_iter().collect(),
                    Shape::Capsule => capsule::<M>(place, vector(ls, shape_at + SHAPE + 12), word(24), t, far)?,
                    Shape::Box => cuboid::<M>(place, &matrix(12), t, far),
                    Shape::Hull(body) => hull::<M>(body, &matrix(0), t, far)?,
                };
                for Contact { distance, normal, point } in contacts {
                    let ids = u32::from(ls.half(shape_at + SHAPE_ID)) << 16 | u32::from(ls.half(triangle_at + TRIANGLE_ID));
                    let words = [distance].into_iter().chain(normal).chain(point).chain([ids, ls.word(shape_at + USER_WORD)]);
                    result.extend(words.flat_map(u32::to_be_bytes));
                }
            }
        }
        Ok(result)
    }
}

/// The ring of this SPU number: bytes that the PPU has not read yet are not overwritten.
struct Ring {
    line: u32,
}
/// What a ring's line says.
struct Line {
    start: u32,
    /// Where the new positions go.
    positions: u32,
    limit: u32,
    /// How far the PPU has read, when somebody looked last, and the address of that.
    read: u32,
    read_address: u32,
    data: u32,
}
impl Line {
    fn new(word: impl Fn(u32) -> u32) -> Self {
        let [start, positions, limit, read, read_address, data] = [0, 4, 8, 16, 20, 24].map(word);
        Self { start, positions, limit, read, read_address, data }
    }
    /// Whether every transfer for it is one that the original can do.
    fn is_sound(&self) -> bool {
        (self.positions | self.data | self.start) % 16 == 0 && self.read_address % 4 == 0 && self.start <= RING && self.data != 0
    }
}
impl Ring {
    /// Finds it, and looks whether it can be used, before anything has begun.
    fn find<T: Host>(ls: &LocalStore, head: u32, t: &T) -> Result<Self, Error> {
        let address = ls.word(head + LINES).wrapping_add(LINE.wrapping_mul(ls.word(SPU_NUMBER)));
        let mut line = [0; LINE as usize];
        t.peek(address, &mut line).ok_or(Error::BadDescriptor)?;
        let word = |at: u32| line[at as usize..].first_chunk().map_or(0, |bytes| u32::from_be_bytes(*bytes));
        let line = Line::new(word);
        if address % 16 != 0 || !line.is_sound() {
            return Err(Error::Halts);
        }
        t.peek(line.positions, &mut [0; 16]).ok_or(Error::BadDescriptor)?;
        t.peek(line.read_address, &mut [0; 4]).ok_or(Error::BadDescriptor)?;
        for at in [0, RING - 16] {
            t.peek(line.data.checked_add(at).ok_or(Error::BadDescriptor)?, &mut [0; 16]).ok_or(Error::BadDescriptor)?;
        }
        Ok(Self { line: address })
    }
    /// Sends `size` bytes from `local`, once there is room.
    fn send<T: Host>(&self, ls: &mut LocalStore, t: &mut T, local: u32, size: u32) -> Result<(), Error> {
        t.transfer(ls, Transfer { command: command::GET, local: RING_LINE, address: self.line, size: LINE, tag: RING_TAG })?;
        t.wait(1 << RING_TAG);
        let mut line = Line::new(|at| ls.word(RING_LINE + at));
        if !line.is_sound() {
            return Err(Error::BadLateInput);
        }
        let mut end = line.start + size;
        let mut reads = 0;
        loop {
            let is_behind = line.read > line.start && line.read <= end;
            if !is_behind && (end <= RING || line.read > size || on(Fault::FullAtWrapIgnored)) {
                break;
            }
            if reads > 0 {
                t.ring_is_full(reads);
            }
            reads += 1;
            let local = POLL + line.read_address % 16;
            t.transfer(ls, Transfer { command: command::GET, local, address: line.read_address, size: 4, tag: RING_TAG })?;
            t.wait(1 << RING_TAG);
            line.read = ls.word(local);
        }
        if end > RING && !on(Fault::ContactRingNeverWraps) {
            line.limit = line.start;
            (line.start, end) = (0, size);
        }
        for at in (0..size).step_by(CHUNK as usize) {
            let (local, address) = (local + at, line.data.wrapping_add(line.start + at));
            t.transfer(ls, Transfer { command: command::PUT, local, address, size: (size - at).min(CHUNK), tag: TAG })?;
        }
        t.wait(1 << TAG);
        // The PPU goes by these, so they come after all of that.
        ls.set_words(NEW_POSITIONS, &[end, line.positions, line.limit, 0]);
        t.publish(ls, Transfer { command: command::PUT, local: NEW_POSITIONS, address: line.positions, size: 16, tag: TAG })?;
        t.wait(1 << TAG);
        Ok(())
    }
}
