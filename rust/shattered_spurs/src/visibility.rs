//! Boxes and spheres against planes, and how far away they are.
//!
//! A plane (x, y, z, d) has its positive side outside. A body is outside of a set
//! of planes if it lies completely on the positive side of one, and inside if no
//! part of it is on the positive side of any.

use crate::fault::{Fault, on};
use crate::local_store::LocalStore;
use crate::math::{Arith, IntegersOnly, Lane, SIGN, gt, rsqrt_estimate};
use std::marker::PhantomData;

/// 0.5, and the number just above 1 that the root's Newton step uses.
const HALF: u32 = 0x3F00_0000;
const ABOVE_ONE: u32 = 0x3F80_0001;

/// A box or a sphere.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    /// Its center.
    pub center: [u32; 3],
    /// Half the size of a box along each axis. Of a sphere, the first is the radius.
    pub extent: [u32; 3],
}

/// Planes in the local store, 16 bytes each.
#[derive(Clone, Copy, Debug)]
#[allow(missing_docs)]
pub struct Planes {
    pub at: u32,
    pub count: u32,
}

/// The tests for one body. `SPHERE` says which kind it is.
pub trait Tests {
    /// A body, prepared.
    type Body;
    /// A set of planes, prepared: many bodies are tested against the same ones.
    type Set;
    /// Prepares planes.
    fn set(&mut self, ls: &LocalStore, planes: Planes) -> Self::Set;
    /// Prepares a body.
    fn body(&mut self, body: Body) -> Self::Body;
    /// Whether the body is outside of these planes.
    fn outside<const SPHERE: bool>(&mut self, ls: &LocalStore, set: &Self::Set, body: &Self::Body) -> bool;
    /// Whether the body is inside of these planes.
    fn inside<const SPHERE: bool>(&mut self, ls: &LocalStore, set: &Self::Set, body: &Self::Body) -> bool;
    /// The distance from a point to the nearest part of the body, times `scale`.
    fn distance<const SPHERE: bool>(&mut self, body: &Self::Body, eye: [u32; 3], scale: u32) -> u32;
}

/// One plane after the other, up to the first that decides.
pub struct OneByOne<M>(PhantomData<M>);
impl<M> OneByOne<M> {
    /// There is no state.
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}
impl<M> Default for OneByOne<M> {
    fn default() -> Self {
        Self::new()
    }
}

/// How many of the planes to look at.
fn used(planes: Planes) -> u32 {
    if on(Fault::LastPlaneSkipped) { planes.count.saturating_sub(1) } else { planes.count }
}

impl<M: Lane> OneByOne<M> {
    /// How far the center is on the positive side of a plane.
    #[inline(always)]
    fn side(plane: [u32; 4], [x, y, z]: [u32; 3]) -> u32 {
        M::fa(M::fma(z, plane[2], M::fma(x, plane[0], M::fm(y, plane[1]))), plane[3])
    }
    /// How far the body reaches from its center towards a plane.
    #[inline(always)]
    fn reach<const SPHERE: bool>(plane: [u32; 4], extent: [u32; 3]) -> u32 {
        if SPHERE {
            return extent[0];
        }
        let sign = if on(Fault::ReachWithSign) { SIGN } else { 0 };
        let along = |i: usize| M::fm(extent[i], plane[i]) & (!SIGN | sign);
        M::fa(M::fa(along(0), along(1)), along(2))
    }
    #[inline(always)]
    fn plane(ls: &LocalStore, at: u32) -> [u32; 4] {
        let quad = ls.unaligned_quad(at);
        [0, 4, 8, 12].map(|k| u32::from_be_bytes([quad[k], quad[k + 1], quad[k + 2], quad[k + 3]]))
    }
}

