//! SPU arithmetic in NEON registers.
//!
//! With the processor set to round toward zero and to flush denormals
//! (`SPU_FLOAT_RZ` in the port), one instruction gives an SPU result, except that
//!
//! - an operand with exponent field 255 is an infinity or not a number,
//! - a result too large stops at the largest *host* number,
//! - a zero result can be −0.
//!
//! [`Neon`] watches for the first two and leaves such groups to
//! [`Exact`](crate::math::Exact); [`Arith::bits`] settles the third.
//!
//! **Rounding mode.** Rust assumes the default mode for its own floating point.
//! So nothing here uses it: every instruction whose result depends on the mode is
//! in an `asm!`, which the compiler neither computes in advance nor moves across
//! the instructions that change the mode.
#![allow(unsafe_code)]

use crate::fault::{Fault, on};
use crate::job_84ab28ab::{Frame, Slot, process as process_with};
use crate::local_store::{LocalStore, Quad};
use crate::math::{Arith, RECIPROCAL, RECIPROCAL_ROOT, SIGN};
use crate::{cull, skinning, transform, vertex};
use std::arch::aarch64::*;
use std::arch::asm;

/// Round toward zero (bits 22 and 23), flush to zero (bit 24).
pub const TRUNCATING: u64 = 0x01C0_0000;
/// Round to nearest, keep denormals: what Rust assumes.
pub const DEFAULT: u64 = 0;

/// Sets the floating-point mode of this thread until it is dropped.
pub struct Mode {
    before: u64,
    changed: bool,
}

impl Mode {
    /// Reads the mode, and writes it only if it is another one: writing is slow.
    ///
    /// # Safety
    /// Unless `mode` is [`DEFAULT`], no Rust floating-point operation may run in
    /// this thread until the value is dropped.
    pub unsafe fn enter(mode: u64) -> Self {
        let before: u64;
        // SAFETY: reads a register.
        unsafe { asm!("mrs {}, fpcr", out(reg) before, options(nostack)) };
        let changed = before != mode;
        if changed {
            // SAFETY: only the mode changes, and the caller answers for that.
            unsafe { asm!("msr fpcr, {}", in(reg) mode, options(nostack)) };
        }
        Self { before, changed }
    }
}
impl Drop for Mode {
    fn drop(&mut self) {
        if self.changed {
            // SAFETY: puts back what `enter` found.
            unsafe { asm!("msr fpcr, {}", in(reg) self.before, options(nostack)) };
        }
    }
}

/// The mode for a whole job. Only for `run`, which uses Rust floating point in
/// the scalar form alone, and then does not ask to truncate.
pub(crate) fn job_mode(truncate: bool) -> Mode {
    // SAFETY: as said above.
    unsafe { Mode::enter(if truncate { TRUNCATING } else { DEFAULT }) }
}

/// SPU arithmetic in NEON registers. While it exists, the thread truncates.
pub struct Neon {
    /// All ones in the lanes that were exact so far.
    good: uint32x4_t,
    _mode: Mode,
}

/// One floating-point instruction with two operands.
macro_rules! instruction {
    ($name:literal, $x:expr, $y:expr) => {{
        let r: uint32x4_t;
        // SAFETY: works on registers only; NEON is part of every AArch64 target.
        unsafe {
            asm!(concat!($name, " {r:v}.4s, {x:v}.4s, {y:v}.4s"), r = lateout(vreg) r, x = in(vreg) $x,
                 y = in(vreg) $y, options(nomem, nostack))
        };
        r
    }};
}
/// The same with one operand and a constant.
macro_rules! convert {
    ($text:literal, $x:expr) => {{
        let r: uint32x4_t;
        // SAFETY: as above.
        unsafe { asm!($text, r = lateout(vreg) r, x = in(vreg) $x, options(nomem, nostack)) };
        r
    }};
}

