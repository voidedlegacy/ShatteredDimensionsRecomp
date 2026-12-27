//! SPU single precision.
//!
//! The SPU truncates, has no infinity and no NaN (exponent field 255 is one more
//! range of numbers), reads a number with exponent field 0 as zero, and never
//! returns −0 from an operation. A host `f32` differs in all of that, so numbers
//! are carried as bits.
//!
//! There are three forms of the arithmetic, all with the same results:
//!
//! - [`Scalar`] goes through `f64`, where every SPU number and every product of
//!   two is exact. It is the form for processors without a fast path.
//! - [`Exact`] uses integers only. It does not depend on the rounding mode of the
//!   processor, so the NEON form falls back to it.
//! - `simd_aarch64::Neon` lets the processor do it.
//!
//! The kernels are written once, against [`Arith`].

use crate::fault::{Fault, on};
use crate::local_store::Quad;

/// The sign bit.
pub const SIGN: u32 = 0x8000_0000;
/// 1.0, 0.5, and the number just above 1 that the root's Newton step uses.
const ONE: u32 = 0x3F80_0000;
const HALF: u32 = 0x3F00_0000;
const ABOVE_ONE: u32 = 0x3F80_0001;

// ---- through f64 ----

/// The number as an `f64`. Exact, also for exponent field 255.
#[inline(always)]
fn widen(x: u32) -> f64 {
    let magnitude = if x & 0x7F80_0000 == 0 { 0 } else { (u64::from(x & !SIGN) << 29) + (896 << 52) };
    f64::from_bits(magnitude | u64::from(x & SIGN) << 32)
}

/// Cuts to an SPU number: toward zero, too small is +0, too large is the largest.
#[inline(always)]
fn narrow(x: f64) -> u32 {
    let bits = x.to_bits();
    let (sign, magnitude) = ((bits >> 32) as u32 & SIGN, bits & !(1 << 63));
    let cut = ((magnitude >> 29).wrapping_sub(896 << 23)) as u32;
    if magnitude < 897 << 52 {
        if on(Fault::NegativeZeroKept) { sign } else { 0 }
    } else if magnitude >= 1152 << 52 {
        sign | !SIGN
    } else {
        sign | cut
    }
}

/// `p + c` cut to an SPU number. The sum rounds to nearest at 53 bits; the error
/// of that (Knuth's two-sum) tells whether it went away from zero.
#[inline(always)]
fn sum(p: f64, c: f64) -> u32 {
    let s = p + c;
    let part = s - p;
    let error = (p - (s - part)) + (c - part);
    let away = (error != 0.0) & ((error < 0.0) != (s < 0.0));
    narrow(f64::from_bits(s.to_bits() - u64::from(away)))
}

/// The host's own way, for the errors that use it.
#[cold]
fn host_fma(x: u32, y: u32, z: u32) -> u32 {
    let [x, y, z] = [x, y, z].map(f32::from_bits);
    x.mul_add(y, z).to_bits()
}

/// x·y + z, cut once.
#[inline(always)]
pub fn fma(x: u32, y: u32, z: u32) -> u32 {
    if on(Fault::RoundToNearest) {
        return host_fma(x, y, z);
    }
    if on(Fault::ProductRoundedFirst) {
        return fa(fm(x, y), z);
    }
    if on(Fault::ExtendedRangeIsInfinity) && [x, y, z].iter().any(|v| v >> 23 & 255 == 255) {
        return z & SIGN | 0x7F80_0000;
    }
    sum(widen(x) * widen(y), widen(z))
}
/// x + y.
#[inline(always)]
pub fn fa(x: u32, y: u32) -> u32 {
    sum(widen(x), widen(y))
}
/// x · y.
#[inline(always)]
pub fn fm(x: u32, y: u32) -> u32 {
    narrow(widen(x) * widen(y))
}
/// x − y.
#[inline(always)]
pub fn fs(x: u32, y: u32) -> u32 {
    fa(x, y ^ SIGN)
}
/// x·y − z.
#[inline(always)]
pub fn fms(x: u32, y: u32, z: u32) -> u32 {
    fma(x, y, z ^ SIGN)
}
/// z − x·y.
#[inline(always)]
pub fn fnms(x: u32, y: u32, z: u32) -> u32 {
    fma(x ^ SIGN, y, z)
}

// ---- integers only ----

/// The operations with integers only.
pub mod exact {
    use super::SIGN;

