//! Which triangles are drawn.
//!
//! A culled triangle becomes three indices FFFF, which the RSX skips, or is
//! overwritten by the next visible one. Which of the two depends on where it is,
//! and the count of indices includes the FFFF ones.

use crate::fault::{Fault, on};
use crate::job_84ab28ab::{Frame, Slot, cull_flags};
use crate::local_store::{LocalStore, Quad};
use crate::math::{Arith, Exact, SIGN, fm, fms, fs};

/// The six planes in the flags of `clip`.
const PLANES: u32 = 0x3F;

/// The indices of a triangle.
#[inline(always)]
fn triangle(ls: &LocalStore, at: u32) -> [u16; 3] {
    [ls.half(at), ls.half(at + 2), ls.half(at + 4)]
}
#[inline(always)]
fn set_triangle(ls: &mut LocalStore, at: u32, indices: [u16; 3]) {
    for (k, index) in indices.into_iter().enumerate() {
        ls.set_half(at + 2 * k as u32, index);
    }
}

/// The three vertices of a triangle in the clip buffer.
#[inline(always)]
fn corners(ls: &LocalStore, frame: &Frame, slot: &Slot, indices: [u16; 3]) -> [Quad; 3] {
    let base = if on(Fault::CullIgnoresBase) { 0 } else { slot.index_base as u16 };
    indices.map(|index| ls.quad(frame.clip_buffer + 16 * u32::from(index.wrapping_sub(base))))
}
#[inline(always)]
fn word(quad: &Quad, k: usize) -> u32 {
    u32::from_be_bytes([quad[4 * k], quad[4 * k + 1], quad[4 * k + 2], quad[4 * k + 3]])
}

/// Whether a triangle is outside of one plane or shows the wrong side.
/// `clockwise` is the side that is culled: the one with a positive area.
#[inline(always)]
fn is_culled(v: &[Quad; 3], clockwise: bool) -> bool {
    let flags = [word(&v[0], 2), word(&v[1], 2), word(&v[2], 2)];
    if flags[0] & flags[1] & flags[2] & PLANES != 0 {
        return true;
    }
    // With a vertex behind the viewer the area says nothing.
    if (flags[0] | flags[1] | flags[2]) & SIGN != 0 && !on(Fault::CullIgnoresHighFlag) {
        return false;
    }
    let edge = |from: usize, k: usize| fs(word(&v[2], k), word(&v[from], k));
    let other = if on(Fault::CullOtherEdges) { 0 } else { 1 };
    let area = fms(edge(0, 0), edge(other, 1), fm(edge(0, 1), edge(other, 0)));
    (area & SIGN == 0) == clockwise
}

/// The same for four triangles: all ones in the lane of a culled one.
#[inline(always)]
fn culled_lanes<A: Arith>(a: &mut A, triangles: &[[Quad; 3]; 4], clockwise: bool) -> A::U {
    let v: [[A::U; 4]; 3] = [0, 1, 2].map(|corner| {
        let rows = [0, 1, 2, 3].map(|t: usize| a.load(triangles[t][corner]));
        a.transpose(rows)
    });
    let (both, any) = (a.and(v[0][2], v[1][2]), a.or(v[0][2], v[1][2]));
    let (both, any) = (a.and(both, v[2][2]), a.or(any, v[2][2]));
    let planes = a.splat(PLANES);
    let both = a.and(both, planes);
    let inside = a.is_zero(both);

    let [p0, p1, p2] = v.map(|corner| [a.float(corner[0]), a.float(corner[1])]);
    let p1 = if on(Fault::CullOtherEdges) { p0 } else { p1 };
    let (e1x, e1y) = (a.fs(p2[0], p0[0]), a.fs(p2[1], p0[1]));
    let (e2x, e2y) = (a.fs(p2[0], p1[0]), a.fs(p2[1], p1[1]));
    let other = a.fm(e1y, e2x);
    let area = a.fms(e1x, e2y, other);
    let area = a.bits(area);
    let side = a.splat(if clockwise { SIGN } else { 0 });
    let hidden = a.xor(area, side); // the sign bit: shows the culled side
    let hidden = if on(Fault::CullIgnoresHighFlag) { hidden } else { a.and_not(hidden, any) };
    let hidden = a.shr::<31>(hidden);
    let shown = a.is_zero(hidden);
    let visible = a.and(inside, shown);
    a.is_zero(visible)
}

