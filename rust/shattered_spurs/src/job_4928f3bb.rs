//! Job 4928F3BBDBAC320E: moves a trail along with what draws it: the producer of what
//! job 9811847F draws.
//!
//! Inputs: settings, state, nodes, points and this frame. The nodes are a ring, newest
//! at the head, and each has up to four points across the trail. At a fixed rate the
//! emitter leaves a node behind, with some nodes between it and the last one, whose
//! points go on a curve as soon as its next nodes are known.
//!
//! State, points, nodes and the result go back where they came from. Before that nothing
//! outside has changed.

use crate::fault::{Fault, on};
use crate::local_store::{LocalStore, a16};
use crate::math::{Lane, SIGN, exact, gt};
use crate::single::{HALF, MINUS_ONE, ONE, Single, V3, add, along, div, each, length, scale, singly, sub, vector};
use crate::transfer::{Backend, Entry, Error, Transfer, Transfers, command, inputs};

/// Settings.
const LIFE: u32 = 0x1C0;
const RATE: u32 = 0x1D8;
const BETWEEN: u32 = 0x1DC;
const NODES: u32 = 0x1E0;
/// Seconds in which v, the coordinate along the trail, goes from 1 to 0.
const PERIOD: u32 = 0x1E4;
const SETTINGS: u32 = 0x200;

/// State. The address of the nodes is at its start.
const HEAD: u32 = 4;
const CAPACITY: u32 = 8;
const LIVE: u32 = 0x0C;
/// A byte: the emitter stands still.
const HOLD: u32 = 0x10;
const OLD_MATRIX: u32 = 0x18;
const HAS_OLD_MATRIX: u32 = 0x58;
const SINCE_NODE: u32 = 0x5C;
const OFFSET: u32 = 0x60;
/// How many nodes were held, and their addresses.
const HELD: u32 = 0x64;
const HELD_NODES: u32 = 0x68;
const MATRIX_IS_GOOD: u32 = 0xB8;
const POINTS: u32 = 0xC8;
/// The bone of each point, and its place there.
const BONES: u32 = 0xCC;
const PLACES: u32 = 0xDC;
const HAS_CENTER: u32 = 0x150;
const VERTICES: u32 = 0x158;
const V: u32 = 0x15C;
const LENGTH: u32 = 0x160;
/// A byte: there is a new node.
const EMITTED: u32 = 0x168;
const STATE: u32 = 0x170;

/// This frame. The result is at its start: the center of a box, and half its size.
const TIME: u32 = 0x18;
/// A byte: no more nodes.
const STOP: u32 = 0x1C;
/// Addresses: of the frame, the nodes, the state and the points.
const FRAME_ADDRESS: u32 = 0x24;
const NODES_ADDRESS: u32 = 0x2C;
const STATE_ADDRESS: u32 = 0x34;
const POINTS_ADDRESS: u32 = 0x3C;
const CENTER: u32 = 0x40;
const MATRIX: u32 = 0x50;
const BONE_MATRICES: u32 = 0x90;
const RESULT: u32 = 0x20;

/// Points of a node, and held nodes, that the state has room for.
const MOST_POINTS: u32 = 4;
const MOST_HELD: u32 = 20;
/// Bytes of a node and of a point.
const NODE: u32 = 24;
const POINT: u32 = 12;
/// The largest transfer.
const LARGEST: u32 = 0x4000;
/// More steps than any sound trail takes. The original would never end with some others.
const MOST_STEPS: u32 = 100_000;

/// The least time that a node has left: 0.00001.
const LEAST_TIME: u32 = 0x3727_C5AC;
/// Points that are closer than this have no direction: 0.0001.
const SHORT: u32 = 0x38D1_B717;
const THREE: u32 = 0x4040_0000;
const MINUS_TWO: u32 = 0xC000_0000;
const MINUS_THREE: u32 = 0xC040_0000;

mod flag {
    pub const ALIVE: u32 = 1;
    /// It stays where it is, and only ages.
    pub const HELD: u32 = 2;
    /// The curves go past it: it is between two others.
    pub const BETWEEN: u32 = 8;
}

