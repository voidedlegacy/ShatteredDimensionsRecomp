//! Render state: what a draw changes for itself, and how it is put back.
//!
//! Part of it goes to the RSX at once. The rest are constants for fragment programs:
//! they are kept in a block here, and a job for each draw takes what its program uses.

use crate::command_writer::{Writer, method};
use crate::fault::{Fault, on};
use crate::host::Host;
use crate::math::{exact, gt, recip};
use crate::transfer::Error;
use crate::vector::{ONE, exact_div};

/// Vectors in the constant block.
pub(crate) const CONSTANTS: usize = 141;
/// Colors that a draw can have of its own.
pub(crate) const COLORS: u32 = 4;
const TEXTURE_MATRICES: usize = 6;

/// Numbers of constants. The game names none of them: these names are guesses.
mod constant {
    pub const TINT: usize = 16;
    pub const FIRST_COLOR: usize = 9;
    pub const AMBIENT: usize = 54;
    pub const OVERLAY: usize = 56;
    pub const FACTORS: usize = 57;
    pub const LEVEL: usize = 58;
    pub const FADE: usize = 62;
    pub const ALPHA: usize = 76;
}
/// Numbers of vertex constants.
const VERTEX_FACTOR: u32 = 23;
const VERTEX_VECTORS: u32 = 40;
const VERTEX_TEXTURE_MATRIX: u32 = 44;

/// Flags of a draw's state.
mod flag {
    pub const MATERIAL: u32 = 1;
    pub const VECTORS: u32 = 2;
    pub const TEXTURES: u32 = 4;
    pub const AMBIENT: u32 = 8;
    pub const TINT: u32 = 0x10;
    pub const FADE: u32 = 0x20;
    pub const NO_COLOR: u32 = 0x40;
    pub const NO_DEPTH_WRITE: u32 = 0x80;
    pub const ALL_CHANNELS: u32 = 0x100;
}
/// Bits of a material's mask: four colors, six matrices, and these.
mod material {
    pub const COLORS: u32 = 0xF;
    pub const FIRST_MATRIX: u32 = 0x10;
    pub const ALPHA: u32 = 0x1000;
    pub const LEVEL: u32 = 0x2000;
    pub const FACTOR: [u32; 2] = [0x4000, 0x8000];
    pub const OVERLAY: u32 = 0x1_0000;
}
/// Bits of the two words of flags for all draws.
const ALPHA_IN_CONSTANT: u32 = 8;
const HAS_VERTEX_FACTOR: u32 = 0x400;
const NO_DEPTH_TEST: u32 = 0x200;
const NO_DEPTH_WRITE: u32 = 0x400;
const DEPTH_TEST_ON: u32 = 0x800;
const NO_COLOR: u32 = 0x8_0000;
/// The bit of the defaults that allows constant 58.
const HAS_LEVEL: u32 = 0x400_0000;

/// Blend mode that leaves everything as it is.
const KEEP_BLEND: u32 = 5;
const RED_GREEN_BLUE: u32 = 0x0001_0101;
const ALL_CHANNELS: u32 = 0x0101_0101;

const BLEND_ENABLE: u32 = method(1, 0x0310);
const BLEND_FACTORS: u32 = method(2, 0x0314);
const BLEND_EQUATION: u32 = method(1, 0x0320);
const COLOR_MASK: u32 = method(1, 0x0324);
const ALPHA_ENABLE: u32 = method(1, 0x0304);
const ALPHA_FUNCTION: u32 = method(2, 0x0308);
const DEPTH_FUNCTION: u32 = method(1, 0x0A6C);
const DEPTH_WRITE: u32 = method(1, 0x0A70);
const DEPTH_TEST: u32 = method(1, 0x0A74);
const LESS_OR_EQUAL: u32 = 0x203;
const GREATER_OR_EQUAL: u32 = 0x206;
const ALWAYS: u32 = 0x207;

/// Bytes of an entry in a draw's list of textures: unit, filter, and the texture at +4.
pub(crate) const TEXTURE_ENTRY: u32 = 32;
/// How a texture goes on at its edges.
const TEXTURE_WRAPS: u32 = 0x3_0303;
pub(crate) const SHADOW_WRAPS: u32 = 0x3_0505;

