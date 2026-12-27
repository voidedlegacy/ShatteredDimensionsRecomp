//! A capsule against a triangle: up to two contacts.
//!
//! First comes the face of the triangle, with the lower end of the axis or with all of
//! it. What that leaves open goes on to the edges, and they pass it on to the corners.

use crate::collision::{Contact, SHORT, SHORT_SQUARED, Triangle};
use crate::fault::{Fault, on};
use crate::math::{Lane, exact::eq, gt};
use crate::single::{
    HALF, MINUS_ONE, ONE, V3, abs, add, along, back, clamp_part, clamp_signed, cross, div, dot, each, length, neg, opposite, scale, sqrt,
    sub, unit,
};
use crate::transfer::Error;

/// More than any place on the axis: ±10,000, −1,000,000, and ±10^10.
const FAR_ALONG: u32 = 0x461C_4000;
const FAR_BACK: u32 = 0xC61C_4000;
const NEVER: u32 = 0xC974_2400;
const WHOLE_LINE: [u32; 2] = [0xD015_02F9, 0x5015_02F9];

/// What a test says about the rest of them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Next {
    /// There is no contact at all.
    Nothing,
    GoOn,
    /// The contacts so far are the ones.
    Finish,
}

struct Capsule<'a> {
    t: &'a Triangle,
    center: V3,
    /// From the center to an end. It points away from the triangle's plane.
    axis: V3,
    radius: u32,
    half_radius: u32,
    far: u32,
    /// The normal on the side that the center is on.
    normal: V3,
    /// Of the center above the plane, and how much of the axis goes up.
    above: u32,
    rise: u32,
    /// The same for the planes of the edges.
    outside: [u32; 3],
    slope: [u32; 3],
    /// Edges to look at: a bit each.
    edges: u32,
    /// Corners to look at: two bits each, for the two ends or sides.
    corners: u32,
    sides: u32,
    /// The largest distance that something was found at.
    best: u32,
    contacts: Vec<Contact>,
}

/// The contacts of a capsule that are closer than `far`.
pub(crate) fn capsule<M: Lane>(center: V3, axis: V3, radius: u32, t: &Triangle, far: u32) -> Result<Vec<Contact>, Error> {
    let mut rise = dot::<M>(t.plane.normal, axis);
    let mut above = t.plane.distance::<M>(center);
    let reach = M::fa(far, radius);
    if gt(M::fs(abs(above), abs(rise)), reach) {
        return Ok(vec![]);
    }
    let (mut normal, mut up) = (t.plane.normal, axis);
    if t.is_two_sided() && gt(0, above) {
        (above, rise, normal) = (neg(above), neg(rise), opposite(normal));
    }
    if gt(0, rise) {
        (rise, up) = (neg(rise), opposite(up));
    }
    let slope = t.edges.map(|edge| dot::<M>(edge.normal, up));
    let outside = t.edges.map(|edge| edge.distance::<M>(center));
    if outside.iter().zip(slope).any(|(&outside, slope)| gt(M::fs(outside, abs(slope)), reach)) {
        return Ok(vec![]);
    }
    let mut c = Capsule {
        t, center, axis: up, radius, half_radius: M::fm(radius, HALF), far, normal, above, rise, outside, slope, edges: 0, corners: 0,
        sides: if t.is_two_sided() { 3 } else { 1 }, best: M::fs(M::fs(M::fs(abs(above), rise), radius), SHORT), contacts: vec![],
    };
    Ok(match c.find::<M>()? {
        Next::Nothing => vec![],
        Next::GoOn => c.contacts,
        // One that is behind a one-sided triangle does not count.
        Next::Finish => match c.contacts.first() {
            Some(first) if !t.is_two_sided() && !gt(dot::<M>(first.normal, t.plane.normal), 0) => vec![],
            _ => c.contacts,
        },
    })
}