/// A node as it is in memory. The links are addresses, 0 for none.
#[derive(Clone, Copy)]
struct Node {
    /// Seconds left.
    time: u32,
    v: u32,
    flags: u32,
    /// From the head, along the trail.
    distance: u32,
    newer: u32,
    older: u32,
}
impl Node {
    fn read(ls: &LocalStore, at: u32) -> Self {
        let [time, v, flags, distance, newer, older] = [0, 4, 8, 12, 16, 20].map(|k| ls.word(at + k));
        Self { time, v, flags, distance, newer, older }
    }
    fn write(&self, ls: &mut LocalStore, at: u32) {
        ls.set_words(at, &[self.time, self.v, self.flags, self.distance, self.newer, self.older]);
    }
    fn is(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }
}

/// Runs the job that is set up in `ls`. `float_rz` is as in [`crate::transfer::Options`].
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T, backend: Backend, float_rz: bool) -> Result<(), Error> {
    let tag = ls.word(entry.context + 0x24) & 31;
    let (inputs, count) = inputs::<5>(ls, entry)?;
    if count != 5 {
        return Err(Error::MissingInput);
    }
    let [(settings, _), (state, _), (nodes_at, nodes_room), (points_at, points_room), (frame, frame_size)] = inputs;
    let is_whole = inputs[0].1 >= SETTINGS && inputs[1].1 >= STATE && frame_size >= BONE_MATRICES;
    if !is_whole || inputs.iter().any(|(at, _)| at % 16 != 0) {
        return Err(Error::BadMesh);
    }
    let (most, across) = (ls.word(settings + NODES), ls.word(state + POINTS));
    let (head, capacity) = (ls.word(state + HEAD), ls.word(state + CAPACITY));
    let (base, held) = (ls.word(state), ls.word(state + HELD));
    // One transfer takes all nodes, and so there are not many.
    let is_sound = most <= LARGEST / NODE && across <= MOST_POINTS && head < most && capacity <= most
        && held <= MOST_HELD && ls.word(settings + BETWEEN) <= most
        && base != 0 && base.checked_add(NODE * most).is_some();
    if !is_sound {
        return Err(Error::BadMesh);
    }
    let [nodes_size, points_size] = [NODE * most, POINT * most * across].map(a16);
    let bones: [u32; MOST_POINTS as usize] = std::array::from_fn(|i| ls.word(state + BONES + 4 * i as u32));
    let bones_fit = bones[..across as usize].iter().all(|&bone| bone < (frame_size - BONE_MATRICES) / 64);
    if a16(nodes_room) < nodes_size || a16(points_room) < points_size || !bones_fit {
        return Err(Error::BadMesh);
    }
    let puts = [
        (state, STATE_ADDRESS, STATE), (points_at, POINTS_ADDRESS, points_size), (nodes_at, NODES_ADDRESS, nodes_size),
        (frame, FRAME_ADDRESS, RESULT),
    ]
    .map(|(local, address, size)| Transfer { command: command::PUT, local, address: ls.word(frame + address), size, tag });
    if puts.iter().any(|put| put.address % 16 != 0 || put.size > LARGEST) {
        return Err(Error::Halts);
    }
    if puts.iter().any(|put| put.address == 0 && put.size != 0) {
        return Err(Error::BadDescriptor);
    }

    let nodes = (0..most).map(|i| Node::read(ls, nodes_at + NODE * i)).collect();
    // Behind the points of the nodes are those before the first node, and after the last.
    let points = (0..most * across).map(|i| vector(ls, points_at + POINT * i)).chain([[0; 3]; 2 * MOST_POINTS as usize]).collect();
    let trail = Trail { ls, settings, state, frame, base, nodes, points, across: across as usize, bones, steps: 0 };
    let (nodes, points) = singly(backend, float_rz, trail)?;
    for (at, node) in (nodes_at..).step_by(NODE as usize).zip(&nodes) {
        node.write(ls, at);
    }
    for (at, point) in (points_at..).step_by(POINT as usize).zip(&points[..(most * across) as usize]) {
        ls.set_words(at, point);
    }
    if on(Fault::HeldListMoved) {
        // Where the nodes were here, not where they go.
        for at in (state + HELD_NODES..).step_by(4).take(held as usize) {
            ls.set_word(at, ls.word(at).wrapping_sub(ls.word(frame + NODES_ADDRESS)).wrapping_add(nodes_at));
        }
    }

    // From here on others see it.
    for put in puts {
        t.transfer(ls, put)?;
    }
    Ok(())
}

