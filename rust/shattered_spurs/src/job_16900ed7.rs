//! Job 16900ED71ADEE8FB: one step for up to 170 particles of one emitter.
//!
//! Inputs: the particles, which it changes in place, the emitter, the pictures if
//! the emitter has some, and room for a box. The system, with the modules that push
//! the particles, is in the first cache buffer. After the lists the descriptor has
//! which emitter of the system it is, the number of particles, and where to put them
//! and the box.
//!
//! **It refuses a system with a collision module that is on** ([`Error::NotSupported`]).
//! Nothing outside has changed then, so the recompiled job can run.

use crate::fault::{Fault, on};
use crate::local_store::LocalStore;
use crate::math::Arith;
use crate::particles::{Cloud, PARTICLE};
use crate::transfer::{Backend, Entry, Error, Transfer, Transfers, command, inputs};
use crate::vector::{Work, with_arithmetic};

/// The largest transfer that the original accepts.
const MOST: u32 = 0x4000;
const EMITTER: u32 = 0xF0;
/// A system has this many emitters.
const SLOTS: u32 = 8;
const PICTURE: u32 = 36;
const BOX: u32 = 0x20;

struct Step<'a, 'b>(&'a Cloud, &'a mut LocalStore<'b>);
impl Work for Step<'_, '_> {
    type Output = ();
    fn run<A: Arith>(self, a: &mut A) {
        self.0.update(a, self.1);
    }
}

/// Runs the job that is set up in `ls`. `float_rz` is as in
/// [`crate::transfer::Options`].
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T, backend: Backend, float_rz: bool) -> Result<(), Error> {
    let Entry { context, descriptor, .. } = entry;
    let (inputs, input_count) = inputs::<4>(ls, entry)?;
    let [(particles, particle_size), (emitter, emitter_size), ..] = inputs;
    if input_count < 3 {
        return Err(Error::MissingInput);
    }
    let pictures = ls.word(emitter + 0xBC);
    let has_pictures = pictures != 0;
    let bounds_at = 2 + usize::from(has_pictures);
    if input_count <= bounds_at {
        return Err(Error::MissingInput);
    }
    // The original does not look at the counts of the lists: what follows them has a
    // fixed place, one for emitters with pictures and one for the others.
    if input_count != bounds_at + 1 || ls.word(descriptor + 0x24) != 8 {
        return Err(Error::BadMesh);
    }
    let (bounds, bounds_size) = inputs[bounds_at];
    let system = ls.word(context + 4);
    if system == 0 {
        return Err(Error::MissingInput);
    }
    let user = descriptor + 0x30 + 8 * (input_count as u32 + 1);
    let [slot, count, particles_ea, bounds_ea] = [4, 0xC, 0x14, 0x1C].map(|at| ls.word(user + at));
    let tag = ls.word(context + 0x24);
    let too_many = has_pictures && u64::from(pictures) * u64::from(PICTURE) > inputs[2].1.into();
    if emitter_size < EMITTER || bounds_size < BOX || slot >= SLOTS || too_many || system % 16 != 0 || bounds % 16 != 0 {
        return Err(Error::BadMesh);
    }
    let size = count.checked_mul(PARTICLE).filter(|&size| size <= MOST).ok_or(Error::Halts)?;
    if count == 0 || size > particle_size {
        return Err(Error::BadMesh);
    }
    if (particles_ea | bounds_ea) % 16 != 0 || tag > 31 {
        return Err(Error::Halts);
    }
    let pictures = if has_pictures { inputs[2].0 } else { 0 };
    let cloud = Cloud { particles, count, emitter, pictures, system, slot, bounds };
    // With a second cache buffer: what the particles can hit.
    if ls.word(system + 0x50) != 0 {
        return Err(Error::NotSupported);
    }
    if cloud.has_collision(ls) && !on(Fault::CollisionSkipped) {
        return Err(Error::NotSupported);
    }

    with_arithmetic(backend, float_rz, Step(&cloud, ls));
    let mut puts = [(particles, particles_ea, size), (bounds, bounds_ea, BOX)];
    if on(Fault::BoxSentFirst) {
        puts.reverse();
    }
    for (local, address, size) in puts {
        t.transfer(ls, Transfer { command: command::PUT, local, address, size, tag })?;
    }
    Ok(())
}
