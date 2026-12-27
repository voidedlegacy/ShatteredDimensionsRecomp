//! Job BE9F0B01B96E74CD: makes one pose of two.
//!
//! Inputs: a node of the animation tree, then for the second pose, if there is one, and
//! for the first: header, flags, transforms and floats; and then the header of the
//! result. The node says how to combine them.
//!
//! The PPU may take the pose as soon as it sees the node, so that is sent last. Before
//! the first transfer nothing outside has changed.
//!
//! Some of it looks like a mistake, but is what the game was made with: the range of
//! joints in the header is what was looked at, not what was found, and "combine" mixes
//! the floats of the first pose with those that the result had before.

use crate::fault::{Fault, on};
use crate::joint::{
    ADDRESSES, FIRST, FLAGS, HALF_PI, HEADER, LAST, NO_TURN, SMALL, TRANSFORM, Transform, UNSET, VALID, acos, cos, other_half,
    product, sin,
};
use crate::local_store::{LocalStore, a16};
use crate::math::{Lane, exact, gt};
use crate::single::{MINUS_ONE, ONE, Single, div, each, singly};
use crate::transfer::{Backend, Entry, Error, Transfer, Transfers, command, fits, inputs};

/// Where a header has its weight.
const WEIGHT: u32 = 0x18;
/// The flag of a pose that is a difference, or has a weight of its own.
const WEIGHTED: u16 = 1;
/// The node's bit that says it is done.
const DONE: u32 = 0x1000;
/// Blending by less than this, or by more than the other, is a copy: 0.001 and 0.999.
const ALMOST_NONE: u32 = 0x3A83_126E;
const ALMOST_ALL: u32 = 0x3F7F_BE76;
/// The largest transfer.
const LARGEST: u32 = 0x4000;

/// What to do. The lowest bit of the node's mode decides.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Copy,
    Overlay,
    Blend,
    Add,
    AddToSecond,
    WeightedBlend,
    Combine,
    Nothing,
}
impl Mode {
    fn of(bits: u32) -> Self {
        use Mode::*;
        [Copy, Overlay, Blend, Add, AddToSecond, WeightedBlend, Combine].get(bits.trailing_zeros() as usize).copied().unwrap_or(Nothing)
    }
}

/// A pose in the local store: where its parts are.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Pose {
    header: u32,
    flags: u32,
    transforms: u32,
    floats: u32,
}

