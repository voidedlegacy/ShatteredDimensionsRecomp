//! Shapes against triangles: what job 1ED5B24D finds out for the game's physics.
//!
//! A triangle is part of a surface. An edge or a corner of it is "closed" where another
//! triangle goes on: what touches there is pushed along the triangle's normal, as if the
//! surface had no edge. At an "open" one it is pushed away from the edge itself.
//!
//! The way of the originals decides which of several equal contacts wins, and the last
//! bits. So the order of all steps and comparisons is theirs, and so are their mistakes.
//! In a few cases nobody has seen what they do, or they use a number that they never set:
//! there the answer is [`Error::NotSupported`], and the original has to do it.

use crate::fault::{Fault, on};
use crate::math::{Lane, gt};
use crate::single::{ONE, V3, abs, add, along, back, cross, div, dot, each, neg, opposite, scale, sqrt, sub, unit};
#[cfg(doc)]
use crate::transfer::Error;

/// Lengths that count as none: 0.0001, and the square of it.
pub(crate) const SHORT: u32 = 0x38D1_B717;
pub(crate) const SHORT_SQUARED: u32 = 0x322B_CC76;

/// Where a shape touches a triangle, or almost does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Contact {
    /// Below 0 if they overlap.
    pub distance: u32,
    /// The way that the shape is pushed.
    pub normal: V3,
    /// On the triangle.
    pub point: V3,
}

/// A plane. Its normal points outward.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Plane {
    pub normal: V3,
    pub w: u32,
}
impl Plane {
    #[inline(always)]
    pub fn distance<M: Lane>(&self, p: V3) -> u32 {
        M::fa(dot::<M>(p, self.normal), self.w)
    }
}

mod flag {
    pub const TWO_SIDED: u32 = 2;
    /// The first of three bits each.
    pub const CLOSED_CORNER: u32 = 4;
    pub const CLOSED_EDGE: u32 = 0x20;
}

/// A triangle with the planes through its edges.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Triangle {
    pub plane: Plane,
    pub corners: [V3; 3],
    /// Edge i goes from corner i to the next.
    pub edges: [Plane; 3],
    flags: u32,
}
impl Triangle {
    pub fn new<M: Lane>(corners: [V3; 3], flags: u32) -> Self {
        let [a, b, c] = corners;
        let normal = unit::<M>(cross::<M>(sub::<M>(a, b), sub::<M>(a, c)));
        let edges = std::array::from_fn(|i| {
            // A third point above the corner. The way there is not quite the normal again.
            let above = add::<M>(normal, corners[i]);
            let up = if on(Fault::EdgeFromNormal) { normal } else { sub::<M>(above, corners[i]) };
            let side = unit::<M>(cross::<M>(up, sub::<M>(above, corners[(i + 1) % 3])));
            Plane { normal: side, w: neg(dot::<M>(above, side)) }
        });
        Self { plane: Plane { normal, w: neg(dot::<M>(normal, a)) }, corners, edges, flags }
    }
    pub fn is_two_sided(&self) -> bool {
        self.flags & flag::TWO_SIDED != 0
    }
    pub fn has_closed_corner(&self, i: usize) -> bool {
        self.flags & flag::CLOSED_CORNER << i != 0
    }
    pub fn has_closed_edge(&self, i: usize) -> bool {
        self.flags & flag::CLOSED_EDGE << i != 0
    }
    /// The start of edge i, and the way to its end.
    pub fn edge<M: Lane>(&self, i: usize) -> (V3, V3) {
        (self.corners[i], sub::<M>(self.corners[(i + 1) % 3], self.corners[i]))
    }
}