/// Selects the texture at `at` for a unit.
pub(crate) fn set_texture<T: Host>(out: &mut Writer<T>, unit: u32, texture: u32, wraps: u32) -> Result<(), Error> {
    let of_unit = |count, start: u32| method(count, start + 32 * unit);
    let levels = u32::from(out.ls.byte(texture + 1)) & 0xF;
    out.emit(&[of_unit(1, 0x1A0C), 1 << 31 | levels << 15])?;
    out.emit(&[of_unit(1, 0x1A08), wraps])?;
    out.emit(&[of_unit(1, 0x1A14), 0x0206_2000])?;
    let byte = |k| u32::from(out.ls.byte(texture + k));
    let format = byte(1) << 16 | byte(0) << 8 | byte(2) << 4 | 8 | byte(3) << 2 | (byte(14) + 1);
    let size = u32::from(out.ls.half(texture + 12)) << 20 | out.ls.word(texture + 16);
    let [remap, image, offset] = [4, 8, 20].map(|k| out.ls.word(texture + k));
    out.emit(&[
        of_unit(2, 0x1A00), offset, format, of_unit(1, 0x1A18), image, method(1, 0x1840 + 4 * unit), size, of_unit(1, 0x1A10), remap,
    ])
}

/// The state between draws.
pub(crate) struct RenderState {
    pub constants: [[u32; 4]; CONSTANTS],
    /// Texture matrices that are not the identity.
    changed: [bool; TEXTURE_MATRICES],
    /// Two words of flags for all draws.
    flags: [u32; 2],
    /// Where the defaults are.
    defaults: u32,
    /// The surface wants the alpha reference as a half.
    half_alpha: bool,
}

impl RenderState {
    pub fn new(constants: [[u32; 4]; CONSTANTS], flags: [u32; 2], defaults: u32, half_alpha: bool) -> Self {
        Self { constants, changed: [false; TEXTURE_MATRICES], flags, defaults, half_alpha }
    }