struct Trail<'a, 'b> {
    ls: &'a mut LocalStore<'b>,
    settings: u32,
    state: u32,
    frame: u32,
    /// The address of the first node.
    base: u32,
    nodes: Vec<Node>,
    /// For each node one behind the other.
    points: Vec<V3>,
    /// Points of a node.
    across: usize,
    bones: [u32; MOST_POINTS as usize],
    steps: u32,
}
impl Single for Trail<'_, '_> {
    type Output = Result<(Vec<Node>, Vec<V3>), Error>;
    fn run<M: Lane>(mut self) -> Self::Output {
        self.step::<M>()?;
        Ok((self.nodes, self.points))
    }
}

/// A direction and how far it is there. What is too close has none.
fn direction<M: Lane>(way: V3) -> (V3, u32) {
    let length = length::<M>(way);
    (if gt(SHORT, length) { [0; 3] } else { scale::<M>(way, div::<M>(ONE, length)) }, length)
}
fn at_least_some_time(time: u32) -> u32 {
    if gt(LEAST_TIME, time) { LEAST_TIME } else { time }
}

impl Trail<'_, '_> {
    fn setting(&self, at: u32) -> u32 {
        self.ls.word(self.settings + at)
    }
    fn state(&self, at: u32) -> u32 {
        self.ls.word(self.state + at)
    }
    fn set_state(&mut self, at: u32, word: u32) {
        self.ls.set_word(self.state + at, word);
    }
    fn count(&mut self, at: u32, more: u32) {
        self.set_state(at, self.state(at).wrapping_add(more));
    }
    /// Vertices of a node: a single point becomes two.
    fn vertices(&self) -> u32 {
        self.across.max(2) as u32
    }
    fn tick(&mut self) -> Result<(), Error> {
        self.steps += 1;
        if self.steps > MOST_STEPS { Err(Error::BadMesh) } else { Ok(()) }
    }

    // The ring.
    fn head(&self) -> usize {
        self.state(HEAD) as usize
    }
    fn after(&self, node: usize) -> Result<usize, Error> {
        // The original stops at a ring of nothing.
        (node + 1).checked_rem(self.state(CAPACITY) as usize).ok_or(Error::Halts)
    }
    fn oldest(&self) -> Result<Option<usize>, Error> {
        self.after(self.head()).map(Some)
    }
    /// The node at `address`, if there is one.
    fn node_at(&self, address: u32, base: u32) -> Result<usize, Error> {
        let offset = address.wrapping_sub(base);
        let node = (offset / NODE) as usize;
        if offset % NODE == 0 && node < self.nodes.len() { Ok(node) } else { Err(Error::BadMesh) }
    }
    fn follow(&self, link: u32) -> Result<Option<usize>, Error> {
        if link == 0 { Ok(None) } else { self.node_at(link, self.base).map(Some) }
    }
    fn newer(&self, node: usize) -> Result<Option<usize>, Error> {
        self.follow(self.nodes[node].newer)
    }
    fn older(&self, node: usize) -> Result<Option<usize>, Error> {
        self.follow(self.nodes[node].older)
    }
    fn address(&self, node: usize) -> u32 {
        self.base + NODE * node as u32
    }
    /// Makes the oldest node the head.
    fn advance(&mut self) -> Result<usize, Error> {
        let old = self.head();
        let new = self.after(old)?;
        let oldest = self.after(new)?;
        self.set_state(HEAD, new as u32);
        self.nodes[new].newer = 0;
        self.nodes[new].older = self.address(old);
        self.nodes[old].newer = self.address(new);
        self.nodes[oldest].older = 0;
        if !self.nodes[new].is(flag::ALIVE) {
            self.count(LIVE, 1);
            self.count(VERTICES, self.vertices());
        }
        Ok(new)
    }