impl Capsule<'_> {
    fn find<M: Lane>(&mut self) -> Result<Next, Error> {
        let next = if gt(self.rise, self.half_radius) { self.steep::<M>() } else { self.flat::<M>() };
        if next != Next::GoOn || self.edges == 0 {
            return Ok(next);
        }
        for i in 0..3 {
            if self.edges >> i & 1 == 0 {
                continue;
            }
            let slope = self.slope[i];
            let next = if self.t.has_closed_edge(i) {
                if gt(SHORT, abs(slope)) { self.beside_closed::<M>(i)? } else { self.across_closed::<M>(i) }
            } else {
                let slope_2 = M::fm(slope, slope);
                if gt(SHORT_SQUARED, M::fma(self.rise, self.rise, slope_2)) {
                    self.along_open::<M>(i)
                } else if gt(slope_2, SHORT_SQUARED) {
                    self.across_open::<M>(i)
                } else if gt(self.above, 0) {
                    self.beside_open::<M>(i)
                } else {
                    Next::GoOn
                }
            };
            if next != Next::GoOn {
                return Ok(next);
            }
        }
        Ok(if self.corners == 0 { Next::GoOn } else { self.at_corners::<M>() })
    }
    fn take(&mut self, contact: Contact) {
        self.best = contact.distance;
        self.contacts = vec![contact];
    }
    fn mark(&mut self, sides: u32, corner: usize) {
        self.corners |= sides << (2 * corner);
    }

    /// The axis is steep: its lower end.
    fn steep<M: Lane>(&mut self) -> Next {
        let (above, rise) = (self.above, self.rise);
        // Where on the axis it meets the plane, or the lower end.
        let at = if gt(0, M::fs(abs(above), rise)) {
            div::<M>(neg(above), rise)
        } else if gt(above, 0) {
            MINUS_ONE
        } else {
            return Next::Nothing;
        };
        for i in 0..3 {
            if gt(M::fma(at, self.slope[i], self.outside[i]), 0) {
                self.edges |= 1 << i;
            }
        }
        if self.edges != 0 {
            return Next::GoOn;
        }
        if gt(0, above) {
            self.best = M::fs(M::fs(neg(above), rise), self.radius);
            self.edges = 7;
            return Next::GoOn;
        }
        let end = M::fs(above, rise);
        let point = add::<M>(scale::<M>(self.normal, neg(above)), self.center);
        self.take(Contact { distance: M::fs(end, self.radius), normal: self.normal, point });
        if gt(0, end) {
            self.edges = 7;
            return Next::GoOn;
        }
        Next::Finish
    }

    /// The axis is nearly parallel: the part of it that is above the triangle.
    fn flat<M: Lane>(&mut self) -> Next {
        let (mut from, mut to) = (FAR_BACK, FAR_ALONG);
        for i in 0..3 {
            // Outside at the one end, and how much more at the other.
            let more = M::fa(self.slope[i], self.slope[i]);
            let start = M::fs(self.outside[i], self.slope[i]);
            if gt(start, 0) {
                self.edges |= 1 << i;
                if gt(0, more) {
                    let at = div::<M>(neg(start), more);
                    if gt(at, from) {
                        from = at;
                    }
                } else {
                    to = NEVER;
                }
            } else if gt(more, 0) {
                let at = div::<M>(neg(start), more);
                if !gt(at, ONE) {
                    self.edges |= 1 << i;
                }
                if gt(to, at) {
                    to = at;
                }
            }
        }
        if gt(from, to) || gt(from, ONE) || gt(0, to) {
            return Next::GoOn;
        }
        let ends = [from, to].map(|x| M::fs(M::fa(x, x), ONE));
        let clamped = ends.map(clamp_signed);
        let mut above = clamped.map(|at| M::fma(self.rise, at, self.above));
        let mut normal = self.normal;
        if gt(0, M::fa(above[1], above[0])) {
            if !self.t.is_two_sided() {
                return Next::Nothing;
            }
            normal = opposite(normal);
            above = above.map(neg);
        }
        let on_axis = clamped.map(|at| along::<M>(self.center, self.axis, at));
        let (radius, far, half_2) = (self.radius, self.far, M::fm(self.half_radius, self.half_radius));
        let point = |k: usize| back::<M>(on_axis[k], normal, above[k]);
        if gt(SHORT, self.rise) {
            let way = sub::<M>(on_axis[1], on_axis[0]);
            if gt(dot::<M>(way, way), half_2) {
                let distances = above.map(|above| M::fs(above, radius));
                if gt(distances[0], far) {
                    return Next::Nothing;
                }
                self.take(Contact { distance: distances[0], normal, point: point(0) });
                if !gt(distances[1], far) {
                    self.contacts.push(Contact { distance: distances[1], normal, point: point(1) });
                }
                return Next::Finish;
            }
            // Short: one in the middle.
            let sum = M::fa(above[0], above[1]);
            let distance = M::fms(sum, HALF, radius);
            if gt(distance, far) {
                return Next::Nothing;
            }
            let middle = add::<M>(on_axis[0], on_axis[1]);
            self.take(Contact { distance, normal, point: scale::<M>(back::<M>(middle, normal, sum), HALF) });
            return Next::Finish;
        }
        let low = usize::from(!gt(above[1], above[0]));
        let high = 1 - low;
        if eq(ends[low], clamped[low]) {
            // The lower end is not above the triangle.
            return Next::GoOn;
        }
        let distance = M::fs(above[low], radius);
        let points = [low, high].map(point);
        self.take(Contact { distance, normal, point: points[0] });
        let way = sub::<M>(points[1], points[0]);
        let least = if on(Fault::SecondEndByDiameter) { M::fm(half_2, 0x4080_0000) } else { half_2 };
        if gt(dot::<M>(way, way), least) {
            let axis_2 = dot::<M>(self.axis, self.axis);
            let part = div::<M>(axis_2, M::fnms(self.rise, self.rise, axis_2));
            let second = M::fnms(radius, sqrt::<M>(part), above[high]);
            if gt(far, second) && gt(second, distance) {
                self.contacts.push(Contact { distance: second, normal, point: points[1] });
            }
        }
        if gt(above[low], 0) {
            return Next::Finish;
        }
        self.edges = 7;
        Next::GoOn
    }

    /// A closed edge, and no end of the axis is farther outside of it than the other.
    fn beside_closed<M: Lane>(&mut self, i: usize) -> Result<Next, Error> {
        let (outside, slope, radius, above, rise) = (self.outside[i], self.slope[i], self.radius, self.above, self.rise);
        let (far, normal) = (self.far, self.normal);
        if !gt(0, M::fs(outside, radius)) {
            return Ok(Next::Nothing);
        }
        let mut sides = self.sides;
        if gt(rise, SHORT) {
            if gt(0, M::fa(outside, slope)) {
                sides &= !1;
            }
            if gt(0, M::fs(outside, slope)) {
                sides &= !2;
            }
        }
        if sides == 0 {
            return Ok(Next::GoOn);
        }
        let j = (i + 1) % 3;
        let (start, way) = self.t.edge::<M>(i);
        let way_2 = dot::<M>(way, way);
        // Along the edge, from 0 to 1: the center, and the axis.
        let middle = div::<M>(dot::<M>(way, sub::<M>(self.center, start)), way_2);
        let reach = div::<M>(dot::<M>(way, self.axis), way_2);
        let depth = sqrt::<M>(M::fms(radius, radius, M::fm(outside, outside)));
        let half_2 = M::fm(self.half_radius, self.half_radius);
        if gt(SHORT, rise) {
            // It lies along the edge.
            if gt(0, above) {
                return Ok(Next::Nothing);
            }
            if gt(0, M::fa(middle, abs(reach))) {
                self.mark(sides, i);
                return Ok(Next::GoOn);
            }
            if gt(M::fs(middle, abs(reach)), ONE) {
                self.mark(sides, j);
                return Ok(Next::GoOn);
            }
            let distance = M::fs(above, depth);
            if gt(self.best, distance) {
                return Ok(Next::GoOn);
            }
            if gt(distance, far) {
                return Ok(Next::Nothing);
            }
            let (to, from) = (clamp_part(M::fa(middle, reach)), clamp_part(M::fs(middle, reach)));
            let shared = scale::<M>(way, M::fs(to, from));
            let contact = |at: u32| Contact { distance, normal, point: along::<M>(start, way, at) };
            if gt(dot::<M>(shared, shared), half_2) {
                self.take(contact(from));
                self.contacts.push(contact(to));
            } else {
                self.take(contact(M::fm(M::fa(from, to), HALF)));
            }
            return Ok(Next::Finish);
        }
        if gt(SHORT, abs(reach)) {
            // It stands on the edge.
            if gt(0, above) {
                return Ok(Next::Nothing);
            }
            if gt(0, middle) {
                self.mark(sides, i);
                return Ok(Next::GoOn);
            }
            if gt(middle, ONE) {
                self.mark(sides, j);
                return Ok(Next::GoOn);
            }
            let distance = M::fs(M::fs(above, rise), depth);
            if gt(self.best, distance) {
                return Ok(Next::GoOn);
            }
            if gt(distance, far) {
                return Ok(Next::Nothing);
            }
            self.take(Contact { distance, normal, point: along::<M>(start, way, middle) });
            return Ok(Next::Finish);
        }

        // The lines on the capsule that are right above and below the edge.
        let across = cross::<M>(way, self.axis);
        let up = dot::<M>(across, normal);
        let is_up = !gt(0, up);
        let height = if is_up { up } else { neg(up) };
        let part = div::<M>(if is_up { depth } else { neg(depth) }, length::<M>(across));
        let shift = div::<M>(dot::<M>(way, scale::<M>(across, part)), way_2);
        let base = M::fs(middle, reach);
        let ends = [M::fa(shift, M::fa(middle, reach)), M::fs(base, shift)];
        let clamped = ends.map(clamp_part);
        if eq(clamped[0], clamped[1]) {
            self.mark(sides, if eq(clamped[0], 0) { i } else { j });
            return Ok(Next::GoOn);
        }
        let above_at = |at: u32, from: u32| M::fma(rise, div::<M>(M::fs(at, M::fs(middle, shift)), reach), from);
        let above_first = M::fa(depth, M::fa(rise, above));
        let above_second =
            if eq(clamped[1], ends[1]) { M::fs(M::fs(above, rise), depth) } else { above_at(clamped[1], M::fa(height, above)) };
        let heights = [above_first, above_second];
        let (mut one, mut other, mut sign) = (0, 1, ONE);
        if gt(0, M::fa(heights[0], heights[1])) {
            if !self.t.is_two_sided() {
                return Ok(Next::Nothing);
            }
            (one, other, sign) = (1, 0, MINUS_ONE);
        }
        let mut next = Next::Finish;
        let corner_at = |at: u32| if eq(at, 0) { i } else { j };
        if !eq(ends[one], clamped[one]) {
            next = Next::GoOn;
            self.mark(sides & 1 << other, corner_at(clamped[one]));
        }
        if !eq(ends[other], clamped[other]) {
            self.mark(sides & 1 << one, corner_at(clamped[other]));
            return Ok(Next::GoOn);
        }
        let distance = M::fm(sign, heights[other]);
        if gt(self.best, distance) {
            return Ok(Next::GoOn);
        }
        if gt(distance, far) {
            return Ok(Next::Nothing);
        }
        let normal = scale::<M>(normal, sign);
        let point = along::<M>(start, way, clamped[other]);
        self.take(Contact { distance, normal, point });
        let second = M::fma(sign, shift, base);
        if gt(0, second) || gt(second, ONE) {
            return Err(Error::NotSupported); // the original at 0x60C8: the game was never seen to go there
        }
        let second_distance = M::fm(sign, M::fs(M::fa(rise, above), depth));
        if gt(second_distance, M::fa(distance, self.half_radius)) {
            return Ok(next);
        }
        let way = scale::<M>(way, M::fs(second, clamped[other]));
        if !gt(half_2, dot::<M>(way, way)) {
            self.contacts.push(Contact { distance: second_distance, normal, point: add::<M>(way, point) });
        }
        Ok(next)
    }

    /// A closed edge that the axis goes across: from above and from below.
    fn across_closed<M: Lane>(&mut self, i: usize) -> Next {
        let (outside, slope, radius) = (self.outside[i], self.slope[i], self.radius);
        if !gt(radius, M::fs(outside, abs(slope))) {
            return Next::Nothing;
        }
        if !gt(M::fa(outside, abs(slope)), 0) {
            return Next::GoOn;
        }
        let mut sides = 3;
        if gt(self.rise, SHORT) {
            if gt(0, M::fa(outside, slope)) {
                sides = 1;
            }
            if gt(0, M::fs(outside, slope)) {
                sides &= if on(Fault::ClosedEdgeOtherEnd) { !2 } else { !1 };
            }
            if sides == 0 {
                return Next::GoOn;
            }
        }
        let j = (i + 1) % 3;
        let (start, way) = self.t.edge::<M>(i);
        let way_2 = dot::<M>(way, way);
        // From the axis to the surface that faces the edge.
        let across = cross::<M>(self.axis, way);
        let across = scale::<M>(across, div::<M>(radius, length::<M>(across)));
        let up = dot::<M>(across, self.normal);
        let (down, up) = if gt(up, 0) { (opposite(across), neg(up)) } else { (across, up) };
        let down_outside = dot::<M>(down, self.t.edges[i].normal);
        for side in 0..2 {
            if sides >> side & 1 == 0 {
                continue;
            }
            let sign = if side == 0 { ONE } else { MINUS_ONE };
            let at = div::<M>(neg(M::fma(sign, down_outside, outside)), slope);
            let is_beyond = gt(abs(at), ONE);
            let at = if is_beyond { clamp_signed(at) } else { at };
            let mut distance = M::fm(sign, M::fma(self.rise, at, self.above));
            let lowest = M::fa(up, distance);
            if !is_beyond && !gt(lowest, self.best) {
                continue;
            }
            if gt(lowest, self.far) {
                return Next::Nothing;
            }
            let along_axis = scale::<M>(self.axis, at);
            let part_of = |from: V3| div::<M>(dot::<M>(way, sub::<M>(add::<M>(from, along_axis), start)), way_2);
            let beyond = |part: u32| if gt(0, part) { Some(i) } else { gt(part, ONE).then_some(j) };
            let mut part = part_of(along::<M>(self.center, down, sign));
            if let Some(corner) = beyond(part) {
                self.mark(sides, corner);
                continue;
            }
            if is_beyond {
                part = part_of(self.center);
                if let Some(corner) = beyond(part) {
                    self.mark(sides, corner);
                    continue;
                }
                let end_outside = M::fma(at, slope, outside);
                let depth_2 = M::fms(radius, radius, M::fm(end_outside, end_outside));
                if gt(depth_2, 0) {
                    distance = M::fs(distance, sqrt::<M>(depth_2));
                }
                if !gt(distance, self.best) {
                    continue;
                }
                if gt(distance, self.far) {
                    return Next::Nothing;
                }
            } else {
                distance = lowest;
            }
            if !self.t.is_two_sided() && side == 1 {
                self.best = distance;
                self.contacts.clear();
            } else {
                self.take(Contact { distance, normal: scale::<M>(self.normal, sign), point: along::<M>(start, way, part) });
            }
        }
        Next::GoOn
    }

    /// An open edge, and no end of the axis is farther outside of it than the other.
    fn beside_open<M: Lane>(&mut self, i: usize) -> Next {
        let (above, rise, outside, radius) = (self.above, self.rise, self.outside[i], self.radius);
        if gt(0, outside) && gt(M::fs(abs(above), rise), 0) {
            return Next::GoOn;
        }
        if gt(outside, M::fa(radius, self.far)) {
            return Next::Nothing;
        }
        let distance = M::fs(outside, radius);
        if gt(self.best, distance) {
            return Next::GoOn;
        }
        let (start, way) = self.t.edge::<M>(i);
        let meets = div::<M>(neg(above), rise);
        let at = clamp_signed(meets);
        let part = dot::<M>(way, sub::<M>(along::<M>(self.center, self.axis, at), start));
        if gt(0, part) {
            self.mark(self.sides, i);
            return Next::GoOn;
        }
        let way_2 = dot::<M>(way, way);
        if gt(part, way_2) {
            self.mark(self.sides, (i + 1) % 3);
            return Next::GoOn;
        }
        let side = self.t.edges[i].normal;
        if eq(meets, at) {
            self.take(Contact { distance, normal: side, point: along::<M>(start, way, div::<M>(part, way_2)) });
            return if gt(outside, 0) { Next::Finish } else { Next::GoOn };
        }
        let up = M::fma(rise, at, above);
        let distance = M::fs(sqrt::<M>(M::fma(up, up, M::fm(outside, outside))), radius);
        if gt(distance, self.far) {
            return Next::Nothing;
        }
        if gt(self.best, distance) {
            return Next::GoOn;
        }
        let away = each(|k| M::fma(up, self.normal[k], M::fm(outside, side[k])));
        self.take(Contact { distance, normal: unit::<M>(away), point: along::<M>(start, way, div::<M>(part, way_2)) });
        Next::Finish
    }

    /// An open edge that the axis is parallel to.
    fn along_open<M: Lane>(&mut self, i: usize) -> Next {
        let (above, outside) = (self.above, self.outside[i]);
        let reach = M::fa(self.radius, self.far);
        let away_2 = M::fma(outside, outside, M::fm(above, above));
        if gt(away_2, M::fm(reach, reach)) {
            return Next::Nothing;
        }
        let (start, way) = self.t.edge::<M>(i);
        let way_2 = dot::<M>(way, way);
        let reach = div::<M>(dot::<M>(way, self.axis), way_2);
        let middle = div::<M>(dot::<M>(way, sub::<M>(self.center, start)), way_2);
        let (to, from) = (clamp_part(M::fa(middle, reach)), clamp_part(M::fs(middle, reach)));
        if eq(to, from) {
            self.mark(self.sides, if eq(from, 0) { i } else { (i + 1) % 3 });
            return Next::GoOn;
        }
        if gt(0, above) {
            return Next::Nothing;
        }
        let away = sqrt::<M>(away_2);
        let normal = if eq(away, 0) {
            self.normal
        } else {
            let (up, side) = (div::<M>(above, away), div::<M>(outside, away));
            each(|k| M::fma(side, self.t.edges[i].normal[k], M::fm(up, self.normal[k])))
        };
        let distance = M::fs(away, self.radius);
        let shared = scale::<M>(way, M::fs(to, from));
        if gt(M::fm(self.half_radius, self.half_radius), dot::<M>(shared, shared)) {
            self.take(Contact { distance, normal, point: along::<M>(start, way, M::fm(M::fa(to, from), HALF)) });
        } else {
            let point = along::<M>(start, way, from);
            self.take(Contact { distance, normal, point });
            self.contacts.push(Contact { distance, normal, point: add::<M>(shared, point) });
        }
        Next::Finish
    }

    /// Whether the axis meets the plane inside of edge i, or not at all.
    fn meets_inside<M: Lane>(&self, i: usize) -> bool {
        if !gt(0, M::fs(abs(self.above), self.rise)) {
            return true;
        }
        let place = along::<M>(self.center, self.axis, div::<M>(neg(self.above), self.rise));
        !gt(0, self.t.edges[i].distance::<M>(place))
    }
    /// An open edge that the axis goes across.
    fn across_open<M: Lane>(&mut self, i: usize) -> Next {
        let (outside, slope, radius) = (self.outside[i], self.slope[i], self.radius);
        let j = (i + 1) % 3;
        let (start, way) = self.t.edge::<M>(i);
        let mut across = unit::<M>(cross::<M>(self.axis, way));
        let mut across_side = dot::<M>(across, self.t.edges[i].normal);
        if gt(0, across_side) {
            (across, across_side) = (opposite(across), neg(across_side));
        }
        let away = dot::<M>(sub::<M>(self.center, start), across);
        let reach = M::fa(radius, self.far);
        if gt(away, reach) {
            return Next::Nothing;
        }
        let nearest = div::<M>(neg(M::fnms(across_side, away, outside)), slope);
        let at = clamp_signed(nearest);
        let on_axis = along::<M>(self.center, self.axis, at);
        let part = div::<M>(dot::<M>(way, sub::<M>(on_axis, start)), dot::<M>(way, way));
        if eq(nearest, at) {
            let (corner, other) = if gt(0, part) {
                (i, (j + 1) % 3)
            } else if gt(part, ONE) {
                (j, j)
            } else {
                let distance = M::fs(away, radius);
                if gt(self.best, distance) {
                    return Next::GoOn;
                }
                self.take(Contact { distance, normal: across, point: along::<M>(start, way, part) });
                return if gt(away, 0) { Next::Finish } else { Next::GoOn };
            };
            if self.meets_inside::<M>(other) {
                self.mark(self.sides, corner);
            }
            return Next::GoOn;
        }
        // An end of the axis.
        if gt(0, M::fma(slope, at, outside)) {
            return Next::GoOn;
        }
        if gt(0, part) {
            self.mark(self.sides, i);
            return Next::GoOn;
        }
        if gt(part, ONE) {
            self.mark(self.sides, j);
            return Next::GoOn;
        }
        let point = along::<M>(start, way, part);
        let away = sub::<M>(on_axis, point);
        let away_2 = dot::<M>(away, away);
        if gt(away_2, M::fm(reach, reach)) {
            return Next::GoOn;
        }
        let length = sqrt::<M>(away_2);
        let distance = M::fs(length, radius);
        if !gt(distance, self.best) {
            return Next::GoOn;
        }
        self.take(Contact { distance, normal: scale::<M>(away, div::<M>(ONE, length)), point });
        Next::Finish
    }

    /// The corners that the edges left.
    fn at_corners<M: Lane>(&mut self) -> Next {
        let axis_2 = dot::<M>(self.axis, self.axis);
        for k in 0..3 {
            let sides = self.corners >> (2 * k) & 3;
            if sides == 0 {
                continue;
            }
            let point = self.t.corners[k];
            if self.t.has_closed_corner(k) {
                let Some([first, last]) = self.pierce::<M>(point) else { return Next::Nothing };
                let ways = [(1, first, self.normal), (2, neg(last), opposite(self.normal))];
                for (side, distance, normal) in ways {
                    if sides & side != 0 && gt(distance, self.best) {
                        if gt(distance, self.far) {
                            return Next::Nothing;
                        }
                        self.take(Contact { distance, normal, point });
                    }
                }
            } else {
                let at = clamp_signed(div::<M>(dot::<M>(self.axis, sub::<M>(point, self.center)), axis_2));
                let away = sub::<M>(along::<M>(self.center, self.axis, at), point);
                let away_2 = dot::<M>(away, away);
                let reach = M::fa(self.far, self.radius);
                if gt(away_2, M::fm(reach, reach)) {
                    return Next::Nothing;
                }
                let length = sqrt::<M>(away_2);
                let distance = M::fs(length, self.radius);
                if gt(distance, self.best) {
                    self.take(Contact { distance, normal: scale::<M>(away, div::<M>(ONE, length)), point });
                }
            }
        }
        Next::Finish
    }
    /// How far from `point` the line along the normal goes into the capsule, and out.
    fn pierce<M: Lane>(&self, point: V3) -> Option<[u32; 2]> {
        let (start, way) = (sub::<M>(self.center, self.axis), add::<M>(self.axis, self.axis));
        let normal = self.normal;
        let from = sub::<M>(point, start);
        let (a, b) = (cross::<M>(normal, way), cross::<M>(from, way));
        let (a_2, way_2, b_2) = (dot::<M>(a, a), dot::<M>(way, way), dot::<M>(b, b));
        let radius_2 = M::fm(self.radius, self.radius);
        let mut at = if gt(SHORT_SQUARED, a_2) {
            if gt(div::<M>(b_2, way_2), radius_2) {
                return None;
            }
            WHOLE_LINE
        } else {
            let ab = dot::<M>(a, b);
            let inside = M::fms(ab, ab, M::fm(a_2, M::fnms(radius_2, way_2, b_2)));
            if gt(0, inside) {
                return None;
            }
            let root = sqrt::<M>(inside);
            [M::fs(neg(ab), root), M::fs(root, ab)].map(|x| div::<M>(x, a_2))
        };
        for (k, at) in at.iter_mut().enumerate() {
            let part = div::<M>(dot::<M>(way, sub::<M>(along::<M>(point, normal, *at), start)), way_2);
            let end = clamp_part(part);
            if !gt(0, part) && !gt(part, ONE) {
                continue;
            }
            // Through the sphere at that end.
            let from = sub::<M>(point, along::<M>(start, way, end));
            let (normal_2, along_normal) = (dot::<M>(normal, normal), dot::<M>(normal, from));
            let inside =
                M::fms(along_normal, along_normal, M::fm(normal_2, M::fs(dot::<M>(from, from), radius_2)));
            if gt(0, inside) {
                return None;
            }
            let root = sqrt::<M>(inside);
            let root = if (k == 0) != on(Fault::PierceRootsSwapped) { neg(root) } else { root };
            *at = div::<M>(M::fs(root, along_normal), normal_2);
        }
        Some(at)
    }
}
