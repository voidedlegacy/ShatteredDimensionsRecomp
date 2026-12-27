//! Numbers one at a time, and vectors of three of them, for jobs that decide something
//! after almost every step. Four lanes would mostly compute what nobody asks for.
//!
//! As in [`crate::vector`], every function does the steps of the originals in their
//! order: each step cuts, so another order gives other bits.

use crate::local_store::LocalStore;
use crate::math::{IntegersOnly, Lane, SIGN, ThroughF64, gt, recip, rsqrt_estimate};
use crate::transfer::Backend;

pub(crate) const ONE: u32 = 0x3F80_0000;
pub(crate) const MINUS_ONE: u32 = ONE | SIGN;
pub(crate) const HALF: u32 = 0x3F00_0000;
/// Just above 1: what the correction of a root starts from.
const ABOVE_ONE: u32 = 0x3F80_0001;

/// x, y and z.
pub(crate) type V3 = [u32; 3];

/// Work that is written once for both ways to compute.
pub(crate) trait Single {
    type Output;
    fn run<M: Lane>(self) -> Self::Output;
}

/// Runs `work` the fastest way that is right on this thread.
///
/// `float_rz` says whether the thread truncates now, and does not change the result.
/// The way through `f64` needs a processor that rounds to nearest. [`Backend::Neon`]
/// sees to that where it can; without it a thread that truncates uses integers. The
/// thread has its own mode again afterwards.
pub(crate) fn singly<W: Single>(backend: Backend, float_rz: bool, work: W) -> W::Output {
    /// Kept in one piece, so that it runs in the mode set around it.
    #[inline(never)]
    fn through_f64<W: Single>(work: W) -> W::Output {
        work.run::<ThroughF64>()
    }
    #[cfg(all(target_arch = "aarch64", feature = "neon"))]
    if backend == Backend::Neon {
        let _mode = crate::simd_aarch64::job_mode(false);
        return through_f64(work);
    }
    let _ = backend;
    if float_rz { work.run::<IntegersOnly>() } else { through_f64(work) }
}

pub(crate) const fn neg(x: u32) -> u32 {
    x ^ SIGN
}
pub(crate) const fn abs(x: u32) -> u32 {
    x & !SIGN
}
/// n / d: the reciprocal estimate and one correction.
#[inline(always)]
pub(crate) fn div<M: Lane>(n: u32, d: u32) -> u32 {
    let r = recip(d);
    let q = M::fm(n, r);
    M::fma(M::fnms(q, d, n), r, q)
}
/// √x: the estimate of 1/√x and one correction.
#[inline(always)]
pub(crate) fn sqrt<M: Lane>(x: u32) -> u32 {
    let e = rsqrt_estimate(x);
    let h = M::fm(e, x);
    M::fma(M::fnms(e, h, ABOVE_ONE), M::fm(h, HALF), h)
}
/// The number, but not above 1.
pub(crate) fn at_most_one(x: u32) -> u32 {
    if gt(x, ONE) { ONE } else { x }
}
/// The number between −1 and 1.
pub(crate) fn clamp_signed(x: u32) -> u32 {
    let x = at_most_one(x);
    if gt(MINUS_ONE, x) { MINUS_ONE } else { x }
}

/// The number between 0 and 1.
pub(crate) fn clamp_part(x: u32) -> u32 {
    let x = at_most_one(x);
    if gt(0, x) { 0 } else { x }
}

/// The vector at `at`.
#[inline(always)]
pub(crate) fn vector(ls: &LocalStore, at: u32) -> V3 {
    [0, 4, 8].map(|k| ls.word(at + k))
}
/// Component by component.
#[inline(always)]
pub(crate) fn each(f: impl FnMut(usize) -> u32) -> V3 {
    [0, 1, 2].map(f)
}
#[inline(always)]
pub(crate) fn add<M: Lane>(a: V3, b: V3) -> V3 {
    each(|k| M::fa(a[k], b[k]))
}
#[inline(always)]
pub(crate) fn sub<M: Lane>(a: V3, b: V3) -> V3 {
    each(|k| M::fs(a[k], b[k]))
}
#[inline(always)]
pub(crate) fn scale<M: Lane>(a: V3, s: u32) -> V3 {
    a.map(|x| M::fm(x, s))
}
/// p + t·d.
#[inline(always)]
pub(crate) fn along<M: Lane>(p: V3, d: V3, t: u32) -> V3 {
    each(|k| M::fma(t, d[k], p[k]))
}
/// p − t·d.
#[inline(always)]
pub(crate) fn back<M: Lane>(p: V3, d: V3, t: u32) -> V3 {
    each(|k| M::fnms(t, d[k], p[k]))
}
/// From a to b.
#[inline(always)]
pub(crate) fn between<M: Lane>(a: V3, b: V3, t: u32) -> V3 {
    along::<M>(a, sub::<M>(b, a), t)
}
/// The vector the other way.
#[inline(always)]
pub(crate) fn opposite(a: V3) -> V3 {
    a.map(neg)
}
#[inline(always)]
pub(crate) fn cross<M: Lane>(a: V3, b: V3) -> V3 {
    [(1, 2), (2, 0), (0, 1)].map(|(i, j)| M::fms(a[i], b[j], M::fm(a[j], b[i])))
}
/// z·z' + (x·x' + y·y').
#[inline(always)]
pub(crate) fn dot<M: Lane>(a: V3, b: V3) -> u32 {
    M::fma(a[2], b[2], M::fma(a[0], b[0], M::fm(a[1], b[1])))
}
#[inline(always)]
pub(crate) fn length<M: Lane>(a: V3) -> u32 {
    sqrt::<M>(dot::<M>(a, a))
}
/// The direction, with length 1.
#[inline(always)]
pub(crate) fn unit<M: Lane>(a: V3) -> V3 {
    scale::<M>(a, div::<M>(ONE, length::<M>(a)))
}
