//! Vectors of three numbers, one in each of the first three lanes, and the few
//! operations on them that several jobs share. Every function does the steps of the
//! originals in their order: each step cuts, so another order gives other bits.

use crate::local_store::LocalStore;
use crate::math::{Arith, Exact, Scalar};
use crate::transfer::Backend;

/// 1.0 and 0.5.
pub(crate) const ONE: u32 = 0x3F80_0000;
pub(crate) const HALF: u32 = 0x3F00_0000;
/// Just above 1: what the correction of a root starts from.
const ABOVE_ONE: u32 = 0x3F80_0001;
/// Squared lengths up to this are no direction.
pub(crate) const TOO_SHORT: u32 = 0x3727_C5AC;

/// Work that is written once for every arithmetic.
pub(crate) trait Work {
    type Output;
    fn run<A: Arith>(self, a: &mut A) -> Self::Output;
}

/// Runs `work` with the arithmetic that `backend` asks for and this processor has.
///
/// `float_rz` says whether the thread truncates now, and does not change the result.
/// The thread has its own mode again afterwards.
pub(crate) fn with_arithmetic<W: Work>(backend: Backend, float_rz: bool, work: W) -> W::Output {
    /// Kept in one piece, so that it runs in the mode set around it.
    #[inline(never)]
    fn scalar<W: Work>(work: W) -> W::Output {
        work.run(&mut Scalar::new())
    }
    #[cfg(all(target_arch = "aarch64", feature = "neon"))]
    {
        use crate::simd_aarch64::{job_mode, scope};
        let _mode = job_mode(float_rz && backend == Backend::Neon);
        if backend == Backend::Neon { scope(|a| work.run(a)) } else { scalar(work) }
    }
    // Nothing here can change the mode, so in a thread that truncates only integers do.
    #[cfg(not(all(target_arch = "aarch64", feature = "neon")))]
    {
        let _ = backend;
        if float_rz { work.run(&mut Exact::new()) } else { scalar(work) }
    }
}

/// Runs `$kernel(arithmetic, arguments)`, and again with integers if it was not exact.
macro_rules! exactly {
    ($a:expr, $kernel:ident, $($argument:expr),* $(,)?) => {{
        let result = $kernel($a, $($argument),*);
        if $a.exact() { result } else { $kernel(&mut $crate::math::Exact::new(), $($argument),*) }
    }};
}
pub(crate) use exactly;

/// One number in every lane.
#[inline(always)]
pub(crate) fn number<A: Arith>(a: &mut A, v: u32) -> A::F {
    let v = a.splat(v);
    a.float(v)
}
/// Four words as numbers.
#[inline(always)]
pub(crate) fn numbers<A: Arith>(a: &mut A, v: [u32; 4]) -> A::F {
    let v = a.words(v);
    a.float(v)
}
/// The words of a result.
#[inline(always)]
pub(crate) fn bits<A: Arith>(a: &mut A, v: A::F) -> [u32; 4] {
    let v = a.bits(v);
    a.to_words(v)
}
/// The first lane of a result.
#[inline(always)]
pub(crate) fn first<A: Arith>(a: &mut A, v: A::F) -> u32 {
    bits(a, v)[0]
}

/// The vector at `at`. The fourth lane is 0.
#[inline(always)]
pub(crate) fn load<A: Arith>(a: &mut A, ls: &LocalStore, at: u32) -> A::F {
    let (quad, mask) = (a.load(ls.unaligned_quad(at)), a.words([!0, !0, !0, 0]));
    let v = a.and(quad, mask);
    a.float(v)
}
/// Stores the vector at `at`, and nothing behind it.
#[inline(always)]
pub(crate) fn store<A: Arith>(a: &mut A, ls: &mut LocalStore, at: u32, v: A::F) {
    let v = bits(a, v);
    ls.set_words(at, &v[..3]);
}

