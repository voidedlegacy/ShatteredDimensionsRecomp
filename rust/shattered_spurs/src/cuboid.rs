//! A box against a triangle.
//!
//! The three directions of its faces come first, then the edges of the triangle. If none
//! of those keeps the two farther apart than the triangle's plane does, the contacts are
//! where the nearest face of the box is above the triangle.

use crate::collision::{Contact, Matrix, SHORT, Triangle, inverse, moved, turned};
use crate::fault::{Fault, on};
use crate::math::{Lane, exact::eq, gt};
use crate::single::{
    MINUS_ONE, ONE, V3, abs, add, along, back, between, clamp_part, div, dot, each, length, neg, opposite, scale, sub,
};

/// More than any distance: 10,000,000 and 100,000.
const FARTHEST: u32 = 0x4B18_9680;
const FAR: u32 = 0x47C3_5000;
/// A face counts as parallel below this part of the box's size: 0.05.
const FLAT: u32 = 0x3D4C_CCCC;

/// What a direction says.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Found {
    /// They are too far apart, so there is no contact.
    Apart,
    /// It keeps them farther apart than those before.
    Better,
    Worse,
}

struct Cuboid<'a> {
    t: &'a Triangle,
    far: u32,
    /// The directions of its axes, its center, and half of its size.
    axes: [V3; 3],
    center: V3,
    half: V3,
    matrix: Matrix,
    /// The triangle as the box sees it.
    normal: V3,
    corners: [V3; 3],
    /// How far each half goes along the triangle's normal, and the center above it.
    shares: V3,
    above: u32,
    best: u32,
    contacts: Vec<Contact>,
}

/// The contacts of a box that are closer than `far`.
pub(crate) fn cuboid<M: Lane>(half: V3, matrix: &Matrix, t: &Triangle, far: u32) -> Vec<Contact> {
    let row = |k: usize| [matrix[4 * k], matrix[4 * k + 1], matrix[4 * k + 2]];
    let inverse = inverse::<M>(matrix);
    let (axes, center) = ([row(0), row(1), row(2)], row(3));
    let above = t.plane.distance::<M>(center);
    let shares = each(|k| M::fm(dot::<M>(axes[k], t.plane.normal), half[k]));
    let reach = M::fa(M::fa(abs(shares[0]), abs(shares[1])), abs(shares[2]));
    let best = M::fs(abs(above), reach);
    if gt(best, far) {
        return vec![];
    }
    let mut c = Cuboid {
        t, far, axes, center, half, matrix: *matrix, normal: turned::<M>(&inverse, t.plane.normal),
        corners: t.corners.map(|p| moved::<M>(&inverse, p)), shares, above, best, contacts: vec![],
    };
    let mut is_better = false;
    for step in 0..4 {
        let found = match step {
            0 => c.faces::<M>(),
            i if t.has_closed_edge(i - 1) => c.closed::<M>(i - 1),
            i => c.open::<M>(i - 1),
        };
        match found {
            Found::Apart => return vec![],
            Found::Better => is_better = true,
            Found::Worse => {}
        }
    }
    if is_better {
        c.contacts
    } else if !t.is_two_sided() && gt(0, above) {
        vec![]
    } else {
        c.patch::<M>()
    }
}