/// The contact of a sphere, if it is closer than `far`.
pub(crate) fn sphere<M: Lane>(center: V3, radius: u32, t: &Triangle, far: u32) -> Option<Contact> {
    let mut above = t.plane.distance::<M>(center);
    let mut normal = t.plane.normal;
    let reach = M::fa(far, radius);
    if !gt(reach, abs(above)) {
        return None;
    }
    if gt(0, above) {
        if !t.is_two_sided() {
            return None;
        }
        (above, normal) = (neg(above), opposite(normal));
    }
    // The edge that it is farthest outside of.
    let (mut outside, mut edge) = (0, None);
    for (i, plane) in t.edges.iter().enumerate() {
        let distance = plane.distance::<M>(center);
        if gt(distance, outside) {
            (outside, edge) = (distance, Some(i));
        }
    }
    let Some(i) = edge else {
        return Some(Contact { distance: M::fs(above, radius), normal, point: back::<M>(center, normal, above) });
    };
    if gt(outside, radius) {
        return None;
    }
    let (above_2, outside_2, radius_2) = (M::fm(above, above), M::fm(outside, outside), M::fm(radius, radius));
    let to_edge_2 = M::fa(above_2, outside_2);
    let limit = if on(Fault::OpenEdgeReachesFar) { M::fm(reach, reach) } else { radius_2 };
    if !t.has_closed_edge(i) && gt(to_edge_2, limit) {
        return None;
    }
    let (start, way) = t.edge::<M>(i);
    let (along_edge, way_2) = (dot::<M>(sub::<M>(center, start), way), dot::<M>(way, way));
    let corner = if gt(0, along_edge) {
        Some(i)
    } else if gt(along_edge, way_2) {
        Some((i + 1) % 3)
    } else {
        None
    };
    // Along the normal down to the surface of the sphere.
    let pushed = |depth_2: u32, point: V3| {
        let distance = M::fs(above, sqrt::<M>(depth_2));
        (!gt(distance, far)).then_some(Contact { distance, normal, point })
    };
    if let Some(k) = corner {
        let point = t.corners[k];
        let away = sub::<M>(center, point);
        let away_2 = dot::<M>(away, away);
        if gt(away_2, M::fm(reach, reach)) {
            return None;
        }
        if t.has_closed_corner(k) && !on(Fault::ClosedCornerIsOpen) {
            let depth_2 = M::fms(radius, radius, M::fs(away_2, above_2));
            return if gt(0, depth_2) { None } else { pushed(depth_2, point) };
        }
        let length = sqrt::<M>(away_2);
        let normal = if gt(length, 0) { scale::<M>(away, div::<M>(ONE, length)) } else { normal };
        return Some(Contact { distance: M::fs(length, radius), normal, point });
    }
    if t.has_closed_edge(i) {
        return pushed(M::fms(radius, radius, outside_2), along::<M>(start, way, div::<M>(along_edge, way_2)));
    }
    let distance = M::fs(sqrt::<M>(to_edge_2), radius);
    if gt(distance, far) {
        return None;
    }
    let away = each(|k| M::fma(above, normal[k], M::fm(outside, t.edges[i].normal[k])));
    Some(Contact { distance, normal: unit::<M>(away), point: sub::<M>(center, away) })
}

/// Four rows of four. The last has the place.
pub(crate) type Matrix = [u32; 16];