    // Points.
    /// Where the points of a node start.
    fn points_of(&self, node: usize) -> usize {
        node * self.across
    }
    /// The place of point `i` now: with its bone, and then with the matrix at `matrix`.
    fn place<M: Lane>(&self, i: usize, matrix: u32) -> V3 {
        let bone = self.frame + BONE_MATRICES + 64 * self.bones[i];
        let place = vector(self.ls, self.state + PLACES + POINT * i as u32);
        let matrix: [[u32; 4]; 4] = std::array::from_fn(|row| self.ls.words4(matrix + 16 * row as u32));
        let rows: [[u32; 4]; 4] = std::array::from_fn(|row| {
            let b = self.ls.words4(bone + 16 * row as u32);
            std::array::from_fn(|c| {
                let sum = M::fma(b[0], matrix[0][c], M::fm(b[1], matrix[1][c]));
                M::fma(b[3], matrix[3][c], M::fma(b[2], matrix[2][c], sum))
            })
        });
        let [x, y, z, w] = std::array::from_fn(|c| {
            let sum = M::fma(place[0], rows[0][c], M::fm(place[1], rows[1][c]));
            M::fa(M::fma(place[2], rows[2][c], sum), rows[3][c])
        });
        scale::<M>([x, y, z], div::<M>(ONE, w))
    }
    fn place_before<M: Lane>(&self, i: usize) -> V3 {
        self.place::<M>(i, self.state + OLD_MATRIX)
    }
    fn place_now<M: Lane>(&self, i: usize) -> V3 {
        self.place::<M>(i, self.frame + MATRIX)
    }

    /// One frame.
    fn step<M: Lane>(&mut self) -> Result<(), Error> {
        let time = self.ls.word(self.frame + TIME);
        let stops = self.ls.byte(self.frame + STOP) != 0;
        let holds = self.ls.byte(self.state + HOLD) != 0;
        let mut since = M::fa(self.state(SINCE_NODE), time);
        let wait = div::<M>(ONE, self.setting(RATE));
        if !gt(wait, since) {
            // One node, however long the frame was.
            while !gt(wait, since) {
                self.tick()?;
                since = M::fs(since, wait);
            }
            if !stops && !holds {
                self.catch_up::<M>()?;
                self.emit::<M>(M::fs(time, self.state(OFFSET)))?;
                self.set_state(OFFSET, 0);
                self.set_state(HELD, 0);
            }
        }
        self.set_state(SINCE_NODE, since);

        self.set_state(VERTICES, 0);
        if self.state(LIVE) != 0 {
            let head = self.head();
            if !holds {
                for i in 0..self.across {
                    let at = self.points_of(head) + i;
                    self.points[at] = self.place_now::<M>(i);
                }
            }
            if (holds || stops) && !on(Fault::HeadNotHeld) {
                self.nodes[head].flags |= flag::HELD;
            }
            self.decay::<M>(time)?;
        }
        let v = self.state(V);
        if gt(self.setting(PERIOD), 0) && gt(0, v) && !on(Fault::VNotWrapped) {
            self.wrap::<M>(v)?;
        }
        self.bounds::<M>()?;
        if !on(Fault::OldMatrixUnknown) {
            self.set_state(HAS_OLD_MATRIX, self.state(MATRIX_IS_GOOD));
        }
        // It does not overlap: they are in two inputs.
        self.ls.copy(self.frame + MATRIX, self.state + OLD_MATRIX, 64).ok_or(Error::BadMesh)
    }