const LARGEST: u32 = 0x7F7F_FFFF;
/// 2^30. Sums of a few products below its square are far from too large.
const SMALL: u32 = 0x4E80_0000;
const NOT_FOURTH: [u32; 4] = [0, 0, 0, !0];

impl Neon {
    /// Sets the processor to truncate.
    ///
    /// # Safety
    /// No Rust floating-point operation may run in this thread until it is dropped.
    #[inline(always)]
    pub unsafe fn enter() -> Self {
        // SAFETY: passed on to the caller; the vector is a constant.
        unsafe {
            let mode = if on(Fault::NeonHostRounding) { DEFAULT } else { TRUNCATING };
            Self { good: vdupq_n_u32(!0), _mode: Mode::enter(mode) }
        }
    }

    /// Notes the lanes of `v` that are not below `limit`.
    #[inline(always)]
    fn below(&mut self, v: uint32x4_t, limit: u32) {
        // SAFETY: NEON is part of every AArch64 target.
        let limit = unsafe { vdupq_n_u32(limit) };
        let good = instruction!("facgt", limit, v);
        // SAFETY: as above.
        self.good = unsafe { vandq_u32(self.good, good) };
    }
    #[inline(always)]
    fn checked(&mut self, v: uint32x4_t) -> uint32x4_t {
        if !on(Fault::NeonNoRangeCheck) {
            self.below(v, LARGEST);
        }
        v
    }
    #[inline(always)]
    fn multiply_add(x: uint32x4_t, y: uint32x4_t, mut z: uint32x4_t) -> uint32x4_t {
        // SAFETY: works on registers only; NEON is part of every AArch64 target.
        unsafe {
            asm!("fmla {z:v}.4s, {x:v}.4s, {y:v}.4s", z = inout(vreg) z, x = in(vreg) x, y = in(vreg) y,
                 options(nomem, nostack))
        };
        z
    }

    /// The interpolation step of both estimates.
    #[inline(always)]
    fn interpolate(x: uint32x4_t, sign: uint32x4_t, exponent: uint32x4_t, entry: uint32x4_t) -> uint32x4_t {
        // SAFETY: works on registers only; NEON is part of every AArch64 target.
        unsafe {
            let base = vshlq_n_u32::<19>(vshrq_n_u32::<10>(entry));
            let low = vandq_u32(x, vdupq_n_u32(0x7_FFFF));
            let step = vmulq_u32(vandq_u32(entry, vdupq_n_u32(0x3FF)), low);
            let fraction = vshrq_n_u32::<9>(vsubq_u32(base, step));
            let number = vorrq_u32(vorrq_u32(sign, vshlq_n_u32::<23>(exponent)), fraction);
            vbicq_u32(number, vceqzq_u32(exponent))
        }
    }
    /// The estimate of 1/√|x|, of numbers without −0.
    #[inline(always)]
    fn root_estimate(bits: uint32x4_t) -> uint32x4_t {
        // SAFETY: works on registers only; NEON is part of every AArch64 target.
        unsafe {
            let field = vandq_u32(vshrq_n_u32::<23>(bits), vdupq_n_u32(255));
            let half = vshrq_n_u32::<1>(vaddq_u32(field, vdupq_n_u32(1)));
            let exponent = vbslq_u32(vceqzq_u32(field), vdupq_n_u32(255), vsubq_u32(vdupq_n_u32(190), half));
            let entry = Self::look_up(&RECIPROCAL_ROOT, vandq_u32(vshrq_n_u32::<18>(bits), vdupq_n_u32(63)));
            Self::interpolate(bits, vdupq_n_u32(0), exponent, entry)
        }
    }
    /// The entries of a table for four indices.
    #[inline(always)]
    fn look_up<const N: usize>(table: &[u32; N], index: uint32x4_t) -> uint32x4_t {
        let mut at = [0u32; 4];
        // SAFETY: the pointers are to arrays of 16 bytes.
        unsafe {
            vst1q_u32(at.as_mut_ptr(), index);
            let entries = at.map(|i| table[i as usize & (N - 1)]);
            vld1q_u32(entries.as_ptr())
        }
    }
}

