//! PPU floating-point arithmetic, down to the bits of a NaN.
//!
//! Rust leaves open which NaN an operation returns; a PPU does not, and neither
//! does the recompiled code: a NaN operand comes through quiet with its sign and
//! payload, the first one in operand order, and an operation that makes a new
//! NaN makes the positive one without a payload.

const QUIET: u64 = 0x0008_0000_0000_0000;
const NEW_NAN: f64 = f64::from_bits(0x7FF8_0000_0000_0000);
/// The fraction bits a single does not have.
const BELOW_SINGLE: u64 = (1 << 29) - 1;

fn quiet(nan: f64) -> f64 {
    f64::from_bits(nan.to_bits() | QUIET)
}

/// `result`, or the NaN that has to be there instead.
fn settle(operands: &[f64], result: f64) -> f64 {
    match operands.iter().find(|x| x.is_nan()) {
        Some(&nan) => quiet(nan),
        None if result.is_nan() => NEW_NAN,
        None => result,
    }
}

/// `a + b`.
pub fn add(a: f64, b: f64) -> f64 {
    settle(&[a, b], a + b)
}

/// `a - b`.
pub fn sub(a: f64, b: f64) -> f64 {
    settle(&[a, b], a - b)
}

/// `a * b`.
pub fn mul(a: f64, b: f64) -> f64 {
    settle(&[a, b], a * b)
}

/// `a / b`.
pub fn div(a: f64, b: f64) -> f64 {
    settle(&[a, b], a / b)
}

/// `a * c + b`, rounded once.
pub fn mul_add(a: f64, c: f64, b: f64) -> f64 {
    settle(&[a, b, c], a.mul_add(c, b))
}

/// `a * c - b`, rounded once. Not [`mul_add`] with `-b`: that would change the
/// sign of a NaN.
pub fn mul_sub(a: f64, c: f64, b: f64) -> f64 {
    settle(&[a, b, c], a.mul_add(c, -b))
}

/// The square root. Of a negative number it is a new NaN, and of -0 it is -0.
pub fn sqrt(x: f64) -> f64 {
    settle(&[x], x.sqrt())
}

/// Rounds to single precision. A NaN keeps what fits of its payload.
pub fn single(x: f64) -> f64 {
    if x.is_nan() { f64::from_bits(quiet(x).to_bits() & !BELOW_SINGLE) } else { f64::from(x as f32) }
}

/// The bits a store of `x` as a single leaves in memory.
pub fn narrow(x: f64) -> u32 {
    if x.is_nan() {
        let bits = quiet(x).to_bits();
        (bits >> 32) as u32 & 0x8000_0000 | 0x7F80_0000 | (bits >> 29) as u32 & 0x007F_FFFF
    } else {
        (x as f32).to_bits()
    }
}

/// Converts to a signed 64-bit integer, towards zero, as the bits a register
/// gets. Too large either way gives the nearest one; a NaN the most negative.
pub fn to_i64(x: f64) -> u64 {
    if x.is_nan() { 1 << 63 } else { x as i64 as u64 }
}

/// The same for a signed 32-bit integer.
pub fn to_i32(x: f64) -> i32 {
    if x.is_nan() { i32::MIN } else { x as i32 }
}

/// `if_not_negative` if `test >= 0`, otherwise (a NaN included) `otherwise`.
pub fn select(test: f64, if_not_negative: f64, otherwise: f64) -> f64 {
    if test >= 0.0 { if_not_negative } else { otherwise }
}