    /// Significand and exponent; `None` for zero.
    fn split(x: u32) -> Option<(u64, i32)> {
        let exponent = x >> 23 & 255;
        (exponent != 0).then(|| (u64::from(x & 0x7F_FFFF | 0x80_0000), exponent as i32 - 150))
    }

    /// significand · 2^exponent, cut to an SPU number.
    fn pack(sign: u32, significand: u128, exponent: i32) -> u32 {
        let top = 127 - significand.leading_zeros() as i32;
        let field = top + exponent + 127;
        if field > 255 {
            return sign | !SIGN;
        }
        if field < 1 {
            return 0;
        }
        let cut = if top >= 23 { (significand >> (top - 23)) as u32 } else { (significand as u32) << (23 - top) };
        sign | (field as u32) << 23 | cut & 0x7F_FFFF
    }

    fn sum(a: (u32, u64, i32), b: (u32, u64, i32)) -> u32 {
        let (a, b) = if a.2 < b.2 { (b, a) } else { (a, b) };
        let distance = a.2 - b.2;
        if distance > 79 {
            // b only decides whether the cut result is one step smaller
            return if a.0 == b.0 { pack(a.0, a.1.into(), a.2) } else { pack(a.0, u128::from(a.1) * 2 - 1, a.2 - 1) };
        }
        let (x, y) = (u128::from(a.1) << distance, u128::from(b.1));
        match x.cmp(&y) {
            _ if a.0 == b.0 => pack(a.0, x + y, b.2),
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => pack(a.0, x - y, b.2),
            std::cmp::Ordering::Less => pack(b.0, y - x, b.2),
        }
    }

    /// x·y + z, cut once.
    pub fn fma(x: u32, y: u32, z: u32) -> u32 {
        let sign = (x ^ y) & SIGN;
        match (split(x), split(y), split(z)) {
            (Some(a), Some(b), None) => pack(sign, (a.0 * b.0).into(), a.1 + b.1),
            (Some(a), Some(b), Some(c)) => sum((sign, a.0 * b.0, a.1 + b.1), (z & SIGN, c.0, c.1)),
            (_, _, Some(_)) => z,
            _ => 0,
        }
    }
    /// x + y.
    pub fn fa(x: u32, y: u32) -> u32 {
        match (split(x), split(y)) {
            (None, None) => 0,
            (None, _) => y,
            (_, None) => x,
            (Some(a), Some(b)) => sum((x & SIGN, a.0, a.1), (y & SIGN, b.0, b.1)),
        }
    }
    /// x · y.
    pub fn fm(x: u32, y: u32) -> u32 {
        fma(x, y, 0)
    }
    /// A signed integer divided by 2^31.
    pub fn from_i31(v: u32) -> u32 {
        if v == 0 { 0 } else { pack(v & SIGN, (v as i32).unsigned_abs().into(), -31) }
    }
    /// The number times 2^31 as a signed integer: cut, and saturated.
    pub fn to_i31(x: u32) -> u32 {
        let Some((significand, exponent)) = split(x) else { return 0 };
        let (shift, negative) = (exponent + 31, x & SIGN != 0);
        if shift >= 8 {
            return if negative { SIGN } else { !SIGN };
        }
        let v = if shift >= 0 { (significand << shift) as u32 } else { (significand >> (-shift).min(63)) as u32 };
        if negative { v.wrapping_neg() } else { v }
    }
    /// The number as an integer: cut, and saturated.
    pub fn to_i32(x: u32) -> i32 {
        let Some((significand, exponent)) = split(x) else { return 0 };
        let magnitude = if exponent > 8 { i64::MAX } else if exponent >= 0 { (significand << exponent) as i64 } else { (significand >> (-exponent).min(63)) as i64 };
        let value = if x & SIGN != 0 { -magnitude } else { magnitude };
        value.clamp(i32::MIN.into(), i32::MAX.into()) as i32
    }
    /// The number as an integer without sign: cut, and saturated at both ends.
    pub fn to_u32(x: u32) -> u32 {
        match split(x) {
            Some((significand, exponent)) if x & SIGN == 0 => match exponent {
                9.. => u32::MAX,
                0..=8 => (significand << exponent) as u32,
                _ => (significand >> (-exponent).min(63)) as u32,
            },
            _ => 0,
        }
    }
    /// An integer without sign as a number, cut.
    pub fn from_u32(v: u32) -> u32 {
        if v == 0 { 0 } else { pack(0, v.into(), 0) }
    }
    /// An integer as a number, cut.
    pub fn from_i32(v: i32) -> u32 {
        if v == 0 { 0 } else { pack(v as u32 & SIGN, v.unsigned_abs().into(), 0) }
    }
    fn key(x: u32) -> i64 {
        let magnitude = if x & 0x7F80_0000 == 0 { 0 } else { i64::from(x & !SIGN) };
        if x & SIGN != 0 { -magnitude } else { magnitude }
    }
    /// x > y.
    pub fn gt(x: u32, y: u32) -> bool {
        key(x) > key(y)
    }
    /// x = y.
    pub fn eq(x: u32, y: u32) -> bool {
        key(x) == key(y)
    }
}
pub use exact::gt;

