//! Between the packed and the unpacked form of vertices, and into the output.

use crate::fault::{Fault, on};
use crate::job_84ab28ab::{Frame, Slot, features};
use crate::local_store::{LocalStore, Quad, a16};
use crate::math::{Arith, Exact, SIGN};
use crate::transform::groups;

/// Unpacks normals, and tangents, from 11:11:10 bits.
pub fn unpack<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    /// No result is out of range: the inputs are below 1.
    #[inline(always)]
    fn group<A: Arith>(a: &mut A, packed: Quad) -> [Quad; 3] {
        let v = a.load(packed);
        let top = a.splat(0xFFE0_0000);
        let (x, y) = (a.shl::<21>(v), a.shl::<10>(v));
        let y = a.and(y, top);
        let top = a.splat(0xFFC0_0000);
        let z = a.and(v, top);
        let scale = if on(Fault::UnpackScale) { 0x3F80_0000 } else { 0x3F80_1002 };
        [(x, scale, 0x3A00_1002), (y, scale, 0x3A00_1002), (z, 0x3F80_2008, 0x3A80_2008)].map(|(v, scale, half)| {
            let v = a.i31_to_float(v);
            let (scale, half) = (a.splat(scale), a.splat(half));
            let (scale, half) = (a.float(scale), a.float(half));
            let v = a.fma_small(v, scale, half);
            let v = a.bits(v);
            a.store(v)
        })
    }
    if frame.features & features::ANY_UNPACK == 0 || frame.features & features::DIRECTIONS == 0 {
        return;
    }
    let n = slot.count;
    let arrays = if frame.has(features::TANGENT) { 2 } else { 1 };
    for array in 0..arrays {
        let from = slot.vertices + 12 * n + 4 * n * array;
        for at in groups(n) {
            let out = group(a, ls.quad(from + at / 3));
            ls.set_group(frame.directions + 12 * n * array + at, out);
        }
    }
    if frame.has(features::TANGENT) {
        slot.handedness = slot.vertices + 20 * n;
    }
}

/// Positions alone, 12 bytes each. Starts at the buffer, not at what is used of it.
pub fn pack_pos(ls: &mut LocalStore, _: &Frame, slot: &mut Slot) {
    let mut to = slot.out_vertices + if on(Fault::PackPositionsAtUsed) { slot.used_vertices } else { 0 };
    for at in groups(slot.count) {
        let [x, y, z] = ls.group(slot.positions + at);
        for k in [0, 4, 8, 12] {
            set_vector(ls, to, [&x, &y, &z], k);
            to += 12;
        }
    }
}

/// Three words from the same place of three quads.
#[inline(always)]
fn set_vector(ls: &mut LocalStore, to: u32, quads: [&Quad; 3], k: usize) {
    for (i, quad) in quads.into_iter().enumerate() {
        ls.set_raw_word(to + 4 * i as u32, [quad[k], quad[k + 1], quad[k + 2], quad[k + 3]]);
    }
}
/// The four words of a quad, `stride` apart.
#[inline(always)]
fn scatter(ls: &mut LocalStore, to: u32, stride: u32, quad: &Quad) {
    for k in 0..4 {
        let i = 4 * k as usize;
        ls.set_raw_word(to + stride * k, [quad[i], quad[i + 1], quad[i + 2], quad[i + 3]]);
    }
}

/// Packs directions into 11:11:10 bits.
#[inline(always)]
fn pack<A: Arith>(a: &mut A, [x, y, z]: [A::F; 3]) -> A::U {
    a.small3([x, y, z]);
    let mut scaled = |v: A::F, scale: u32, minus_half: u32| {
        let (scale, minus_half) = (a.splat(scale), a.splat(minus_half));
        let (scale, minus_half) = (a.float(scale), a.float(minus_half));
        let v = a.fma_small(scale, v, minus_half);
        a.to_i31(v)
    };
    let scale = if on(Fault::PackScale) { 0x3F80_0000 } else { 0x3F7F_E000 };
    let (x, y) = (scaled(x, scale, 0xBA00_0000), scaled(y, scale, 0xBA00_0000));
    let z = scaled(z, 0x3F7F_C000, 0xBA80_0000);
    let (middle, top) = (a.splat(0x3F_F800), a.splat(0xFFC0_0000));
    let (x, y, z) = (a.shr::<21>(x), a.shr::<10>(y), a.and(z, top));
    let y = a.and(y, middle);
    let xy = a.or(x, y);
    a.or(xy, z)
}