    fn blend<T: Host>(&self, out: &mut Writer<T>, mode: u32) -> Result<(), Error> {
        const ADD: u32 = 0x8006;
        const REVERSE_SUBTRACT: u32 = 0x800B;
        const ALPHA: u32 = 0x302;
        const ONE_MINUS_ALPHA: u32 = 0x303;
        let (enable, source, destination, equation) = match mode {
            0 => (0, 1, 0, ADD),
            1 => (1, ALPHA, ONE_MINUS_ALPHA, ADD),
            2 => (1, ALPHA, 1, ADD),
            3 => (1, ALPHA, 1, REVERSE_SUBTRACT),
            4 => (1, 1, 1, ADD),
            _ => return Ok(()),
        };
        let twice = |v: u32| v << 16 | v; // for colors and for alpha
        out.emit(&[BLEND_ENABLE, enable])?;
        out.emit(&[BLEND_FACTORS, twice(source), twice(destination)])?;
        out.emit(&[BLEND_EQUATION, twice(equation)])
    }
    fn depth<T: Host>(&self, out: &mut Writer<T>, test: bool, write: bool) -> Result<(), Error> {
        if test {
            out.emit(&[DEPTH_FUNCTION, LESS_OR_EQUAL])?;
            out.emit(&[DEPTH_TEST, 1])?;
            out.emit(&[DEPTH_WRITE, write.into()])
        } else if write {
            // The RSX only writes if it tests.
            out.emit(&[DEPTH_TEST, 1])?;
            out.emit(&[DEPTH_WRITE, 1])?;
            out.emit(&[DEPTH_FUNCTION, ALWAYS])
        } else {
            out.emit(&[DEPTH_FUNCTION, LESS_OR_EQUAL])?;
            out.emit(&[DEPTH_TEST, 0])?;
            out.emit(&[DEPTH_WRITE, 0])
        }
    }
    /// The alpha test, or what a program needs for its own.
    fn alpha<T: Host>(&mut self, out: &mut Writer<T>, reference: u32) -> Result<(), Error> {
        if self.flags[0] & ALPHA_IN_CONSTANT != 0 {
            const MOST: u32 = 0x437F_0000; // 255
            self.constants[constant::ALPHA] = [0, exact_div(exact::from_u32(reference), MOST), 0, 0];
            return Ok(());
        }
        if reference == 0 {
            out.emit(&[ALPHA_FUNCTION, ALWAYS, 0])?;
            return out.emit(&[ALPHA_ENABLE, 0]);
        }
        const PART: u32 = 0x3B80_8080; // 1 / 255, cut
        let reference = if self.half_alpha { half(exact::fm(exact::from_u32(reference), PART)) } else { reference };
        out.emit(&[ALPHA_FUNCTION, GREATER_OR_EQUAL, reference])?;
        out.emit(&[ALPHA_ENABLE, 1])
    }
    /// Two columns of a texture matrix, or of the identity.
    fn texture_matrix<T: Host>(&mut self, out: &mut Writer<T>, i: usize, matrix: Option<u32>) -> Result<(), Error> {
        if matrix.is_none() && !self.changed[i] {
            return Ok(());
        }
        let columns: [u32; 8] = match matrix {
            Some(at) => std::array::from_fn(|k| out.ls.word(at + 16 * (k as u32 % 4) + 4 * (k as u32 / 4))),
            None => [ONE, 0, 0, 0, 0, ONE, 0, 0],
        };
        out.vertex_constants(VERTEX_TEXTURE_MATRIX + 2 * i as u32, &columns)?;
        self.changed[i] = matrix.is_some();
        Ok(())
    }
    fn factors<T>(&mut self, out: &Writer<T>, of: [u32; 2]) {
        let scale = [0x3C, 0x40].map(|at| out.ls.word(self.defaults + at));
        self.constants[constant::FACTORS] = [exact::fm(of[0], scale[0]), exact::fm(of[1], scale[1]), 0, 0];
    }
    /// The second word of flags, with those of the draw's own.
    fn second_flags(&self, own: u32) -> u32 {
        let mut flags = self.flags[1];
        if own & flag::NO_DEPTH_WRITE != 0 {
            flags |= NO_DEPTH_WRITE;
        }
        if own & flag::NO_COLOR != 0 {
            flags |= NO_COLOR;
        }
        flags
    }