/// A signed integer divided by 2^31.
#[inline(always)]
pub fn from_i31(v: u32) -> u32 {
    narrow(f64::from(v as i32) * (1.0 / 2_147_483_648.0))
}
/// The number times 2^31 as a signed integer: cut, and saturated.
#[inline(always)]
pub fn to_i31(x: u32) -> u32 {
    (widen(x) * 2_147_483_648.0) as i32 as u32
}
/// A small integer, exactly.
#[inline(always)]
pub fn from_byte(v: u8) -> u32 {
    let exponent = 31 - (u32::from(v) | 1).leading_zeros();
    if v == 0 { 0 } else { (127 + exponent) << 23 | u32::from(v) << (23 - exponent) & 0x7F_FFFF }
}

// ---- estimates ----

/// The SPU's reciprocal estimates: a base of 13 bits above a slope of 10, by the
/// top five bits of the fraction.
pub(crate) const RECIPROCAL: [u32; 32] = [
    0x7FFBE0, 0x7F87A6, 0x70EF72, 0x708B40, 0x638B12, 0x633AEA, 0x5792C4, 0x574AA0, 0x4CCA7E, 0x4C9262, 0x430A44,
    0x42D62A, 0x3A2E12, 0x39FDFA, 0x3215E4, 0x31F1D2, 0x2AA9BE, 0x2A85AC, 0x23D59A, 0x23BD8E, 0x1D8576, 0x1D8576,
    0x17AD5A, 0x17AD5A, 0x124543, 0x124543, 0x0D392D, 0x0D392D, 0x08851A, 0x08851A, 0x041D07, 0x041D07,
];
/// The same for the reciprocal root, by the lowest bit of the exponent and the
/// top five of the fraction.
pub(crate) const RECIPROCAL_ROOT: [u32; 64] = [
    0x350160, 0x34E954, 0x2F993D, 0x2F993D, 0x2AA523, 0x2AA523, 0x26190D, 0x26190D, 0x21E4F9, 0x21E4F9, 0x1E00E9,
    0x1E00E9, 0x1A5CD9, 0x1A5CD9, 0x16F8CB, 0x16F8CB, 0x13CCC0, 0x13CCC0, 0x10CCB3, 0x10CCB3, 0x0E00AA, 0x0E00AA,
    0x0B58A1, 0x0B58A1, 0x08D498, 0x08D498, 0x067491, 0x067491, 0x043089, 0x043089, 0x020C83, 0x020C83, 0x7FFDF4,
    0x7FD1DE, 0x7859C8, 0x783DBA, 0x71559C, 0x71559C, 0x6AE57C, 0x6AE57C, 0x64F561, 0x64F561, 0x5F7149, 0x5F7149,
    0x5A4D33, 0x5A4D33, 0x55811F, 0x55811F, 0x51050F, 0x51050F, 0x4CC8FE, 0x4CC8FE, 0x48D0F0, 0x48D0F0, 0x4510E4,
    0x4510E4, 0x4180D7, 0x4180D7, 0x3E24CC, 0x3E24CC, 0x3AF4C3, 0x3AF4C3, 0x37E8BA, 0x37E8BA,
];

