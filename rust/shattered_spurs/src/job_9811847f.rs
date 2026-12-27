//! Job 9811847F86E76455: draws a trail, a ribbon through a list of nodes.
//!
//! Inputs: what to draw, how, colors over time, the nodes, and one to four points for
//! each node. With one point the ribbon turns to the eye, with more they are across
//! it. A node can be a gap: the ribbon ends before it, and the next one starts
//! behind it.
//!
//! The vertices go into the output ring of the SPU number, the commands into a hole in
//! the command buffer, like those of 84AB28AB. The indices are always the same, and in
//! memory already.

use crate::fault::{Fault, on};
use crate::local_store::{LocalStore, SIZE, a16, a128};
use crate::math::{Arith, Exact, exact, gt};
use crate::ring::{Hole, Output, Ring};
use crate::rsx_words::{INVALIDATE_LEN, RELEASE_LEN, Words, draw_len};
use crate::transfer::{Backend, Entry, Error, Transfer, Transfers, command, fits, inputs};
use crate::vector::{
    ONE, TOO_SHORT, Work, bits, cross, div, dot, first, load, number, numbers, unit, with_arithmetic,
};

/// Where the job image keeps its copy of the ring line.
const RING_LINE: u32 = 0x1F00;
/// Bytes in a ring.
const RING: u32 = 0x80_0000;
/// Bytes of a vertex: position, color, two texture coordinates.
const VERTEX: u32 = 36;
const NODE: u32 = 24;
/// The flag of a node that is a gap.
const GAP: u32 = 2;
/// There are colors for this many points of a node.
const MOST_POINTS: u32 = 4;
/// The least size of each input.
const SIZES: [u32; 5] = [0x10, 0x70, 0x1D0, NODE, 12];

/// Where everything is, and how much.
struct Trail {
    look: u32,
    colors: u32,
    nodes: u32,
    points: u32,
    output: u32,
    node_count: u32,
    /// Points of each node.
    width: u32,
}
/// A part of the trail without a gap.
#[derive(Clone, Copy, Default)]
struct Strip {
    /// Its first vertex.
    start: u32,
    rows: u32,
}

impl Trail {
    /// Vertices of each node.
    fn row(&self) -> u32 {
        self.width.max(2)
    }
    fn is_gap(&self, ls: &LocalStore, node: u32) -> bool {
        ls.word(self.nodes + NODE * node + 8) & GAP != 0 && !on(Fault::GapsIgnored)
    }
    /// The nodes that are drawn: the last one first.
    fn drawn<'a>(&'a self, ls: &'a LocalStore) -> impl Iterator<Item = u32> + 'a {
        (0..self.node_count).rev().filter(|&node| !self.is_gap(ls, node))
    }
    /// The parts between gaps, without those of a single row.
    fn strips(&self, ls: &LocalStore) -> Vec<Strip> {
        let mut strips = vec![];
        let (mut start, mut rows) = (0, 0);
        for node in (0..self.node_count).rev() {
            if !self.is_gap(ls, node) {
                rows += 1;
                continue;
            }
            strips.push(Strip { start, rows });
            start += rows * self.row();
            rows = 0;
        }
        strips.push(Strip { start, rows });
        strips.retain(|strip| strip.rows > 1);
        strips
    }
    /// Indices of a strip. Its rows are joined by triangles without area.
    fn indices(&self, strip: Strip) -> u32 {
        (2 * self.row() - 2) * (strip.rows - 1) + 4 * strip.rows - 6
    }
    /// The end of the commands in a copy of the hole at `start`.
    fn commands_end(&self, strips: &[Strip], start: u32, index_offset: u32) -> u32 {
        strips.iter().fold(start, |mut at, &strip| {
            at += 4 * INVALIDATE_LEN;
            for _ in 0..3 {
                at += if at % 128 == 124 { 12 } else { 8 };
            }
            at + 4 * draw_len(self.indices(strip), index_offset)
        }) + 4 * RELEASE_LEN
    }
}