/// Runs the job that is set up in `ls`. `float_rz` is as in [`crate::transfer::Options`].
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T, backend: Backend, float_rz: bool) -> Result<(), Error> {
    let Entry { context, descriptor, .. } = entry;
    let tag = ls.word(context + 0x24) & 31;
    let (inputs, count) = inputs::<10>(ls, entry)?;
    let node = inputs[0].0;
    if count == 0 || inputs[0].1 < HEADER {
        return Err(Error::MissingInput);
    }
    // The node decides, not the number of inputs.
    let has_second = ls.word(node + 0x14) != 0;
    let needed = if has_second { 10 } else { 6 };
    if count < needed {
        return Err(Error::MissingInput);
    }
    let mode = Mode::of(ls.word(node + 8) & 0x7F);
    if !has_second && !matches!(mode, Mode::Copy | Mode::Nothing) {
        return Err(Error::NotSupported); // the original takes its own program for a pose
    }
    let (header, header_size) = inputs[needed - 1];
    let [joints, floats] = [4, 8].map(|at| ls.word(header + at));
    if header_size < HEADER || joints > LARGEST || floats > LARGEST || inputs[..needed].iter().any(|(at, _)| at % 16 != 0) {
        return Err(Error::BadMesh);
    }
    let sizes = [joints, TRANSFORM * joints, 4 * floats];
    let pose = |i: usize| -> Result<Pose, Error> {
        let [(header, header_size), parts @ ..] = [0, 1, 2, 3].map(|k| inputs[i + k]);
        // The last joint is one that is there.
        let is_whole = header_size >= HEADER && parts.iter().zip(sizes).all(|((_, size), needed)| a16(*size) >= needed);
        if !is_whole || ls.word(header + LAST) >= joints { return Err(Error::BadMesh) }
        Ok(Pose { header, flags: parts[0].0, transforms: parts[1].0, floats: parts[2].0 })
    };
    let first = pose(needed - 5)?;
    let second = if has_second { pose(1)? } else { first };

    // The result goes behind each other into the output buffer.
    let base = ls.word(context + 0x1C);
    let [flags_size, transforms_size, floats_size] = sizes.map(a16);
    let total = flags_size + transforms_size + floats_size;
    if total > ls.word(descriptor + 0x18) {
        return Err(Error::OutputTooSmall);
    }
    fits(base, total)?;
    let out = Pose { header, flags: base, transforms: base + flags_size, floats: base + flags_size + transforms_size };
    let [to_flags, to_transforms, to_floats] = [0, 4, 8].map(|k| ls.word(header + ADDRESSES + k));
    let puts = [
        (command::PUT, out.flags, to_flags, flags_size),
        (command::PUT, out.transforms, to_transforms, transforms_size),
        (command::PUT, out.floats, to_floats, floats_size),
        (command::PUT, header, ls.word(node + 0x20), HEADER),
        (command::PUTF, node, ls.word(descriptor + 0x34 + 8 * needed as u32), HEADER),
    ];
    if puts.iter().any(|&(_, local, address, size)| (local | address) % 16 != 0 || size > LARGEST) {
        return Err(Error::Halts);
    }
    if puts.iter().any(|&(_, _, address, size)| address == 0 && size != 0) {
        return Err(Error::BadDescriptor);
    }

    let is_in_place = ls.word(node + 0x10) == ls.word(node + 0x20);
    let mut work = Combine { ls: &mut *ls, first, second, out, joints, floats, mode, weight: 0 };
    work.weight = work.ls.word(node + 0x0C);
    work.prepare(is_in_place, sizes)?;
    singly(backend, float_rz, work);
    let bits = ls.word(node + 8);
    ls.set_word(node + 8, bits | DONE);

    // From here on others see it.
    for (command, local, address, size) in puts {
        t.transfer(ls, Transfer { command, local, address, size, tag })?;
    }
    Ok(())
}

struct Combine<'a, 'b> {
    ls: &'a mut LocalStore<'b>,
    first: Pose,
    second: Pose,
    out: Pose,
    joints: u32,
    floats: u32,
    mode: Mode,
    weight: u32,
}
impl Single for Combine<'_, '_> {
    type Output = ();
    fn run<M: Lane>(mut self) {
        let (a, b) = (self.first, self.second);
        match self.mode {
            Mode::Copy => self.copy(a),
            Mode::Overlay => self.overlay(a, b),
            Mode::Blend => self.blend::<M>(a, b),
            Mode::Add => self.add::<M>(a, b),
            Mode::AddToSecond => self.add::<M>(b, a),
            Mode::WeightedBlend => self.weighted_blend::<M>(a, b),
            Mode::Combine => self.combine::<M>(a, b),
            Mode::Nothing => {}
        }
    }
}

impl Combine<'_, '_> {
    /// Puts into the output buffer what is there before: the first pose if the result
    /// takes its place, else nothing.
    fn prepare(&mut self, is_in_place: bool, sizes: [u32; 3]) -> Result<(), Error> {
        let (from, to) = (self.first, self.out);
        if is_in_place {
            let parts = [(from.flags, to.flags), (from.transforms, to.transforms), (from.floats, to.floats)];
            for ((from, to), size) in parts.into_iter().zip(sizes) {
                self.ls.copy(from, to, size).ok_or(Error::LocalStoreFull)?;
            }
            self.first = self.out;
            return Ok(());
        }
        (0..self.joints).for_each(|i| self.set_flag(i, 0));
        (0..self.floats).for_each(|k| self.ls.set_word(to.floats + 4 * k, UNSET));
        Ok(())
    }