/// The interpolation step both estimates share: base − slope · low fraction.
fn interpolate(x: u32, sign: u32, exponent: u32, entry: u32) -> u32 {
    if exponent == 0 {
        return 0;
    }
    let (base, step) = ((entry >> 10) << 19, (entry & 0x3FF) * (x & 0x7_FFFF));
    sign | exponent << 23 | (base - step) >> 9
}
/// No slope is above its base, so the step never borrows from the exponent.
const _: () = {
    let mut i = 0;
    while i < 64 {
        let [a, b] = [RECIPROCAL[i % 32], RECIPROCAL_ROOT[i]];
        assert!(a & 0x3FF <= a >> 10 && b & 0x3FF <= b >> 10);
        i += 1;
    }
};
/// The reciprocal estimate. No Newton step.
pub fn recip(x: u32) -> u32 {
    if on(Fault::ExactReciprocal) {
        return (1.0 / f32::from_bits(x)).to_bits();
    }
    let exponent = match x >> 23 & 255 {
        0 => 255,
        e => 253u32.saturating_sub(e),
    };
    interpolate(x, x & SIGN, exponent, RECIPROCAL[(x >> 18 & 31) as usize])
}
/// The estimate of 1/√|x|.
pub fn rsqrt_estimate(x: u32) -> u32 {
    let exponent = match x >> 23 & 255 {
        0 => 255,
        e => 190 - e.div_ceil(2),
    };
    interpolate(x, 0, exponent, RECIPROCAL_ROOT[(x >> 18 & 63) as usize])
}
/// 1/√x: the estimate and one Newton step.
#[inline(always)]
fn rsqrt_with(x: u32, fma: impl Fn(u32, u32, u32) -> u32, fm: impl Fn(u32, u32) -> u32) -> u32 {
    if on(Fault::ExactReciprocalRoot) {
        return (1.0 / f32::from_bits(x).sqrt()).to_bits();
    }
    let e = rsqrt_estimate(x);
    if on(Fault::RootWithoutStep) {
        return e;
    }
    let error = fma(e ^ SIGN, fm(e, x), if on(Fault::RootConstantOne) { ONE } else { ABOVE_ONE });
    fma(error, fm(e, HALF), e)
}
/// 1/√x: the estimate and one Newton step.
pub fn rsqrt(x: u32) -> u32 {
    rsqrt_with(x, fma, fm)
}

// ---- four lanes ----

/// SPU arithmetic on four lanes, as the kernels use it.
///
/// `F` holds numbers, `U` bits. They are apart because a fast form may carry −0
/// where the SPU has +0: [`Arith::bits`] is the only way from one to the other,
/// and settles that.
///
/// A fast form may also meet a number it cannot do. It then goes on with a wrong
/// value and remembers it. So the kernels do one group of vertices, ask
/// [`Arith::exact`], and if it says no, do the group again with [`Exact`].
pub trait Arith {
    /// Four numbers.
    type F: Copy;
    /// Four words.
    type U: Copy;
    /// Whether four lanes cost four times one, so that skipping work pays.
    const PER_LANE: bool;

    /// Whether everything since the last call was exact.
    fn exact(&mut self) -> bool;

    /// Four big-endian words.
    fn load(&mut self, quad: Quad) -> Self::U;
    /// Four words as they are in memory.
    fn store(&mut self, v: Self::U) -> Quad;
    /// The same word in every lane.
    fn splat(&mut self, v: u32) -> Self::U;
    /// Four words.
    fn words(&mut self, v: [u32; 4]) -> Self::U;
    /// The words of all lanes.
    fn to_words(&mut self, v: Self::U) -> [u32; 4];
    /// The first three lanes one to the left: y, z, x. The fourth is any lane.
    fn yzx(&mut self, v: Self::F) -> Self::F;
    /// Zero in every lane.
    #[inline(always)]
    fn float_zero(&mut self) -> Self::F {
        let zero = self.splat(0);
        self.float(zero)
    }
    /// Lane `I` in every lane.
    fn lane<const I: usize>(&mut self, v: Self::F) -> Self::F;
    /// Lane i of the result is lane (i + `N`) mod 4.
    fn rotate<const N: i32>(&mut self, v: Self::F) -> Self::F;
    /// Rows to columns.
    fn transpose(&mut self, v: [Self::U; 4]) -> [Self::U; 4];
    /// Bits as numbers.
    fn float(&mut self, v: Self::U) -> Self::F;
    /// Numbers as bits.
    fn bits(&mut self, v: Self::F) -> Self::U;
    /// Lane by lane.
    fn and(&mut self, x: Self::U, y: Self::U) -> Self::U;
    /// Lane by lane.
    fn or(&mut self, x: Self::U, y: Self::U) -> Self::U;
    /// Lane by lane.
    fn xor(&mut self, x: Self::U, y: Self::U) -> Self::U;
    /// x and not y.
    fn and_not(&mut self, x: Self::U, y: Self::U) -> Self::U;
    /// All ones where a word is 0.
    fn is_zero(&mut self, v: Self::U) -> Self::U;
    /// Left by `N` bits.
    fn shl<const N: i32>(&mut self, v: Self::U) -> Self::U;
    /// Right by `N` bits, zeros from the left.
    fn shr<const N: i32>(&mut self, v: Self::U) -> Self::U;

