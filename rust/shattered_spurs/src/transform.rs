//! Positions and directions through matrices: `delta`, `world`, `normal_only`,
//! `morph` and `clip`.

use crate::fault::{Fault, on};
use crate::job_84ab28ab::{Frame, Slot, cull_flags, features};
use crate::local_store::{LocalStore, Quad};
use crate::math::{Arith, Exact, SIGN};

/// The factor of x, of y, of z, and the translation.
pub type Matrix = [[u32; 4]; 4];
/// Every number of a matrix in all four lanes.
type Wide<A> = [[<A as Arith>::F; 4]; 4];

/// Position + delta.
pub fn delta<A: Arith>(a: &mut A, ls: &mut LocalStore, _: &Frame, slot: &mut Slot) {
    #[inline(always)]
    fn group<A: Arith>(a: &mut A, position: [Quad; 3], delta: [Quad; 3]) -> [Quad; 3] {
        [0, 1, 2].map(|k| {
            let (x, d) = (a.load(position[k]), a.load(delta[k]));
            let (x, d) = (a.float(x), a.float(d));
            let sum = if on(Fault::DeltaSubtracted) { a.fs(x, d) } else { a.fa(x, d) };
            let sum = a.bits(sum);
            a.store(sum)
        })
    }
    for at in groups(slot.count) {
        let (x, d) = (ls.group(slot.positions + at), ls.group(slot.deltas + at));
        let mut out = group(a, x, d);
        if !a.exact() {
            out = group(&mut Exact::new(), x, d);
        }
        ls.set_group(slot.positions + at, out);
    }
}

/// The offsets of the groups of four vectors, 48 bytes each.
#[inline(always)]
pub fn groups(count: u32) -> impl Iterator<Item = u32> {
    (0..count.div_ceil(4)).map(|group| 48 * group)
}

/// Position and directions by the world matrix.
pub fn world<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    #[inline(always)]
    fn group<A: Arith>(a: &mut A, m: &Wide<A>, position: [Quad; 3]) -> [Quad; 3] {
        let [x, y, z] = a.vectors(position);
        a.small3([x, y, z]);
        [0, 1, 2].map(|c| {
            let sum = a.fma_small(z, m[2][c], m[3][c]);
            let sum = a.fma_small(y, m[1][c], sum);
            let sum = a.fma_small(x, m[0][c], sum);
            let sum = a.bits(sum);
            a.store(sum)
        })
    }
    let Some(m) = widen(a, &frame.world) else {
        return world(&mut Exact::new(), ls, frame, slot);
    };
    for at in groups(slot.count) {
        let position = ls.group(slot.positions + at);
        let mut out = group(a, &m, position);
        if !a.exact() {
            out = redo_group(&frame.world, position, group::<Exact>);
        }
        ls.set_group(slot.positions + at, out);
    }
    if frame.has(features::NORMAL) {
        let mut rows = direction_rows(a, frame);
        if !a.exact() {
            rows = direction_rows(&mut Exact::new(), frame);
        }
        rotate_directions(a, ls, frame, slot, &rows);
    }
}

/// The directions by the second matrix; the positions stay.
pub fn normal_only<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    #[inline(always)]
    fn rows<A: Arith>(a: &mut A, frame: &Frame) -> Matrix {
        let row = |a: &mut A, k: usize| { let v = lanes(a, frame.second[k]); normalized(a, v) };
        [row(a, 0), row(a, 1), row(a, 2), [0; 4]]
    }
    let mut m = rows(a, frame);
    if !a.exact() {
        m = rows(&mut Exact::new(), frame);
    }
    rotate_directions(a, ls, frame, slot, &m);
}

/// A matrix with each number in four lanes, if a fast form can take all of them.
#[inline(always)]
fn widen<A: Arith>(a: &mut A, m: &Matrix) -> Option<Wide<A>> {
    let wide = m.map(|row| row.map(|v| {
        let v = a.splat(v);
        let v = a.float(v);
        a.small(v);
        v
    }));
    a.exact().then_some(wide)
}