    /// Leaves a node behind, and others between it and the last one. `time` is how long
    /// ago that was.
    fn emit<M: Lane>(&mut self, time: u32) -> Result<(), Error> {
        let old = self.head();
        let old_points = self.points_of(old);
        let new = self.advance()?;
        let full_life = self.setting(LIFE);
        if self.state(LIVE) == 0 {
            self.set_state(V, full_life);
        }
        let is_going_on = self.nodes[old].is(flag::ALIVE);
        let (between, life) = if is_going_on { (self.setting(BETWEEN), self.nodes[old].time) } else { (0, full_life) };
        let part = div::<M>(ONE, exact::from_u32(between + 1));
        let time = if is_going_on { M::fm(part, time) } else { 0 };
        let v = self.state(V);
        let node = &mut self.nodes[new];
        node.time = at_least_some_time(M::fa(time, life));
        node.flags = flag::ALIVE | flag::BETWEEN;
        node.v = v;
        self.set_state(V, M::fma(time, div::<M>(MINUS_ONE, self.setting(PERIOD)), v));
        let points = self.points_of(new);
        for i in 0..self.across {
            self.points[points + i] = self.place_before::<M>(i);
        }
        if between > 0 {
            // They go straight there, in equal steps.
            let mut steps = [[0; 3]; MOST_POINTS as usize];
            for (i, step) in steps.iter_mut().enumerate().take(self.across) {
                let from = self.points[old_points + i];
                *step = scale::<M>(sub::<M>(self.points[points + i], from), part);
                self.points[points + i] = add::<M>(from, *step);
            }
            let less = M::fm(time, div::<M>(ONE, self.setting(PERIOD)));
            for j in 0..between {
                self.tick()?;
                let new = self.advance()?;
                let number = exact::from_u32(j + 2);
                let v = self.state(V);
                let node = &mut self.nodes[new];
                node.time = at_least_some_time(M::fma(time, number, life));
                node.flags = flag::ALIVE | flag::BETWEEN;
                node.v = v;
                self.set_state(V, M::fs(v, less));
                let points = self.points_of(new);
                for (i, step) in steps.into_iter().enumerate().take(self.across) {
                    self.points[points + i] = along::<M>(self.points[old_points + i], step, number);
                }
            }
        }
        if !on(Fault::HeadStaysBetween) {
            let head = self.head();
            self.nodes[head].flags &= !flag::BETWEEN;
        }
        self.ls.0[(self.state + EMITTED) as usize] = 1;
        Ok(())
    }

    /// Moves the nodes that were held to where the emitter would have left them, had it
    /// gone on evenly, and makes new curves around them.
    fn catch_up<M: Lane>(&mut self) -> Result<(), Error> {
        let count = self.state(HELD);
        if count == 0 || self.state(HAS_OLD_MATRIX) & 1 == 0 {
            return Ok(());
        }
        // The addresses are relative to where the nodes go.
        let base = self.ls.word(self.frame + NODES_ADDRESS);
        let held: Vec<usize> =
            (0..count).map(|i| self.node_at(self.state(HELD_NODES + 4 * i), base)).collect::<Result<_, _>>()?;
        if held.iter().any(|&node| self.nodes[node].is(flag::HELD)) {
            return Ok(());
        }
        let part = div::<M>(ONE, exact::from_u32(count + 1));
        let step: Vec<V3> =
            (0..self.across).map(|i| scale::<M>(sub::<M>(self.place_now::<M>(i), self.place_before::<M>(i)), part)).collect();
        let mut way = step.clone();
        for held in held {
            let points = self.points_of(held);
            for i in 0..self.across {
                self.points[points + i] = add::<M>(self.points[points + i], way[i]);
                way[i] = add::<M>(way[i], step[i]);
            }
            let mut window = [None; 4];
            let mut next = self.oldest()?;
            while let Some(node) = next {
                self.tick()?;
                if !self.nodes[node].is(flag::ALIVE) {
                    window = [None; 4];
                } else {
                    self.count(VERTICES, self.vertices());
                    self.push(&mut window, node);
                    let is_last = node == held && !self.nodes[node].is(flag::BETWEEN);
                    if is_last && !on(Fault::CaughtUpNotSmooth) {
                        self.smooth::<M>(window)?;
                    }
                }
                next = self.newer(node)?;
            }
        }
        Ok(())
    }
    /// Adds a node to the last four that curves go through. With none between them there
    /// are no curves.
    fn push(&self, window: &mut [Option<usize>; 4], node: usize) {
        if !self.nodes[node].is(flag::BETWEEN) && self.setting(BETWEEN) != 0 {
            *window = [window[1], window[2], window[3], Some(node)];
        }
    }

    /// All nodes get older. Then a new curve goes to the head, which moves.
    fn decay<M: Lane>(&mut self, time: u32) -> Result<(), Error> {
        if self.state(LIVE) == 1 && !on(Fault::LastNodeAges) {
            return Ok(());
        }
        let head = self.head();
        let mut window = [None; 4];
        let mut next = self.oldest()?;
        while let Some(node) = next {
            self.tick()?;
            let is_alive = self.nodes[node].is(flag::ALIVE)
                && if node != head {
                    self.age::<M>(node, time)
                } else {
                    // This one counts even if its time is over.
                    if self.nodes[node].is(flag::HELD) {
                        self.age::<M>(node, time);
                    } else {
                        self.nodes[node].time = self.setting(LIFE);
                    }
                    true
                };
            if is_alive {
                self.count(VERTICES, self.vertices());
                self.push(&mut window, node);
                if node == head && !self.nodes[node].is(flag::BETWEEN) {
                    self.smooth::<M>(window)?;
                }
            } else {
                window = [None; 4];
            }
            next = self.newer(node)?;
        }
        Ok(())
    }
    /// Whether the node is still alive when it is `time` older.
    fn age<M: Lane>(&mut self, node: usize, time: u32) -> bool {
        let node = &mut self.nodes[node];
        let left = M::fs(node.time, time);
        if gt(left, 0) {
            node.time = left;
        } else {
            (node.time, node.flags) = (0, 0);
        }
        let is_alive = node.is(flag::ALIVE);
        if !is_alive {
            self.count(LIVE, u32::MAX);
        }
        is_alive
    }

