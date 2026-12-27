//! A convex body against a triangle.
//!
//! The body has faces with their neighbours, so the face that looks most in some way is
//! found by going from face to face as long as the next is better. Which one wins when
//! some are equal depends on where that begins, and on the order of the edges.
//!
//! First come the triangle's plane and the faces, then the edges of the triangle, then
//! its closed corners. If the plane is still what keeps the two apart, up to four corners
//! of the face that looks at it are the contacts.

use crate::collision::{Contact, Matrix, Plane, SHORT, SHORT_SQUARED, Triangle, inverse, moved, turned};
use crate::fault::{Fault, on};
use crate::local_store::LocalStore;
use crate::math::{Lane, exact::eq, gt};
use crate::single::{
    HALF, MINUS_ONE, ONE, V3, abs, add, along, back, between, clamp_part, cross, div, dot, each, length, neg, opposite, scale, sqrt, sub,
    unit, vector,
};
use crate::transfer::Error;

/// More than any distance: 10,000,000, 100,000, 10,000 and −1,000,000.
const FARTHEST: u32 = 0x4B18_9680;
const FAR: u32 = 0x47C3_5000;
const FAR_CUT: u32 = 0x461C_4000;
const NEVER: u32 = 0xC974_2400;
/// The largest number: no limit.
const NO_LIMIT: u32 = 0x7FFF_FFFF;
/// The part of the body's size that counts as close: 0.1.
const TENTH: u32 = 0x3DCC_CCCC;

/// Faces that the original has marks for.
const MOST_FACES: u32 = 256;
/// Bytes of a body before its arrays, of a face and of an edge.
const HEADER: u32 = 0x48;
const FACE: u32 = 20;
const EDGE: u32 = 20;
const VERTEX: u32 = 12;

struct Face {
    plane: Plane,
    edges: std::ops::Range<usize>,
}
#[derive(Clone, Copy)]
struct Edge {
    /// Through the edge, across the face.
    plane: Plane,
    vertex: usize,
    neighbor: usize,
}

/// A convex body. All its numbers lead to something that is there.
pub(crate) struct Hull {
    vertices: Vec<V3>,
    faces: Vec<Face>,
    edges: Vec<Edge>,
    /// Where to begin: for each axis the faces that look back and forth along it.
    starts: [usize; 6],
    center: V3,
    half: V3,
}

impl Hull {
    /// The body at `at`, which ends before `end`. `None` if something of it is not there,
    /// or a face has no edges: nobody has seen the original do that (0xDDE8).
    pub fn read(ls: &LocalStore, at: u32, end: u32) -> Option<Self> {
        if at.checked_add(HEADER)? > end {
            return None;
        }
        let half = |k: u32| u32::from(ls.half(at + k));
        let counts = [half(0), half(2), half(4)];
        // The addresses are relative to that of the vertices.
        let base = ls.word(at + 0x34);
        let array = |k: u32, count: u32, size: u32| {
            let start = (at + HEADER).checked_add(ls.word(at + k).wrapping_sub(base))?;
            let is_there = start % 4 == 0 && start.checked_add(count * size)? <= end;
            is_there.then(|| (0..count).map(move |i| start + size * i))
        };
        let plane = |at: u32| Plane { normal: vector(ls, at), w: ls.word(at + 12) };
        let [vertices, faces, edges] = counts;
        if faces == 0 || faces > MOST_FACES {
            return None;
        }
        let pair = |at: u32| [ls.half(at + 0x10), ls.half(at + 0x12)].map(usize::from);
        let body = Self {
            vertices: array(0x34, vertices, VERTEX)?.map(|at| vector(ls, at)).collect(),
            faces: array(0x3C, faces, FACE)?
                .map(|at| {
                    let [count, first] = pair(at);
                    Face { plane: plane(at), edges: first..first + count }
                })
                .collect(),
            edges: array(0x40, edges, EDGE)?
                .map(|at| {
                    let [vertex, neighbor] = pair(at);
                    Edge { plane: plane(at), vertex, neighbor }
                })
                .collect(),
            starts: std::array::from_fn(|k| half(8 + 2 * k as u32) as usize),
            center: vector(ls, at + 0x14),
            half: vector(ls, at + 0x20),
        };
        let faces = body.faces.len();
        // Places in a face's outline are also used as numbers of vertices.
        let is_face = |face: &Face| !face.edges.is_empty() && face.edges.end <= body.edges.len() && face.edges.len() <= body.vertices.len();
        let is_sound = body.starts.iter().all(|&start| start < faces)
            && body.faces.iter().all(is_face)
            && body.edges.iter().all(|edge| edge.vertex < body.vertices.len() && edge.neighbor < faces);
        is_sound.then_some(body)
    }