/// A direction through the first three rows.
pub(crate) fn turned<M: Lane>(m: &Matrix, v: V3) -> V3 {
    each(|k| M::fma(v[2], m[8 + k], M::fma(v[0], m[k], M::fm(v[1], m[4 + k]))))
}
/// A point through all of it.
pub(crate) fn moved<M: Lane>(m: &Matrix, v: V3) -> V3 {
    let w = M::fa(M::fma(v[2], m[11], M::fma(v[0], m[3], M::fm(v[1], m[7]))), m[15]);
    let part = div::<M>(ONE, w);
    let turned = turned::<M>(m, v);
    each(|k| M::fm(M::fa(turned[k], m[12 + k]), part))
}
/// The matrix that undoes `m`, by its cofactors.
pub(crate) fn inverse<M: Lane>(m: &Matrix) -> Matrix {
    let [a, b, c, d]: [[u32; 4]; 4] = std::array::from_fn(|column| std::array::from_fn(|row| m[4 * row + column]));
    let of = |x: [u32; 4], y: [u32; 4]| move |i: usize, j: usize| M::fm(x[i], y[j]);
    let (ab, cd) = (of(a, b), of(c, d));
    // The sum of the first three products less that of the others, each from its last.
    let less = |p: [(u32, u32); 6]| {
        let sum = |[x, y, z]: [(u32, u32); 3]| M::fma(x.0, x.1, M::fma(y.0, y.1, M::fm(z.0, z.1)));
        M::fs(sum([p[0], p[1], p[2]]), sum([p[3], p[4], p[5]]))
    };
    let mut first = [(cd(1, 2), b[3]), (cd(2, 3), b[1]), (cd(3, 1), b[2]), (cd(2, 1), b[3]), (cd(3, 2), b[1]), (cd(1, 3), b[2])];
    if on(Fault::InverseOtherOrder) {
        first.swap(0, 1);
    }
    let mut out = [
        less(first),
        less([(cd(2, 0), b[3]), (cd(3, 2), b[0]), (cd(0, 3), b[2]), (cd(0, 2), b[3]), (cd(2, 3), b[0]), (cd(3, 0), b[2])]),
        less([(cd(0, 1), b[3]), (cd(1, 3), b[0]), (cd(3, 0), b[1]), (cd(1, 0), b[3]), (cd(3, 1), b[0]), (cd(0, 3), b[1])]),
        less([(cd(1, 0), b[2]), (cd(2, 1), b[0]), (cd(0, 2), b[1]), (cd(0, 1), b[2]), (cd(1, 2), b[0]), (cd(2, 0), b[1])]),
        less([(cd(2, 1), a[3]), (cd(3, 2), a[1]), (cd(1, 3), a[2]), (cd(1, 2), a[3]), (cd(2, 3), a[1]), (cd(3, 1), a[2])]),
        less([(cd(0, 2), a[3]), (cd(2, 3), a[0]), (cd(3, 0), a[2]), (cd(2, 0), a[3]), (cd(3, 2), a[0]), (cd(0, 3), a[2])]),
        less([(cd(1, 0), a[3]), (cd(3, 1), a[0]), (cd(0, 3), a[1]), (cd(0, 1), a[3]), (cd(1, 3), a[0]), (cd(3, 0), a[1])]),
        less([(cd(0, 1), a[2]), (cd(1, 2), a[0]), (cd(2, 0), a[1]), (cd(1, 0), a[2]), (cd(2, 1), a[0]), (cd(0, 2), a[1])]),
        less([(d[3], ab(1, 2)), (d[1], ab(2, 3)), (d[2], ab(3, 1)), (d[3], ab(2, 1)), (d[1], ab(3, 2)), (d[2], ab(1, 3))]),
        less([(d[3], ab(2, 0)), (d[0], ab(3, 2)), (d[2], ab(0, 3)), (d[3], ab(0, 2)), (d[0], ab(2, 3)), (d[2], ab(3, 0))]),
        less([(d[3], ab(0, 1)), (d[0], ab(1, 3)), (d[1], ab(3, 0)), (d[3], ab(1, 0)), (d[0], ab(3, 1)), (d[1], ab(0, 3))]),
        less([(d[2], ab(1, 0)), (d[0], ab(2, 1)), (d[1], ab(0, 2)), (d[2], ab(0, 1)), (d[0], ab(1, 2)), (d[1], ab(2, 0))]),
        less([(c[1], ab(3, 2)), (c[2], ab(1, 3)), (c[3], ab(2, 1)), (c[2], ab(3, 1)), (c[3], ab(1, 2)), (c[1], ab(2, 3))]),
        less([(c[2], ab(3, 0)), (c[3], ab(0, 2)), (c[0], ab(2, 3)), (c[0], ab(3, 2)), (c[2], ab(0, 3)), (c[3], ab(2, 0))]),
        less([(c[0], ab(3, 1)), (c[1], ab(0, 3)), (c[3], ab(1, 0)), (c[1], ab(3, 0)), (c[3], ab(0, 1)), (c[0], ab(1, 3))]),
        less([(c[1], ab(2, 0)), (c[2], ab(0, 1)), (c[0], ab(1, 2)), (c[0], ab(2, 1)), (c[1], ab(0, 2)), (c[2], ab(1, 0))]),
    ];
    let determinant = M::fma(a[3], out[3], M::fma(a[2], out[2], M::fma(a[0], out[0], M::fm(a[1], out[1]))));
    let part = div::<M>(ONE, determinant);
    out.iter_mut().for_each(|x| *x = M::fm(*x, part));
    out
}