    /// Puts the nodes between the last three of four on curves through all of them.
    fn smooth<M: Lane>(&mut self, window: [Option<usize>; 4]) -> Result<(), Error> {
        let [first, second, Some(third), Some(last)] = window else { return Ok(()) };
        let [c, d] = [third, last].map(|node| self.points_of(node));
        let Some(second) = second else {
            self.line::<M>(c, d, third)?;
            return self.set_times::<M>(third, last);
        };
        let b = self.points_of(second);
        let spare = self.nodes.len() * self.across;
        let (before, after) = (first.map_or(spare, |first| self.points_of(first)), spare + MOST_POINTS as usize);
        if first.is_none() {
            self.go_on::<M>(c, b, before);
        }
        self.go_on::<M>(c, d, after);
        self.curve::<M>([before, b, c, d], second)?;
        self.curve::<M>([b, c, d, after], third)?;
        self.set_times::<M>(second, third)?;
        self.set_times::<M>(third, last)
    }
    /// Makes the points at `to` that come after those at `from` and `through`.
    fn go_on<M: Lane>(&mut self, from: usize, through: usize, to: usize) {
        for i in 0..self.across {
            let last = self.points[through + i];
            self.points[to + i] = add::<M>(last, sub::<M>(last, self.points[from + i]));
        }
    }
    /// Puts the nodes behind `node` between the points at `from` and `to`.
    fn line<M: Lane>(&mut self, from: usize, to: usize, node: usize) -> Result<(), Error> {
        let between = self.setting(BETWEEN);
        let all = exact::from_u32(between + 1);
        let mut next = self.newer(node)?;
        for j in 1..=between {
            let Some(node) = next else { break };
            self.tick()?;
            let part = div::<M>(exact::from_u32(j), all);
            let points = self.points_of(node);
            for i in 0..self.across {
                let from = self.points[from + i];
                self.points[points + i] = along::<M>(from, sub::<M>(self.points[to + i], from), part);
            }
            next = self.newer(node)?;
        }
        Ok(())
    }
    /// Puts the nodes behind `node` on a curve between the middle two of four places.
    fn curve<M: Lane>(&mut self, places: [usize; 4], node: usize) -> Result<(), Error> {
        let between = self.setting(BETWEEN);
        let all = exact::from_u32(between + 1);
        // The curve has steps as long as the one before it, and is stretched in the end.
        let mut shapes = [(0, [0; 3], [0; 3]); MOST_POINTS as usize];
        for (i, shape) in shapes.iter_mut().enumerate().take(self.across) {
            let [a, b, c, d] = places.map(|at| self.points[at + i]);
            let before = length::<M>(sub::<M>(b, a));
            let (way, length) = direction::<M>(sub::<M>(c, b));
            let stretch = if gt(SHORT, before) { 0 } else { div::<M>(length, before) };
            let (next_way, _) = direction::<M>(sub::<M>(d, c));
            let step = if on(Fault::StepOfThisLength) { length } else { before };
            let end = along::<M>(b, way, step);
            *shape = (if on(Fault::CurveNotStretched) { ONE } else { stretch }, end, along::<M>(end, next_way, step));
        }
        let mut next = self.newer(node)?;
        for j in 1..=between {
            let Some(node) = next else { break };
            self.tick()?;
            let part = div::<M>(exact::from_u32(j), all);
            let square = M::fm(part, part);
            let cube = M::fm(square, part);
            let of_end_way = M::fs(cube, square);
            let of_end = M::fma(square, THREE, M::fm(cube, MINUS_TWO));
            let of_way = M::fa(part, M::fma(square, MINUS_TWO, cube));
            let of_start = M::fa(M::fma(square, MINUS_THREE, M::fa(cube, cube)), ONE);
            let points = self.points_of(node);
            for (i, &(stretch, end, after)) in shapes.iter().enumerate().take(self.across) {
                let [a, b] = [places[0], places[1]].map(|at| self.points[at + i]);
                let on_curve = each(|k| {
                    let half = M::fm(M::fs(end[k], b[k]), HALF);
                    let way = M::fma(M::fs(b[k], a[k]), HALF, half);
                    let end_way = M::fma(M::fs(after[k], end[k]), HALF, half);
                    M::fma(end[k], of_end, M::fma(of_end_way, end_way, M::fma(of_start, b[k], M::fm(way, of_way))))
                });
                self.points[points + i] = on_curve;
                // Again: it may be the same place.
                let b = self.points[places[1] + i];
                self.points[points + i] = along::<M>(b, sub::<M>(on_curve, b), stretch);
            }
            next = self.newer(node)?;
        }
        Ok(())
    }
    /// Gives the nodes between two others the times between theirs. Some live again.
    fn set_times<M: Lane>(&mut self, node: usize, last: usize) -> Result<(), Error> {
        let between = self.setting(BETWEEN);
        let all = exact::from_u32(between + 1);
        let from = self.nodes[node].time;
        let more = M::fs(self.nodes[last].time, from);
        let mut next = self.newer(node)?;
        for j in 1..=between {
            let Some(node) = next else { break };
            self.tick()?;
            let time = M::fa(from, M::fm(more, div::<M>(exact::from_u32(j), all)));
            if gt(time, 0) {
                if !self.nodes[node].is(flag::ALIVE) {
                    self.count(LIVE, 1);
                    // Not so everywhere else: there one point counts as two vertices.
                    self.count(VERTICES, if on(Fault::RevivedCountsTwo) { self.vertices() } else { self.across as u32 });
                }
                self.nodes[node].time = time;
                self.nodes[node].flags |= flag::ALIVE;
            }
            next = self.newer(node)?;
        }
        Ok(())
    }