/// One group with integers. Out of line: it is rare, and large.
#[cold]
#[inline(never)]
fn redo_group<const N: usize>(
    m: &Matrix, input: [Quad; 3], group: fn(&mut Exact, &Wide<Exact>, [Quad; 3]) -> [Quad; N],
) -> [Quad; N] {
    group(&mut Exact::new(), &m.map(|row| row.map(|v| [v; 4])), input)
}

/// Four words as numbers.
#[inline(always)]
fn lanes<A: Arith>(a: &mut A, v: [u32; 4]) -> A::F {
    let mut quad = [0; 16];
    for (bytes, word) in quad.chunks_exact_mut(4).zip(v) {
        bytes.copy_from_slice(&word.to_be_bytes());
    }
    let v = a.load(quad);
    a.float(v)
}

/// A row divided by its length, **all four components**, the way the original
/// adds them: x² + y² with z² + w², and for y the pairs y² + z² and w² + x².
/// The two sums can differ in the last bit.
#[inline(always)]
fn normalized<A: Arith>(a: &mut A, v: A::F) -> [u32; 4] {
    let v = if on(Fault::RowWithoutFourth) { let v = a.bits(v); let m = xyz_mask(a); let v = a.and(v, m); a.float(v) } else { v };
    let next = a.rotate::<1>(v);
    let square = a.fm(v, v);
    let pairs = a.fma(next, next, square);
    let opposite = a.rotate::<2>(pairs);
    let sum = a.fa(pairs, opposite);
    let sum = if on(Fault::RowOneLength) { a.lane::<0>(sum) } else { sum };
    let factor = a.rsqrt(sum);
    let row = a.fm(v, factor);
    let row = a.bits(row);
    let quad = a.store(row);
    [0, 4, 8, 12].map(|k| u32::from_be_bytes([quad[k], quad[k + 1], quad[k + 2], quad[k + 3]]))
}
fn xyz_mask<A: Arith>(a: &mut A) -> A::U {
    let mut quad = [255; 16];
    quad[12..].fill(0);
    a.load(quad)
}

/// The three rows that turn a direction by the world matrix, after the second
/// matrix if the mesh wants it.
#[inline(always)]
fn direction_rows<A: Arith>(a: &mut A, frame: &Frame) -> Matrix {
    let mut rows = [[0; 4]; 4];
    for (row, world) in rows.iter_mut().zip(&frame.world[..3]) {
        let w = lanes(a, *world);
        let w = if frame.has(features::SECOND_MATRIX) && !on(Fault::SecondMatrixIgnored) {
            let b = frame.second.map(|row| lanes(a, row));
            let (wx, wy, wz, ww) = (a.lane::<0>(w), a.lane::<1>(w), a.lane::<2>(w), a.lane::<3>(w));
            let (xz, yw) = (a.fm(b[0], wx), a.fm(b[1], wy));
            let (xz, yw) = (a.fma(b[2], wz, xz), a.fma(b[3], ww, yw));
            a.fa(xz, yw)
        } else {
            w
        };
        *row = normalized(a, w);
    }
    rows
}

/// Every normal, and every tangent if there are any, by three rows.
#[inline(always)]
fn rotate_directions<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &Slot, rows: &Matrix) {
    #[inline(always)]
    fn group<A: Arith>(a: &mut A, m: &Wide<A>, direction: [Quad; 3]) -> [Quad; 3] {
        let [x, y, z] = a.vectors(direction);
        a.small3([x, y, z]);
        [0, 1, 2].map(|c| {
            let sum = a.fm_small(z, m[2][c]);
            let sum = a.fma_small(y, m[1][c], sum);
            let sum = a.fma_small(x, m[0][c], sum);
            let sum = a.bits(sum);
            a.store(sum)
        })
    }
    let Some(m) = widen(a, rows) else {
        return rotate_directions(&mut Exact::new(), ls, frame, slot, rows);
    };
    let count = if frame.has(features::TANGENT) { 2 * slot.count } else { slot.count };
    for at in groups(count) {
        let direction = ls.group(frame.directions + at);
        let mut out = group(a, &m, direction);
        if !a.exact() {
            out = redo_group(rows, direction, group::<Exact>);
        }
        ls.set_group(frame.directions + at, out);
    }
}