/// The indices and the verdict of `count` (at most four) triangles from `at` on.
#[inline(always)]
fn judge<A: Arith>(
    a: &mut A, ls: &LocalStore, frame: &Frame, slot: &Slot, at: u32, count: usize,
) -> ([[u16; 3]; 4], [bool; 4]) {
    let mut clockwise = frame.cull & cull_flags::CLOCKWISE != 0;
    if on(Fault::CullZeroAreaFlipped) {
        clockwise = !clockwise;
    }
    let mut indices = [[0; 3]; 4];
    let mut vertices = [[[0; 16]; 3]; 4];
    for t in 0..count {
        indices[t] = triangle(ls, at + 6 * t as u32);
        vertices[t] = corners(ls, frame, slot, indices[t]);
    }
    if A::PER_LANE {
        let mut culled = [false; 4];
        for (culled, vertices) in culled.iter_mut().zip(&vertices).take(count) {
            *culled = is_culled(vertices, clockwise);
        }
        return (indices, culled);
    }
    let lanes = culled_lanes(a, &vertices, clockwise);
    let mut quad = a.store(lanes);
    if !a.exact() {
        quad = redo(&vertices, clockwise);
    }
    (indices, [quad[0] != 0, quad[4] != 0, quad[8] != 0, quad[12] != 0])
}
#[cold]
#[inline(never)]
fn redo(vertices: &[[Quad; 3]; 4], clockwise: bool) -> Quad {
    let a = &mut Exact::new();
    let lanes = culled_lanes(a, vertices, clockwise);
    a.store(lanes)
}

/// Culls by plane and by side. Works in batches of eight triangles that keep
/// their place, culled ones as FFFF. Only what is left over is moved together:
/// behind the batches, or to the start if no batch has a visible triangle.
pub fn cull_back<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    let start = slot.indices;
    let count = slot.index_count / 3;
    let batched = if on(Fault::CullCompactsBatches) { 0 } else { count / 8 * 8 };
    let mut any = false;
    let mut at = start;
    for _ in 0..batched / 4 {
        let (indices, culled) = judge(a, ls, frame, slot, at, 4);
        for (indices, culled) in indices.into_iter().zip(culled) {
            let mask = if culled { 0xFFFF } else { 0 };
            set_triangle(ls, at, indices.map(|index| index | mask));
            any |= !culled;
            at += 6;
        }
    }
    let mut to = if any || on(Fault::CullKeepsEnd) { at } else { start };
    let mut left = count - batched;
    while left > 0 {
        let n = left.min(4);
        // Reads before it writes: `to` is never ahead of `at`.
        let (indices, culled) = judge(a, ls, frame, slot, at, n as usize);
        for (indices, culled) in indices.into_iter().zip(culled).take(n as usize) {
            if !(culled && on(Fault::CullSkipsHiddenWrite)) {
                set_triangle(ls, to, indices); // also a culled one, like the original
            }
            to += if culled { 0 } else { 6 };
        }
        at += 6 * n;
        left -= n;
    }
    slot.visible = (to - start) / 2;
    if on(Fault::CullCountsVisible) {
        slot.visible = (0..slot.visible).filter(|k| ls.half(start + 2 * k) != 0xFFFF).count() as u32;
    }
}

/// Culls by plane only, and moves the visible triangles together.
pub fn cull_frustum(ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    let start = slot.indices;
    let mut to = start;
    for t in 0..slot.index_count / 3 {
        let indices = triangle(ls, start + 6 * t);
        let [p, q, r] = corners(ls, frame, slot, indices);
        let culled = word(&p, 2) & word(&q, 2) & word(&r, 2) & PLANES != 0;
        let restart = culled && on(Fault::FrustumRestarts);
        set_triangle(ls, to, if restart { [0xFFFF; 3] } else { indices });
        to += if culled { 0 } else { 6 };
    }
    slot.visible = (to - start) / 2;
}