    // Headers.
    fn pose_flags(&self, pose: Pose) -> u16 {
        self.ls.half(pose.header + FLAGS)
    }
    fn is_valid(&self, pose: Pose) -> bool {
        self.pose_flags(pose) & VALID != 0
    }
    fn weight_of(&self, pose: Pose) -> u32 {
        self.ls.word(pose.header + WEIGHT)
    }
    /// Clears flags of the result, and then sets some.
    fn mark(&mut self, clear: u16, set: u16) {
        let flags = self.pose_flags(self.out) & !clear | set;
        self.ls.set_half(self.out.header + FLAGS, flags);
    }
    /// The joints that at least one of two poses may have, if any.
    fn range(&self, a: Pose, b: Pose) -> Option<(u32, u32)> {
        let [first, other_first] = [a, b].map(|pose| self.ls.word(pose.header + FIRST));
        let [last, other_last] = [a, b].map(|pose| self.ls.word(pose.header + LAST));
        let (first, last) = (first.min(other_first), last.max(other_last));
        (first <= last).then_some((first, last))
    }
    /// The result has these joints, and those it had before.
    fn merge(&mut self, (mut first, mut last): (u32, u32)) {
        let header = self.out.header;
        if self.is_valid(self.out) && !on(Fault::OldRangeForgotten) {
            first = first.min(self.ls.word(header + FIRST));
            last = last.max(self.ls.word(header + LAST));
        }
        self.ls.set_words(header + FIRST, &[first, last]);
    }
    /// The result has no joint.
    fn clear(&mut self) {
        let header = self.out.header;
        self.ls.set_words(header + FIRST, &[self.joints, 0]);
        (0..self.joints).for_each(|i| self.set_flag(i, 0));
        self.mark(VALID, 0);
    }

    // Joints.
    fn set_flag(&mut self, i: u32, flag: u8) {
        self.ls.0[(self.out.flags + i) as usize] = flag;
    }
    fn joint(&self, pose: Pose, i: u32) -> Option<Transform> {
        (self.ls.byte(pose.flags + i) & 1 != 0).then(|| Transform::load(self.ls, pose.transforms + TRANSFORM * i))
    }
    fn set_joint(&mut self, i: u32, transform: &Transform) {
        transform.store(self.ls, self.out.transforms + TRANSFORM * i);
        let flag = self.ls.byte(self.out.flags + i);
        self.set_flag(i, flag | 1);
    }
    /// Makes every joint in the range of two poses. Returns the range if there was one.
    /// What `make` leaves out stays as it is, or goes with `clear_absent`.
    fn each_joint(
        &mut self, a: Pose, b: Pose, clear_absent: bool, make: impl Fn(Option<Transform>, Option<Transform>) -> Option<Transform>,
    ) -> Option<(u32, u32)> {
        let (first, last) = self.range(a, b)?;
        let mut any = false;
        for i in first..=last {
            match make(self.joint(a, i), self.joint(b, i)) {
                Some(transform) => {
                    self.set_joint(i, &transform);
                    any = true;
                }
                None if clear_absent => self.set_flag(i, 0),
                None => {}
            }
        }
        let range = if on(Fault::RangeNotScanned) { (0, 0) } else { (first, last) };
        any.then_some(range)
    }