/// `x * scale` as the vector unit does it, on the bits of singles. With `flush`
/// (VSCR's non-Java bit) numbers too small to be normal become zero, going in
/// and coming out. Any NaN comes out as the one without sign and payload.
pub fn vector_mul(x: u32, scale: u32, flush: bool) -> u32 {
    let settle = |bits: u32| if flush && bits & 0x7F80_0000 == 0 { bits & 0x8000_0000 } else { bits };
    let product = f32::from_bits(settle(x)) * f32::from_bits(settle(scale));
    if product.is_nan() { 0x7FC0_0000 } else { settle(product.to_bits()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNALLING: f64 = f64::from_bits(0xFFF0_0000_2000_0001);
    const OTHER: f64 = f64::from_bits(0x7FF8_0000_4000_0000);

    #[test]
    fn numbers_are_plain_arithmetic() {
        assert_eq!((sub(3.0, 1.0), mul(3.0, 2.0), div(3.0, 2.0), mul_add(3.0, 2.0, 1.0)), (2.0, 6.0, 1.5, 7.0));
        assert_eq!((add(3.0, 1.0), mul_sub(3.0, 2.0, 1.0), sqrt(9.0)), (4.0, 5.0, 3.0));
        assert_eq!(sqrt(-0.0).to_bits(), (-0.0f64).to_bits());
        assert_eq!(single(0.1), f64::from(0.1f32));
        assert_eq!(narrow(single(0.1)), 0.1f32.to_bits());
        assert_eq!((select(0.0, 1.0, 2.0), select(-0.0, 1.0, 2.0), select(-1.0, 1.0, 2.0)), (1.0, 1.0, 2.0));
    }

    #[test]
    fn the_first_nan_comes_through_quiet() {
        let first = quiet(SIGNALLING).to_bits();
        assert_eq!(sub(SIGNALLING, OTHER).to_bits(), first);
        assert_eq!(add(SIGNALLING, OTHER).to_bits(), first);
        assert_eq!(add(OTHER, SIGNALLING).to_bits(), OTHER.to_bits());
        assert_eq!(mul(OTHER, SIGNALLING).to_bits(), OTHER.to_bits());
        assert_eq!(div(1.0, SIGNALLING).to_bits(), first);
        assert_eq!(mul_add(1.0, OTHER, SIGNALLING).to_bits(), first); // the addend goes before c
        assert_eq!(mul_sub(1.0, OTHER, SIGNALLING).to_bits(), first); // and keeps its sign
        assert_eq!(mul_sub(1.0, SIGNALLING, 0.0).to_bits(), first);
        assert_eq!(sqrt(SIGNALLING).to_bits(), first);
        assert_eq!(select(OTHER, 1.0, 2.0), 2.0);
    }

    #[test]
    fn a_fused_operation_rounds_once() {
        let x = 1.0 + f64::EPSILON;
        assert_eq!(mul_sub(x, x, 1.0 + 2.0 * f64::EPSILON), f64::EPSILON * f64::EPSILON);
        assert_eq!(x * x - (1.0 + 2.0 * f64::EPSILON), 0.0);
    }

    #[test]
    fn a_new_nan_is_the_positive_one() {
        let new = NEW_NAN.to_bits();
        assert_eq!(sub(f64::INFINITY, f64::INFINITY).to_bits(), new);
        assert_eq!(add(f64::INFINITY, f64::NEG_INFINITY).to_bits(), new);
        assert_eq!(mul(0.0, f64::NEG_INFINITY).to_bits(), new);
        assert_eq!(div(-0.0, 0.0).to_bits(), new);
        assert_eq!(mul_add(f64::INFINITY, 1.0, f64::NEG_INFINITY).to_bits(), new);
        assert_eq!(mul_sub(f64::INFINITY, 1.0, f64::INFINITY).to_bits(), new);
        assert_eq!(sqrt(-1.0).to_bits(), new);
    }

    #[test]
    fn rounding_a_nan_cuts_its_payload() {
        assert_eq!(single(SIGNALLING).to_bits(), 0xFFF8_0000_2000_0000);
        assert_eq!(narrow(SIGNALLING), 0xFFC0_0001);
    }

    #[test]
    fn conversion_cuts_and_saturates() {
        let two_63 = 9_223_372_036_854_775_808.0;
        assert_eq!((to_i64(1.9), to_i64(-1.9), to_i64(-0.5)), (1, -1i64 as u64, 0));
        assert_eq!((to_i64(two_63), to_i64(f64::INFINITY)), (i64::MAX as u64, i64::MAX as u64));
        assert_eq!((to_i64(-two_63), to_i64(f64::NEG_INFINITY)), (1 << 63, 1 << 63));
        assert_eq!((to_i64(f64::NAN), to_i64(SIGNALLING)), (1 << 63, 1 << 63));
        assert_eq!((to_i32(1.9), to_i32(-1.9), to_i32(f64::NAN)), (1, -1, i32::MIN));
        assert_eq!((to_i32(2_147_483_648.0), to_i32(f64::NEG_INFINITY)), (i32::MAX, i32::MIN));
    }

    #[test]
    fn vector_mul_flushes_only_when_told_to() {
        assert_eq!(vector_mul(255f32.to_bits(), (1.0f32 / 255.0).to_bits(), true), 1f32.to_bits());
        assert_eq!(vector_mul(1, 1f32.to_bits(), false), 1);
        assert_eq!(vector_mul(0x8000_0001, 1f32.to_bits(), true), 0x8000_0000);
        assert_eq!(vector_mul(1f32.to_bits(), 0xFFC0_1234, true), 0x7FC0_0000);
    }
}
