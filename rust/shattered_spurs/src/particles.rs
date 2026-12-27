//! What happens to particles in one step: gravity, up to four modules that push
//! them, time, and the picture each one shows. The kernels of job 16900ED7.
//!
//! A particle is 96 bytes. It is alive while its age is between 0 and its life.
//!
//! | Offset | |
//! |---|---|
//! | +0x00, +0x04 | Age, life |
//! | +0x08, +0x14 | Velocity, position |
//! | +0x20 | Four texture coordinates |
//! | +0x40, +0x4C | Two axes |
//! | +0x58 | Brightness |

use crate::fault::{Fault, on};
use crate::local_store::LocalStore;
use crate::math::{Arith, Exact, SIGN, exact, gt};
use crate::vector::{
    HALF, ONE, bits, cross, div, dot, exactly, first, inverse, load, matrix, note, number, numbers, rotate, select, sqrt, store, three, unit,
};

/// Bytes of a particle.
pub const PARTICLE: u32 = 96;
/// The parts of a particle.
#[allow(missing_docs)]
pub mod part {
    pub const AGE: u32 = 0;
    pub const LIFE: u32 = 4;
    pub const VELOCITY: u32 = 8;
    pub const POSITION: u32 = 0x14;
    pub const PICTURE: u32 = 0x20;
    pub const AXIS_S: u32 = 0x40;
    pub const AXIS_T: u32 = 0x4C;
    pub const BRIGHTNESS: u32 = 0x58;
}
/// The age of a particle that has died.
const DEAD: u32 = 0xBF80_0000;
/// Bounds without anything in them. The upper one is the smallest number above zero,
/// not the lowest number: the box of particles that are all below zero reaches up to
/// zero.
const NOWHERE_LOW: u32 = 0x7FFF_FFFF;
const NOWHERE_HIGH: u32 = 0x0080_0000;
/// Larger than what a fast form takes, and still a number to the processor.
const FAR: u32 = 0x7F7F_FFFF;

/// Bits of [`Emission::flags`].
mod shape {
    /// The bounds start with a ball, or with a box.
    pub const BALL: u32 = 2;
    pub const BOX: u32 = 4;
    /// They start with nothing.
    pub const NOTHING: u32 = 16;
    /// The particles are in the space of their emitter.
    pub const LOCAL: u32 = 64;
}
/// Bits of the emitter's first word.
mod picture {
    /// The pictures go with the age divided by the life.
    pub const BY_LIFE: u32 = 4;
    /// They start again after the last one.
    pub const LOOP: u32 = 8;
}
/// What a module does.
mod module_kind {
    pub const FORCE: u32 = 1;
    pub const PUSH: u32 = 2;
    pub const DRAG: u32 = 3;
    pub const PULL: u32 = 4;
    pub const VORTEX: u32 = 5;
    pub const COLLISION: u32 = 6;
}
const MODULES: u32 = 4;
const MODULE: u32 = 108;

/// Where everything is in the local store.
#[derive(Clone, Copy, Debug)]
#[allow(missing_docs)]
pub struct Cloud {
    pub particles: u32,
    pub count: u32,
    /// 0xF0 bytes.
    pub emitter: u32,
    /// 36 bytes for each picture, or 0.
    pub pictures: u32,
    /// 0x2B0 bytes.
    pub system: u32,
    /// Which of the system's eight emitters this is.
    pub slot: u32,
    /// 0x20 bytes for the result.
    pub bounds: u32,
}

/// The slot of the system that belongs to the emitter.
#[derive(Clone, Copy)]
struct Emission {
    flags: u32,
    extents: [u32; 3],
    scale: u32,
}

