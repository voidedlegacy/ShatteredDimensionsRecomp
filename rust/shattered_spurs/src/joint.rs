//! What BE9F0B01 and 9FDE3AD8 share: poses, and the turning of joints.
//!
//! A pose is a header, and for each joint a flag and a transform, and then a list of
//! single numbers, the floats. The game has all of them in memory of their own, whose
//! addresses are in the header.

use crate::fault::{Fault, on};
use crate::local_store::LocalStore;
use crate::math::{Lane, SIGN, exact, gt};
use crate::single::{ONE, V3, clamp_signed, div, each, sqrt, vector};

/// Bytes of a header, and of a transform.
pub(crate) const HEADER: u32 = 0x30;
pub(crate) const TRANSFORM: u32 = 40;
/// Where a header has the first and the last joint that is there, and its flags.
pub(crate) const FIRST: u32 = 0x0C;
pub(crate) const LAST: u32 = 0x10;
pub(crate) const FLAGS: u32 = 0x14;
/// Where it has the addresses of the joints' flags, the transforms and the floats.
pub(crate) const ADDRESSES: u32 = 0x1C;
/// The flag of a pose with something in it.
pub(crate) const VALID: u16 = 2;
/// A float that nobody has set: −1000.
pub(crate) const UNSET: u32 = 0xC47A_0000;
/// Small numbers do not count: 0.0001.
pub(crate) const SMALL: u32 = 0x38D1_B717;

const PI: u32 = 0x4049_0FDA;
pub(crate) const HALF_PI: u32 = 0x3FC9_0FDA;

/// x, y, z and w.
pub(crate) type Quaternion = [u32; 4];
pub(crate) const NO_TURN: Quaternion = [0, 0, 0, ONE];

/// Where a joint is, in the space of its parent.
#[derive(Clone, Copy)]
pub(crate) struct Transform {
    pub position: V3,
    pub rotation: Quaternion,
    pub scale: V3,
}
impl Transform {
    pub fn load(ls: &LocalStore, at: u32) -> Self {
        Self { position: vector(ls, at), rotation: ls.words4(at + 12), scale: vector(ls, at + 28) }
    }
    pub fn store(&self, ls: &mut LocalStore, at: u32) {
        ls.set_words(at, &self.position);
        ls.set_words(at + 12, &self.rotation);
        ls.set_words(at + 28, &self.scale);
    }
    /// Between two of them, `w` of the way to the second.
    pub fn between<M: Lane>(a: &Self, b: &Self, w: u32) -> Self {
        let rest = M::fs(ONE, w);
        let mix = |x: V3, y: V3| each(|k| M::fma(rest, x[k], M::fm(w, y[k])));
        Self {
            position: mix(a.position, b.position),
            rotation: slerp::<M>(a.rotation, b.rotation, w),
            scale: mix(a.scale, b.scale),
        }
    }
}

/// Sine of x, and with `quarters` = 1 its cosine: by the nearest multiple of π/2, and a
/// polynomial for the rest.
fn wave<M: Lane>(x: u32, quarters: u32) -> u32 {
    let turns = M::fm(x, 0x3F22_F983); // 2/π
    let nearest = exact::to_i32(M::fa(turns, turns & SIGN | 0x3F00_0000));
    let count = exact::from_i32(nearest);
    // π/2 in two parts.
    let r = M::fnms(count, 0x33A2_2168, M::fnms(count, 0x3FC9_0FD9, x));
    let z = M::fm(r, r);
    let quarter = (nearest as u32).wrapping_add(quarters);
    let v = if quarter & 1 == 0 {
        let p = M::fma(M::fma(z, 0xB94C_8C6D, 0x3C08_8342), z, 0xBE2A_AAA1);
        M::fma(p, M::fm(z, r), r)
    } else {
        let p = M::fma(M::fma(z, 0xBAB2_4992, 0x3D2A_A035), z, 0xBEFF_FFDF);
        M::fma(p, z, ONE)
    };
    if quarter & 2 != 0 { v ^ SIGN } else { v }
}
pub(crate) fn sin<M: Lane>(x: u32) -> u32 {
    wave::<M>(x, 0)
}
pub(crate) fn cos<M: Lane>(x: u32) -> u32 {
    wave::<M>(x, 1)
}
/// The angle with this cosine.
pub(crate) fn acos<M: Lane>(cosine: u32) -> u32 {
    let c = cosine & !SIGN;
    let horner = |factors: [u32; 4]| {
        let [first, rest @ ..] = factors;
        rest.into_iter().fold(first, |sum, factor| M::fma(sum, c, factor))
    };
    let square = M::fm(c, c);
    let low = horner([0xBD4D_8392, 0x3DB6_3A9E, 0xBE5B_BFCA, HALF_PI]);
    let high = horner([0xBAA5_7A2C, 0x3BDA_90C5, 0xBC8B_FC66, 0x3CFD_10F8]);
    let p = M::fma(high, M::fm(square, square), low);
    let root = sqrt::<M>(M::fs(ONE, c));
    if cosine & SIGN != 0 { M::fnms(root, p, PI) } else { M::fm(root, p) }
}
/// The angle π − `angle`.
pub(crate) fn other_half<M: Lane>(angle: u32) -> u32 {
    M::fs(PI, angle)
}

/// Turns from `a` to `b` by the shorter way, `w` of it.
pub(crate) fn slerp<M: Lane>(a: Quaternion, mut b: Quaternion, w: u32) -> Quaternion {
    let mut cosine = M::fma(b[3], a[3], M::fma(b[2], a[2], M::fma(b[0], a[0], M::fm(b[1], a[1]))));
    if gt(SMALL | SIGN, cosine) && !on(Fault::SlerpLongWay) {
        cosine ^= SIGN;
        b = b.map(|x| x ^ SIGN);
    }
    let rest = M::fs(ONE, w);
    let [of_a, of_b] = if gt(M::fs(ONE, cosine), SMALL) && !on(Fault::SlerpLinear) {
        let angle = acos::<M>(cosine);
        let whole = sin::<M>(angle);
        [rest, w].map(|part| div::<M>(sin::<M>(M::fm(angle, part)), whole))
    } else {
        [rest, w]
    };
    let mut turn = [0, 1, 2, 3].map(|k: usize| M::fma(of_a, a[k], M::fm(of_b, b[k])));
    if !on(Fault::SlerpUnclamped) {
        // Of the four, only this one.
        turn[3] = clamp_signed(turn[3]);
    }
    turn
}
/// a · b.
pub(crate) fn product<M: Lane>([ax, ay, az, aw]: Quaternion, [bx, by, bz, bw]: Quaternion) -> Quaternion {
    [
        M::fnms(az, by, M::fma(ay, bz, M::fma(aw, bx, M::fm(ax, bw)))),
        M::fma(bx, az, M::fma(bw, ay, M::fms(aw, by, M::fm(ax, bz)))),
        M::fma(bw, az, M::fnms(bx, ay, M::fma(aw, bz, M::fm(ax, by)))),
        M::fnms(bz, az, M::fnms(ay, by, M::fms(aw, bw, M::fm(ax, bx)))),
    ]
}