impl Cuboid<'_> {
    fn faces<M: Lane>(&mut self) -> Found {
        let mut best = M::fa(self.best, SHORT);
        let (mut contacts, mut is_better, mut is_apart) = (None, false, false);
        for a in 0..3 {
            let (mut low, mut high, mut corner) = (FARTHEST, neg(FARTHEST), 0);
            for (q, place) in self.corners.iter().enumerate() {
                if gt(place[a], high) {
                    (high, corner) = (place[a], q);
                }
                if gt(low, place[a]) {
                    low = place[a];
                }
            }
            // The highest corner is the one, even where the lowest is the nearest.
            let is_above = gt(M::fa(high, low), 0);
            if on(Fault::LowestCornerUsed) && is_above {
                corner = (0..3).rfind(|&q| eq(self.corners[q][a], low)).unwrap_or(corner);
            }
            let (sign, distance) =
                if is_above { (MINUS_ONE, M::fs(low, self.half[a])) } else { (ONE, M::fs(neg(high), self.half[a])) };
            if gt(distance, self.far) {
                return Found::Apart;
            }
            if gt(distance, 0) {
                if is_apart {
                    return Found::Apart; // even if both are near
                }
                is_apart = true;
            }
            if gt(best, distance) {
                continue;
            }
            is_better = true;
            contacts = None;
            let facing = M::fm(sign, self.normal[a]);
            let is_seen = self.t.is_two_sided() || !gt(0, facing);
            let point = self.t.corners[corner];
            if !self.t.has_closed_corner(corner) {
                best = distance;
                if is_seen {
                    contacts = Some(Contact { distance, normal: self.axes[a].map(|x| M::fm(sign, x)), point });
                }
                continue;
            }
            // Along the triangle's normal instead, if that leads to this face.
            let size = abs(self.normal[a]);
            let way = div::<M>(distance, size);
            if gt(SHORT, size) || gt(best, way) {
                best = distance;
                continue;
            }
            let part = div::<M>(distance, self.normal[a]);
            let is_beside = |k: usize| {
                gt(abs(M::fma(part, self.normal[k], self.corners[corner][k])), M::fa(self.half[k], SHORT))
            };
            if is_beside((a + 1) % 3) || is_beside((a + 2) % 3) {
                best = distance;
                continue;
            }
            if gt(way, self.far) {
                return Found::Apart;
            }
            best = way;
            if is_seen {
                let normal = self.t.plane.normal;
                contacts = Some(Contact { distance: way, normal: if gt(0, facing) { opposite(normal) } else { normal }, point });
            }
        }
        if !is_better {
            return Found::Worse;
        }
        self.best = best;
        self.contacts = Vec::from_iter(contacts);
        Found::Better
    }

    /// A closed edge: where the plane through it cuts the edges of the box.
    fn closed<M: Lane>(&mut self, i: usize) -> Found {
        let edge = self.t.edges[i];
        let outside = edge.distance::<M>(self.center);
        let slope = each(|k| M::fm(dot::<M>(edge.normal, self.axes[k]), self.half[k]));
        if gt(M::fs(outside, M::fa(M::fa(abs(slope[0]), abs(slope[1])), abs(slope[2]))), 0) {
            return Found::Apart;
        }
        let mut cuts = Vec::with_capacity(12);
        let (mut high, mut low) = (neg(FAR), FAR);
        for a in 0..3 {
            if eq(slope[a], 0) {
                continue;
            }
            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
            let part = div::<M>(ONE, slope[a]);
            for (sign_b, sign_c) in [(MINUS_ONE, MINUS_ONE), (ONE, MINUS_ONE), (MINUS_ONE, ONE), (ONE, ONE)] {
                let at = M::fm(part, neg(M::fma(sign_c, slope[c], M::fma(sign_b, slope[b], outside))));
                if gt(abs(at), ONE) {
                    continue;
                }
                let mut place = self.center;
                for (axis, at) in [(a, at), (b, sign_b), (c, sign_c)] {
                    place = along::<M>(place, self.axes[axis], M::fm(at, self.half[axis]));
                }
                let above = self.t.plane.distance::<M>(place);
                if !gt(high, above) {
                    high = above;
                }
                if gt(low, above) {
                    low = above;
                }
                cuts.push((place, above));
            }
        }
        if cuts.is_empty() {
            return Found::Worse;
        }
        let reach = (1..3).fold(if gt(self.shares[0], 0) { neg(slope[0]) } else { slope[0] }, |reach, k| {
            if gt(self.shares[k], 0) { M::fs(reach, slope[k]) } else { M::fa(reach, slope[k]) }
        });
        let (start, way) = self.t.edge::<M>(i);
        let part = div::<M>(ONE, dot::<M>(way, way));
        let mut best = M::fa(self.best, SHORT);
        let mut is_better = false;
        for (sign, distance) in [(ONE, low), (MINUS_ONE, neg(high))] {
            if gt(0, M::fma(reach, sign, outside)) || gt(best, distance) {
                continue;
            }
            if gt(distance, self.far) {
                return Found::Apart;
            }
            // All that are as near as the nearest, if each is beside the edge.
            let limit = M::fa(distance, SHORT);
            let most = if on(Fault::FewerCutPoints) { 3 } else { 7 };
            let mut near = Vec::with_capacity(most);
            let mut is_beside = true;
            for &(place, above) in &cuts {
                let above = M::fm(sign, above);
                if gt(above, limit) {
                    continue;
                }
                let along_edge = dot::<M>(way, sub::<M>(place, start));
                let at = M::fm(part, along_edge);
                if gt(0, along_edge) || gt(at, ONE) {
                    is_beside = false;
                    break;
                }
                near.push((above, at));
                if near.len() == most {
                    break;
                }
            }
            if !is_beside {
                continue;
            }
            best = distance;
            is_better = true;
            if sign == MINUS_ONE && !self.t.is_two_sided() {
                near.clear();
            }
            let normal = scale::<M>(self.t.plane.normal, sign);
            self.contacts =
                near.into_iter().map(|(distance, at)| Contact { distance, normal, point: along::<M>(start, way, at) }).collect();
        }
        if !is_better {
            return Found::Worse;
        }
        self.best = best;
        Found::Better
    }

    /// An open edge: the directions across it and an axis of the box.
    fn open<M: Lane>(&mut self, i: usize) -> Found {
        let j = (i + 1) % 3;
        let start = self.corners[i];
        let way = sub::<M>(self.corners[j], start);
        let inward = sub::<M>(self.corners[(j + 1) % 3], start);
        let across = [[0, neg(way[2]), way[1]], [way[2], 0, neg(way[0])], [neg(way[1]), way[0], 0]];
        let mut best = M::fa(self.best, SHORT);
        let (mut found, mut is_better) = (None, false);
        for (k, across) in across.into_iter().enumerate() {
            let inward = dot::<M>(inward, across);
            if gt(SHORT, abs(inward)) {
                continue;
            }
            let length = length::<M>(across);
            let across = scale::<M>(across, div::<M>(ONE, if gt(inward, 0) { neg(length) } else { length }));
            let reach = each(|k| abs(M::fm(self.half[k], across[k])));
            let reach = M::fa(M::fa(reach[0], reach[1]), reach[2]);
            let distance = M::fs(neg(dot::<M>(across, start)), reach);
            if gt(best, distance) {
                continue;
            }
            if gt(distance, self.far) {
                return Found::Apart;
            }
            best = distance;
            found = None;
            is_better = true;
            if !self.t.is_two_sided() && gt(0, dot::<M>(across, self.normal)) {
                continue;
            }
            // Where the triangle's edge passes the edge of the box.
            let (mut up, mut at) = (self.above, 0);
            for b in [(k + 1) % 3, (k + 2) % 3] {
                if gt(0, across[b]) {
                    (up, at) = (M::fa(up, self.shares[b]), M::fma(way[b], self.half[b], at));
                } else {
                    (up, at) = (M::fs(up, self.shares[b]), M::fnms(way[b], self.half[b], at));
                }
            }
            if gt(abs(up), abs(self.shares[k])) {
                continue;
            }
            let part = div::<M>(up, self.shares[k]);
            let at = M::fma(part, M::fm(way[k], self.half[k]), M::fs(at, dot::<M>(way, start)));
            let way_2 = dot::<M>(way, way);
            if !gt(0, at) && !gt(at, way_2) {
                found = Some((across, div::<M>(at, way_2)));
            }
        }
        if !is_better {
            return Found::Worse;
        }
        // The new distance is not kept: the next edge has to beat the old one.
        if on(Fault::OpenEdgeStored) {
            self.best = best;
        }
        let contact = found.map(|(normal, at)| Contact {
            distance: best,
            normal: turned::<M>(&self.matrix, normal),
            point: between::<M>(self.t.corners[i], self.t.corners[j], at),
        });
        self.contacts = Vec::from_iter(contact);
        Found::Better
    }

    /// The part of the nearest face that is above the triangle.
    fn patch<M: Lane>(&self) -> Vec<Contact> {
        let (t, shares) = (self.t, self.shares);
        let a = usize::from(!gt(abs(shares[0]), abs(shares[1])));
        let a = if gt(abs(shares[a]), abs(shares[2])) { a } else { 2 };
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        let is_above = !gt(0, self.above);
        let (sign, normal, w) =
            if is_above { (ONE, t.plane.normal, t.plane.w) } else { (MINUS_ONE, opposite(t.plane.normal), neg(t.plane.w)) };
        let size = M::fa(M::fa(self.half[0], self.half[1]), self.half[2]);
        let flat = M::fm(size, if on(Fault::FlatterFace) { 0x3D75_C28F } else { FLAT });
        let half = |k: usize| self.axes[k].map(|x| M::fm(self.half[k], x));
        // The end that is nearer to the triangle.
        let lower = |p: V3, k: usize| {
            if gt(0, M::fm(sign, shares[k])) { add::<M>(p, half(k)) } else { sub::<M>(p, half(k)) }
        };
        let place = lower(self.center, a);
        let is_wide = |k: usize| gt(flat, abs(shares[k]));
        let first = if is_wide(b) { vec![sub::<M>(place, half(b)), add::<M>(place, half(b))] } else { vec![lower(place, b)] };
        let places = match first[..] {
            _ if !is_wide(c) => first.iter().map(|&p| lower(p, c)).collect(),
            [p, q] => vec![sub::<M>(p, half(c)), sub::<M>(q, half(c)), add::<M>(q, half(c)), add::<M>(p, half(c))],
            _ => vec![sub::<M>(first[0], half(c)), add::<M>(first[0], half(c))],
        };

        let mut contacts = vec![];
        let mut drop = |place: V3| {
            let distance = M::fa(w, dot::<M>(normal, place));
            if !gt(distance, self.far) {
                contacts.push(Contact { distance, normal, point: back::<M>(place, normal, distance) });
            }
        };
        match places[..] {
            [place] => {
                let distance = self.best;
                if gt(distance, SHORT) && t.edges.iter().any(|edge| gt(edge.distance::<M>(place), SHORT)) {
                    return vec![];
                }
                return vec![Contact { distance, normal, point: back::<M>(place, normal, distance) }];
            }
            [p, q] => {
                let (mut from, mut to) = (neg(FAR), FAR);
                for edge in &t.edges {
                    let (x, y) = (edge.distance::<M>(p), edge.distance::<M>(q));
                    let at = div::<M>(x, M::fs(x, y));
                    if gt(x, 0) {
                        if gt(y, 0) {
                            return vec![];
                        }
                        if gt(at, from) {
                            from = at;
                        }
                    } else if gt(y, 0) && gt(to, at) {
                        to = at;
                    }
                }
                let (to, from) = (clamp_part(to), clamp_part(from));
                if gt(from, to) {
                    return vec![];
                }
                let way = sub::<M>(q, p);
                drop(along::<M>(p, way, from));
                drop(along::<M>(p, way, to));
            }
            _ => {
                let outside: Vec<[u32; 3]> = places.iter().map(|&p| t.edges.map(|edge| edge.distance::<M>(p))).collect();
                let is_in = |q: usize, k: usize| !gt(outside[q][k], 0);
                for q in 0..places.len() {
                    let Some(k) = (0..3).find(|&k| !is_in(q, k)) else {
                        drop(places[q]);
                        continue;
                    };
                    // Where its two edges come into the triangle.
                    for o in [(q + 3) & 3, (q + 1) & 3] {
                        if (0..3).any(|k| !is_in(q, k) && !is_in(o, k)) {
                            continue;
                        }
                        let at = div::<M>(outside[q][k], M::fs(outside[q][k], outside[o][k]));
                        let rest = M::fs(ONE, at);
                        let is_outside =
                            |k: usize| gt(M::fma(rest, outside[q][k], M::fm(at, outside[o][k])), 0);
                        if !is_outside((k + 1) % 3) && !is_outside((k + 2) % 3) {
                            drop(between::<M>(places[q], places[o], at));
                        }
                    }
                }
                // Corners of the triangle between two edges that cut the face.
                let is_cut = |k: usize| (0..places.len()).any(|q| !is_in(q, k)) || on(Fault::AllCornersInPatch);
                for k in 0..3 {
                    if !is_cut(k) || !is_cut((k + 2) % 3) {
                        continue;
                    }
                    let corner = self.corners[k];
                    let slope = M::fm(sign, self.normal[a]);
                    let face = if gt(slope, 0) { neg(self.half[a]) } else { self.half[a] };
                    let distance = div::<M>(M::fs(face, corner[a]), slope);
                    let is_beside =
                        |w: usize| gt(abs(M::fma(sign, M::fm(distance, self.normal[w]), corner[w])), self.half[w]);
                    if !gt(distance, self.far) && !is_beside(b) && !is_beside(c) {
                        contacts.push(Contact { distance, normal, point: t.corners[k] });
                    }
                }
            }
        }
        contacts
    }
}