impl Cloud {
    fn emission(&self, ls: &LocalStore) -> Emission {
        let [flags, x, y, z, scale] = [0, 4, 8, 12, 16].map(|at| ls.word(self.system + 0x210 + 20 * self.slot + at));
        Emission { flags, extents: [x, y, z], scale }
    }
    /// The matrix of the emitter.
    fn matrix(&self) -> u32 {
        self.system + 0x0C
    }
    fn time_step(&self, ls: &LocalStore) -> u32 {
        ls.word(self.system + 4)
    }
    /// The modules that are on for this emitter.
    fn modules(&self, ls: &LocalStore) -> impl Iterator<Item = u32> + use<> {
        let mask = ls.word(self.system + 0x4C);
        let (emitter, first) = (1 << self.slot, self.system + 0x54);
        let on: [bool; MODULES as usize] =
            std::array::from_fn(|i| mask >> i & 1 != 0 && ls.word(first + MODULE * i as u32 + 4) & emitter != 0);
        (0..MODULES).filter(move |&i| on[i as usize]).map(move |i| first + MODULE * i)
    }
    /// Whether a module that is on tests for collisions. Nobody has seen one, and
    /// nothing here can do it.
    pub fn has_collision(&self, ls: &LocalStore) -> bool {
        self.modules(ls).any(|at| ls.word(at) == module_kind::COLLISION)
    }
    fn particle(&self, i: u32) -> u32 {
        self.particles + PARTICLE * i
    }

    /// One step for every particle, and the box around them.
    pub fn update<A: Arith>(&self, a: &mut A, ls: &mut LocalStore) {
        let emission = self.emission(ls);
        let start = exactly!(a, first_bounds, ls, self.matrix(), emission);
        self.fall(a, ls, emission);
        for at in self.modules(ls) {
            if (module_kind::FORCE..=module_kind::VORTEX).contains(&ls.word(at)) {
                let module = exactly!(a, prepare, self, ls, at, emission);
                push(a, ls, self, &module);
            }
        }
        let mut bounds = Bounds { live: 0, low: start[0], high: start[1] };
        let done = age(a, ls, self, &mut bounds, 0);
        if done < self.count {
            age(&mut Exact::new(), ls, self, &mut bounds, done);
        }
        self.choose_pictures(a, ls);
        ls.set_word(self.bounds, bounds.live);
        if let Some(words) = exactly!(a, last_bounds, ls, self, emission, &bounds) {
            ls.set_words(self.bounds + 4, &words);
        }
    }

    /// Gravity.
    fn fall<A: Arith>(&self, a: &mut A, ls: &mut LocalStore, emission: Emission) {
        #[inline(always)]
        fn change<A: Arith>(a: &mut A, ls: &LocalStore, cloud: &Cloud, emission: Emission) -> Option<[u32; 4]> {
            let (x, y) = (number(a, ls.word(cloud.emitter + 0xE0)), number(a, ls.word(cloud.emitter + 0xDC)));
            let factor = a.fm(x, y);
            if exact::eq(first(a, factor), 0) {
                return None;
            }
            let (gravity, dt) = (load(a, ls, cloud.system + 0x204), number(a, cloud.time_step(ls)));
            let force = a.fm(factor, gravity);
            let mut change = a.fm(force, dt);
            if emission.flags & shape::LOCAL != 0 && !on(Fault::GravityNotTurned) {
                let m = matrix(a, ls, cloud.matrix());
                change = rotate(a, &m, change);
                change = three(a, change);
            }
            Some(bits(a, change))
        }
        #[inline(always)]
        fn add<A: Arith>(a: &mut A, ls: &LocalStore, at: u32, change: [u32; 4]) -> [u32; 4] {
            let (v, change) = (load(a, ls, at), numbers(a, change));
            let v = a.fa(v, change);
            bits(a, v)
        }
        let Some(change) = exactly!(a, change, ls, self, emission) else { return };
        for i in 0..self.count {
            let at = self.particle(i);
            if !gt(0, ls.word(at)) {
                let v = exactly!(a, add, ls, at + part::VELOCITY, change);
                ls.set_words(at + part::VELOCITY, &v[..3]);
            }
        }
    }

