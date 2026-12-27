//! Random shapes and triangles for job 1ED5B24D. Most are placed so that they almost
//! touch, and some so that many distances are exactly equal: those are where the order of
//! the original's comparisons shows.

use super::Random;
use super::last::{DATA, a16, between, once_in, put_half};
use super::oracle::Image;
use super::six::{Case, pick, put_words, word};

type F3 = [f32; 3];
type Outlines = Vec<Vec<usize>>;

fn dot(a: F3, b: F3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: F3, b: F3) -> F3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn sub(a: F3, b: F3) -> F3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn unit(a: F3) -> F3 {
    let length = dot(a, a).sqrt().max(1e-12);
    a.map(|x| x / length)
}
fn any(random: &mut Random) -> F3 {
    [(); 3].map(|()| between(random, -1.0, 1.0))
}
fn sign(random: &mut Random) -> f32 {
    if random.percent(50) { 1.0 } else { -1.0 }
}
/// Three directions at right angles, the first one given.
fn frame(first: F3, random: &mut Random) -> [F3; 3] {
    let second = unit(cross(first, any(random)));
    [first, second, cross(first, second)]
}

/// What a case is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Several shapes of any kind, and several triangles.
    Mixed,
    Spheres,
    Capsules,
    Boxes,
    Hulls,
    /// A box whose edge runs along a closed edge of the triangle.
    Ridge,
    /// A corner of the triangle on the outline of a face of a hull.
    Outline,
    /// Spheres and capsules on a grid.
    GridRound,
    /// Box-like hulls on a grid.
    GridHull,
    /// Boxes whose faces lie in the triangle's planes.
    Aligned,
    /// An edge of the triangle that is parallel to one of a hull.
    Parallel,
    /// A capsule that ends right above a corner, almost parallel to a closed edge.
    EndAtCorner,
    /// A corner exactly on the outline of a hull whose outline is a little too small.
    OnOutline,
    /// `Parallel`, but the outline has its vertices in another order.
    Shuffled,
    /// So many contacts that the result takes more than one transfer.
    Many,
}

/// The head, shapes, triangles and the ring.
const HEAD: u32 = DATA;
pub const SHAPES: u32 = DATA + 0x1000;
const TRIANGLES: u32 = DATA + 0x8000;
const LINES: u32 = DATA + 0xA000;
const RING: u32 = DATA + 0xB000;

struct Build<'a> {
    random: &'a mut Random,
    case: Case,
    /// Where the next shape goes.
    at: u32,
    shapes: u32,
    triangles: Vec<[F3; 3]>,
    far: f32,
    /// The hull that was made last, in the world: vertices, outlines and normals.
    body: (Vec<F3>, Outlines, Vec<F3>),
}

pub fn contacts_case(random: &mut Random, kind: Kind) -> Case {
    use Kind::*;
    let case = Case::new(Image::Contacts, RING + 0x4_0000 + 0x1000);
    let mut b = Build { random, case, at: SHAPES, shapes: 0, triangles: vec![], far: 0.0, body: Default::default() };
    match kind {
        Mixed => b.scene(&[0, 1, 2, 3], true),
        Spheres => b.scene(&[0], false),
        Capsules => b.scene(&[1], false),
        Boxes => b.scene(&[2], false),
        Hulls => b.scene(&[3], false),
        Many => b.many(),
        Ridge => b.ridge(),
        Outline => b.outline(),
        GridRound => b.grid_round(),
        GridHull => b.grid_hull(),
        Aligned => b.aligned(),
        Parallel => b.parallel(false),
        Shuffled => b.parallel(true),
        EndAtCorner => b.end_at_corner(),
        OnOutline => b.on_outline(),
    }
    b.finish(kind)
}