// SAFETY of the blocks below: the intrinsics work on registers, or on arrays of
// 16 bytes, and NEON is part of every AArch64 target.
impl Arith for Neon {
    type F = uint32x4_t;
    type U = uint32x4_t;
    const PER_LANE: bool = false;

    #[inline(always)]
    fn exact(&mut self) -> bool {
        unsafe {
            let exact = vminvq_u32(self.good) == !0;
            self.good = vdupq_n_u32(!0);
            exact
        }
    }
    #[inline(always)]
    fn load(&mut self, quad: Quad) -> uint32x4_t {
        unsafe { vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(quad.as_ptr()))) }
    }
    #[inline(always)]
    fn store(&mut self, v: uint32x4_t) -> Quad {
        let mut quad = [0; 16];
        unsafe { vst1q_u8(quad.as_mut_ptr(), vrev32q_u8(vreinterpretq_u8_u32(v))) };
        quad
    }
    #[inline(always)]
    fn splat(&mut self, v: u32) -> uint32x4_t {
        unsafe { vdupq_n_u32(v) }
    }
    #[inline(always)]
    fn words(&mut self, v: [u32; 4]) -> uint32x4_t {
        unsafe { vld1q_u32(v.as_ptr()) }
    }
    #[inline(always)]
    fn to_words(&mut self, v: uint32x4_t) -> [u32; 4] {
        let mut words = [0; 4];
        unsafe { vst1q_u32(words.as_mut_ptr(), v) };
        words
    }
    #[inline(always)]
    fn yzx(&mut self, v: uint32x4_t) -> uint32x4_t {
        unsafe { vcopyq_laneq_u32::<2, 0>(vextq_u32::<1>(v, v), v) }
    }
    #[inline(always)]
    fn lane<const I: usize>(&mut self, v: uint32x4_t) -> uint32x4_t {
        unsafe {
            match I {
                0 => vdupq_laneq_u32::<0>(v),
                1 => vdupq_laneq_u32::<1>(v),
                2 => vdupq_laneq_u32::<2>(v),
                _ => vdupq_laneq_u32::<3>(v),
            }
        }
    }
    #[inline(always)]
    fn rotate<const N: i32>(&mut self, v: uint32x4_t) -> uint32x4_t {
        unsafe { vextq_u32::<N>(v, v) }
    }
    #[inline(always)]
    fn transpose(&mut self, [a, b, c, d]: [uint32x4_t; 4]) -> [uint32x4_t; 4] {
        unsafe {
            let (ac0, ac1, bd0, bd1) = (vzip1q_u32(a, c), vzip2q_u32(a, c), vzip1q_u32(b, d), vzip2q_u32(b, d));
            [vzip1q_u32(ac0, bd0), vzip2q_u32(ac0, bd0), vzip1q_u32(ac1, bd1), vzip2q_u32(ac1, bd1)]
        }
    }
    #[inline(always)]
    fn float(&mut self, v: uint32x4_t) -> uint32x4_t {
        v
    }
    /// Adding +0 turns −0 into +0 when truncating, and changes nothing else.
    #[inline(always)]
    fn bits(&mut self, v: uint32x4_t) -> uint32x4_t {
        if on(Fault::NeonSignedZero) {
            return v;
        }
        let zero = self.splat(0);
        instruction!("fadd", v, zero)
    }
    #[inline(always)]
    fn and(&mut self, x: uint32x4_t, y: uint32x4_t) -> uint32x4_t {
        unsafe { vandq_u32(x, y) }
    }
    #[inline(always)]
    fn or(&mut self, x: uint32x4_t, y: uint32x4_t) -> uint32x4_t {
        unsafe { vorrq_u32(x, y) }
    }
    #[inline(always)]
    fn xor(&mut self, x: uint32x4_t, y: uint32x4_t) -> uint32x4_t {
        unsafe { veorq_u32(x, y) }
    }
    #[inline(always)]
    fn and_not(&mut self, x: uint32x4_t, y: uint32x4_t) -> uint32x4_t {
        unsafe { vbicq_u32(x, y) }
    }
    #[inline(always)]
    fn is_zero(&mut self, v: uint32x4_t) -> uint32x4_t {
        unsafe { vceqzq_u32(v) }
    }
    #[inline(always)]
    fn shl<const N: i32>(&mut self, v: uint32x4_t) -> uint32x4_t {
        unsafe { vshlq_n_u32::<N>(v) }
    }
    #[inline(always)]
    fn shr<const N: i32>(&mut self, v: uint32x4_t) -> uint32x4_t {
        unsafe { vshrq_n_u32::<N>(v) }
    }

    #[inline(always)]
    fn fma(&mut self, x: uint32x4_t, y: uint32x4_t, z: uint32x4_t) -> uint32x4_t {
        self.checked(Self::multiply_add(x, y, z))
    }
    #[inline(always)]
    fn fm(&mut self, x: uint32x4_t, y: uint32x4_t) -> uint32x4_t {
        self.checked(instruction!("fmul", x, y))
    }
    #[inline(always)]
    fn fa(&mut self, x: uint32x4_t, y: uint32x4_t) -> uint32x4_t {
        self.checked(instruction!("fadd", x, y))
    }
    #[inline(always)]
    fn neg(&mut self, x: uint32x4_t) -> uint32x4_t {
        unsafe { veorq_u32(x, vdupq_n_u32(SIGN)) }
    }

    #[inline(always)]
    fn small(&mut self, v: uint32x4_t) {
        if !on(Fault::NeonNoInputCheck) {
            self.below(v, SMALL);
        }
    }
    #[inline(always)]
    fn small_xyz(&mut self, v: uint32x4_t) {
        if !on(Fault::NeonNoInputCheck) {
            let limit = self.splat(SMALL);
            let good = instruction!("facgt", limit, v);
            self.good = unsafe { vandq_u32(self.good, vorrq_u32(good, vld1q_u32(NOT_FOURTH.as_ptr()))) };
        }
    }
    #[inline(always)]
    fn fma_small(&mut self, x: uint32x4_t, y: uint32x4_t, z: uint32x4_t) -> uint32x4_t {
        Self::multiply_add(x, y, z)
    }
    #[inline(always)]
    fn fm_small(&mut self, x: uint32x4_t, y: uint32x4_t) -> uint32x4_t {
        instruction!("fmul", x, y)
    }
    #[inline(always)]
    fn fma_xyz(&mut self, x: uint32x4_t, y: uint32x4_t, z: uint32x4_t) -> uint32x4_t {
        Self::multiply_add(x, y, z)
    }
    #[inline(always)]
    fn fm_xyz(&mut self, x: uint32x4_t, y: uint32x4_t) -> uint32x4_t {
        instruction!("fmul", x, y)
    }

    #[inline(always)]
    fn fa_small(&mut self, x: uint32x4_t, y: uint32x4_t) -> uint32x4_t {
        instruction!("fadd", x, y)
    }
    #[inline(always)]
    fn abs(&mut self, x: uint32x4_t) -> uint32x4_t {
        unsafe { vbicq_u32(x, vdupq_n_u32(SIGN)) }
    }
    #[inline(always)]
    fn rsqrt_estimate(&mut self, x: uint32x4_t) -> uint32x4_t {
        let bits = self.bits(x);
        Self::root_estimate(bits)
    }
    #[inline(always)]
    fn any(&mut self, v: uint32x4_t) -> bool {
        unsafe { vmaxvq_u32(v) != 0 }
    }

    #[inline(always)]
    fn gt(&mut self, x: uint32x4_t, y: uint32x4_t) -> uint32x4_t {
        instruction!("fcmgt", x, y)
    }
    #[inline(always)]
    fn recip(&mut self, x: uint32x4_t) -> uint32x4_t {
        let x = self.bits(x);
        unsafe {
            let field = vandq_u32(vshrq_n_u32::<23>(x), vdupq_n_u32(255));
            // 253 − e, not below 0, and 255 for zero
            let exponent = vorrq_u32(vqsubq_u32(vdupq_n_u32(253), field), vandq_u32(vceqzq_u32(field), vdupq_n_u32(255)));
            let entry = Self::look_up(&RECIPROCAL, vandq_u32(vshrq_n_u32::<18>(x), vdupq_n_u32(31)));
            Self::interpolate(x, vandq_u32(x, vdupq_n_u32(SIGN)), exponent, entry)
        }
    }
    #[inline(always)]
    fn rsqrt(&mut self, x: uint32x4_t) -> uint32x4_t {
        let bits = self.bits(x);
        let e = Self::root_estimate(bits);
        let (above_one, half) = (self.splat(0x3F80_0001), self.splat(0x3F00_0000));
        let (product, halved) = (self.fm(e, x), self.fm(e, half));
        let minus = self.neg(e);
        let error = self.fma(minus, product, above_one);
        self.fma(error, halved, e)
    }
    #[inline(always)]
    fn i31_to_float(&mut self, v: uint32x4_t) -> uint32x4_t {
        convert!("scvtf {r:v}.4s, {x:v}.4s, #31", v)
    }
    #[inline(always)]
    fn to_i31(&mut self, x: uint32x4_t) -> uint32x4_t {
        convert!("fcvtzs {r:v}.4s, {x:v}.4s, #31", x)
    }
    #[inline(always)]
    fn bytes_to_float(&mut self, v: [u8; 4]) -> uint32x4_t {
        let words = unsafe {
            let bytes = vcreate_u8(u64::from(u32::from_le_bytes(v)));
            vmovl_u16(vget_low_u16(vmovl_u8(bytes)))
        };
        convert!("ucvtf {r:v}.4s, {x:v}.4s", words)
    }
}