    // Floats.
    fn float(&self, pose: Pose, k: u32) -> u32 {
        self.ls.word(pose.floats + 4 * k)
    }
    /// Makes every float. `None` leaves one as it is.
    fn each_float(&mut self, make: impl Fn(&Self, u32) -> Option<u32>) {
        for k in 0..self.floats {
            if let Some(value) = make(self, k) {
                self.ls.set_word(self.out.floats + 4 * k, value);
            }
        }
        if self.floats > 0 {
            self.mark(0, VALID);
        }
    }
    fn copy_floats(&mut self, from: Pose) {
        if from != self.out {
            self.each_float(|all, k| Some(all.float(from, k)).filter(|&v| is_set(v) || on(Fault::UnsetFloatCopied)));
        }
    }
    fn blend_floats<M: Lane>(&mut self, a: Pose, b: Pose) {
        let w = self.weight;
        self.mix_floats::<M>(a, b, M::fs(ONE, w), w, |only, _| only);
    }
    /// Both times their factors. `alone` makes one that the other pose does not have.
    fn mix_floats<M: Lane>(&mut self, a: Pose, b: Pose, of_a: u32, of_b: u32, alone: impl Fn(u32, u32) -> u32) {
        self.each_float(|all, k| {
            let (x, y) = (all.float(a, k), all.float(b, k));
            Some(match (is_set(x), is_set(y)) {
                (true, true) => M::fma(of_a, x, M::fm(of_b, y)),
                (true, false) => alone(x, of_a),
                (false, true) => alone(y, of_b),
                (false, false) => UNSET,
            })
        });
    }

    // Modes.
    fn copy(&mut self, from: Pose) {
        let out = self.out;
        if out == from || !self.is_valid(from) {
            return;
        }
        if (self.pose_flags(out) ^ self.pose_flags(from)) & WEIGHTED != 0 {
            self.clear();
            self.ls.set_word(out.header + WEIGHT, self.weight_of(from));
        }
        match self.each_joint(from, from, false, |joint, _| joint) {
            Some(range) => {
                self.merge(range);
                self.mark(WEIGHTED, self.pose_flags(from));
            }
            None => self.clear(),
        }
        self.copy_floats(from);
    }
    fn overlay(&mut self, a: Pose, b: Pose) {
        if a == self.out {
            return self.copy(b);
        }
        if !self.is_valid(a) && !self.is_valid(b) {
            return;
        }
        let both_weighted = self.pose_flags(a) & self.pose_flags(b) & WEIGHTED;
        match self.each_joint(a, b, false, |a, b| b.or(a)) {
            Some(range) => {
                self.merge(range);
                self.mark(WEIGHTED ^ both_weighted, VALID | both_weighted);
            }
            None => self.clear(),
        }
        // The other way round than the joints.
        let from = if self.is_valid(b) != on(Fault::OverlayFloatsSwapped) { a } else { b };
        self.copy_floats(from);
    }
    /// With almost no weight on one of the two, this copies the other.
    fn is_almost_a_copy(&mut self, a: Pose, b: Pose) -> bool {
        let only = if gt(ALMOST_NONE, self.weight) {
            a
        } else if gt(self.weight, ALMOST_ALL) {
            b
        } else {
            return false;
        };
        self.copy(only);
        true
    }
    fn blend<M: Lane>(&mut self, a: Pose, b: Pose) {
        if !self.is_valid(a) && !self.is_valid(b) || self.is_almost_a_copy(a, b) {
            return;
        }
        let w = self.weight;
        match self.each_joint(a, b, false, |a, b| between::<M>(a, b, w)) {
            Some(range) => {
                self.merge(range);
                self.mark(WEIGHTED, VALID);
            }
            None => self.clear(),
        }
        self.blend_floats::<M>(a, b);
    }
    /// `base`, and on top of it `added` with its weight.
    fn add<M: Lane>(&mut self, base: Pose, added: Pose) {
        let weight = self.weight_of(added);
        if !self.is_valid(added) || gt(SMALL, weight) {
            return self.copy(base);
        }
        let range = self.each_joint(base, added, false, |base, added| match (base, added) {
            (Some(base), Some(added)) => Some(sum::<M>(&base, &weighted::<M>(&added, weight))),
            (base, _) => base,
        });
        match range {
            Some(range) => {
                self.merge(range);
                self.mark(0, VALID);
            }
            None => self.copy(base),
        }
        self.each_float(|all, k| {
            let (x, y) = (all.float(base, k), all.float(added, k));
            is_set(x).then(|| if is_set(y) { M::fma(y, weight, x) } else { x })
        });
        self.mark(WEIGHTED, 0);
    }
    /// Unlike [`Self::blend`], this does not look whether any pose is valid.
    fn weighted_blend<M: Lane>(&mut self, a: Pose, b: Pose) {
        if on(Fault::NoPoseNoBlend) && !self.is_valid(a) && !self.is_valid(b) || self.is_almost_a_copy(a, b) {
            return;
        }
        let w = self.weight;
        self.weigh_both::<M>(a, b, |a, b| between::<M>(a, b, w));
        self.blend_floats::<M>(a, b);
    }
    fn combine<M: Lane>(&mut self, a: Pose, b: Pose) {
        self.weigh_both::<M>(a, b, |a, b| match (a, b) {
            (Some(a), Some(b)) => Some(sum::<M>(&a, &b)),
            (a, b) => a.or(b),
        });
        let (out, w) = (self.out, self.weight);
        let of_out = M::fm(M::fs(ONE, w), self.weight_of(out));
        let of_a = M::fm(w, self.weight_of(a));
        // Not those of `b`: the original never reads them.
        let with = if on(Fault::CombineUsesSecond) { b } else { out };
        self.mix_floats::<M>(with, a, of_out, of_a, |only, factor| M::fm(factor, only));
    }
    /// Gives every joint the weight of its pose, and makes the result of both.
    fn weigh_both<M: Lane>(&mut self, a: Pose, b: Pose, make: impl Fn(Option<Transform>, Option<Transform>) -> Option<Transform>) {
        let (of_a, of_b) = (self.weight_of(a), self.weight_of(b));
        let range = self.each_joint(a, b, !on(Fault::AbsentJointStays), |a, b| {
            make(a.map(|a| weighted::<M>(&a, of_a)), b.map(|b| weighted::<M>(&b, of_b)))
        });
        match range {
            Some(range) => {
                self.merge(range);
                let weight = if on(Fault::WeightKept) { self.weight } else { ONE };
                self.ls.set_word(self.out.header + WEIGHT, weight);
                self.mark(0, VALID | WEIGHTED);
            }
            None => self.clear(),
        }
    }
}