impl<M: Lane> Tests for OneByOne<M> {
    type Body = Body;
    type Set = Planes;
    #[inline(always)]
    fn set(&mut self, _: &LocalStore, planes: Planes) -> Planes {
        planes
    }
    #[inline(always)]
    fn body(&mut self, body: Body) -> Body {
        body
    }
    #[inline(always)]
    fn outside<const SPHERE: bool>(&mut self, ls: &LocalStore, planes: &Planes, body: &Body) -> bool {
        (0..used(*planes)).any(|i| {
            let plane = Self::plane(ls, planes.at + 16 * i);
            let (side, reach) = (Self::side(plane, body.center), Self::reach::<SPHERE>(plane, body.extent));
            if on(Fault::TouchingIsOutside) { !gt(reach, side) } else { gt(side, reach) }
        })
    }
    #[inline(always)]
    fn inside<const SPHERE: bool>(&mut self, ls: &LocalStore, planes: &Planes, body: &Body) -> bool {
        !(0..used(*planes)).any(|i| {
            let plane = Self::plane(ls, planes.at + 16 * i);
            let (side, reach) = (Self::side(plane, body.center), Self::reach::<SPHERE>(plane, body.extent));
            if on(Fault::PartlyInsideCounts) { gt(side, reach) } else { gt(M::fa(side, reach), 0) }
        })
    }
    #[inline(always)]
    fn distance<const SPHERE: bool>(&mut self, body: &Body, eye: [u32; 3], scale: u32) -> u32 {
        let Body { center, extent } = body;
        let [x, y, z] = [0, 1, 2].map(|i| {
            let along = M::fs(eye[i], center[i]);
            if SPHERE {
                return along;
            }
            let beyond = M::fs(along & !SIGN, extent[i] & !SIGN);
            if gt(beyond, 0) || on(Fault::DistanceInsideCounts) { beyond } else { 0 }
        });
        let squared = if SPHERE {
            M::fma(z, z, M::fma(x, x, M::fm(y, y)))
        } else {
            M::fa(M::fa(M::fm(y, y), M::fm(x, x)), M::fm(z, z))
        };
        let e = rsqrt_estimate(squared);
        let estimate = M::fm(e, squared);
        let error = M::fma(e ^ SIGN, estimate, ABOVE_ONE);
        let root = M::fma(error, M::fm(estimate, HALF), estimate);
        let root = if on(Fault::DistanceWithoutStep) { estimate } else { root };
        let nearest = if SPHERE && !on(Fault::DistanceToCenter) {
            let surface = M::fs(root, extent[0]);
            if gt(surface, 0) { surface } else { 0 }
        } else {
            root
        };
        M::fm(nearest, scale)
    }
}

/// Four planes at once. What the arithmetic cannot do exactly goes to
/// [`OneByOne`] with integers.
pub struct FourAtOnce<'a, A: Arith>(pub &'a mut A);

/// A [`Body`] in registers: each number in all lanes, and the vectors for the
/// distance.
pub struct Spread<A: Arith> {
    body: Body,
    /// All its numbers are small enough that no sum overflows.
    small: bool,
    center: [A::F; 3],
    extent: [A::F; 3],
}

/// Fours of planes in a set. An occluder has two at most.
const FOURS: usize = 3;

/// [`Planes`] in registers: their x in one, then y, z and d, four planes in each.
pub struct Ready<A: Arith> {
    planes: Planes,
    /// All numbers are small enough, and there are not too many planes.
    small: bool,
    fours: [[A::F; 4]; FOURS],
    used: usize,
}

impl<A: Arith> FourAtOnce<'_, A> {
    /// The numbers in all lanes, and whether they are small.
    #[inline(always)]
    fn spread(&mut self, [x, y, z]: [u32; 3]) -> [A::F; 3] {
        [x, y, z].map(|v| {
            let v = self.0.splat(v);
            self.0.float(v)
        })
    }
    /// Three numbers in the lanes of one vector.
    #[inline(always)]
    fn vector(&mut self, [x, y, z]: [u32; 3]) -> A::F {
        let mut quad = [0; 16];
        for (bytes, word) in quad.chunks_exact_mut(4).zip([x, y, z, 0]) {
            bytes.copy_from_slice(&word.to_be_bytes());
        }
        let v = self.0.load(quad);
        let v = self.0.float(v);
        self.0.small(v);
        v
    }
    /// `None` if it was not exact.
    #[inline(always)]
    fn some_plane<const SPHERE: bool, const INSIDE: bool>(
        &mut self, set: &Ready<A>, body: &Spread<A>,
    ) -> Option<bool> {
        if !body.small || !set.small {
            return None;
        }
        let a = &mut *self.0;
        let ([cx, cy, cz], [ex, ey, ez]) = (body.center, body.extent);
        for &[x, y, z, d] in &set.fours[..set.used] {
            let sum = a.fm_small(cy, y);
            let sum = a.fma_small(cx, x, sum);
            let sum = a.fma_small(cz, z, sum);
            let side = a.fa_small(sum, d);
            let reach = if SPHERE {
                ex
            } else {
                let along = [(ex, x), (ey, y), (ez, z)].map(|(e, n)| {
                    let v = a.fm_small(e, n);
                    if on(Fault::ReachWithSign) { v } else { a.abs(v) }
                });
                let reach = a.fa_small(along[0], along[1]);
                a.fa_small(reach, along[2])
            };
            let found = if INSIDE && !on(Fault::PartlyInsideCounts) {
                let zero = a.float_zero();
                let farthest = a.fa_small(side, reach);
                a.gt(farthest, zero)
            } else if !INSIDE && on(Fault::TouchingIsOutside) {
                let nearer = a.gt(reach, side);
                a.is_zero(nearer)
            } else {
                a.gt(side, reach)
            };
            if !a.exact() {
                return None;
            }
            if a.any(found) {
                return Some(true);
            }
        }
        Some(false)
    }
    /// The same as [`OneByOne::distance`], a lane for each axis, then lane 0.
    #[inline(always)]
    fn near<const SPHERE: bool>(&mut self, body: &Body, eye: [u32; 3], scale: u32) -> Option<u32> {
        let (center, eye) = (self.vector(body.center), self.vector(eye));
        let last = self.vector([scale, body.extent[0], 0]);
        let extent = if SPHERE { center } else { self.vector(body.extent) };
        let a = &mut *self.0;
        let minus = a.neg(center);
        let along = a.fa_small(eye, minus);
        let squared = if SPHERE {
            let [x, y, z] = [along, a.lane::<1>(along), a.lane::<2>(along)];
            let sum = a.fm_small(y, y);
            let sum = a.fma_small(x, x, sum);
            a.fma_small(z, z, sum)
        } else {
            let (along, extent) = (a.abs(along), a.abs(extent));
            let minus = a.neg(extent);
            let beyond = a.fa_small(along, minus);
            let zero = a.float_zero();
            let some = a.gt(beyond, zero);
            let square = a.fm_small(beyond, beyond);
            let square = a.bits(square);
            let square = if on(Fault::DistanceInsideCounts) { square } else { a.and(square, some) };
            let x = a.float(square);
            let [y, z] = [a.lane::<1>(x), a.lane::<2>(x)];
            let sum = a.fa_small(y, x);
            a.fa_small(sum, z)
        };
        // All below 2^64 so far, and a root is at most 2^32.
        let e = a.rsqrt_estimate(squared);
        let estimate = a.fm_small(e, squared);
        let [half, above_one] = [HALF, ABOVE_ONE].map(|v| {
            let v = a.splat(v);
            a.float(v)
        });
        let minus = a.neg(e);
        let error = a.fma_small(minus, estimate, above_one);
        let halved = a.fm_small(estimate, half);
        let root = a.fma_small(error, halved, estimate);
        let root = if on(Fault::DistanceWithoutStep) { estimate } else { root };
        // The root of zero is zero, whatever its estimate was.
        let zero = a.float_zero();
        let some = a.gt(squared, zero);
        let root = a.bits(root);
        let root = if on(Fault::NeonRootOfZero) { root } else { a.and(root, some) };
        let mut nearest = a.float(root);
        if SPHERE && !on(Fault::DistanceToCenter) {
            let radius = a.lane::<1>(last);
            let minus = a.neg(radius);
            let surface = a.fa_small(nearest, minus);
            let some = a.gt(surface, zero);
            let surface = a.bits(surface);
            let surface = a.and(surface, some);
            nearest = a.float(surface);
        }
        let scaled = a.fm_small(nearest, last);
        let scaled = a.bits(scaled);
        let [b0, b1, b2, b3, ..] = a.store(scaled);
        a.exact().then_some(u32::from_be_bytes([b0, b1, b2, b3]))
    }
}

