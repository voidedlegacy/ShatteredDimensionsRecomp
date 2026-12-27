//! Positions and directions by up to four matrices of the palette.

use crate::fault::{Fault, on};
use crate::job_84ab28ab::{Frame, Slot, features};
use crate::local_store::{LocalStore, Quad, a16};
use crate::math::{Arith, Exact};
use crate::transform::groups;

/// A weight of 255 is just under 1.
const WEIGHT: u32 = 0x3B80_8080;

/// Everything four vertices need besides the palette: positions, normals and
/// tangents, matrix numbers and weights. Influence k of vertex v is byte 4k + v.
struct Group {
    vectors: [[Quad; 3]; 3],
    matrices: Quad,
    weights: Quad,
}

/// Where the skin data starts: behind every array the mesh has.
fn skin_data(slot: &Slot, attributes: u32) -> u32 {
    let has = |bit: u32| attributes >> bit & 1;
    let n = slot.count;
    slot.vertices + n * (12 + 4 * (has(1) + has(2) + has(4) + (attributes >> 5 & 15))) + a16(n * has(2))
}

/// Skins positions, and the directions that the mesh has and the output wants.
pub fn skin<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    slot.skin = skin_data(slot, frame.attributes);
    if frame.attributes & 4 != 0 && frame.has(features::TANGENT) {
        skin_vectors::<A, 3>(a, ls, frame, slot);
    } else if frame.attributes & 2 != 0 && frame.has(features::NORMAL) {
        skin_vectors::<A, 2>(a, ls, frame, slot);
    } else {
        skin_vectors::<A, 1>(a, ls, frame, slot);
    }
}

/// `N` vectors of each vertex: the position, then directions.
#[inline(always)]
fn skin_vectors<A: Arith, const N: usize>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &Slot) {
    let base = [slot.positions, frame.directions, frame.directions + 12 * slot.count];
    let mut skin = slot.skin;
    for at in groups(slot.count) {
        let mut group = Group { vectors: [[[0; 16]; 3]; 3], matrices: ls.quad(skin), weights: ls.quad(skin + 16) };
        for (vector, base) in group.vectors.iter_mut().zip(base).take(N) {
            *vector = ls.group(base + at);
        }
        let mut out = skin_group::<A, N>(a, ls, frame.palette, &group);
        if !a.exact() {
            out = redo::<N>(ls, frame.palette, &group);
        }
        for (vector, base) in out.into_iter().zip(base) {
            ls.set_group(base + at, vector);
        }
        skin += 32;
    }
}

#[cold]
#[inline(never)]
fn redo<const N: usize>(ls: &LocalStore, palette: u32, group: &Group) -> [[Quad; 3]; N] {
    skin_group::<Exact, N>(&mut Exact::new(), ls, palette, group)
}

#[inline(always)]
fn skin_group<A: Arith, const N: usize>(a: &mut A, ls: &LocalStore, palette: u32, group: &Group) -> [[Quad; 3]; N] {
    let mut vectors: [[A::F; 3]; N] = [[a.float_zero(); 3]; N];
    for (vector, quads) in vectors.iter_mut().zip(&group.vectors) {
        *vector = a.vectors(*quads);
        a.small3(*vector);
    }
    let factor = a.splat(if on(Fault::SkinWeightScale) { WEIGHT + 1 } else { WEIGHT });
    let factor = a.float(factor);
    // Most vertices have one or two influences. One that no vertex of the group
    // has adds zero to every sum, which changes none.
    let weights: [Option<A::F>; 4] = [0, 1, 2, 3].map(|k| {
        let bytes: [u8; 4] = [0, 1, 2, 3].map(|v| group.weights[4 * k + v]);
        let skip = if on(Fault::SkinSkipsHalfWeights) { bytes[0] == 0 } else { bytes == [0; 4] };
        let skip = skip || k == 3 && on(Fault::SkinThreeInfluences);
        (!skip).then(|| {
            let v = a.bytes_to_float(bytes);
            a.fm_small(v, factor)
        })
    });
    let sums = [
        skin_vertex::<A, N, 0>(a, ls, palette, group, &vectors, &weights),
        skin_vertex::<A, N, 1>(a, ls, palette, group, &vectors, &weights),
        skin_vertex::<A, N, 2>(a, ls, palette, group, &vectors, &weights),
        skin_vertex::<A, N, 3>(a, ls, palette, group, &vectors, &weights),
    ];
    let mut out = [[[0; 16]; 3]; N];
    for (j, out) in out.iter_mut().enumerate() {
        let rows = sums.map(|vertex| a.bits(vertex[j]));
        let [x, y, z, _] = a.transpose(rows);
        let mut columns = [x, y, z];
        if j > 0 {
            let [x, y, z] = columns.map(|v| a.float(v));
            let square = a.fm(x, x);
            let square = a.fma(y, y, square);
            let square = a.fma(z, z, square);
            let factor = a.rsqrt(square);
            columns = [x, y, z].map(|v| {
                let v = a.fm(v, factor);
                a.bits(v)
            });
        }
        *out = columns.map(|v| a.store(v));
    }
    out
}

/// The weighted sums of vertex `V` of the group, as x y z and one unused lane.
#[inline(always)]
fn skin_vertex<A: Arith, const N: usize, const V: usize>(
    a: &mut A, ls: &LocalStore, palette: u32, group: &Group, vectors: &[[A::F; 3]; N], weights: &[Option<A::F>; 4],
) -> [A::F; N] {
    let mut sums = [a.float_zero(); N];
    let vectors = vectors.map(|vector| vector.map(|v| a.lane::<V>(v)));
    for (k, weight) in weights.iter().enumerate() {
        let Some(weight) = *weight else { continue };
        let weight = a.lane::<V>(weight);
        let at = palette + 64 * u32::from(group.matrices[4 * k + V]);
        let m = [0, 16, 32, 48].map(|row| {
            let v = a.load(ls.quad(at + row));
            let v = a.float(v);
            a.small_xyz(v);
            v
        });
        for (j, ([x, y, z], sum)) in vectors.into_iter().zip(&mut sums).enumerate() {
            let v = if j == 0 { a.fma_xyz(z, m[2], m[3]) } else { a.fm_xyz(z, m[2]) };
            let v = a.fma_xyz(y, m[1], v);
            let v = a.fma_xyz(x, m[0], v);
            *sum = a.fma_xyz(v, weight, *sum);
        }
    }
    sums
}