    /// Copies the texture coordinates of the picture that each particle shows now.
    fn choose_pictures<A: Arith>(&self, a: &mut A, ls: &mut LocalStore) {
        let count = ls.word(self.emitter + 0xBC);
        if count == 0 || self.pictures == 0 {
            return;
        }
        let flags = ls.word(self.emitter);
        let [rate, cycles] = [0xC0, 0xC4].map(|at| ls.word(self.emitter + at));
        /// How far, in pictures.
        #[inline(always)]
        fn by_life<A: Arith>(a: &mut A, age: u32, life: u32, pictures: u32) -> u32 {
            let [age, life, pictures] = [age, life, pictures].map(|v| number(a, v));
            let n = a.fm(age, pictures);
            let n = div(a, n, life);
            first(a, n)
        }
        #[inline(always)]
        fn by_age<A: Arith>(a: &mut A, age: u32, rate: u32) -> u32 {
            let (age, rate) = (number(a, age), number(a, rate));
            let n = a.fm(rate, age);
            first(a, n)
        }
        let pictures = exact::fm(cycles, exact::from_u32(count));
        for i in 0..self.count {
            let at = self.particle(i);
            let age = ls.word(at);
            if gt(0, age) {
                continue;
            }
            let picture = if flags & picture::BY_LIFE != 0 {
                let life = ls.word(at + part::LIFE);
                exact::to_u32(exactly!(a, by_life, age, life, pictures)) % count
            } else {
                let picture = exact::to_u32(exactly!(a, by_age, age, rate));
                if flags & picture::LOOP != 0 && !on(Fault::PicturesStopAtLast) { picture % count } else { picture.min(count - 1) }
            };
            let from = self.pictures + 36 * picture + 4;
            for k in 0..8 {
                ls.set_raw_word(at + part::PICTURE + 4 * k, ls.raw_word(from + 4 * k));
            }
        }
    }
}

/// The matrix times a position, with the division by the fourth coordinate.
#[inline(always)]
fn place<A: Arith>(a: &mut A, m: &[A::F; 4], v: A::F) -> A::F {
    let turned = rotate(a, m, v);
    let moved = a.fa(turned, m[3]);
    let w = a.lane::<3>(moved);
    let k = inverse(a, w);
    let v = a.fm(moved, k);
    three(a, v)
}

/// The inverse of a matrix: for each number of it, two sums of three products that are
/// subtracted from each other. Each entry of a sum names the rows of two factors that
/// are multiplied first, and the row of the third.
#[inline(always)]
fn inverted<A: Arith>(a: &mut A, m: &[A::F; 4]) -> [A::F; 4] {
    type Sum = [[usize; 3]; 3];
    const SIDES: [[Sum; 2]; 4] = [
        [[[1, 2, 3], [2, 3, 1], [3, 1, 2]], [[2, 1, 3], [3, 2, 1], [1, 3, 2]]],
        [[[2, 0, 3], [3, 2, 0], [0, 3, 2]], [[0, 2, 3], [2, 3, 0], [3, 0, 2]]],
        [[[0, 1, 3], [1, 3, 0], [3, 0, 1]], [[1, 0, 3], [3, 1, 0], [0, 3, 1]]],
        [[[1, 0, 2], [2, 1, 0], [0, 2, 1]], [[0, 1, 2], [1, 2, 0], [2, 0, 1]]],
    ];
    // The last four have their products in another order.
    const LAST: [[Sum; 2]; 4] = [
        [[[3, 2, 1], [1, 3, 2], [2, 1, 3]], [[3, 1, 2], [1, 2, 3], [2, 3, 1]]],
        [[[3, 0, 2], [0, 2, 3], [2, 3, 0]], [[3, 2, 0], [0, 3, 2], [2, 0, 3]]],
        [[[3, 1, 0], [0, 3, 1], [1, 0, 3]], [[3, 0, 1], [0, 1, 3], [1, 3, 0]]],
        [[[2, 0, 1], [0, 1, 2], [1, 2, 0]], [[2, 1, 0], [0, 2, 1], [1, 0, 2]]],
    ];
    let m = m.map(|row| [a.lane::<0>(row), a.lane::<1>(row), a.lane::<2>(row), a.lane::<3>(row)]);
    let sum = |a: &mut A, sum: &Sum, [first, second, third]: [usize; 3]| {
        let mut total = None;
        for &[i, j, k] in sum.iter().rev() {
            let product = a.fm(m[i][first], m[j][second]);
            total = Some(match total {
                None => a.fm(product, m[k][third]),
                Some(total) => a.fma(product, m[k][third], total),
            });
        }
        total.expect("a sum has three products")
    };
    let number = |a: &mut A, sums: &[Sum; 2], columns: [usize; 3]| {
        let (plus, minus) = (sum(a, &sums[0], columns), sum(a, &sums[1], columns));
        a.fs(plus, minus)
    };
    let mut rows = [[m[0][0]; 4]; 4];
    // The four rows need columns c·d·b, c·d·a, a·b·d and a·b·c. In the second one the
    // two sums are the other way round.
    for k in 0..4 {
        let turned = [SIDES[k][1], SIDES[k][0]];
        rows[0][k] = number(a, &SIDES[k], [2, 3, 1]);
        rows[1][k] = number(a, &turned, [2, 3, 0]);
        rows[2][k] = number(a, &SIDES[k], [0, 1, 3]);
        rows[3][k] = number(a, &LAST[k], [0, 1, 2]);
    }
    let sum = a.fm(m[1][0], rows[0][1]);
    let sum = a.fma(m[0][0], rows[0][0], sum);
    let sum = a.fma(m[2][0], rows[0][2], sum);
    let determinant = a.fma(m[3][0], rows[0][3], sum);
    let k = inverse(a, determinant);
    rows.map(|row| {
        let mut words = [0; 4];
        for (word, v) in words.iter_mut().zip(row) {
            let v = a.fm(v, k);
            *word = first(a, v);
        }
        numbers(a, words)
    })
}