    /// x·y + z.
    fn fma(&mut self, x: Self::F, y: Self::F, z: Self::F) -> Self::F;
    /// x · y.
    fn fm(&mut self, x: Self::F, y: Self::F) -> Self::F;
    /// x + y.
    fn fa(&mut self, x: Self::F, y: Self::F) -> Self::F;
    /// −x.
    fn neg(&mut self, x: Self::F) -> Self::F;
    /// x − y.
    #[inline(always)]
    fn fs(&mut self, x: Self::F, y: Self::F) -> Self::F {
        let y = self.neg(y);
        self.fa(x, y)
    }
    /// x·y − z.
    #[inline(always)]
    fn fms(&mut self, x: Self::F, y: Self::F, z: Self::F) -> Self::F {
        let z = self.neg(z);
        self.fma(x, y, z)
    }

    /// Notes that these numbers go into [`Arith::fma_small`] and [`Arith::fm_small`].
    fn small(&mut self, v: Self::F);
    /// The same for three vectors.
    #[inline(always)]
    fn small3(&mut self, [x, y, z]: [Self::F; 3]) {
        self.small(x);
        self.small(y);
        self.small(z);
    }
    /// A group of vectors from memory, as x, y and z.
    #[inline(always)]
    fn vectors(&mut self, quads: [Quad; 3]) -> [Self::F; 3] {
        quads.map(|quad| {
            let bits = self.load(quad);
            self.float(bits)
        })
    }
    /// The same for the first three lanes; the fourth is never used.
    fn small_xyz(&mut self, v: Self::F);
    /// x·y + z, where no result can overflow: every factor and first addend was
    /// passed to [`Arith::small`] (below 2^30), or is a sum of such products
    /// times at most 1.
    fn fma_small(&mut self, x: Self::F, y: Self::F, z: Self::F) -> Self::F;
    /// x · y under the same condition.
    fn fm_small(&mut self, x: Self::F, y: Self::F) -> Self::F;
    /// [`Arith::fma_small`] where the fourth lane is never used.
    fn fma_xyz(&mut self, x: Self::F, y: Self::F, z: Self::F) -> Self::F;
    /// [`Arith::fm_small`] where the fourth lane is never used.
    fn fm_xyz(&mut self, x: Self::F, y: Self::F) -> Self::F;

    /// x + y under the same condition.
    fn fa_small(&mut self, x: Self::F, y: Self::F) -> Self::F;
    /// |x|.
    fn abs(&mut self, x: Self::F) -> Self::F;
    /// The estimate of 1/√|x|. Where x is 0 it is not exact, and not noted.
    fn rsqrt_estimate(&mut self, x: Self::F) -> Self::F;
    /// Whether any bit is set.
    fn any(&mut self, v: Self::U) -> bool;

    /// All ones where x > y.
    fn gt(&mut self, x: Self::F, y: Self::F) -> Self::U;
    /// The reciprocal estimate.
    fn recip(&mut self, x: Self::F) -> Self::F;
    /// 1/√x: the estimate and one Newton step.
    fn rsqrt(&mut self, x: Self::F) -> Self::F;
    /// Signed integers divided by 2^31.
    fn i31_to_float(&mut self, v: Self::U) -> Self::F;
    /// Numbers times 2^31 as signed integers: cut, and saturated.
    fn to_i31(&mut self, x: Self::F) -> Self::U;
    /// Four small integers.
    fn bytes_to_float(&mut self, v: [u8; 4]) -> Self::F;
}

/// The arithmetic of one lane, for [`PerLane`].
pub trait Lane {
    /// x·y + z.
    fn fma(x: u32, y: u32, z: u32) -> u32;
    /// x + y.
    fn fa(x: u32, y: u32) -> u32;
    /// x · y.
    fn fm(x: u32, y: u32) -> u32;
    /// x − y.
    #[inline(always)]
    fn fs(x: u32, y: u32) -> u32 {
        Self::fa(x, y ^ SIGN)
    }
    /// x·y − z.
    #[inline(always)]
    fn fms(x: u32, y: u32, z: u32) -> u32 {
        Self::fma(x, y, z ^ SIGN)
    }
    /// z − x·y.
    #[inline(always)]
    fn fnms(x: u32, y: u32, z: u32) -> u32 {
        Self::fma(x ^ SIGN, y, z)
    }
    /// A signed integer divided by 2^31.
    fn from_i31(v: u32) -> u32;
    /// The number times 2^31 as a signed integer.
    fn to_i31(x: u32) -> u32;
}

