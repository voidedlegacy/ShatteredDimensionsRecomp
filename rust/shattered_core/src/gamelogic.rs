//! Small helpers of GameLogic.sprx, on plain values, and how all of its code
//! loads and stores singles.

use crate::float;
use crate::guest::GuestMemory;

/// Bit 1 of a flag word (guest `0x3075D284`).
pub const fn flag_bit_one(flags: u16) -> bool {
    flags & 2 != 0
}

const F32_QUIET: u32 = 0x0040_0000;

/// Whether these `f32` bits are a NaN.
pub const fn is_nan_bits(single: u32) -> bool {
    single & 0x7FFF_FFFF > 0x7F80_0000
}

/// The `f64` a single-precision load leaves in a register, as bits.
///
/// Every number converts exactly. A NaN keeps its sign and payload and comes out
/// quiet, which is what the recompiled code does on the hosts it runs on (a real
/// PPU would keep a signalling NaN signalling). Spelt out in integers because
/// Rust leaves the bits of a converted NaN open.
pub const fn widen_single(single: u32) -> u64 {
    if is_nan_bits(single) {
        let sign = (single as u64 >> 31) << 63;
        let payload = ((single | F32_QUIET) as u64 & 0x007F_FFFF) << 29;
        sign | 0x7FF0_0000_0000_0000 | payload
    } else {
        (f32::from_bits(single) as f64).to_bits()
    }
}

/// Loads a single.
pub fn read_single(memory: &impl GuestMemory, address: u32) -> f64 {
    f64::from_bits(widen_single(memory.read_u32(address)))
}

/// Stores a single.
pub fn write_single(memory: &impl GuestMemory, address: u32, value: f64) {
    memory.write_u32(address, float::narrow(value));
}

/// Copies a single that is loaded and stored at once: it arrives bit for bit.
///
/// Storing a single undoes loading it on a PPU, whatever it is. In the
/// recompiled code that only holds if the store comes right after the load. If
/// there is another store between the two, a signalling NaN arrives quiet: use
/// [`read_single`] and [`write_single`] there. No camera or button has one, but
/// this way there is no difference at all.
pub fn copy_single(memory: &impl GuestMemory, to: u32, from: u32) {
    memory.write_u32(to, memory.read_u32(from));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_bit_one_for_every_word() {
        for flags in 0..=u16::MAX {
            assert_eq!(flag_bit_one(flags), (flags >> 1) % 2 == 1);
        }
    }

    #[test]
    fn widening_numbers_is_exact() {
        for single in [0.0f32, -0.0, 1.0, -1.5, f32::MIN_POSITIVE, 1e-45, -1e-45, f32::MAX, f32::INFINITY, f32::NEG_INFINITY] {
            let wide = f64::from_bits(widen_single(single.to_bits()));
            assert_eq!(wide.to_bits(), f64::from(single).to_bits());
            assert_eq!(wide as f32, single);
        }
        assert_eq!(widen_single(0x8000_0000), 0x8000_0000_0000_0000); // -0
        assert_eq!(widen_single(0x0000_0001), 0x36A0_0000_0000_0000); // smallest subnormal
    }

    #[test]
    fn widening_a_nan_keeps_sign_and_payload_and_quiets_it() {
        assert_eq!(widen_single(0x7FC0_0000), 0x7FF8_0000_0000_0000);
        assert_eq!(widen_single(0xFFC0_0001), 0xFFF8_0000_2000_0000);
        assert_eq!(widen_single(0x7F80_0001), 0x7FF8_0000_2000_0000); // signalling
        assert_eq!(widen_single(0xFFBF_FFFF), 0xFFFF_FFFF_E000_0000);
        assert!(!is_nan_bits(0x7F80_0000) && !is_nan_bits(0xFF80_0000));
    }
}