/// Bounds before any particle: low and high.
#[inline(always)]
fn first_bounds<A: Arith>(a: &mut A, ls: &LocalStore, matrix_at: u32, emission: Emission) -> [[u32; 4]; 2] {
    let Emission { flags, extents, .. } = emission;
    if flags & shape::NOTHING != 0 {
        let high = if on(Fault::EmptyBoundsAreLowest) { 0xFF7F_FFFF } else { NOWHERE_HIGH };
        return [[NOWHERE_LOW, NOWHERE_LOW, NOWHERE_LOW, 0], [high, high, high, 0]];
    }
    let m = matrix(a, ls, matrix_at);
    let middle = if flags & shape::LOCAL != 0 { a.float_zero() } else { load(a, ls, matrix_at + 0x30) };
    let reach = if flags & shape::BALL != 0 {
        numbers(a, [extents[0], extents[0], extents[0], 0])
    } else if flags & shape::BOX != 0 {
        let mut reach = [0, 1, 2].map(|k| {
            let extent = number(a, extents[k]);
            let part = a.fm(extent, m[k]);
            a.abs(part)
        });
        reach[0] = a.fa(reach[0], reach[1]);
        let reach = a.fa(reach[0], reach[2]);
        three(a, reach)
    } else {
        // As it is: not even a −0 changes.
        let raw = |at: u32| if flags & shape::LOCAL != 0 { 0 } else { ls.word(matrix_at + 0x30 + at) };
        return [[raw(0), raw(4), raw(8), 0]; 2];
    };
    let (low, high) = (a.fs(middle, reach), a.fa(middle, reach));
    [low, high].map(|v| bits(a, v))
}

/// A module, brought into the space of the particles.
#[derive(Clone, Copy, Debug, Default)]
struct Module<V> {
    /// The middle of a ball or of a turned box, or the low corner of a box.
    corner: V,
    /// The high corner.
    end: V,
    /// The axes of a turned box.
    axes: [V; 3],
    /// Where the module is, and where it points.
    center: V,
    axis: V,
    /// The axis with its strength.
    force: V,
    drag: V,
    /// In every lane: strength, where its reach starts, 1 / how wide that is, and k1.
    strength: V,
    near: V,
    width: V,
    limit: V,
    pull: V,
}
impl<V: Copy> Module<V> {
    fn map<W>(&self, mut f: impl FnMut(V) -> W) -> Module<W> {
        Module {
            corner: f(self.corner), end: f(self.end), axes: self.axes.map(&mut f), center: f(self.center), axis: f(self.axis),
            force: f(self.force), drag: f(self.drag), strength: f(self.strength), near: f(self.near), width: f(self.width),
            limit: f(self.limit), pull: f(self.pull),
        }
    }
}
/// The same in words, and what is compared as such.
#[derive(Clone, Copy, Debug)]
struct Prepared {
    kind: u32,
    volume: u32,
    module: Module<[u32; 4]>,
    /// The half sizes of a turned box, or the squared radius of a ball.
    half: [u32; 3],
    square: u32,
    /// Particles from this age on are left alone.
    age_limit: u32,
}