/// Positions into the output, and the directions if the job changed them.
pub fn write_xyz<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    #[inline(always)]
    fn group<A: Arith>(a: &mut A, direction: [Quad; 3]) -> Quad {
        let v = a.vectors(direction);
        let packed = pack(a, v);
        a.store(packed)
    }
    let (stride, n) = (frame.stride, slot.count);
    let arrays = match frame.features {
        f if f & features::ANY_REPACK == 0 || f & features::DIRECTIONS == 0 => 0,
        f if f & features::TANGENT == 0 => 1,
        _ => 2,
    };
    let mut to = slot.out_vertices + slot.used_vertices;
    for at in groups(n) {
        let [x, y, z] = ls.group(slot.positions + at);
        for k in 0..4 {
            set_vector(ls, to + stride * k, [&x, &y, &z], 4 * k as usize);
        }
        for array in 0..arrays {
            let direction = ls.group(frame.directions + 12 * n * array + at);
            let mut out = group(a, direction);
            if !a.exact() {
                out = group(&mut Exact::new(), direction);
            }
            scatter(ls, to + 12 + 4 * array, stride, &out);
        }
        to += 4 * stride;
    }
}

/// Copies the attributes the job did not change from the source.
pub fn passthrough(ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    let (stride, n) = (frame.stride, slot.count);
    let out = slot.out_vertices + slot.used_vertices;
    let copy = |ls: &mut LocalStore, from: u32, offset: u32| {
        for v in (0..n).step_by(4) {
            let quad = ls.quad(from + 4 * v);
            scatter(ls, out + offset + stride * v, stride, &quad);
        }
    };
    let repacked = frame.features & features::ANY_REPACK != 0 && !on(Fault::CopyOverPacked);
    let mut from = slot.vertices + a16(12 * n);
    let mut offset = 12;
    if frame.attributes & 2 != 0 {
        if frame.has(features::NORMAL) {
            if !repacked {
                copy(ls, from, offset);
            }
            offset = 16;
        }
        from += a16(4 * n);
    }
    if frame.attributes & 4 != 0 {
        if frame.has(features::TANGENT) {
            if !repacked {
                copy(ls, from, offset);
            }
            offset += 8;
        }
        from += a16(4 * n) + a16(n);
    }
    if frame.attributes & 0x10 != 0 {
        if frame.has(features::COLOR) {
            copy(ls, from, offset);
            offset += 4;
        }
        from += a16(4 * n);
    }
    if !frame.has(features::UV) {
        return;
    }
    let mut resume = None;
    for set in 0..frame.uv_sets() {
        if set == frame.replaced_uv && frame.has_replacement_uv {
            // From here on every set comes from the replacement stream.
            resume = Some(from + 4 * n);
            from = slot.replacement_uv;
        } else if let (true, Some(source)) = (on(Fault::ReplacementUvOnce), resume.take()) {
            from = source;
        }
        if frame.outputs_uv(set) {
            copy(ls, from, offset);
            offset += 4;
        }
        from += 4 * n;
    }
}

/// The cross product of normal and tangent, into the output.
pub fn binormal<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    #[inline(always)]
    fn group<A: Arith>(a: &mut A, normal: [Quad; 3], tangent: [Quad; 3], left: [u8; 4]) -> Quad {
        let n = a.vectors(normal);
        let t = a.vectors(tangent);
        a.small3(n);
        a.small3(t);
        let mut flips = [0; 16];
        if !on(Fault::BinormalNoHandedness) {
            [flips[0], flips[4], flips[8], flips[12]] = left.map(|byte| byte & 0x80);
        }
        let flips = a.load(flips);
        let cross = [(1, 2), (2, 0), (0, 1)].map(|(j, k)| {
            let other = a.fm_small(n[k], t[j]);
            let other = a.neg(other);
            let v = a.fma_small(n[j], t[k], other);
            let v = a.bits(v);
            let v = a.xor(v, flips);
            a.float(v)
        });
        let packed = pack(a, cross);
        a.store(packed)
    }
    const _: () = assert!(SIGN == 0x80 << 24, "the top bit of a handedness byte becomes the sign");
    let (stride, n) = (frame.stride, slot.count);
    let mut to = slot.out_vertices + slot.used_vertices + 0x14;
    for at in groups(n) {
        let (normal, tangent) = (ls.group(frame.directions + at), ls.group(frame.directions + 12 * n + at));
        let left = [0, 1, 2, 3].map(|k| ls.byte(slot.handedness + at / 12 + k));
        let mut out = group(a, normal, tangent, left);
        if !a.exact() {
            out = group(&mut Exact::new(), normal, tangent, left);
        }
        scatter(ls, to, stride, &out);
        to += 4 * stride;
    }
}