/// Runs the job that is set up in `ls`. Returns how many strips it drew. `float_rz` is
/// as in [`crate::transfer::Options`].
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T, backend: Backend, float_rz: bool) -> Result<u32, Error> {
    let Entry { context, descriptor, stack } = entry;
    let tag = ls.word(context + 0x24) & 31;
    let (inputs, input_count) = inputs::<5>(ls, entry)?;
    if input_count < 5 {
        return Err(Error::MissingInput);
    }
    let [head, look, colors, nodes, points] = inputs.map(|(at, _)| at);
    let [address, size, vertices, counts] = ls.words4(head);
    let hole = Hole { address, size };
    let mut output = Output::new(ls.word(descriptor + 0x18), ls.word(context + 0x1C));
    let trail = Trail {
        look, colors, nodes, points, output: output.base, node_count: counts & 0xFFFF, width: ls.half(look + 0x10).into(),
    };
    let whole = inputs.iter().zip(SIZES).all(|((at, size), least)| *size >= least && at % 16 == 0);
    let points_needed = 12 * u64::from(trail.width) * u64::from(trail.node_count);
    if !whole || !(1..=MOST_POINTS).contains(&trail.width) || trail.node_count == 0
        || NODE * trail.node_count > a16(inputs[3].1) || points_needed > a16(inputs[4].1).into()
    {
        return Err(Error::BadMesh);
    }
    if address % 16 != 0 {
        return Err(Error::BadMesh);
    }
    if size < 4 * RELEASE_LEN {
        return Err(Error::HoleTooSmall);
    }
    let drawn = trail.drawn(ls).count() as u32;
    if vertices as usize > SIZE / VERTEX as usize || size as usize > SIZE || drawn * trail.row() > vertices {
        return Err(Error::OutputTooSmall);
    }
    let sent = (VERTEX * vertices).next_multiple_of(64);
    let needed = u64::from(a16(VERTEX * vertices)) + Output::hole_size(size) + 16;
    if needed > output.size.into() {
        return Err(Error::OutputTooSmall);
    }
    fits(output.base, output.size)?;
    fits(stack, 0)?;
    if stack < 0x400 {
        return Err(Error::LocalStoreFull);
    }
    let index_offset = ls.word(look + 0x0C);
    let strips = trail.strips(ls);
    let _ = output.take(ls, t, VERTEX * vertices)?;
    let start = output.take_hole(ls, t, hole)?;
    if trail.commands_end(&strips, start, index_offset) > hole.end(start) {
        return Err(Error::HoleTooSmall);
    }

    // From here on others see it.
    let ring = Ring { table: ls.word(look), size: RING, line: RING_LINE, poll: (stack - POLL) & !127, tag };
    let room = ring.reserve(ls, t, a128(sent))?;
    with_arithmetic(backend, float_rz, Vertices(&trail, ls));
    t.transfer(ls, Transfer { command: command::PUT, local: trail.output, address: room.address, size: sent, tag })?;
    let local = output.take(ls, t, 4)?;
    room.read_back(ls, t, local, tag)?;

    let mut words = Words::new(ls, start);
    for &strip in &strips {
        let offset = room.offset.wrapping_add(VERTEX * strip.start);
        words.invalidate_caches();
        for (slot, at) in [(0, 0), (3, 12), (8, 28)] {
            words.vertex_array_in_line(slot, offset.wrapping_add(at));
        }
        words.draw_strip(trail.indices(strip), index_offset);
    }
    room.release(&mut words);
    words.fill(hole.end(start));
    hole.publish(ls, t, start, tag)?;
    Ok(strips.len() as u32)
}
/// From the stack pointer down to where the read position is read to.
const POLL: u32 = 0x380;