/// z·z' + (x·x' + y·y'), in every lane.
#[inline(always)]
pub(crate) fn dot<A: Arith>(a: &mut A, v: A::F, w: A::F) -> A::F {
    let [x, y, z] = [a.lane::<0>(v), a.lane::<1>(v), a.lane::<2>(v)];
    let [i, j, k] = [a.lane::<0>(w), a.lane::<1>(w), a.lane::<2>(w)];
    let sum = a.fm(y, j);
    let sum = a.fma(x, i, sum);
    a.fma(z, k, sum)
}
/// The cross product. The first product of each lane is not cut before the difference.
#[inline(always)]
pub(crate) fn cross<A: Arith>(a: &mut A, v: A::F, w: A::F) -> A::F {
    let (v1, w1) = (a.yzx(v), a.yzx(w));
    let second = a.fm(v1, w);
    let turned = a.fms(v, w1, second);
    a.yzx(turned)
}
/// n / d: the reciprocal estimate and one correction.
#[inline(always)]
pub(crate) fn div<A: Arith>(a: &mut A, n: A::F, d: A::F) -> A::F {
    let r = a.recip(d);
    let q = a.fm(n, r);
    let minus = a.neg(q);
    let rest = a.fma(minus, d, n);
    a.fma(rest, r, q)
}
/// 1 / d.
#[inline(always)]
pub(crate) fn inverse<A: Arith>(a: &mut A, d: A::F) -> A::F {
    let one = number(a, ONE);
    div(a, one, d)
}
/// √x: the estimate of 1/√x and one correction.
#[inline(always)]
pub(crate) fn sqrt<A: Arith>(a: &mut A, x: A::F) -> A::F {
    let e = a.rsqrt_estimate(x);
    let h = a.fm(e, x);
    let (minus, above_one, half) = (a.neg(e), number(a, ABOVE_ONE), number(a, HALF));
    let error = a.fma(minus, h, above_one);
    let halved = a.fm(h, half);
    a.fma(error, halved, h)
}
/// The vector with length 1.
#[inline(always)]
pub(crate) fn unit<A: Arith>(a: &mut A, v: A::F) -> A::F {
    let square = dot(a, v, v);
    let length = sqrt(a, square);
    let k = inverse(a, length);
    a.fm(v, k)
}
/// The vector times the first three rows of a matrix, without the fourth.
#[inline(always)]
pub(crate) fn rotate<A: Arith>(a: &mut A, m: &[A::F; 4], v: A::F) -> A::F {
    let [x, y, z] = [a.lane::<0>(v), a.lane::<1>(v), a.lane::<2>(v)];
    let sum = a.fm(y, m[1]);
    let sum = a.fma(x, m[0], sum);
    a.fma(z, m[2], sum)
}
/// The vector in lanes that are 0 but for the first three.
#[inline(always)]
pub(crate) fn three<A: Arith>(a: &mut A, v: A::F) -> A::F {
    let (v, mask) = (a.bits(v), a.words([!0, !0, !0, 0]));
    let v = a.and(v, mask);
    a.float(v)
}
/// Lane by lane `x` where `mask` is set, else `y`.
#[inline(always)]
pub(crate) fn select<A: Arith>(a: &mut A, mask: A::U, x: A::F, y: A::F) -> A::F {
    let (x, y) = (a.bits(x), a.bits(y));
    let (x, y) = (a.and(x, mask), a.and_not(y, mask));
    let v = a.or(x, y);
    a.float(v)
}
/// Notes numbers that a comparison of a fast form would get wrong.
#[inline(always)]
pub(crate) fn note<A: Arith, const N: usize>(a: &mut A, v: [A::F; N]) {
    for v in v {
        a.small(v);
    }
}
/// A matrix in rows.
#[inline(always)]
pub(crate) fn matrix<A: Arith>(a: &mut A, ls: &LocalStore, at: u32) -> [A::F; 4] {
    [0, 16, 32, 48].map(|row| numbers(a, [0, 4, 8, 12].map(|k| ls.word(at + row + k))))
}
/// [`div`] of single numbers, with integers.
pub(crate) fn exact_div(n: u32, d: u32) -> u32 {
    let a = &mut Exact::new();
    let (n, d) = (number(a, n), number(a, d));
    let v = div(a, n, d);
    first(a, v)
}