/// Runs `f` with the NEON arithmetic. For tests: `f` must not use Rust's own
/// floating point.
pub fn scope<R>(f: impl FnOnce(&mut Neon) -> R) -> R {
    // SAFETY: the kernels and the tests keep to that.
    f(&mut unsafe { Neon::enter() })
}

/// Gives a kernel its NEON form, compiled once, with the mode set around it.
macro_rules! kernels {
    ($($(#[$text:meta])* $name:ident = $kernel:path;)*) => {$(
        $(#[$text])*
        pub fn $name(ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
            #[target_feature(enable = "neon")]
            #[inline(never)]
            fn run(ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
                // SAFETY: a kernel has no floating point besides its `Arith`,
                // and `Exact`, which it falls back to, uses integers.
                $kernel(&mut unsafe { Neon::enter() }, ls, frame, slot);
            }
            // SAFETY: NEON is part of every AArch64 target.
            unsafe { run(ls, frame, slot) }
        }
    )*};
}
kernels! {
    /// See [`vertex::unpack`].
    unpack = vertex::unpack;
    /// See [`transform::delta`].
    delta = transform::delta;
    /// See [`skinning::skin`].
    skin = skinning::skin;
    /// See [`transform::world`].
    world = transform::world;
    /// See [`transform::normal_only`].
    normal_only = transform::normal_only;
    /// See [`transform::morph`].
    morph = transform::morph;
    /// See [`transform::clip`].
    clip = transform::clip;
    /// See [`cull::cull_back`].
    cull_back = cull::cull_back;
    /// See [`vertex::write_xyz`].
    write_xyz = vertex::write_xyz;
    /// See [`vertex::binormal`].
    binormal = vertex::binormal;
    /// All of a segment. See [`crate::job_84ab28ab::process`].
    process = process_with;
}