struct Vertices<'a, 'b>(&'a Trail, &'a mut LocalStore<'b>);
impl Work for Vertices<'_, '_> {
    type Output = ();
    fn run<A: Arith>(self, a: &mut A) {
        let Self(trail, ls) = self;
        let mut at = trail.output;
        // The direction of the ribbon, kept where two nodes are too close.
        let mut direction = [0; 4];
        for node in (0..trail.node_count).rev() {
            if trail.is_gap(ls, node) {
                continue;
            }
            let mut next = row(a, ls, trail, node, at, direction);
            if !a.exact() {
                next = row(&mut Exact::new(), ls, trail, node, at, direction);
            }
            direction = next;
            at += VERTEX * trail.row();
        }
    }
}

/// The vertices of one node. Returns the direction for the next one.
#[inline(always)]
fn row<A: Arith>(a: &mut A, ls: &mut LocalStore, trail: &Trail, node: u32, at: u32, direction: [u32; 4]) -> [u32; 4] {
    let (entry, look) = (trail.nodes + NODE * node, trail.look);
    // How much of its life is over, and between which colors that is.
    let (left, life, one) = (number(a, ls.word(entry)), number(a, ls.word(trail.colors + 0x1C0)), number(a, ONE));
    let part = div(a, left, life);
    let mut time = a.fs(one, part);
    let time_word = first(a, time);
    let key = |k: u32| ls.word(trail.colors + 0x1C4 + 4 * k);
    let found = (0..3).find(|&k| !gt(time_word, key(k)));
    let mut between = one;
    if let Some(k) = found {
        let before = number(a, if k == 0 { 0 } else { key(k - 1) });
        let after = number(a, key(k));
        let length = a.fs(after, before);
        time = a.fs(time, before);
        if !exact::eq(first(a, length), 0) {
            between = div(a, time, length);
        }
    }
    let k = found.unwrap_or(2);
    let v = if ls.half(look + 0x12) != 0 {
        ls.word(entry + 4)
    } else if ls.half(look + 0x14) == 0 {
        first(a, time)
    } else {
        let (distance, length) = (number(a, ls.word(entry + 0x0C)), number(a, ls.word(look + 0x68)));
        let part = div(a, distance, length);
        first(a, part)
    };
    let (rgb, alpha) = (ls.word(look + 4), ls.word(look + 8));
    let brightness = numbers(a, [rgb, rgb, rgb, if on(Fault::AlphaLikeColors) { rgb } else { alpha }]);
    let color = |a: &mut A, ls: &LocalStore, point: u32| {
        let start = numbers(a, ls.words4(trail.colors + 64 * point + 16 * k));
        let change = numbers(a, ls.words4(trail.colors + 0x100 + 48 * point + 16 * k));
        let color = a.fma(between, change, start);
        let color = a.fm(brightness, color);
        bits(a, color)
    };
    let put = |ls: &mut LocalStore, i: u32, position: [u32; 3], color: [u32; 4], u: u32| {
        let at = at + VERTEX * i;
        ls.set_words(at, &position);
        ls.set_words(at + 12, &color);
        ls.set_words(at + 28, &[u, v]);
    };
    let from = trail.points + 12 * trail.width * node;
    if trail.width == 1 {
        let (point, eye) = (load(a, ls, from), load(a, ls, look + 0x58));
        let view = a.fs(point, eye);
        let view = unit(a, view);
        // For the first node this is what is in front of the points.
        let before = load(a, ls, from - 12);
        let along = a.fs(before, point);
        let square = dot(a, along, along);
        let mut along_unit = numbers(a, direction);
        if gt(first(a, square), TOO_SHORT) || on(Fault::ShortDirectionTaken) {
            along_unit = unit(a, along);
        }
        let side = cross(a, along_unit, view);
        let half_width = number(a, ls.word(look + 0x64));
        let side = a.fm(half_width, side);
        let (left, right) = (a.fa(side, point), a.fs(point, side));
        let color = color(a, ls, 0);
        for (i, (position, u)) in [(left, 0), (right, ONE)].into_iter().enumerate() {
            let [x, y, z, _] = bits(a, position);
            put(ls, i as u32, [x, y, z], color, u);
        }
        return bits(a, along_unit);
    }
    // Along the row by the squares of the distances: not their sum, but as it was.
    let mut sums = [a.float_zero(); MOST_POINTS as usize];
    for i in 1..trail.width as usize {
        let (this, before) = (load(a, ls, from + 12 * i as u32), load(a, ls, from + 12 * i as u32 - 12));
        let step = a.fs(this, before);
        let square = dot(a, step, step);
        sums[i] = a.fa(sums[i - 1], square);
    }
    let total = sums[trail.width as usize - 1];
    let is_long = gt(first(a, total), 0);
    for i in 0..trail.width {
        let u = if is_long {
            let u = div(a, sums[i as usize], total);
            first(a, u)
        } else {
            0
        };
        let position = [0, 4, 8].map(|k| ls.word(from + 12 * i + k));
        let color = color(a, ls, i);
        put(ls, i, position, color, u);
    }
    direction
}