    fn edges(&self, face: usize) -> &[Edge] {
        &self.edges[self.faces[face].edges.clone()]
    }
    fn normal(&self, face: usize) -> V3 {
        self.faces[face].plane.normal
    }
    /// The vertex where edge `k` of a face begins.
    fn vertex(&self, face: usize, k: usize) -> V3 {
        self.vertices[self.edges(face)[k].vertex]
    }
    /// The face to begin with to go this way.
    fn start(&self, way: V3) -> usize {
        let k = largest(way);
        self.starts[2 * k + usize::from(gt(way[k], 0))]
    }
    /// Goes to neighbours as long as one is better. `None` if one gets above `limit`.
    fn climb(&self, start: usize, limit: u32, score: impl Fn(usize) -> Option<u32>) -> Option<Top> {
        let mut top = Top { face: start, best: score(start)?, has_ended: false };
        if gt(top.best, limit) {
            return None;
        }
        for _ in 0..self.faces.len() {
            let before = top.face;
            let mut is_better = false;
            for edge in self.edges(before) {
                let Some(score) = score(edge.neighbor).filter(|&score| gt(score, top.best)) else { continue };
                if gt(score, limit) {
                    return None;
                }
                (top.face, top.best, is_better) = (edge.neighbor, score, true);
            }
            if !is_better {
                top.has_ended = true;
                break;
            }
        }
        Some(top)
    }
}
/// The end of a way over the faces.
struct Top {
    face: usize,
    best: u32,
    /// No neighbour was better. Else it only took too long.
    has_ended: bool,
}

/// The axis that a vector goes along most.
fn largest(way: V3) -> usize {
    let k = usize::from(gt(abs(way[1]), abs(way[0])));
    if gt(abs(way[2]), abs(way[k])) { 2 } else { k }
}
fn smaller(x: u32, y: u32) -> u32 {
    if gt(x, y) { y } else { x }
}

/// What a direction says.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Found {
    /// They are too far apart, so there is no contact.
    Apart,
    /// It keeps them farther apart than those before.
    Better,
    Worse,
}
/// Where the contacts come from at the end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Found,
    Front,
    Back,
}

struct Test<'a> {
    body: &'a Hull,
    t: &'a Triangle,
    far: u32,
    matrix: Matrix,
    /// The triangle as the body sees it.
    plane: Plane,
    corners: [V3; 3],
    /// Closer than this is one place.
    tolerance: u32,
    best: u32,
    /// The face that looks at the triangle's plane.
    face: usize,
    /// Closed corners to look at.
    marked: [bool; 3],
    contacts: Vec<Contact>,
}

/// The contacts of a convex body that are closer than `far`.
pub(crate) fn hull<M: Lane>(body: &Hull, matrix: &Matrix, t: &Triangle, far: u32) -> Result<Vec<Contact>, Error> {
    let inverse = inverse::<M>(matrix);
    let corners = t.corners.map(|p| moved::<M>(&inverse, p));
    let normal = turned::<M>(&inverse, t.plane.normal);
    let tenth = if on(Fault::ToleranceLarger) { 0x3DF5_C28F } else { TENTH };
    let mut test = Test {
        body, t, far, matrix: *matrix, plane: through::<M>(normal, normal, corners[0]), corners,
        tolerance: M::fm(length::<M>(body.half), tenth), best: NEVER, face: 0, marked: [false; 3], contacts: vec![],
    };
    Ok(if test.find::<M>()? { test.contacts } else { vec![] })
}
/// A plane through `p`, with another normal for its place.
fn through<M: Lane>(normal: V3, own: V3, p: V3) -> Plane {
    let w = M::fnms(own[2], p[2], M::fnms(own[0], p[0], M::fm(neg(own[1]), p[1])));
    Plane { normal, w }
}