/// Lanes through `f64`. The processor must round to nearest, as Rust assumes.
pub struct ThroughF64;
/// Lanes with integers only.
pub struct IntegersOnly;

macro_rules! lane {
    ($name:ty, $from:path) => {
        impl Lane for $name {
            #[inline(always)]
            fn fma(x: u32, y: u32, z: u32) -> u32 { use $from as m; m::fma(x, y, z) }
            #[inline(always)]
            fn fa(x: u32, y: u32) -> u32 { use $from as m; m::fa(x, y) }
            #[inline(always)]
            fn fm(x: u32, y: u32) -> u32 { use $from as m; m::fm(x, y) }
            #[inline(always)]
            fn from_i31(v: u32) -> u32 { use $from as m; m::from_i31(v) }
            #[inline(always)]
            fn to_i31(x: u32) -> u32 { use $from as m; m::to_i31(x) }
        }
    };
}
lane!(ThroughF64, crate::math);
lane!(IntegersOnly, crate::math::exact);

/// Four lanes, one after the other.
pub struct PerLane<M>(std::marker::PhantomData<M>);
/// The portable form.
pub type Scalar = PerLane<ThroughF64>;
/// The form that works in any rounding mode.
pub type Exact = PerLane<IntegersOnly>;

impl<M> PerLane<M> {
    /// There is no state.
    pub const fn new() -> Self {
        Self(std::marker::PhantomData)
    }
}
impl<M> Default for PerLane<M> {
    fn default() -> Self {
        Self::new()
    }
}

#[inline(always)]
fn each(f: impl Fn(usize) -> u32) -> [u32; 4] {
    [f(0), f(1), f(2), f(3)]
}
/// The fourth lane is not computed.
#[inline(always)]
fn xyz(f: impl Fn(usize) -> u32) -> [u32; 4] {
    [f(0), f(1), f(2), 0]
}

impl<M: Lane> Arith for PerLane<M> {
    type F = [u32; 4];
    type U = [u32; 4];
    const PER_LANE: bool = true;

    #[inline(always)]
    fn exact(&mut self) -> bool { true }
    #[inline(always)]
    fn load(&mut self, q: Quad) -> [u32; 4] {
        each(|i| u32::from_be_bytes([q[4 * i], q[4 * i + 1], q[4 * i + 2], q[4 * i + 3]]))
    }
    #[inline(always)]
    fn store(&mut self, v: [u32; 4]) -> Quad {
        let mut quad = [0; 16];
        for (bytes, word) in quad.chunks_exact_mut(4).zip(v) {
            bytes.copy_from_slice(&word.to_be_bytes());
        }
        quad
    }
    #[inline(always)]
    fn splat(&mut self, v: u32) -> [u32; 4] { [v; 4] }
    #[inline(always)]
    fn words(&mut self, v: [u32; 4]) -> [u32; 4] { v }
    #[inline(always)]
    fn to_words(&mut self, v: [u32; 4]) -> [u32; 4] { v }
    #[inline(always)]
    fn yzx(&mut self, v: [u32; 4]) -> [u32; 4] { [v[1], v[2], v[0], v[3]] }
    #[inline(always)]
    fn lane<const I: usize>(&mut self, v: [u32; 4]) -> [u32; 4] { [v[I]; 4] }
    #[inline(always)]
    fn rotate<const N: i32>(&mut self, v: [u32; 4]) -> [u32; 4] { each(|i| v[(i + N as usize) & 3]) }
    #[inline(always)]
    fn transpose(&mut self, v: [[u32; 4]; 4]) -> [[u32; 4]; 4] {
        [0, 1, 2, 3].map(|column| each(|row| v[row][column]))
    }
    #[inline(always)]
    fn float(&mut self, v: [u32; 4]) -> [u32; 4] { v }
    #[inline(always)]
    fn bits(&mut self, v: [u32; 4]) -> [u32; 4] { v }
    #[inline(always)]
    fn and(&mut self, x: [u32; 4], y: [u32; 4]) -> [u32; 4] { each(|i| x[i] & y[i]) }
    #[inline(always)]
    fn or(&mut self, x: [u32; 4], y: [u32; 4]) -> [u32; 4] { each(|i| x[i] | y[i]) }
    #[inline(always)]
    fn xor(&mut self, x: [u32; 4], y: [u32; 4]) -> [u32; 4] { each(|i| x[i] ^ y[i]) }
    #[inline(always)]
    fn and_not(&mut self, x: [u32; 4], y: [u32; 4]) -> [u32; 4] { each(|i| x[i] & !y[i]) }
    #[inline(always)]
    fn is_zero(&mut self, v: [u32; 4]) -> [u32; 4] { each(|i| if v[i] == 0 { !0 } else { 0 }) }
    #[inline(always)]
    fn shl<const N: i32>(&mut self, v: [u32; 4]) -> [u32; 4] { each(|i| v[i] << N) }
    #[inline(always)]
    fn shr<const N: i32>(&mut self, v: [u32; 4]) -> [u32; 4] { each(|i| v[i] >> N) }