/// Moves positions and directions part of the way to a second shape. It runs
/// after the transformation, so that shape is in world space.
pub fn morph<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    #[inline(always)]
    fn group<A: Arith>(a: &mut A, factor: u32, from: [Quad; 3], to: [Quad; 3]) -> [Quad; 3] {
        let factor = a.splat(factor);
        let factor = a.float(factor);
        [0, 1, 2].map(|k| {
            let (x, y) = (a.load(from[k]), a.load(to[k]));
            let (x, y) = (a.float(x), a.float(y));
            let way = a.fs(y, x);
            let out = if on(Fault::MorphRoundedTwice) { let part = a.fm(way, factor); a.fa(part, x) } else { a.fma(way, factor, x) };
            let out = a.bits(out);
            a.store(out)
        })
    }
    let size = 12 * slot.count;
    let mut stream = slot.morph;
    let mut part = |a: &mut A, base: u32| {
        for at in groups(slot.count) {
            let (from, to) = (ls.group(base + at), ls.group(stream + at));
            let mut out = group(a, frame.morph_factor, from, to);
            if !a.exact() {
                out = group(&mut Exact::new(), frame.morph_factor, from, to);
            }
            ls.set_group(base + at, out);
        }
        stream += size;
    };
    if frame.cull & cull_flags::MORPH_POSITIONS != 0 {
        part(a, slot.positions);
    }
    if frame.has(features::NORMAL) && frame.cull & cull_flags::MORPH_NORMALS != 0 {
        part(a, frame.directions);
        if frame.has(features::TANGENT) && frame.cull & cull_flags::MORPH_TANGENTS != 0 {
            part(a, frame.directions + size);
        }
    }
}

/// For each vertex: x/w and y/w on the screen, and which planes it is outside of.
pub fn clip<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    #[inline(always)]
    fn group<A: Arith>(a: &mut A, m: &Wide<A>, position: [Quad; 3]) -> [Quad; 4] {
        let [x, y, z] = a.vectors(position);
        a.small3([x, y, z]);
        let [cx, cy, cz, cw] = [0, 1, 2, 3].map(|c| {
            let sum = a.fma_small(z, m[2][c], m[3][c]);
            let sum = a.fma_small(y, m[1][c], sum);
            a.fma_small(x, m[0][c], sum)
        });
        let zero = a.splat(0);
        let (zero_number, minus_w) = (a.float(zero), a.neg(cw));
        let behind = a.gt(zero_number, cz);
        let outside = [a.gt(cx, cw), a.gt(minus_w, cx), a.gt(cy, cw), a.gt(minus_w, cy), a.gt(cz, cw), behind];
        let mut flags = zero;
        for (k, mask) in outside.into_iter().enumerate() {
            let k = if on(Fault::ClipSwappedPlanes) { k ^ 1 } else { k };
            let bit = a.splat(1 << k);
            let bit = a.and(mask, bit);
            flags = a.or(flags, bit);
        }
        if !on(Fault::ClipKeepsFlagsAtZeroW) {
            let w = a.bits(cw);
            let w_is_zero = a.is_zero(w);
            flags = a.and_not(flags, w_is_zero);
        }
        if !on(Fault::ClipNoHighFlag) {
            let high = a.splat(SIGN);
            let high = a.and(behind, high);
            flags = a.or(flags, high);
        }
        let r = a.recip(cw);
        let (sx, sy) = (a.fm(cx, r), a.fm(cy, r));
        let (sx, sy) = (a.bits(sx), a.bits(sy));
        a.transpose([sx, sy, flags, zero]).map(|v| a.store(v))
    }
    let Some(m) = widen(a, &frame.clip) else {
        return clip(&mut Exact::new(), ls, frame, slot);
    };
    let mut to = frame.clip_buffer;
    for at in groups(slot.count) {
        let position = ls.group(slot.positions + at);
        let mut out = group(a, &m, position);
        if !a.exact() {
            out = redo_group(&frame.clip, position, group::<Exact>);
        }
        for quad in out {
            ls.set_quad(to, quad);
            to += 16;
        }
    }
}