    /// Sets the state at `at` in a draw record. `textures` is where the draw has a list of
    /// them, and how many there are.
    pub fn set<T: Host>(&mut self, out: &mut Writer<T>, at: u32, textures: (u32, u32)) -> Result<(), Error> {
        let defaults = self.defaults;
        let own = out.ls.word(at);
        let flags = self.second_flags(own);
        let blend = out.ls.word(at + 4);
        if blend != KEEP_BLEND {
            self.blend(out, blend)?;
        }
        if flags & DEPTH_TEST_ON != 0 {
            out.emit(&[DEPTH_TEST, 1])?;
        }
        if flags & (NO_DEPTH_TEST | NO_DEPTH_WRITE) != 0 {
            self.depth(out, flags & NO_DEPTH_TEST == 0, flags & NO_DEPTH_WRITE == 0)?;
        }
        if self.flags[0] & HAS_VERTEX_FACTOR != 0 {
            const SCALE: u32 = 0x3A9D_4951; // 0.0012
            let x = out.ls.word(at + 0x230);
            let [scale, second, third] = [0x14, 0x18, 0x1C].map(|k| out.ls.word(defaults + k));
            let first = exact::fm(exact::fm(x, exact::fm(x, scale)), SCALE);
            out.vertex_constants(VERTEX_FACTOR, &[first, second, third, 0])?;
        }
        if flags & NO_COLOR != 0 {
            out.emit(&[COLOR_MASK, 0])?;
        }
        if own & flag::VECTORS != 0 {
            let vectors: [u32; 16] = std::array::from_fn(|k| out.ls.word(at + 0x1EC + 4 * k as u32));
            out.vertex_constants(VERTEX_VECTORS, &vectors)?;
        }
        if own & flag::MATERIAL != 0 {
            self.set_material(out, at)?;
        }
        if own & flag::TEXTURES != 0 {
            for entry in (textures.0..).step_by(TEXTURE_ENTRY as usize).take(textures.1 as usize) {
                let [unit, wrap] = [0, 1].map(|k| u32::from(out.ls.byte(entry + k)));
                let wraps = if on(Fault::TextureWrapsLikeShadow) { SHADOW_WRAPS } else { TEXTURE_WRAPS };
                set_texture(out, unit, entry + 4, wrap << 20 | wraps)?;
            }
        }
        if own & flag::AMBIENT != 0 {
            self.constants[constant::AMBIENT] = [0; 4];
        }
        if own & flag::TINT != 0 {
            self.constants[constant::TINT] = out.ls.words4(at + 0x244);
        }
        if own & flag::FADE != 0 {
            self.constants[constant::FADE] = out.ls.words4(at + 0x254);
        }
        if own & flag::ALL_CHANNELS != 0 {
            out.emit(&[COLOR_MASK, ALL_CHANNELS])?;
        }
        Ok(())
    }
    fn set_material<T: Host>(&mut self, out: &mut Writer<T>, at: u32) -> Result<(), Error> {
        let defaults = self.defaults;
        let mask = out.ls.word(at + 0x1E8);
        for i in 0..out.ls.word(defaults + 4).min(COLORS) {
            if mask >> i & 1 != 0 {
                let bias = out.ls.word(defaults + 0x24 + 4 * i);
                let mut color = out.ls.words4(at + 8 + 16 * i);
                for v in &mut color[..3] {
                    *v = exact::fa(exact::fa(*v, *v), bias);
                    if gt(ONE, *v) && !on(Fault::ColorsNotLinear) {
                        *v = to_linear(*v);
                    }
                }
                self.constants[constant::FIRST_COLOR + i as usize] = color;
            }
        }
        for i in 0..TEXTURE_MATRICES {
            if mask & material::FIRST_MATRIX << i != 0 {
                self.texture_matrix(out, i, Some(at + 0x48 + 64 * i as u32))?;
            }
        }
        if mask & material::ALPHA != 0 {
            let reference = out.ls.word(at + 0x1D8);
            self.alpha(out, reference)?;
        }
        if mask & material::LEVEL != 0 && out.ls.word(defaults) & HAS_LEVEL != 0 {
            self.constants[constant::LEVEL] = [out.ls.word(at + 0x1DC), 0, 0, 0];
        }
        if mask & (material::FACTOR[0] | material::FACTOR[1]) != 0 {
            let of = [0, 1].map(|k| {
                let own = mask & material::FACTOR[k] != 0;
                out.ls.word(if own { at + 0x1E0 } else { defaults + 0x34 } + 4 * k as u32)
            });
            self.factors(out, of);
        }
        if mask & material::OVERLAY != 0 {
            self.constants[constant::OVERLAY] = out.ls.words4(at + 0x1C8);
        }
        Ok(())
    }

    /// Puts back what [`RenderState::set`] has changed for the same draw.
    pub fn restore<T: Host>(&mut self, out: &mut Writer<T>, at: u32) -> Result<(), Error> {
        let defaults = self.defaults;
        let own = out.ls.word(at);
        let flags = self.second_flags(own);
        if !matches!(out.ls.word(at + 4), 0 | KEEP_BLEND) {
            self.blend(out, 0)?;
        }
        if flags & (NO_DEPTH_TEST | NO_DEPTH_WRITE) != 0 {
            self.depth(out, true, true)?;
        }
        if flags & NO_COLOR != 0 {
            out.emit(&[COLOR_MASK, RED_GREEN_BLUE])?;
        }
        if own & flag::MATERIAL != 0 {
            let mask = out.ls.word(at + 0x1E8);
            if mask & material::COLORS != 0 {
                for i in 0..out.ls.word(defaults + 4).min(COLORS) {
                    self.constants[constant::FIRST_COLOR + i as usize] = out.ls.words4(defaults + 0x44 + 16 * i);
                }
            }
            for i in 0..TEXTURE_MATRICES {
                if mask & material::FIRST_MATRIX << i != 0 && !on(Fault::TextureMatrixStays) {
                    self.texture_matrix(out, i, None)?;
                }
            }
            if mask & material::ALPHA != 0 {
                let reference = out.ls.word(defaults + 8);
                self.alpha(out, reference)?;
            }
            if mask & material::LEVEL != 0 && out.ls.word(defaults) & HAS_LEVEL != 0 {
                self.constants[constant::LEVEL] = [out.ls.word(defaults + 0x20), 0, 0, 0];
            }
            if mask & (material::FACTOR[0] | material::FACTOR[1]) != 0 {
                let of = [0x34, 0x38].map(|at| out.ls.word(defaults + at));
                self.factors(out, of);
            }
            if mask & material::OVERLAY != 0 {
                self.constants[constant::OVERLAY] = out.ls.words4(defaults + 0x84);
            }
        }
        if own & flag::AMBIENT != 0 && !on(Fault::AmbientStaysOff) {
            self.constants[constant::AMBIENT] = out.ls.words4(at + 0x234);
        }
        if own & flag::ALL_CHANNELS != 0 {
            out.emit(&[COLOR_MASK, RED_GREEN_BLUE])?;
        }
        Ok(())
    }
}