    /// Makes v positive again, everywhere by the same.
    fn wrap<M: Lane>(&mut self, v: u32) -> Result<(), Error> {
        let more = self.setting(LIFE);
        self.set_state(V, M::fa(v, more));
        let mut next = Some(self.head());
        while let Some(node) = next {
            self.tick()?;
            if self.nodes[node].is(flag::ALIVE) {
                self.nodes[node].v = M::fa(self.nodes[node].v, more);
            }
            next = self.older(node)?;
        }
        Ok(())
    }

    /// Measures the trail: a box around it, and how long it is up to each node.
    fn bounds<M: Lane>(&mut self) -> Result<(), Error> {
        let head = self.head();
        let mut center = if self.state(HAS_CENTER) != 0 { vector(self.ls, self.frame + CENTER) } else { [0; 3] };
        let mut size = [0; 3];
        if self.nodes[head].is(flag::ALIVE) {
            // The largest number, and its opposite.
            let (mut low, mut high) = ([!SIGN; 3], [!0; 3]);
            let (mut distance, mut before) = (0, None);
            let mut next = Some(head);
            while let Some(node) = next {
                self.tick()?;
                if self.nodes[node].is(flag::ALIVE) {
                    let points = self.points_of(node);
                    for point in &self.points[points..points + self.across] {
                        low = each(|k| if gt(low[k], point[k]) { point[k] } else { low[k] });
                        high = each(|k| if gt(point[k], high[k]) { point[k] } else { high[k] });
                    }
                    let first = if self.across == 0 { [0; 3] } else { self.points[points] };
                    if let Some(before) = before {
                        distance = M::fa(distance, length::<M>(sub::<M>(before, first)));
                    }
                    self.nodes[node].distance = distance;
                    before = Some(first);
                }
                next = self.older(node)?;
            }
            self.set_state(LENGTH, distance);
            size = each(|k| M::fm(M::fs(high[k], low[k]), HALF));
            center = add::<M>(size, low);
        }
        self.ls.set_words(self.frame, &center);
        self.ls.set_words(self.frame + 12, &size);
        Ok(())
    }
}