impl<A: Arith> Tests for FourAtOnce<'_, A> {
    type Body = Spread<A>;
    type Set = Ready<A>;
    #[inline(always)]
    fn set(&mut self, ls: &LocalStore, planes: Planes) -> Ready<A> {
        let a = &mut *self.0;
        let count = used(planes);
        let used = count.div_ceil(4) as usize;
        let mut fours = [[a.float_zero(); 4]; FOURS];
        for (four, first) in fours.iter_mut().take(used).zip((0..).step_by(4)) {
            // The last one fills up the lanes behind it.
            let rows = [0, 1, 2, 3].map(|k| a.load(ls.unaligned_quad(planes.at + 16 * (first + k).min(count - 1))));
            *four = a.transpose(rows).map(|v| a.float(v));
            for v in *four {
                a.small(v);
            }
        }
        Ready { planes, small: a.exact() && used <= FOURS, fours, used: used.min(FOURS) }
    }
    #[inline(always)]
    fn body(&mut self, body: Body) -> Spread<A> {
        let (center, extent) = (self.spread(body.center), self.spread(body.extent));
        self.0.small3(center);
        self.0.small3(extent);
        let small = self.0.exact();
        Spread { body, small, center, extent }
    }
    #[inline(always)]
    fn outside<const SPHERE: bool>(&mut self, ls: &LocalStore, set: &Ready<A>, body: &Spread<A>) -> bool {
        let found = self.some_plane::<SPHERE, false>(set, body);
        found.unwrap_or_else(|| exactly(|| OneByOne::<IntegersOnly>::new().outside::<SPHERE>(ls, &set.planes, &body.body)))
    }
    #[inline(always)]
    fn inside<const SPHERE: bool>(&mut self, ls: &LocalStore, set: &Ready<A>, body: &Spread<A>) -> bool {
        let found = self.some_plane::<SPHERE, true>(set, body);
        found.map_or_else(|| exactly(|| OneByOne::<IntegersOnly>::new().inside::<SPHERE>(ls, &set.planes, &body.body)), |found| !found)
    }
    #[inline(always)]
    fn distance<const SPHERE: bool>(&mut self, body: &Spread<A>, eye: [u32; 3], scale: u32) -> u32 {
        let near = self.near::<SPHERE>(&body.body, eye, scale);
        near.unwrap_or_else(|| exactly(|| OneByOne::<IntegersOnly>::new().distance::<SPHERE>(&body.body, eye, scale)))
    }
}

/// Rarely needed, so out of the way.
#[cold]
#[inline(never)]
fn exactly<R>(f: impl FnOnce() -> R) -> R {
    f()
}