impl Build<'_> {
    fn words(&mut self, at: u32, words: &[u32]) {
        put_words(&mut self.case.memory, at, words);
    }
    fn numbers(&mut self, at: u32, numbers: &[f32]) {
        for (i, number) in numbers.iter().enumerate() {
            self.words(at + 4 * i as u32, &[number.to_bits()]);
        }
    }
    fn between(&mut self, low: f32, high: f32) -> f32 {
        between(self.random, low, high)
    }
    fn below(&mut self, n: u32) -> u32 {
        self.random.below(n)
    }
    fn mask(&mut self) -> u32 {
        if once_in(self.random, 6) { 1 << self.below(3) } else { !0 }
    }

    /// Adds a triangle.
    fn triangle(&mut self, corners: [F3; 3], flags: u32, mask: u32, skip: u32) {
        let at = TRIANGLES + 52 * self.triangles.len() as u32;
        for (i, corner) in corners.iter().enumerate() {
            self.numbers(at + 12 * i as u32, corner);
        }
        let ids = self.random.word();
        self.words(at + 36, &[flags, mask, skip, ids]);
        self.triangles.push(corners);
    }
    /// The same with the corners in any order.
    fn turned_triangle(&mut self, corners: [F3; 3], flags: u32) {
        let (first, is_flipped) = (self.below(3) as usize, self.random.percent(50));
        let corners = std::array::from_fn(|i| corners[(if is_flipped { 2 - i } else { i } + first) % 3]);
        self.triangle(corners, flags, !0, 0);
    }
    /// Begins a shape. Returns where its numbers go.
    fn shape(&mut self, kind: u32, mask: u32) -> u32 {
        let (user, ids) = (self.random.word(), self.random.word());
        self.words(self.at, &[kind, mask, user, ids]);
        self.shapes += 1;
        self.at + 16
    }
    /// Rows, the place, and sometimes a last column that divides.
    fn matrix(&mut self, at: u32, rows: [F3; 3], place: F3) {
        let is_plain = !once_in(self.random, 12);
        for (i, row) in rows.into_iter().chain([place]).enumerate() {
            let last = match (is_plain, i) {
                (true, 3) => 1.0,
                (true, _) => 0.0,
                (false, 3) => self.between(0.8, 1.3),
                (false, _) => self.between(-0.05, 0.05),
            };
            self.numbers(at + 16 * i as u32, &[row[0], row[1], row[2], last]);
        }
    }

    // ---- all kinds ----

    fn scene(&mut self, kinds: &[u32], has_many: bool) {
        let (shapes, triangles) = if has_many { (1 + self.below(3), 1 + self.below(4)) } else { (1, 1) };
        self.far = match self.below(3) {
            0 => 0.0,
            1 => 0.02,
            _ => self.between(0.0, 0.3),
        };
        let base = if once_in(self.random, 4) { [0.0; 3] } else { [(); 3].map(|()| self.between(-60.0, 60.0)) };
        let size = pick(self.random, &[0.3, 1.0, 4.0]);
        self.triangles_around(base, size, triangles);
        for _ in 0..shapes {
            let kind = pick(self.random, kinds);
            self.shape_at_triangle(kind, size);
            if kind == 3 {
                break; // nothing can come after it
            }
        }
    }
    fn triangles_around(&mut self, base: F3, size: f32, count: u32) {
        let is_grid = once_in(self.random, 3);
        for _ in 0..count {
            let mut corners = [(); 3].map(|()| {
                base.map(|x| x + if is_grid { (self.below(9) as f32 - 4.0) * 0.25 * size } else { self.between(-size, size) })
            });
            if once_in(self.random, 3) {
                let k = self.below(3) as usize;
                corners.iter_mut().for_each(|corner| corner[k] = base[k]);
            }
            let low = match self.below(5) {
                0 => 0xFF,
                1 => 1,
                2 => 0xFD,
                _ => self.below(256),
            };
            let flags = self.random.word() & !0xFF | low;
            let mask = self.mask();
            let skip = if once_in(self.random, 20) { 0x1_0000 } else { self.random.word() & !0x1_0000 };
            self.triangle(corners, flags, mask, skip);
        }
    }
    /// Adds a shape that almost touches one of the triangles.
    fn shape_at_triangle(&mut self, kind: u32, size: f32) {
        let corners = pick(self.random, &self.triangles.clone());
        let mask = self.mask();
        let at = self.shape(kind, mask);
        let (u, v) = match self.below(7) {
            0 => (0.0, 0.0),
            1 => (0.5, 0.0),
            2 => (self.between(0.0, 1.0), 0.0),
            3 => (self.between(-0.3, 1.3), self.between(-0.3, 1.3)),
            4 => {
                let u = self.between(0.0, 1.0);
                (u, 1.0 - u)
            }
            _ => {
                let u = self.between(0.0, 1.0);
                (u, self.between(0.0, 1.0 - u))
            }
        };
        let (e, f) = (sub(corners[1], corners[0]), sub(corners[2], corners[0]));
        let normal = unit(cross(e, f));
        let place: F3 = std::array::from_fn(|k| corners[0][k] + u * e[k] + v * f[k]);
        if kind == 2 {
            self.a_box(at, place, normal, size);
            return;
        }
        if kind == 3 {
            self.a_hull(at, place, normal, size);
            return;
        }
        let radius = if self.random.percent(50) { self.between(0.02, 0.3) } else { self.between(0.1, 1.0) } * size.min(2.0);
        let up = if once_in(self.random, 8) { 0.0 } else { self.between(-1.1, 1.3) };
        let mut center: F3 = std::array::from_fn(|k| place[k] + normal[k] * radius * up);
        if once_in(self.random, 3) {
            center = center.map(|x| x + self.between(-radius, radius));
        }
        self.numbers(at, &center);
        if kind == 0 {
            self.numbers(at + 12, &[radius]);
            self.at = at + 16;
            return;
        }
        let i = self.below(3) as usize;
        let edge = sub(corners[(i + 1) % 3], corners[i]);
        let axis = match self.below(6) {
            0 => normal,
            1 => edge,
            2 => {
                let (p, q) = (self.between(-1.0, 1.0), self.between(-1.0, 1.0));
                std::array::from_fn(|k| p * e[k] + q * f[k])
            }
            3 => std::array::from_fn(|k| if k == i { 1.0 } else { 0.0 }),
            4 => {
                let across = cross(edge, normal);
                let up = if self.random.percent(50) { 0.0 } else { self.between(-1.0, 1.0) };
                std::array::from_fn(|k| across[k] + normal[k] * up)
            }
            _ => any(self.random),
        };
        let length = self.between(0.05, 1.5) * size;
        self.numbers(at + 12, &unit(axis).map(|x| x * length));
        self.numbers(at + 24, &[radius]);
        self.at = at + 28;
    }

    fn a_box(&mut self, at: u32, place: F3, normal: F3, size: f32) {
        let k = [self.between(0.1, 0.5), self.between(0.3, 1.5), 1.0][self.below(3) as usize] * size;
        let half: F3 = [(); 3].map(|()| self.between(0.05, 1.0) * k);
        let first = unit(any(self.random));
        let mut rows = frame(first, self.random);
        match self.below(8) {
            0 | 1 => {
                // A face that is almost parallel.
                let tilt = pick(self.random, &[0.0, 0.01, 0.03, 0.15]);
                let up = unit(normal.map(|x| x + tilt * self.between(-1.0, 1.0)));
                let i = self.below(3) as usize;
                let turned = frame(up, self.random);
                for (k, row) in turned.into_iter().enumerate() {
                    rows[(i + k) % 3] = row;
                }
                if self.random.percent(50) {
                    rows = rows.map(|row| row.map(|x| -x));
                }
            }
            2 | 3 => {
                // An edge that is.
                let i = self.below(3) as usize;
                let flat = unit(cross(normal, unit(cross(normal, any(self.random)))));
                let other = cross(normal, flat);
                let tilt = self.between(-1.0, 1.0);
                let up = unit(std::array::from_fn(|k| normal[k] + other[k] * tilt));
                rows[i] = flat;
                rows[(i + 1) % 3] = unit(cross(flat, up));
                rows[(i + 2) % 3] = cross(flat, rows[(i + 1) % 3]);
            }
            4 => rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            _ => {}
        }
        let reach: f32 = (0..3).map(|k| dot(rows[k], normal).abs() * half[k]).sum();
        let side = if once_in(self.random, 5) { -reach } else { reach };
        let mut center: F3 = std::array::from_fn(|k| place[k] + normal[k] * side);
        if !once_in(self.random, 3) {
            // Its lowest corner is there, not its center.
            for (row, half) in rows.iter().zip(half) {
                let sign = if dot(*row, normal) > 0.0 { 1.0 } else { -1.0 };
                center = std::array::from_fn(|k| center[k] + sign * half * row[k]);
            }
            center = std::array::from_fn(|k| center[k] - normal[k] * reach);
        }
        let gap = self.gap() * k;
        self.numbers(at, &half);
        self.matrix(at + 12, rows, std::array::from_fn(|k| center[k] + normal[k] * gap));
        self.at = at + 0x4C;
    }
    /// How far it is above the triangle, as a part of its size.
    fn gap(&mut self) -> f32 {
        match self.below(4) {
            0 => self.between(-0.05, 0.1),
            1 => self.between(-0.6, 0.1),
            2 => self.between(-2.0, 0.2),
            _ => 0.0,
        }
    }

    // ---- hulls ----

    /// Vertices, and for each face its vertices in order.
    fn body(&mut self) -> (Vec<F3>, Outlines) {
        let scale: F3 = [(); 3].map(|()| self.between(0.3, 1.0));
        match self.below(3) {
            // Triangles only. Not every try has faces that are clearly outside.
            0 => loop {
                let n = 4 + self.below(11) as usize;
                let vertices: Vec<F3> = (0..n)
                    .map(|_| {
                        let p = unit(any(self.random));
                        std::array::from_fn(|k| p[k] * scale[k])
                    })
                    .collect();
                let mut faces = vec![];
                for (i, j, k) in (0..n).flat_map(|i| (i + 1..n).flat_map(move |j| (j + 1..n).map(move |k| (i, j, k)))) {
                    let normal = unit(cross(sub(vertices[j], vertices[i]), sub(vertices[k], vertices[i])));
                    let others = || (0..n).filter(|q| ![i, j, k].contains(q)).map(|q| dot(normal, sub(vertices[q], vertices[i])));
                    if others().all(|x| x < -1e-3) {
                        faces.push(vec![i, j, k]);
                    } else if others().all(|x| x > 1e-3) {
                        faces.push(vec![i, k, j]);
                    }
                }
                if faces.len() == 2 * n - 4 {
                    return (vertices, faces);
                }
            },
            1 => box_body(scale),
            // A prism, or a part of a pyramid.
            _ => {
                let n = 3 + self.below(8) as usize;
                let first = self.between(0.0, std::f32::consts::TAU);
                let top = if self.random.percent(50) { 1.0 } else { self.between(0.3, 1.0) };
                let ring = |radius: f32, z: f32| {
                    (0..n).map(move |i| {
                        let angle = first + i as f32 * std::f32::consts::TAU / n as f32;
                        [angle.cos() * scale[0] * radius, angle.sin() * scale[1] * radius, z]
                    })
                };
                let vertices: Vec<F3> = ring(1.0, -scale[2]).chain(ring(top, scale[2])).collect();
                let mut faces = vec![(0..n).rev().collect(), (n..2 * n).collect()];
                faces.extend((0..n).map(|i| vec![i, (i + 1) % n, n + (i + 1) % n, n + i]));
                if self.random.percent(50) {
                    // Other numbers for the vertices: some of the original's rules go by them.
                    let turned = vertices[n..].iter().chain(&vertices[..n]).copied().collect();
                    let faces = faces.iter().map(|face: &Vec<usize>| face.iter().map(|k| (k + n) % (2 * n)).collect()).collect();
                    return (turned, faces);
                }
                (vertices, faces)
            }
        }
    }
    /// Writes a body behind its shape's matrix. Returns the normals of its faces.
    fn write_body(&mut self, at: u32, vertices: &[F3], faces: &Outlines) -> Vec<F3> {
        let data = at + 0x48;
        let [n, f] = [vertices.len(), faces.len()].map(|n| n as u32);
        let e = faces.iter().map(Vec::len).sum::<usize>() as u32;
        let base = if self.random.percent(50) { data } else { self.random.word() & !3 };
        let places = [0, 12 * n, 24 * n, 24 * n + 20 * f, 24 * n + 20 * f + 20 * e];
        self.words(at, &[n << 16 | f, e << 16 | n]);
        let end = |k: usize, pick: fn(f32, f32) -> f32, from: f32| vertices.iter().map(|p| p[k]).fold(from, pick);
        let (low, high): (F3, F3) =
            (std::array::from_fn(|k| end(k, f32::min, f32::MAX)), std::array::from_fn(|k| end(k, f32::max, f32::MIN)));
        self.numbers(at + 0x14, &[0, 1, 2].map(|k| (low[k] + high[k]) / 2.0));
        self.numbers(at + 0x20, &[0, 1, 2].map(|k| (high[k] - low[k]) / 2.0));
        self.numbers(at + 0x2C, &[1.0, 0.1]);
        self.words(at + 0x34, &places.map(|place| base.wrapping_add(place)));
        for (i, vertex) in vertices.iter().enumerate() {
            self.numbers(data + 12 * i as u32, vertex);
            self.numbers(data + places[1] + 12 * i as u32, &unit(*vertex));
        }
        let mut normals = vec![];
        let mut edge = 0;
        for (i, face) in faces.iter().enumerate() {
            let [a, b, c] = [0, 1, 2].map(|k| vertices[face[k]]);
            let normal = unit(cross(sub(b, a), sub(c, a)));
            normals.push(normal);
            let place = data + places[2] + 20 * i as u32;
            self.numbers(place, &[normal[0], normal[1], normal[2], -dot(normal, a)]);
            self.words(place + 16, &[(face.len() as u32) << 16 | edge]);
            for (k, &from) in face.iter().enumerate() {
                let to = face[(k + 1) % face.len()];
                let has_back = |face: &Vec<usize>| (0..face.len()).any(|k| face[k] == to && face[(k + 1) % face.len()] == from);
                let neighbor = faces.iter().position(has_back).unwrap() as u32;
                let side = unit(cross(sub(vertices[to], vertices[from]), normal));
                let place = data + places[3] + 20 * edge;
                self.numbers(place, &[side[0], side[1], side[2], -dot(side, vertices[from])]);
                self.words(place + 16, &[(from as u32) << 16 | neighbor]);
                edge += 1;
            }
        }
        let any_start = once_in(self.random, 5);
        for k in 0..6 {
            let sign = if k % 2 == 0 { -1.0 } else { 1.0 };
            let score = |face: &usize| sign * normals[*face][k as usize / 2];
            let best = (0..normals.len()).max_by(|a, b| score(a).total_cmp(&score(b))).unwrap() as u32;
            let start = if any_start { self.below(f) } else { best };
            put_half(&mut self.case.memory, at + 8 + 2 * k, start);
        }
        self.at = data + places[4];
        normals
    }
    fn a_hull(&mut self, at: u32, place: F3, normal: F3, size: f32) {
        let k = [self.between(0.1, 0.5), self.between(0.3, 1.5), 1.0][self.below(3) as usize] * size;
        let (vertices, faces) = self.body();
        let offset = if self.random.percent(50) { [0.0; 3] } else { any(self.random).map(|x| x * 0.3) };
        let vertices: Vec<F3> = vertices.iter().map(|p| std::array::from_fn(|i| p[i] * k + offset[i])).collect();
        let normals = self.write_body(at + 0x40, &vertices, &faces);

        let first = unit(any(self.random));
        let mut rows = frame(first, self.random);
        if self.below(5) < 3 {
            // One face looks at the triangle, or almost.
            let face = pick(self.random, &normals);
            let side = if once_in(self.random, 5) { 1.0 } else { -1.0 };
            let tilt = pick(self.random, &[0.0, 0.0, 0.03, 0.15]);
            let way = unit(normal.map(|x| side * x + tilt * self.between(-1.0, 1.0)));
            let (from, to) = (frame(face, self.random), frame(way, self.random));
            rows = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| from[k][i] * to[k][j]).sum()));
        } else if once_in(self.random, 4) {
            rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        }
        let turned = |p: F3| -> F3 { std::array::from_fn(|j| p[0] * rows[0][j] + p[1] * rows[1][j] + p[2] * rows[2][j]) };
        let deepest = vertices.iter().map(|p| turned(*p)).min_by(|a, b| dot(*a, normal).total_cmp(&dot(*b, normal))).unwrap();
        let radius = vertices.iter().map(|p| dot(*p, *p).sqrt()).fold(0.0, f32::max);
        let gap = self.gap() * radius;
        // Its lowest vertex is there, or its middle is above it.
        let base = if once_in(self.random, 3) { normal.map(|x| x * dot(deepest, normal)) } else { deepest };
        let offset: F3 = std::array::from_fn(|k| place[k] - base[k] + normal[k] * gap);
        self.matrix(at, rows, offset);
        let moved = |p: &F3| -> F3 {
            let p = turned(*p);
            std::array::from_fn(|k| p[k] + offset[k])
        };
        self.body = (vertices.iter().map(moved).collect(), faces, normals.iter().map(|n| turned(*n)).collect());
    }

    // ---- exact cases ----

    fn outline(&mut self) {
        self.scene(&[3], false);
        let (vertices, faces, normals) = std::mem::take(&mut self.body);
        let i = self.below(faces.len() as u32) as usize;
        let (face, normal) = (&faces[i], normals[i]);
        // The last edge of a face has rules of its own.
        let k = if self.random.percent(50) { face.len() - 1 } else { self.below(face.len() as u32) as usize };
        let (a, b) = (vertices[face[k]], vertices[face[(k + 1) % face.len()]]);
        let part = [0.0, 1.0, 0.5, self.between(0.0, 1.0)][self.below(4) as usize];
        let gap = [0.0, 0.01, -0.01, self.between(-0.05, 0.05)][self.below(4) as usize];
        let corner: F3 = std::array::from_fn(|k| a[k] + part * (b[k] - a[k]) + normal[k] * gap);
        let mut other = || {
            let more = any(self.random);
            std::array::from_fn(|k| corner[k] + more[k] + normal[k] * 1.5)
        };
        let corners = [corner, other(), other()];
        let flags = if self.random.percent(50) { self.below(4) } else { self.below(256) };
        self.triangles.clear();
        self.turned_triangle(corners, flags);
        self.words(SHAPES + 4, &[!0]);
        self.far = [0.0, 0.02, self.between(0.0, 0.3)][self.below(3) as usize];
    }
    fn ridge(&mut self) {
        self.far = self.between(0.1, 0.4);
        let c = std::f32::consts::FRAC_1_SQRT_2;
        let (x, y) = (self.between(0.1, 0.6), self.between(0.2, 0.6));
        let shift = pick(self.random, &[0.0, 1e-5, 3e-5, 0.01]);
        let up = self.between(-0.1, 0.3) * if once_in(self.random, 3) { -1.0 } else { 1.0 };
        let place = [self.between(-0.5, 0.5), -y / c + shift, up];
        let k = self.below(3) as usize;
        let turned = |p: F3| -> F3 { std::array::from_fn(|j| p[(j + 3 - k) % 3]) };
        let at = self.shape(2, !0);
        self.numbers(at, &[x, y, y]);
        for (i, row) in [[1.0, 0.0, 0.0], [0.0, c, c], [0.0, -c, c], place].into_iter().enumerate() {
            let row = turned(row);
            self.numbers(at + 12 + 16 * i as u32, &[row[0], row[1], row[2], if i == 3 { 1.0 } else { 0.0 }]);
        }
        self.at = at + 0x4C;
        let corners = [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [self.between(-0.5, 0.5), 1.5, 0.0]];
        let flags = 0xE0 | self.below(32);
        self.turned_triangle(corners.map(turned), flags);
    }
    fn aligned(&mut self) {
        self.far = self.between(0.0, 0.4);
        let half: F3 = [(); 3].map(|()| (1 + self.below(4)) as f32 * 0.25);
        let k = self.below(3) as usize;
        let sign = sign(self.random);
        let at = self.shape(2, !0);
        self.numbers(at, &half);
        let mut rows: [F3; 3] = std::array::from_fn(|i| std::array::from_fn(|j| if (i + k) % 3 == j { sign } else { 0.0 }));
        if once_in(self.random, 3) {
            let c = std::f32::consts::FRAC_1_SQRT_2;
            for (i, row) in rows.iter_mut().enumerate() {
                match (i + k) % 3 {
                    0 => [row[0], row[1]] = [c, c],
                    1 => [row[0], row[1]] = [-c, c],
                    _ => {}
                }
            }
        }
        let mut step = |n: u32| (self.random.below(2 * n + 1) as f32 - n as f32) * 0.25;
        let up = half[(5 - k) % 3];
        let (x, y, more_x, more_y) = (step(4), step(4), step(1), step(1));
        let place = [x, y, pick(self.random, &[up, up + 0.1, up - 0.05, -up, 0.0])];
        for (i, row) in rows.into_iter().chain([place]).enumerate() {
            self.numbers(at + 12 + 16 * i as u32, &[row[0], row[1], row[2], if i == 3 { 1.0 } else { 0.0 }]);
        }
        self.at = at + 0x4C;
        let flags = self.below(256) | if self.random.percent(50) { 0xE0 } else { 0 };
        self.turned_triangle([[-0.5, -0.5, 0.0], [0.5 + more_x, -0.5, 0.0], [-0.5, 0.5 + more_y, 0.0]], flags);
    }
    /// A box as a hull, not turned, with exact planes. Returns half of its size.
    fn plain_hull(&mut self, is_shuffled: bool) -> F3 {
        let half: F3 = [(); 3].map(|()| pick(self.random, &[0.5, 1.0, 1.5]));
        let (mut vertices, mut faces) = box_body(half);
        if is_shuffled || !once_in(self.random, 4) {
            let mut to = [4, 5, 7, 6, 0, 1, 3, 2];
            if is_shuffled {
                (1..8).rev().for_each(|i| to.swap(i, self.below(i as u32 + 1) as usize));
            }
            vertices = to.map(|k| vertices[k]).to_vec();
            faces = faces.iter().map(|face| face.iter().map(|k| to.iter().position(|to| to == k).unwrap()).collect()).collect();
        }
        let at = self.shape(3, !0);
        for i in 0..16 {
            self.numbers(at + 4 * i, &[if i % 5 == 0 { 1.0 } else { 0.0 }]);
        }
        self.write_body(at + 0x40, &vertices, &faces);
        for k in 0..6 {
            put_half(&mut self.case.memory, at + 0x48 + 2 * k, k);
        }
        half
    }
    fn parallel(&mut self, is_shuffled: bool) {
        self.far = self.between(0.1, 0.4);
        let half = self.plain_hull(is_shuffled);
        // The first edge is beside the upper edge of the box along y.
        let gap = if once_in(self.random, 4) { f32::from_bits(half[0].to_bits() + self.below(4)) - half[0] } else { self.between(0.0, 0.2) };
        let (x, z) = (half[0] + gap, half[2] + self.between(0.0, 0.2));
        let ends = if once_in(self.random, 3) {
            let end = half[1] * self.between(0.85, 1.15) * sign(self.random);
            [end, end + self.between(-0.12, 0.12)]
        } else {
            [(); 2].map(|()| self.between(-1.2, 1.2) * half[1])
        };
        let third = [x + 1.0, self.between(-1.0, 1.0), z + self.between(0.0, 1.5)];
        let corners = [[x, ends[0], z], [x, ends[1], z], third];
        // The whole scene is turned, and the matrix of the hull with it.
        let k = self.below(3) as usize;
        let flags = pick(self.random, &[2, 0, 0xE2, 0x1E, 0xFF]);
        let corners = corners.map(|p| std::array::from_fn(|j| p[(j + 3 - k) % 3]));
        let is_flipped = self.random.percent(50);
        self.triangle(if is_flipped { [corners[2], corners[1], corners[0]] } else { corners }, flags, !0, 0);
        for i in 0..3 {
            let row: F3 = std::array::from_fn(|j| if (i + k) % 3 == j { 1.0 } else { 0.0 });
            self.numbers(SHAPES + 16 + 16 * i as u32, &row);
        }
    }
    fn end_at_corner(&mut self) {
        self.far = 0.3;
        let way = any(self.random).map(|x| 2.0 * x);
        let other = any(self.random);
        let normal = unit(cross(way, other));
        let (length, tilt, up) = (self.between(0.1, 0.45), self.between(0.0, 0.05), self.between(0.0, 0.3));
        let axis: F3 = std::array::from_fn(|k| way[k] * length + normal[k] * tilt);
        let at = self.shape(1, !0);
        // The corner is at 0, so nothing is rounded away before the job begins.
        let height = 0.2 + up;
        self.numbers(at, &[0, 1, 2].map(|k| axis[k] + normal[k] * height));
        self.numbers(at + 12, &axis);
        self.numbers(at + 24, &[0.25]);
        self.at = at + 28;
        let flags = 0xE0 | self.below(32);
        self.triangle([[0.0; 3], way, other], flags, !0, 0);
    }
    fn on_outline(&mut self) {
        let half = self.plain_hull(false);
        self.far = self.between(0.1, 0.4);
        let data = SHAPES + 0x10 + 0x40 + 0x48;
        for edge in 0..24 {
            let w = data + 24 * 8 + 20 * 6 + 20 * edge + 12;
            let before = f32::from_bits(word(&self.case.memory, w));
            self.numbers(w, &[before + 0.01]);
        }
        // The job's inverse of the matrix takes one step from every number, so these do too.
        for number in 0..24 {
            let before = word(&self.case.memory, data + 4 * number);
            self.words(data + 4 * number, &[before - 1]);
        }
        // Above the highest face, in line with one of its edges.
        let side = |random: &mut Random| if random.percent(50) { 1.0 } else { -1.0 };
        let corner = [half[0] * side(self.random), half[1] * side(self.random), half[2]];
        let part = pick(self.random, &[1.0, 0.5, 0.0]);
        let corner = if self.random.percent(50) { [corner[0] * part, corner[1], corner[2]] } else { [corner[0], corner[1] * part, corner[2]] };
        let mut other = || std::array::from_fn(|k| corner[k] + between(self.random, -1.0, 1.0) + if k == 2 { 1.5 } else { 0.0 });
        let corners = [corner, other(), other()];
        self.turned_triangle(corners, 0);
    }
    /// A triangle with corners on a grid, or in the planes at ±`planes`.
    fn grid_triangle(&mut self, planes: F3) {
        let corners = loop {
            let flat = self.below(5);
            let step = self.grid();
            let level = pick(self.random, &[step, planes[0], planes[1], planes[2], -planes[0], -planes[2]]);
            let corners: [F3; 3] = std::array::from_fn(|_| {
                std::array::from_fn(|k| {
                    let step = self.grid();
                    if k as u32 == flat { level } else { pick(self.random, &[step, planes[k], -planes[k]]) }
                })
            });
            let normal = cross(sub(corners[1], corners[0]), sub(corners[2], corners[0]));
            if dot(normal, normal) > 1e-6 {
                break corners;
            }
        };
        let flags = self.below(256);
        self.triangle(corners, flags, !0, 0);
        self.far = [0.0, 0.25, self.between(0.0, 0.4)][self.below(3) as usize];
    }
    fn grid(&mut self) -> f32 {
        (self.below(9) as f32 - 4.0) * 0.25
    }
    fn grid_hull(&mut self) {
        let half = self.plain_hull(false);
        self.grid_triangle(half);
    }
    fn grid_round(&mut self) {
        let planes = [(); 3].map(|()| self.grid());
        self.grid_triangle(planes);
        let kind = u32::from(!once_in(self.random, 4));
        let at = self.shape(kind, !0);
        let center = [(); 3].map(|()| self.grid());
        self.numbers(at, &center);
        let radius = pick(self.random, &[0.25, 0.5, 0.75]);
        if kind == 0 {
            self.numbers(at + 12, &[radius]);
            self.at = at + 16;
            return;
        }
        let only = if self.random.percent(50) { Some(self.below(3) as usize) } else { None };
        let mut axis: F3 = std::array::from_fn(|k| if only.is_some_and(|only| only != k) { 0.0 } else { self.grid() });
        if axis == [0.0; 3] {
            axis[only.unwrap_or(0)] = 0.5;
        }
        self.numbers(at + 12, &axis);
        self.numbers(at + 24, &[radius]);
        self.at = at + 28;
    }
    fn many(&mut self) {
        let base = [(); 3].map(|()| self.between(-60.0, 60.0));
        let count = 30 + self.below(20);
        self.triangles_around(base, 4.0, count);
        for _ in 0..30 + self.below(20) {
            let kind = self.below(2);
            self.shape_at_triangle(kind, 4.0);
        }
        self.far = 20.0;
    }

    /// The head, the ring and the descriptor.
    fn finish(mut self, kind: Kind) -> Case {
        const END: u32 = 0x4_0000;
        let spu = self.below(6);
        self.case.spu_number = spu;
        let own = [(); 3].map(|()| self.random.word());
        self.words(HEAD, &[self.shapes << 16 | self.triangles.len() as u32, LINES, self.far.to_bits(), own[0], own[1], own[2]]);
        let line = LINES + 32 * spu;
        let read_address = LINES + 0x200 + 16 * spu;
        // Near the end, or anywhere.
        let start = if once_in(self.random, 8) { END - 128 * self.below(3) } else { 128 * self.below(1000) };
        let mut read = 0x5_0000;
        if start < END - 0x100 && self.random.percent(50) {
            read = 128 * self.below(1 + start / 128);
        }
        if once_in(self.random, 5) {
            // The ring is full until the PPU reads on.
            read = if start >= END - 0x200 { 128 * self.below(3) } else { start + 128 * (1 + self.below(2)) };
            self.case.others.watch = (read_address, 1 + self.below(5), 0x5_0000);
        }
        let junk = [(); 2].map(|()| self.random.word());
        self.words(line, &[start, LINES + 0x300 + 16 * spu, junk[0], junk[1], read, read_address, RING, !0]);
        self.words(read_address, &[read]);
        let inputs =
            [(HEAD, 0x20), (SHAPES, a16(self.at - SHAPES)), (TRIANGLES, a16(52 * self.triangles.len() as u32))];
        self.case.head(&inputs, &[], 0, if kind == Kind::Many { 0x1_8000 } else { 0x1000 });
        self.case.text = format!(
            "{kind:?}: {} shapes, {} triangles, far {}, SPU {spu}, ring at {start:X}, read to {read:X}, {:X?}",
            self.shapes, self.triangles.len(), self.far, self.case.others.watch);
        self.case
    }
}

fn box_body(half: F3) -> (Vec<F3>, Outlines) {
    let vertices = (0..8).map(|i| std::array::from_fn(|k| if i >> k & 1 != 0 { half[k] } else { -half[k] })).collect();
    let faces = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
    (vertices, faces.iter().map(|face| face.to_vec()).collect())
}