/// Shapes a module can be limited to.
mod volume {
    pub const BOX: u32 = 1;
    pub const BALL: u32 = 2;
    pub const TURNED_BOX: u32 = 4;
}

#[inline(always)]
fn prepare<A: Arith>(a: &mut A, cloud: &Cloud, ls: &LocalStore, at: u32, emission: Emission) -> Prepared {
    use module_kind::*;
    let [kind, _, volume] = [0, 4, 8].map(|k| ls.word(at + k));
    // Drag looks at the flags of the system, not of the emitter.
    let flags = if kind == DRAG && !on(Fault::DragSpaceOfEmitter) { ls.word(cloud.system) } else { emission.flags };
    let local = flags & shape::LOCAL != 0;
    let m = matrix(a, ls, cloud.matrix());
    let to = match ls.word(at + 0x34) {
        0 if !local => Some(m),
        1 if local => Some(inverted(a, &m)),
        _ => None,
    };
    let zero = a.float_zero();
    let mut module = Module {
        corner: zero, end: zero, axes: [zero; 3], center: zero, axis: zero, force: zero, drag: zero, strength: zero, near: zero,
        width: zero, limit: zero, pull: zero,
    };
    let mut center = load(a, ls, at + 0x38);
    let brought = |a: &mut A, offset: u32| {
        let v = load(a, ls, at + offset);
        let v = a.fa(v, center);
        to.map_or(v, |m| place(a, &m, v))
    };
    let mut axes = [load(a, ls, at + 0x44), load(a, ls, at + 0x50)];
    let half = [0, 4, 8].map(|k| ls.word(at + 0x18 + k));
    let mut square = 0;
    if volume & volume::BOX != 0 {
        let (middle, half) = (brought(a, 0x0C), load(a, ls, at + 0x18));
        module.corner = a.fs(middle, half);
        module.end = a.fa(middle, half);
    } else if volume & volume::BALL != 0 {
        module.corner = brought(a, 0x24);
        let radius = number(a, ls.word(at + 0x30));
        let radius = a.fm(radius, radius);
        square = first(a, radius);
    } else if volume & volume::TURNED_BOX != 0 {
        module.corner = brought(a, 0x24);
    }
    let mut axis = axes[0];
    if let Some(m) = &to {
        axes = axes.map(|v| {
            let v = rotate(a, m, v);
            three(a, v)
        });
        axis = axes[0];
        center = place(a, m, center);
        if kind == FORCE {
            axis = unit(a, axis);
        }
    }
    module.axes = [axes[0], axes[1], cross(a, axes[0], axes[1])];
    let [k0, k1, k2, k3] = [0x5C, 0x60, 0x64, 0x68].map(|k| number(a, ls.word(at + k)));
    let (dt, scale) = (number(a, cloud.time_step(ls)), number(a, emission.scale));
    let strength = a.fm(k0, dt);
    module.strength = a.fm(strength, scale);
    module.force = a.fm(axis, module.strength);
    if kind <= PUSH && !on(Fault::BoxAxisKept) {
        // The original keeps the force where the first axis of the volume was.
        module.axes[0] = module.force;
    }
    module.limit = k1;
    module.near = a.fm(scale, k2);
    match kind {
        PUSH => {
            let width = a.fms(scale, k3, module.near);
            module.width = inverse(a, width);
        }
        DRAG => {
            let (rates, one) = (load(a, ls, at + 0x5C), number(a, ONE));
            let lost = a.fm(dt, rates);
            let kept = a.fs(one, lost);
            let mask = a.gt(one, lost);
            module.drag = select(a, mask, kept, zero);
        }
        VORTEX => {
            let pull = a.fm(dt, k1);
            let pull = a.fm(scale, pull);
            module.pull = a.neg(pull);
        }
        _ => {}
    }
    module.center = center;
    module.axis = axis;
    // These can be as they were in the system: no arithmetic has looked at them.
    if !on(Fault::NeonRawNotNoted) {
        note(a, [center, axis, module.limit]);
    }
    let module = module.map(|v| bits(a, v));
    Prepared { kind, volume, module, half, square, age_limit: ls.word(cloud.emitter + 0x44) }
}