fn is_set(value: u32) -> bool {
    !exact::eq(value, UNSET)
}
/// Between two joints, or the only one that is there.
fn between<M: Lane>(a: Option<Transform>, b: Option<Transform>, w: u32) -> Option<Transform> {
    match (a, b) {
        (Some(a), Some(b)) => Some(Transform::between::<M>(&a, &b, w)),
        (a, b) => a.or(b),
    }
}
/// One transform after the other.
fn sum<M: Lane>(a: &Transform, b: &Transform) -> Transform {
    let (x, y) = if on(Fault::ProductTurnedRound) { (b, a) } else { (a, b) };
    Transform {
        position: each(|k| M::fa(a.position[k], b.position[k])),
        rotation: product::<M>(x.rotation, y.rotation),
        scale: each(|k| M::fm(a.scale[k], b.scale[k])),
    }
}
/// `w` of a transform: of the way, of the angle, and of what the scale is more than 1.
fn weighted<M: Lane>(t: &Transform, w: u32) -> Transform {
    let angle = acos::<M>(t.rotation[3]);
    let (sign, short) = if gt(angle, HALF_PI) && !on(Fault::LongWayRound) { (MINUS_ONE, other_half::<M>(angle)) } else { (ONE, angle) };
    let mut rotation = NO_TURN;
    if gt(angle & 0x7FFF_FFFF, ALMOST_NONE) {
        let part = M::fm(short, w);
        let factor = M::fm(sign, div::<M>(sin::<M>(part), sin::<M>(angle)));
        for (to, from) in rotation.iter_mut().zip(&t.rotation[..3]) {
            *to = M::fm(*from, factor);
        }
        rotation[3] = cos::<M>(part);
    }
    Transform {
        position: t.position.map(|x| M::fm(w, x)),
        rotation,
        scale: t.scale.map(|x| M::fma(M::fs(x, ONE), w, ONE)),
    }
}