impl Test<'_> {
    /// Whether they are near enough for contacts.
    fn find<M: Lane>(&mut self) -> Result<bool, Error> {
        let t = self.t;
        let back = Plane { normal: opposite(self.plane.normal), w: neg(self.plane.w) };
        if self.plane_side::<M>(self.plane) == Found::Apart {
            return Ok(false);
        }
        let mut source = match self.plane_side::<M>(back) {
            Found::Apart => return Ok(false),
            // From behind there are no contacts.
            Found::Better if t.is_two_sided() => Source::Back,
            Found::Better => Source::Found,
            Found::Worse => Source::Front,
        };
        match self.faces::<M>()? {
            Found::Apart => return Ok(false),
            Found::Better => {
                source = Source::Found;
                let is_behind = |contact: &Contact| gt(0, dot::<M>(t.plane.normal, contact.normal));
                if !t.is_two_sided() && self.contacts.first().is_some_and(is_behind) {
                    self.contacts.clear();
                }
            }
            Found::Worse => {}
        }
        let mut is_edge = false;
        for i in 0..3 {
            match if t.has_closed_edge(i) { self.closed::<M>(i) } else { self.open::<M>(i)? } {
                Found::Apart => return Ok(false),
                Found::Better => is_edge = true,
                Found::Worse => {}
            }
        }
        if is_edge {
            return Ok(true);
        }
        for i in 0..3 {
            if self.marked[i] && t.has_closed_corner(i) {
                match self.corner::<M>(i) {
                    Found::Apart => return Ok(false),
                    Found::Better => source = Source::Found,
                    Found::Worse => {}
                }
            }
        }
        match source {
            Source::Found => {}
            Source::Front => self.contacts = self.patch::<M>(ONE)?,
            Source::Back => self.contacts = self.patch::<M>(MINUS_ONE)?,
        }
        Ok(true)
    }

    /// One side of the triangle's plane: how far the nearest vertex is from it.
    fn plane_side<M: Lane>(&mut self, plane: Plane) -> Found {
        let way = opposite(plane.normal);
        let body = self.body;
        let Some(top) = body.climb(body.start(way), NO_LIMIT, |face| Some(dot::<M>(body.normal(face), way))) else {
            return Found::Worse;
        };
        let low = body.edges(top.face).iter().fold(FARTHEST, |low, edge| smaller(low, plane.distance::<M>(body.vertices[edge.vertex])));
        if gt(low, self.far) {
            return Found::Apart;
        }
        if gt(self.best, low) {
            return Found::Worse;
        }
        (self.best, self.face) = (low, top.face);
        Found::Better
    }

    /// The faces of the body: the one that keeps the triangle farthest away.
    fn faces<M: Lane>(&mut self) -> Result<Found, Error> {
        let [a, b, c] = self.corners;
        let low = each(|k| smaller(smaller(a[k], b[k]), c[k]));
        let high = each(|k| {
            let high = if gt(b[k], a[k]) { b[k] } else { a[k] };
            if gt(high, c[k]) { high } else { c[k] }
        });
        // Begin on the side where the boxes around the two are farthest apart.
        let middle = each(|k| M::fm(M::fa(low[k], high[k]), HALF));
        let way = sub::<M>(middle, self.body.center);
        let apart = each(|k| M::fs(M::fs(abs(way[k]), M::fs(high[k], middle[k])), self.body.half[k]));
        let k = usize::from(gt(apart[1], apart[0]));
        let k = if gt(apart[2], apart[k]) { 2 } else { k };
        let start = self.body.starts[2 * k + usize::from(!gt(0, way[k]))];
        let lowest = |face: usize| {
            let plane = self.body.faces[face].plane;
            let [x, y, z] = self.corners.map(|corner| dot::<M>(plane.normal, corner));
            Some(M::fa(smaller(z, smaller(x, y)), plane.w))
        };
        let Some(top) = self.body.climb(start, self.far, lowest) else { return Ok(Found::Apart) };
        if gt(M::fa(self.best, SHORT), top.best) {
            return Ok(Found::Worse);
        }
        let plane = self.body.faces[top.face].plane;
        let above = self.corners.map(|corner| plane.distance::<M>(corner));
        let (mut i, mut least) = (0, FAR_CUT);
        for (k, &above) in above.iter().enumerate() {
            if gt(least, above) {
                (i, least) = (k, above);
            }
        }
        let (j, other) = ((i + 1) % 3, (i + 2) % 3);
        let j = if gt(above[j], above[other]) { other } else { j };
        if gt(above[j], M::fa(least, self.tolerance)) {
            if self.t.has_closed_corner(i) {
                self.marked[i] = true;
                return Ok(Found::Worse);
            }
            return self.corner_on_face::<M>(top, i);
        }
        // The edge between the two.
        if self.t.has_closed_edge([0, 2, 1][i + j - 1]) {
            return Ok(Found::Worse);
        }
        self.edge_on_face::<M>(top.face, i, j)
    }

    /// One corner is clearly the lowest above a face.
    fn corner_on_face<M: Lane>(&mut self, top: Top, i: usize) -> Result<Found, Error> {
        let corner = self.corners[i];
        let edges = self.body.edges(top.face);
        let normal = turned::<M>(&self.matrix, self.body.normal(top.face));
        let last = edges.len() - 1;
        let outside = (0..edges.len()).map(|k| (if k == 0 { last } else { k - 1 }, k)).find(|&(k, next)| {
            let Plane { normal, w } = edges[k].plane;
            let sum = if next == 0 && !on(Fault::LastOutlineEdgeLikeOthers) {
                M::fma(corner[2], normal[2], M::fma(corner[1], normal[1], M::fm(corner[0], normal[0])))
            } else {
                dot::<M>(corner, normal)
            };
            gt(M::fa(sum, w), 0)
        });
        let mut contact = Contact { distance: top.best, normal: opposite(normal), point: self.t.corners[i] };
        if let Some((k, next)) = outside {
            // The place of an edge in the face, not its vertex, is what is used here.
            let (start, end) = self.outline(top.face, k, next);
            let way = sub::<M>(end, start);
            let part = dot::<M>(way, sub::<M>(corner, start));
            let way_2 = dot::<M>(way, way);
            let nearest =
                if gt(0, part) || gt(part, way_2) { start } else { along::<M>(start, way, div::<M>(part, way_2)) };
            let away = sub::<M>(nearest, corner);
            let away_2 = dot::<M>(away, away);
            if gt(away_2, M::fm(self.far, self.far)) {
                return Ok(Found::Apart);
            }
            let length = sqrt::<M>(away_2);
            if gt(self.best, length) {
                return Ok(Found::Worse);
            }
            if eq(away_2, 0) {
                return Err(Error::NotSupported); // the original at 0xE310: the game was never seen to go there
            }
            // At the last edge the original goes on as if the corner were inside.
            if k != last || on(Fault::LastOutlineEdgeOutside) {
                contact.distance = length;
                contact.normal = turned::<M>(&self.matrix, scale::<M>(away, div::<M>(ONE, length)));
            }
        }
        self.face = top.face;
        self.best = contact.distance;
        self.contacts = vec![contact];
        Ok(Found::Better)
    }
    /// What the original takes for the ends of an edge in a face's outline.
    fn outline(&self, face: usize, k: usize, next: usize) -> (V3, V3) {
        if on(Fault::OutlineCornersRight) {
            return (self.body.vertex(face, k), self.body.vertex(face, next));
        }
        (self.body.vertices[k], self.body.vertices[next])
    }

    /// An edge of the triangle lies above a face: the part of it that is.
    fn edge_on_face<M: Lane>(&mut self, face: usize, i: usize, j: usize) -> Result<Found, Error> {
        let (start, end) = (self.corners[i], self.corners[j]);
        let way = sub::<M>(end, start);
        let plane = self.body.faces[face].plane;
        let (mut from, mut to) = (0, ONE);
        let edges = self.body.edges(face);
        for next in 0..edges.len() {
            let k = if next == 0 { edges.len() - 1 } else { next - 1 };
            let slope = dot::<M>(way, edges[k].plane.normal);
            let outside = edges[k].plane.distance::<M>(start);
            if eq(slope, 0) {
                let is_outside = if on(Fault::ParallelAtZeroInside) { gt(outside, 0) } else { !gt(0, outside) };
                if is_outside {
                    let edge = self.outline(face, k, next);
                    return self.parallel_edges::<M>(start, end, edge);
                }
                continue;
            }
            let at = div::<M>(neg(outside), slope);
            if gt(slope, 0) {
                to = smaller(to, at);
            } else if gt(at, from) {
                from = at;
            }
            if gt(from, to) {
                let edge = (self.body.vertex(face, k), self.body.vertex(face, next));
                let at = M::fm(M::fa(from, to), HALF);
                return Ok(self.edge_misses::<M>(plane.normal, (start, end), edge, at));
            }
        }
        let shared = scale::<M>(way, M::fs(to, from));
        let distance = plane.distance::<M>(along::<M>(start, way, from));
        let rise = dot::<M>(shared, plane.normal);
        self.best = distance;
        let normal = opposite(turned::<M>(&self.matrix, plane.normal));
        let (start, way) = (self.t.corners[i], sub::<M>(self.t.corners[j], self.t.corners[i]));
        let contact = |distance: u32, at: u32| Contact { distance, normal, point: along::<M>(start, way, at) };
        self.contacts = if gt(M::fm(self.tolerance, self.tolerance), dot::<M>(shared, shared)) {
            vec![contact(distance, if gt(SHORT, rise) { M::fm(M::fa(to, from), HALF) } else { from })]
        } else {
            vec![contact(distance, from), contact(M::fa(distance, rise), to)]
        };
        Ok(Found::Better)
    }
    /// The edge goes past the face: the nearest places of the two.
    fn edge_misses<M: Lane>(&mut self, face: V3, (start, end): (V3, V3), edge: (V3, V3), at: u32) -> Found {
        let way = sub::<M>(end, start);
        let other_way = sub::<M>(edge.1, edge.0);
        let place = along::<M>(start, way, clamp_part(at));
        let part = div::<M>(dot::<M>(other_way, sub::<M>(place, edge.0)), dot::<M>(other_way, other_way));
        let nearest = along::<M>(edge.0, other_way, clamp_part(part));
        let part = dot::<M>(way, sub::<M>(nearest, start));
        let way_2 = dot::<M>(way, way);
        let point = if gt(0, part) {
            start
        } else if gt(part, way_2) && !on(Fault::MissedEdgeEndIgnored) {
            end
        } else {
            along::<M>(start, way, div::<M>(part, way_2))
        };
        let away = sub::<M>(nearest, point);
        let away_2 = dot::<M>(away, away);
        if gt(away_2, M::fm(self.far, self.far)) {
            return Found::Apart;
        }
        let distance = sqrt::<M>(away_2);
        if gt(self.best, distance) {
            return Found::Worse;
        }
        self.best = distance;
        let normal = if eq(distance, 0) { face } else { scale::<M>(away, div::<M>(ONE, distance)) };
        // The point stays as the body sees it.
        self.contacts = vec![Contact { distance, normal: turned::<M>(&self.matrix, normal), point }];
        Found::Better
    }
    /// The edge is parallel to one of the face, and outside of it.
    fn parallel_edges<M: Lane>(&mut self, start: V3, end: V3, edge: (V3, V3)) -> Result<Found, Error> {
        let way = sub::<M>(end, start);
        let other_way = sub::<M>(edge.1, edge.0);
        let (way_2, other_2) = (dot::<M>(way, way), dot::<M>(other_way, other_way));
        // The nearest place on the other for an end, and the nearest here for that one.
        let nearest = |end: V3| {
            let part = clamp_part(div::<M>(dot::<M>(other_way, sub::<M>(end, edge.0)), other_2));
            let other = along::<M>(edge.0, other_way, part);
            let part = clamp_part(div::<M>(dot::<M>(way, sub::<M>(other, start)), way_2));
            let place = along::<M>(start, way, part);
            (place, sub::<M>(other, place))
        };
        let [(place, away), (other_place, other_away)] = [end, start].map(nearest);
        let (length, other_length) = (length::<M>(away), self::length::<M>(other_away));
        let distance = smaller(other_length, length);
        if gt(distance, self.far) {
            return Ok(Found::Apart);
        }
        if gt(self.best, distance) {
            return Ok(Found::Worse);
        }
        let apart = sub::<M>(place, other_place);
        if !gt(self.tolerance, dot::<M>(apart, apart)) {
            // Two contacts. The original puts the normal where the point goes, so what it
            // has for the normal is whatever was there before.
            return Err(Error::NotSupported);
        }
        if !gt(SHORT, abs(M::fs(length, other_length))) {
            return Err(Error::NotSupported); // the original at 0xE420: the game was never seen to go there
        }
        let point = scale::<M>(add::<M>(other_place, place), HALF);
        let normal = turned::<M>(&self.matrix, scale::<M>(other_away, div::<M>(ONE, distance)));
        self.best = distance;
        self.contacts = vec![Contact { distance, normal, point: moved::<M>(&self.matrix, point) }];
        Ok(Found::Better)
    }

    /// Cuts the body with a plane: of the two places where the cut leaves a face, those of
    /// the face that looks most into `way`, and that face.
    fn cut<M: Lane>(&self, mut plane: Plane, way: V3) -> Option<(V3, V3, usize)> {
        let body = self.body;
        let k = largest(way);
        let mut face = body.starts[2 * k + usize::from(!gt(way[k], 0))];
        if gt(0, plane.distance::<M>(body.vertex(face, 0))) {
            plane = Plane { normal: opposite(plane.normal), w: neg(plane.w) };
        }
        let heights =
            |face: usize| -> Vec<u32> { body.edges(face).iter().map(|edge| plane.distance::<M>(body.vertices[edge.vertex])).collect() };
        let mut above = heights(face);
        let (mut at, mut low) = (0, above[0]);
        for (k, &above) in above.iter().enumerate().skip(1) {
            if gt(low, above) {
                (at, low) = (k, above);
            }
        }
        // Down to a face with a vertex on the other side.
        if gt(low, 0) {
            let mut seen = [false; MOST_FACES as usize];
            let mut left = body.faces.len();
            loop {
                let edges = body.edges(face);
                // The faces on both sides of the lowest vertex.
                let near = M::fa(low, SHORT);
                let mut lowest = (FAR_CUT, None);
                for (turn, k) in [(at + edges.len() - 1) % edges.len(), at].into_iter().enumerate() {
                    let next = edges[k].neighbor;
                    let (mut low, mut found) = (FAR_CUT, None);
                    if !seen[next] {
                        low = near;
                        let heights = heights(next);
                        let mut at = None;
                        for (k, &height) in heights.iter().enumerate() {
                            if gt(low, height) {
                                (low, at) = (height, Some(k));
                            }
                        }
                        found = at.map(|at| (at, next, heights));
                    }
                    if turn == 0 || gt(lowest.0, low) {
                        lowest = (low, found);
                    }
                    if gt(0, low) {
                        break;
                    }
                }
                let next;
                (low, next) = lowest;
                (at, face, above) = next?;
                if gt(0, low) {
                    break;
                }
                left -= 1;
                if left == 0 {
                    return None;
                }
                seen[face] = true;
            }
        }
        // Along the cut, as long as the next face looks more into the way.
        let mut best = dot::<M>(body.normal(face), way);
        for _ in 0..body.faces.len() {
            let mut sign = if above.last().is_some_and(|&last| gt(0, last)) { MINUS_ONE } else { ONE };
            // The two edges where it comes in and goes out.
            let mut crossed = [None; 2];
            let mut before = above.len() - 1;
            for (k, &height) in above.iter().enumerate() {
                let height = M::fm(sign, height);
                let stays = gt(height, 0) || sign == ONE && eq(height, 0) && !on(Fault::CutTieDropped);
                if !stays {
                    sign = neg(sign);
                    if crossed[0].is_none() {
                        crossed[0] = Some(before);
                    } else {
                        crossed[1] = Some(before);
                        break;
                    }
                }
                before = k;
            }
            let [Some(first), Some(second)] = crossed else { return None };
            let mut next = None;
            for neighbor in [first, second].map(|k| body.edges(face)[k].neighbor) {
                let score = dot::<M>(way, body.normal(neighbor));
                if gt(score, best) {
                    (best, next) = (score, Some(neighbor));
                }
            }
            let Some(next) = next else {
                let place = |k: usize| {
                    let end = (k + 1) % above.len();
                    let at = div::<M>(neg(above[k]), M::fs(above[end], above[k]));
                    between::<M>(body.vertex(face, k), body.vertex(face, end), at)
                };
                return Some((place(first), place(second), face));
            };
            face = next;
            above = heights(face);
        }
        None
    }

    /// A closed edge: the plane through it along the triangle's normal cuts the body.
    fn closed<M: Lane>(&mut self, i: usize) -> Found {
        let j = (i + 1) % 3;
        let start = self.corners[i];
        let way = sub::<M>(self.corners[j], start);
        let side = cross::<M>(way, self.plane.normal);
        // Its place is that of the longer normal.
        let edge = through::<M>(unit::<M>(side), side, start);
        let Some(top) = self.cut::<M>(edge, self.plane.normal) else { return Found::Worse };
        let Some(bottom) = self.cut::<M>(edge, opposite(self.plane.normal)) else { return Found::Worse };
        let way_2 = dot::<M>(way, way);
        let tolerance_2 = M::fm(self.tolerance, self.tolerance);
        let part_of = |place: V3| div::<M>(dot::<M>(way, sub::<M>(place, start)), way_2);
        let mut best = M::fa(self.best, SHORT);
        let mut found = None;
        for (sign, (p, q, face)) in [(ONE, bottom), (MINUS_ONE, top)] {
            if gt(dot::<M>(self.body.normal(face), edge.normal), 0) {
                continue;
            }
            let above = |place: V3| M::fm(self.plane.distance::<M>(place), sign);
            let (above_p, above_q) = (above(p), above(q));
            let is_swapped = gt(above_p, above_q);
            let (near, distance, other, other_distance) =
                if is_swapped { (q, above_q, p, above_p) } else { (p, above_p, q, above_q) };
            if !gt(distance, best) {
                continue;
            }
            if gt(distance, self.far) {
                return Found::Apart;
            }
            let (part, other_part) = (part_of(near), part_of(other));
            if gt(M::fa(distance, SHORT), other_distance) {
                // Both are as near: the part that is beside the edge.
                let (clamped, other_clamped) = (clamp_part(part), clamp_part(other_part));
                let first = if eq(clamped, part) {
                    near
                } else if eq(other_clamped, clamped) {
                    continue;
                } else {
                    between::<M>(other, near, div::<M>(M::fs(clamped, other_part), M::fs(part, other_part)))
                };
                let second = if eq(other_clamped, other_part) {
                    other
                } else {
                    between::<M>(near, other, div::<M>(M::fs(other_clamped, part), M::fs(other_part, part)))
                };
                best = distance;
                let apart = sub::<M>(second, first);
                found = Some(if gt(tolerance_2, dot::<M>(apart, apart)) {
                    (sign, [Some((distance, scale::<M>(add::<M>(second, first), HALF))), None])
                } else {
                    (sign, [Some((distance, first)), Some((distance, second))])
                });
                continue;
            }
            if gt(0, part) {
                self.marked[i] = true;
                continue;
            }
            if gt(part, ONE) {
                self.marked[j] = true;
                continue;
            }
            best = distance;
            let mut second = None;
            if gt(self.far, other_distance) && gt(M::fa(distance, self.tolerance), other_distance) {
                let clamped = clamp_part(other_part);
                let (mut place, mut place_distance) = (other, other_distance);
                if gt(0, other_part) || gt(other_part, ONE) {
                    place = between::<M>(near, other, div::<M>(M::fs(clamped, part), M::fs(other_part, part)));
                    place_distance = M::fm(sign, self.plane.distance::<M>(place));
                }
                let apart = sub::<M>(place, near);
                if gt(dot::<M>(apart, apart), tolerance_2) {
                    second = Some((place_distance, place));
                }
            }
            found = Some((sign, [Some((distance, near)), second]));
        }
        let Some((sign, places)) = found else { return Found::Worse };
        self.best = best;
        self.contacts.clear();
        let is_behind = sign == MINUS_ONE;
        if is_behind && !self.t.is_two_sided() {
            return Found::Better;
        }
        let normal = if is_behind { opposite(self.t.plane.normal) } else { self.t.plane.normal };
        let contact = |(distance, place): (u32, V3)| {
            Contact { distance, normal, point: back::<M>(moved::<M>(&self.matrix, place), normal, distance) }
        };
        self.contacts = places.into_iter().flatten().map(contact).collect();
        Found::Better
    }

    /// An open edge, against the edges of one face of the body.
    fn open<M: Lane>(&mut self, i: usize) -> Result<Found, Error> {
        let body = self.body;
        let j = (i + 1) % 3;
        let start = self.corners[i];
        let way = sub::<M>(self.corners[j], start);
        let side = cross::<M>(way, self.plane.normal);
        let half = scale::<M>(way, HALF);
        let middle = add::<M>(half, start);
        let k = largest(side);
        let lowest = |face: usize| {
            let plane = body.faces[face].plane;
            M::fs(plane.distance::<M>(middle), abs(dot::<M>(half, plane.normal)))
        };
        let first = body.starts[2 * k + usize::from(!gt(side[k], 0))];
        // Only faces that look back over the edge, but for the first.
        let score = |face: usize| (face == first || gt(0, dot::<M>(body.normal(face), side))).then(|| lowest(face));
        let Some(top) = body.climb(first, self.far, score) else { return Ok(Found::Apart) };
        if !top.has_ended {
            return Err(Error::NotSupported); // the original at 0x44BC: a sound body never gets here
        }
        let plane = body.faces[top.face].plane;
        if gt(top.best, plane.distance::<M>(self.corners[(j + 1) % 3])) {
            return Ok(Found::Worse);
        }
        let slope = dot::<M>(half, plane.normal);
        // The end that is lower.
        let end = if gt(0, slope) { add::<M>(half, middle) } else { sub::<M>(middle, half) };
        let mut best = if on(Fault::OpenEdgeTakesTies) { self.best } else { M::fa(self.best, SHORT) };
        let mut found = None;
        let edges = body.edges(top.face);
        for next in 0..edges.len() {
            let k = if next == 0 { edges.len() - 1 } else { next - 1 };
            let outline = edges[k].plane;
            if gt(0, outline.distance::<M>(end)) {
                continue;
            }
            let (from, to) = (body.vertices[edges[k].vertex], body.vertices[edges[next].vertex]);
            let across = cross::<M>(sub::<M>(to, from), half);
            let across_2 = dot::<M>(across, across);
            if gt(SHORT_SQUARED, across_2) {
                continue;
            }
            let length = sqrt::<M>(across_2);
            let length = if gt(dot::<M>(across, plane.normal), 0) { neg(length) } else { length };
            let across = scale::<M>(across, div::<M>(ONE, length));
            if gt(0, dot::<M>(across, side)) || gt(dot::<M>(across, outline.normal), 0) {
                continue;
            }
            let distance = dot::<M>(across, sub::<M>(to, end));
            if gt(distance, self.far) {
                return Ok(Found::Apart);
            }
            if !gt(best, distance) {
                (best, found) = (distance, Some(across));
            }
        }
        let Some(across) = found else { return Ok(Found::Worse) };
        self.best = best;
        self.contacts.clear();
        if self.t.is_two_sided() || !gt(0, dot::<M>(across, self.plane.normal)) {
            let above = M::fma(dot::<M>(across, plane.normal), best, plane.distance::<M>(start));
            let at = clamp_part(div::<M>(neg(above), M::fa(slope, slope)));
            let point = between::<M>(self.t.corners[i], self.t.corners[j], at);
            self.contacts.push(Contact { distance: best, normal: turned::<M>(&self.matrix, across), point });
        }
        Ok(Found::Better)
    }

    /// Where a line from `from` goes into the body: how far, and through which face.
    fn enter<M: Lane>(&self, from: V3, way: V3) -> Option<(u32, usize)> {
        let body = self.body;
        let k = largest(way);
        let mut face = body.starts[2 * k + usize::from(gt(0, way[k]))];
        for _ in 0..body.faces.len() {
            let plane = body.faces[face].plane;
            let slope = dot::<M>(way, plane.normal);
            let above = plane.distance::<M>(from);
            if !gt(0, slope) || gt(M::fa(slope, above), 0) {
                return None;
            }
            let at = div::<M>(above, neg(slope));
            let place = along::<M>(from, way, at);
            // On, over the edge that it is farthest outside of.
            let (mut outside, mut next) = (0, None);
            for edge in body.edges(face) {
                let distance = edge.plane.distance::<M>(place);
                if gt(distance, outside) {
                    (outside, next) = (distance, Some(edge.neighbor));
                }
            }
            let Some(next) = next else { return Some((at, face)) };
            face = next;
        }
        None
    }
    /// A closed corner: the line through it along the normal, both ways.
    fn corner<M: Lane>(&mut self, i: usize) -> Found {
        let reach = M::fa(self.far, ONE);
        let corner = self.corners[i];
        let mut found = Found::Worse;
        let forth = scale::<M>(self.plane.normal, reach);
        for (way, is_behind) in [(forth, false), (opposite(forth), true)] {
            let Some((at, face)) = self.enter::<M>(corner, way) else {
                // Then the way before does not count either.
                return if on(Fault::FirstRayStays) { found } else { Found::Worse };
            };
            let normal = self.body.normal(face);
            let height = dot::<M>(normal, corner);
            if [1, 2].iter().any(|k| gt(height, dot::<M>(normal, self.corners[(i + k) % 3]))) {
                continue; // another corner is lower
            }
            let distance = M::fm(reach, at);
            if !gt(distance, self.best) {
                continue;
            }
            if gt(distance, self.far) {
                return Found::Apart;
            }
            self.best = distance;
            self.contacts.clear();
            found = Found::Better;
            if is_behind && !self.t.is_two_sided() {
                break;
            }
            let normal = if is_behind { opposite(self.t.plane.normal) } else { self.t.plane.normal };
            self.contacts.push(Contact { distance, normal, point: self.t.corners[i] });
        }
        found
    }

    /// The face that looks at the triangle: up to four of its vertices above it. `sign`
    /// says from which side.
    fn patch<M: Lane>(&self, sign: u32) -> Result<Vec<Contact>, Error> {
        let plane = Plane { normal: scale::<M>(self.plane.normal, sign), w: M::fm(self.plane.w, sign) };
        let face = self.body.faces[self.face].plane;
        let edges = self.body.edges(self.face);
        let limit = smaller(M::fma(length::<M>(self.body.half), TENTH, self.best), self.far);
        let (mut low, mut lowest) = (FAR, None);
        let mut places = vec![];
        for edge in edges {
            let vertex = self.body.vertices[edge.vertex];
            let distance = M::fa(plane.w, dot::<M>(plane.normal, vertex));
            if gt(distance, limit) {
                continue;
            }
            if gt(low, distance) {
                (low, lowest) = (distance, Some(places.len()));
            }
            places.push((distance, vertex));
        }
        let sides: [Plane; 3] = std::array::from_fn(|i| {
            let side = cross::<M>(sub::<M>(self.corners[(i + 1) % 3], self.corners[i]), self.plane.normal);
            through::<M>(unit::<M>(side), side, self.corners[i])
        });
        if places.len() > 4 {
            // The lowest, and then for each side the one that is farthest out.
            let mut left: Vec<_> = places.into_iter().map(Some).collect();
            places = Vec::from_iter(lowest.and_then(|k| left[k].take()));
            for side in &sides {
                let (mut outside, mut farthest) = (neg(FAR), None);
                for (k, place) in left.iter().enumerate() {
                    let Some((_, place)) = place else { continue };
                    let distance = side.distance::<M>(*place);
                    if gt(distance, outside) {
                        (outside, farthest) = (distance, Some(k));
                    }
                }
                places.extend(farthest.and_then(|k| left[k].take()));
            }
            if places.len() != 4 {
                return Err(Error::NotSupported); // so far away that the original reads what is not there
            }
        }
        let mut found = vec![];
        let mut moved_in = vec![];
        for (distance, place) in places {
            let Some(i) = sides.iter().position(|side| gt(side.distance::<M>(place), 0)) else {
                found.push((distance, back::<M>(place, plane.normal, distance)));
                continue;
            };
            // Onto the edge. What is beyond a corner is left out: the original's check of
            // whether it has the corner already is the wrong way round.
            let start = self.corners[i];
            let way = sub::<M>(self.corners[(i + 1) % 3], start);
            let (part, way_2) = (dot::<M>(sub::<M>(place, start), way), dot::<M>(way, way));
            if !gt(0, part) && !gt(part, way_2) {
                moved_in.push(along::<M>(start, way, div::<M>(part, way_2)));
            } else if on(Fault::PatchKeepsCorners) {
                moved_in.push(self.corners[if gt(0, part) { i } else { (i + 1) % 3 }]);
            }
        }
        let slope = dot::<M>(plane.normal, face.normal);
        for place in moved_in {
            let distance = neg(div::<M>(face.distance::<M>(place), slope));
            let is_outside = |edge: &Edge| gt(edge.plane.distance::<M>(place), 0);
            if !gt(distance, limit) && !edges.iter().any(is_outside) {
                found.push((distance, place));
            }
        }
        let normal = scale::<M>(self.t.plane.normal, sign);
        Ok(found.into_iter().map(|(distance, place)| Contact { distance, normal, point: moved::<M>(&self.matrix, place) }).collect())
    }
}