impl Prepared {
    #[inline(always)]
    fn contains<A: Arith>(&self, a: &mut A, m: &Module<A::F>, position: A::F) -> bool {
        if on(Fault::VolumeIgnored) {
            return true;
        }
        if self.volume & volume::BOX != 0 {
            let (below, above) = (a.gt(m.corner, position), a.gt(position, m.end));
            let outside = a.or(below, above);
            return !a.any(outside);
        }
        let from = a.fs(position, m.corner);
        if self.volume & volume::BALL != 0 {
            let square = dot(a, from, from);
            return !gt(first(a, square), self.square);
        }
        // The half sizes are in the other order than the axes.
        self.volume & volume::TURNED_BOX == 0 || (0..3).all(|i| {
            let along = dot(a, from, m.axes[i]);
            !gt(first(a, along) & !SIGN, self.half[2 - i])
        })
    }

    /// The new velocity of a particle.
    #[inline(always)]
    fn apply<A: Arith>(&self, a: &mut A, m: &Module<A::F>, position: A::F, velocity: A::F) -> Option<A::F> {
        use module_kind::*;
        if !self.contains(a, m, position) {
            return None;
        }
        Some(match self.kind {
            FORCE => a.fa(velocity, m.force),
            DRAG => a.fm(velocity, m.drag),
            PUSH => {
                let from = a.fs(position, m.center);
                let square = dot(a, from, from);
                let distance = sqrt(a, square);
                let past = a.fs(distance, m.near);
                let part = a.fm(m.width, past);
                let part = first(a, part);
                let part = if gt(ONE, part) { part } else { ONE };
                let part = number(a, if gt(0, part) { 0 } else { part });
                let one = number(a, ONE);
                let strength = a.fs(one, part);
                let v = a.fma(strength, m.force, velocity);
                let (square, most) = (dot(a, v, v), a.fm(m.limit, m.limit));
                if !gt(first(a, square), first(a, most)) || on(Fault::NoSpeedLimit) {
                    return Some(v);
                }
                let speed = sqrt(a, square);
                let k = div(a, m.limit, speed);
                a.fm(v, k)
            }
            PULL => {
                let from = a.fs(position, m.center);
                let square = dot(a, from, from);
                let distance = sqrt(a, square);
                let mut strength = distance;
                if !exact::eq(first(a, distance), 0) {
                    let minus = a.neg(m.strength);
                    strength = div(a, minus, distance);
                }
                a.fma(strength, from, velocity)
            }
            _ => {
                let from = a.fs(position, m.center);
                let square = dot(a, from, from);
                if exact::eq(first(a, square), 0) {
                    return None;
                }
                let distance = sqrt(a, square);
                let k = inverse(a, distance);
                let out = a.fm(from, k);
                let around = if on(Fault::VortexTurnsBack) { cross(a, m.axis, out) } else { cross(a, out, m.axis) };
                let v = a.fma(m.strength, around, velocity);
                let v = a.fma(out, m.pull, v);
                let square = dot(a, v, v);
                let speed = sqrt(a, square);
                if !gt(first(a, speed), first(a, m.near)) {
                    return Some(v);
                }
                let k = inverse(a, speed);
                let v = a.fm(v, k);
                a.fm(v, m.near)
            }
        })
    }
}

/// One module on every particle that is young enough, and in its volume.
fn push<A: Arith>(a: &mut A, ls: &mut LocalStore, cloud: &Cloud, prepared: &Prepared) {
    #[inline(always)]
    fn one<A: Arith>(a: &mut A, ls: &LocalStore, at: u32, prepared: &Prepared, m: &Module<A::F>) -> Option<[u32; 4]> {
        let position = load(a, ls, at + part::POSITION);
        let velocity = load(a, ls, at + part::VELOCITY);
        note(a, [position]);
        let v = prepared.apply(a, m, position, velocity)?;
        Some(bits(a, v))
    }
    let module = prepared.module.map(|v| numbers(a, v));
    note(a, [module.corner, module.end]);
    if !a.exact() {
        // Only an `Arith` that has limits comes here.
        return push(&mut Exact::new(), ls, cloud, prepared);
    }
    for i in 0..cloud.count {
        let at = cloud.particle(i);
        let age = ls.word(at);
        if gt(0, age) || !gt(prepared.age_limit, age) {
            continue;
        }
        let mut v = one(a, ls, at, prepared, &module);
        if !a.exact() {
            v = one(&mut Exact::new(), ls, at, prepared, &prepared.module);
        }
        if let Some(v) = v {
            ls.set_words(at + part::VELOCITY, &v[..3]);
        }
    }
}