    #[inline(always)]
    fn fma(&mut self, x: [u32; 4], y: [u32; 4], z: [u32; 4]) -> [u32; 4] { each(|i| M::fma(x[i], y[i], z[i])) }
    #[inline(always)]
    fn fm(&mut self, x: [u32; 4], y: [u32; 4]) -> [u32; 4] { each(|i| M::fm(x[i], y[i])) }
    #[inline(always)]
    fn fa(&mut self, x: [u32; 4], y: [u32; 4]) -> [u32; 4] { each(|i| M::fa(x[i], y[i])) }
    #[inline(always)]
    fn neg(&mut self, x: [u32; 4]) -> [u32; 4] { each(|i| x[i] ^ SIGN) }

    #[inline(always)]
    fn small(&mut self, _: [u32; 4]) {}
    #[inline(always)]
    fn small_xyz(&mut self, _: [u32; 4]) {}
    #[inline(always)]
    fn fma_small(&mut self, x: [u32; 4], y: [u32; 4], z: [u32; 4]) -> [u32; 4] { self.fma(x, y, z) }
    #[inline(always)]
    fn fm_small(&mut self, x: [u32; 4], y: [u32; 4]) -> [u32; 4] { self.fm(x, y) }
    #[inline(always)]
    fn fma_xyz(&mut self, x: [u32; 4], y: [u32; 4], z: [u32; 4]) -> [u32; 4] { xyz(|i| M::fma(x[i], y[i], z[i])) }
    #[inline(always)]
    fn fm_xyz(&mut self, x: [u32; 4], y: [u32; 4]) -> [u32; 4] { xyz(|i| M::fm(x[i], y[i])) }

    #[inline(always)]
    fn fa_small(&mut self, x: [u32; 4], y: [u32; 4]) -> [u32; 4] { self.fa(x, y) }
    #[inline(always)]
    fn abs(&mut self, x: [u32; 4]) -> [u32; 4] { each(|i| x[i] & !SIGN) }
    #[inline(always)]
    fn rsqrt_estimate(&mut self, x: [u32; 4]) -> [u32; 4] { each(|i| rsqrt_estimate(x[i])) }
    #[inline(always)]
    fn any(&mut self, v: [u32; 4]) -> bool { v != [0; 4] }

    #[inline(always)]
    fn gt(&mut self, x: [u32; 4], y: [u32; 4]) -> [u32; 4] { each(|i| if gt(x[i], y[i]) { !0 } else { 0 }) }
    #[inline(always)]
    fn recip(&mut self, x: [u32; 4]) -> [u32; 4] { each(|i| recip(x[i])) }
    #[inline(always)]
    fn rsqrt(&mut self, x: [u32; 4]) -> [u32; 4] { each(|i| rsqrt_with(x[i], M::fma, M::fm)) }
    #[inline(always)]
    fn i31_to_float(&mut self, v: [u32; 4]) -> [u32; 4] { each(|i| M::from_i31(v[i])) }
    #[inline(always)]
    fn to_i31(&mut self, x: [u32; 4]) -> [u32; 4] { each(|i| M::to_i31(x[i])) }
    #[inline(always)]
    fn bytes_to_float(&mut self, v: [u8; 4]) -> [u32; 4] { each(|i| from_byte(v[i])) }
}