/// x to the power 2.2: from the colors of a screen to amounts of light. The steps are
/// those of the original, 2 to the power 2.2 · log2(x), so that the bits are, too.
fn to_linear(x: u32) -> u32 {
    use exact::{fa, fm, fma};
    const MINUS: u32 = 0x8000_0000;
    if x & 0x7F80_0000 == 0 {
        return 0;
    }
    // x = m · 2^e with m from √½ to √2.
    let m = x & 0x7F_FFFF | 0x3F00_0000;
    let is_low = gt(0x3F35_04F3, m);
    let m = if is_low { fa(m, m) } else { m };
    let e = (x >> 23 & 255) as i32 - 126 - i32::from(is_low);
    // The logarithm, as a series in q = (m − 1) / (m + 1).
    let (above, below) = (fa(m, ONE), fa(m, ONE ^ MINUS));
    let r = recip(above);
    let q = fm(below, r);
    let error = fma(above ^ MINUS, r, 0x3F80_0001);
    let q = fma(error, q, q);
    let z = fm(q, q);
    let series = fma(fma(z, 0x3E99_0214, 0x3ECC_AE10), z, 0x3F2A_AABF);
    let rest = fm(fm(q, fma(series, z, below ^ MINUS)), 0x3FB8_AA3B);
    let rest = fma(below, 0x32A5_705F, rest);
    let log = fa(fma(below, 0x3FB8_AA3A, exact::from_i32(e)), rest);
    let y = fm(log, 0x400C_CCCC);
    // 2^y = 2^n · 2^−f.
    let up = if y >> 31 != 0 { 0 } else { 0x3F7F_FFFF };
    let n = exact::to_i32(fa(y, up));
    let f = fm(fa(exact::from_i32(n), y ^ MINUS), 0x3F31_7217);
    let square = fm(f, f);
    let high = fma(f, fma(f, fma(f, 0xB914_2E40, 0x3AAE_4F6F), 0xBC08_026D), 0x3D2A_A0E5);
    let low = fma(f, fma(f, fma(f, 0xBE2A_AA4F, 0x3EFF_FFFD), 0xBF80_0000), ONE);
    let power = fma(fm(square, square), high, low);
    let scale = (n.wrapping_add(126) as u32) << 23;
    if gt(0xC2FC_0000, y) {
        0
    } else if gt(y, 0x4300_FFFF) {
        0x7FFF_FFFF
    } else {
        fm(power, fa(scale, scale))
    }
}

/// The number as a half, rounded to the nearest. Too large is the largest.
fn half(x: u32) -> u32 {
    let (sign, exponent, fraction) = (x >> 16 & 0x8000, (x >> 23 & 255) as i32 - 112, x & 0x7F_FFFF);
    let round = if on(Fault::HalfNotRounded) { 0 } else { 0x1000 };
    match exponent {
        1..=30 => (sign | (fraction + round) >> 13 | (exponent as u32) << 10) & 0xFFFF,
        31.. => (sign | 0x7BFF) & 0xFBFF,
        -10..=0 => sign | ((fraction | 0x80_0000) >> (1 - exponent)).wrapping_add(round) >> 13,
        _ if exponent == -112 => 0,
        _ => sign,
    }
}