/// The bounds so far.
struct Bounds {
    live: u32,
    low: [u32; 4],
    high: [u32; 4],
}

/// Makes the particles from `start` on older, and moves them. Returns the number of
/// the first one that needs [`Exact`]; the bounds are those before it.
fn age<A: Arith>(a: &mut A, ls: &mut LocalStore, cloud: &Cloud, bounds: &mut Bounds, start: u32) -> u32 {
    let empty = bounds.low[0] == NOWHERE_LOW;
    // To a fast form the empty bound is not a number. This is as good: everything it
    // takes is below.
    let low = if empty && !A::PER_LANE { [FAR, FAR, FAR, 0] } else { bounds.low };
    let (mut low, mut high) = (numbers(a, low), numbers(a, bounds.high));
    note(a, [high]);
    if !empty {
        note(a, [low]);
    }
    if !a.exact() {
        return start;
    }
    let dt = number(a, cloud.time_step(ls));
    let mut live = 0;
    let mut end = cloud.count;
    for i in start..cloud.count {
        let at = cloud.particle(i);
        let age = ls.word(at);
        if gt(0, age) {
            continue;
        }
        let now = number(a, age);
        let now = a.fa(now, dt);
        let now = first(a, now);
        if gt(now, ls.word(at + part::LIFE)) {
            if !a.exact() {
                end = i;
                break;
            }
            ls.set_word(at, DEAD);
            continue;
        }
        let (velocity, position) = (load(a, ls, at + part::VELOCITY), load(a, ls, at + part::POSITION));
        let position = a.fma(dt, velocity, position);
        note(a, [position]);
        if !a.exact() {
            end = i;
            break;
        }
        ls.set_word(at, now);
        store(a, ls, at + part::POSITION, position);
        let (above, below) = (a.gt(position, high), a.gt(low, position));
        high = select(a, above, position, high);
        low = select(a, below, position, low);
        live += 1;
    }
    if live > 0 {
        bounds.live += live;
        [bounds.low, bounds.high] = [low, high].map(|v| bits(a, v));
    }
    end
}

/// The box around the particles: its middle, half its size, and the size of one
/// particle. `None` if there is nothing in it.
#[inline(always)]
fn last_bounds<A: Arith>(a: &mut A, ls: &LocalStore, cloud: &Cloud, emission: Emission, bounds: &Bounds) -> Option<[u32; 7]> {
    let (mut low, mut high) = (numbers(a, bounds.low), numbers(a, bounds.high));
    note(a, [low, high]);
    if emission.flags & shape::LOCAL != 0 && !on(Fault::BoundsNotTurned) {
        let m = matrix(a, ls, cloud.matrix());
        let (x, y) = (rotate(a, &m, low), rotate(a, &m, high));
        let (x_larger, y_larger) = (a.gt(x, y), a.gt(y, x));
        let (larger, smaller) = (select(a, y_larger, y, x), select(a, x_larger, y, x));
        (low, high) = (a.fa(smaller, m[3]), a.fa(larger, m[3]));
    }
    if exact::eq(first(a, low), NOWHERE_LOW) {
        return None;
    }
    let mut largest = NOWHERE_HIGH;
    for i in 0..8 {
        let key = ls.word(cloud.emitter + 0x5C + 4 * i);
        if gt(key, largest) {
            largest = key;
        }
    }
    let half = number(a, HALF);
    let [largest, size, scale] = [largest, ls.word(cloud.emitter + 0x4C), emission.scale].map(|v| number(a, v));
    let size = a.fm(size, half);
    let size = a.fm(size, scale);
    let size = a.fm(largest, size);
    let reach = a.fs(high, low);
    let reach = a.fm(reach, half);
    let middle = a.fa(low, reach);
    let reach = a.fa(reach, size);
    let [m, r] = [middle, reach].map(|v| bits(a, v));
    Some([m[0], m[1], m[2], r[0], r[1], r[2], first(a, size)])
}
