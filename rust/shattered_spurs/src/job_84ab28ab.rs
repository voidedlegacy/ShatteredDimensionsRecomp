//! Job 84AB28ABEF1E4A21: one mesh, in segments, to vertices, indices and the RSX
//! commands that draw them.
//!
//! The job reserves room in the output ring of its SPU number. Then, for every
//! segment: get the next one, process this one, put it into the ring. Last it
//! fills a hole in the command buffer. The RSX waits at the start of that hole,
//! so those bytes have to arrive after everything else ([`Transfers::publish`]).

use crate::fault::{Fault, on};
use crate::local_store::{LocalStore, SIZE, a16, a128};
use crate::math::{Arith, Scalar};
use crate::ring::{CHUNK, Hole, Ring};
use crate::rsx_words::{INVALIDATE_LEN, RELEASE_LEN, Words, draw_len};
use crate::transfer::{self, fits};
use crate::{cull, skinning, transform, vertex};

pub use crate::ring::{Output, Room};
pub use crate::transfer::{Backend, Entry, Error, Options, Refused, Transfer, Transfers, command};

/// Bits of [`Frame::features`].
#[allow(missing_docs)]
pub mod features {
    pub const COLOR: u32 = 0x2;
    pub const NORMAL: u32 = 0x4;
    pub const TANGENT: u32 = 0x8;
    pub const UV: u32 = 0x20;
    pub const WORLD: u32 = 0x4000;
    pub const SKIN: u32 = 0x8000;
    pub const DELTAS: u32 = 0x2_0000;
    pub const BINORMAL: u32 = 0x4_0000;
    pub const SECOND_MATRIX: u32 = 0x8_0000;
    /// Normal or tangent.
    pub const DIRECTIONS: u32 = NORMAL | TANGENT;
    /// Anything but the position.
    pub const ANY_ATTRIBUTE: u32 = COLOR | DIRECTIONS | UV;
    /// Any of these unpacks the directions. The highest is also UV set 7; the
    /// original does not tell the two apart.
    pub const ANY_UNPACK: u32 = 0x100C_C000;
    /// Any of these packs them again.
    pub const ANY_REPACK: u32 = 0x8_C000;
}
/// Bits of [`Frame::cull`].
#[allow(missing_docs)]
pub mod cull_flags {
    pub const CULL: u32 = 0x1;
    /// Triangles of positive area are hidden, else those of negative area.
    pub const CLOCKWISE: u32 = 0x2;
    /// Either of these culls by side.
    pub const BY_SIDE: u32 = 0x6;
    pub const MORPH_POSITIONS: u32 = 0x8;
    pub const MORPH_NORMALS: u32 = 0x10;
    pub const MORPH_TANGENTS: u32 = 0x20;
}

/// What the kernels read and no segment changes.
#[derive(Clone, Debug, Default)]
#[allow(missing_docs)]
pub struct Frame {
    pub features: u32,
    pub cull: u32,
    /// Bytes per output vertex.
    pub stride: u32,
    /// What the source has: 2 normal, 4 tangent, 0x10 color, UV sets in bits 5 to 8.
    pub attributes: u32,
    pub replaced_uv: u32,
    pub has_replacement_uv: bool,
    pub has_morph: bool,
    pub morph_factor: u32,
    pub clip: transform::Matrix,
    pub world: transform::Matrix,
    /// The second matrix for directions.
    pub second: transform::Matrix,
    /// Local store addresses.
    pub clip_buffer: u32,
    pub directions: u32,
    pub palette: u32,
}

impl Frame {
    /// Reads the parameters at `p`. The buffers are left at 0.
    pub fn read(ls: &LocalStore, p: u32, attributes: u32) -> Self {
        let matrix = |at: u32| [0, 16, 32, 48].map(|row| ls.words4(p + at + row));
        Self {
            features: ls.word(p + 0x0C),
            stride: ls.word(p + 0x10),
            cull: ls.word(p + 0x14),
            replaced_uv: ls.word(p + 0x20),
            morph_factor: ls.word(p + 0x28),
            clip: matrix(0x30),
            world: matrix(0x70),
            second: matrix(0xB0),
            attributes,
            ..Self::default()
        }
    }
    /// Whether a feature is on.
    #[inline(always)]
    pub fn has(&self, feature: u32) -> bool {
        self.features & feature != 0
    }
    /// UV sets in the source.
    pub fn uv_sets(&self) -> u32 {
        self.attributes >> 5 & 15
    }
    /// Whether a UV set goes to the output.
    pub fn outputs_uv(&self, set: u32) -> bool {
        self.features.checked_shr(21 + set).unwrap_or(0) & 1 != 0
    }
}

/// One segment in work: its buffers in the local store.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Slot {
    pub indices: u32,
    pub index_count: u32,
    pub index_base: u32,
    /// Indices to draw, the skipped FFFF ones among them.
    pub visible: u32,
    pub vertices: u32,
    pub count: u32,
    pub deltas: u32,
    pub replacement_uv: u32,
    pub morph: u32,
    /// The same as `vertices`: positions are transformed in place.
    pub positions: u32,
    pub handedness: u32,
    pub skin: u32,
    pub out_vertices: u32,
    pub used_vertices: u32,
    pub out_indices: u32,
    pub used_indices: u32,
}

/// Everything that happens to a segment between its two transfers.
pub fn process<A: Arith>(a: &mut A, ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    vertex::unpack(a, ls, frame, slot);
    if frame.has(features::DELTAS) {
        transform::delta(a, ls, frame, slot);
    }
    if frame.has(features::SKIN) {
        skinning::skin(a, ls, frame, slot);
    }
    if frame.has(features::WORLD) {
        transform::world(a, ls, frame, slot);
    } else if frame.has(features::SECOND_MATRIX) {
        transform::normal_only(a, ls, frame, slot);
    }
    if frame.has_morph {
        transform::morph(a, ls, frame, slot);
    }
    if frame.cull & cull_flags::CULL != 0 {
        transform::clip(a, ls, frame, slot);
        if frame.cull & cull_flags::BY_SIDE != 0 {
            cull::cull_back(a, ls, frame, slot);
        } else {
            cull::cull_frustum(ls, frame, slot);
        }
        if slot.visible == 0 {
            // The room for the vertices stays: later indices count on it.
            slot.used_vertices += slot.count * frame.stride;
            return;
        }
    } else {
        slot.visible = if on(Fault::UncullCopiesWholeTriangles) { slot.index_count / 3 * 3 } else { slot.index_count };
    }
    // In range: `run` checked the sizes of both buffers.
    ls.copy(slot.indices, slot.out_indices + slot.used_indices, 2 * slot.visible);
    slot.used_indices += 2 * slot.visible;
    slot.used_vertices += if frame.has(features::ANY_ATTRIBUTE) {
        vertex::write_xyz(a, ls, frame, slot);
        vertex::passthrough(ls, frame, slot);
        if frame.has(features::BINORMAL) {
            vertex::binormal(a, ls, frame, slot);
        }
        slot.count * frame.stride
    } else {
        vertex::pack_pos(ls, frame, slot);
        12 * slot.count
    };
}

// ---- the job ----

/// A running job. The fields are those of the original's state block.
#[derive(Clone, Debug, Default)]
#[allow(missing_docs)]
pub struct Job {
    pub entry_context: u32,
    pub entry_descriptor: u32,
    pub parameters: u32,
    pub mesh: u32,
    pub scratch: u32,
    /// Buffers of the second slot: vertices, indices, deltas, UV, morph.
    pub second_slot: [u32; 5],
    pub output: Output,
    /// Next bytes of the delta, UV and morph streams. 0 if there is none.
    pub streams: [u32; 3],
    pub slots: [Slot; 2],
    pub room: Room,
    /// Where the next vertices and indices go.
    pub vertex_address: u32,
    pub index_address: u32,
    pub visible: u32,
    /// Whether the last segment sent data.
    pub sent: bool,
    pub frame: Frame,
    segments: u32,
    tag: u32,
    stack: u32,
}

/// Bytes of the state block, below the stack pointer.
const STATE: u32 = 0x100;
/// Where the job image keeps its copy of the ring line, and the SPU number.
const RING_LINE: u32 = 0x6100;
/// Bytes in a ring.
const RING: u32 = 0x80_0000;
/// The tag of the inputs.
const INPUT_TAG: u32 = 10;

/// Runs the job that is set up in `ls`.
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T, options: Options) -> Result<Job, Error> {
    #[cfg(all(target_arch = "aarch64", feature = "neon"))]
    let _mode = {
        // The scalar form is the only code here with Rust floating point, and
        // needs the mode that Rust assumes.
        crate::simd_aarch64::job_mode(options.float_rz && options.backend == Backend::Neon)
    };
    let mut job = Job::prepare(ls, entry, &options)?;
    job.allocate(ls, t)?;
    let vertex_room = job.reserve(ls, t)?;
    for segment in 0..job.segments {
        job.get_segment(ls, t, segment + 1)?;
        let slot = &mut job.slots[segment as usize & 1];
        match options.backend {
            #[cfg(all(target_arch = "aarch64", feature = "neon"))]
            Backend::Neon => crate::simd_aarch64::process(ls, &job.frame, slot),
            _ => process_scalar(ls, &job.frame, slot),
        }
        job.put_segment(ls, t, segment)?;
    }
    job.finish(ls, t, vertex_room)?;
    Ok(job)
}

/// Kept in one piece, so that it runs in the mode set by `run`.
#[inline(never)]
fn process_scalar(ls: &mut LocalStore, frame: &Frame, slot: &mut Slot) {
    process(&mut Scalar::new(), ls, frame, slot);
}

impl Job {
    /// Finds inputs and buffers. Changes nothing outside the local store, and
    /// refuses what the original would run into without a check.
    fn prepare(ls: &mut LocalStore, entry: Entry, options: &Options) -> Result<Self, Error> {
        let Entry { context, descriptor, stack } = entry;
        let mut job = Self { entry_context: context, entry_descriptor: descriptor, stack, ..Self::default() };
        fits(stack, 0)?;
        if stack < 4 * STATE {
            return Err(Error::LocalStoreFull);
        }
        job.output = Output::new(ls.word(descriptor + 0x18), ls.word(context + 0x1C));
        job.tag = ls.word(context + 0x24) & 31;
        job.scratch = ls.word(context + 0x20);

        let (inputs, input_count) = transfer::inputs::<9>(ls, entry)?;
        let mut next = 0;
        let mut input = |least: u32| {
            let (at, size) = inputs[next];
            next += 1;
            if next > input_count {
                Err(Error::MissingInput)
            } else if size < least {
                Err(Error::BadMesh)
            } else {
                Ok(at)
            }
        };
        let p = input(0xF4)?;
        let g = input(0x40)?;
        let mesh_size = inputs[1].1;
        (job.parameters, job.mesh) = (p, g);
        ls.set_word(p + 0xF0, g); // the original does; its kernels read it there
        job.frame = Frame::read(ls, p, ls.word(g));
        let frame = &mut job.frame;

        let [largest_indices, most_vertices, largest_data, segments] = [0xC, 0x10, 0x14, 0x18].map(|at| ls.word(g + at));
        job.segments = segments;
        if segments == 0 || segments > (mesh_size - 0x20) / 0x20 || most_vertices % 4 != 0 || most_vertices > 0x4000 {
            return Err(Error::BadMesh);
        }
        // Entries 2, 3 and the streams are reused by every second segment.
        let morph_size = if ls.word(p + 0x24) != 0 { ls.word(p + 0x2C) } else { 0 };
        let mut even = Segment::default();
        for i in 0..segments {
            let s = Segment::read(ls, g, i);
            let whole = s.count >= 4 && s.count % 4 == 0 && s.count <= most_vertices;
            if !whole || s.index_count > largest_indices || (segments > 1 && s.size > largest_data) || morph_size > 0x100 {
                return Err(Error::BadMesh);
            }
            if i % 2 == 0 {
                even.count = even.count.max(s.count);
                even.size = even.size.max(s.size);
                even.index_count = even.index_count.max(s.index_count);
            }
        }
        let indices = input(2 * even.index_count)?;
        let vertices = input(even.size)?;
        let streams = [(0x18, 12), (0x1C, 4), (0x24, morph_size)];
        let has_deltas = frame.has(features::DELTAS);
        let first = Segment::read(ls, g, 0);
        for (stream, (at, size)) in job.streams.iter_mut().zip(streams) {
            let address = ls.word(p + at);
            if address != 0 {
                *stream = address.wrapping_add(size * first.count);
            }
        }
        frame.has_replacement_uv = job.streams[1] != 0;
        frame.has_morph = job.streams[2] != 0;
        let mut stream = |present: bool, size: u32| if present { input(size * even.count) } else { Ok(0) };
        let deltas = stream(has_deltas, 12)?;
        let replacement_uv = stream(frame.has_replacement_uv, 4)?;
        let morph = stream(frame.has_morph, morph_size)?;
        if frame.has(features::SKIN) {
            frame.palette = input(0)?;
        }

        // The scratch buffer: positions, clip data, directions, the second slot.
        frame.clip_buffer = job.scratch + 12 * most_vertices;
        let mut free = u64::from(job.scratch) + 28 * u64::from(most_vertices);
        let mut take = |size: u32| {
            let at = free;
            free += u64::from(a16(size));
            at as u32
        };
        if frame.has(features::NORMAL) {
            frame.directions = take(if frame.has(features::TANGENT) { 24 } else { 12 } * most_vertices);
        }
        if segments > 1 {
            let sizes = [
                (true, largest_data),
                (true, largest_indices.saturating_mul(2)),
                (has_deltas, 12 * most_vertices),
                (frame.has_replacement_uv, 4 * most_vertices),
                (frame.has_morph, morph_size * most_vertices),
            ];
            if largest_data as usize > SIZE || largest_indices as usize > SIZE {
                return Err(Error::LocalStoreFull);
            }
            for (buffer, (_, size)) in job.second_slot.iter_mut().zip(sizes).filter(|(_, (present, _))| *present) {
                *buffer = take(size);
            }
        }
        if free > u64::from(stack - STATE) {
            return Err(Error::LocalStoreFull);
        }

        // Everything `allocate` and `finish` will take from the output buffer.
        let hole = ls.word(p + 8);
        if hole < 4 * RELEASE_LEN {
            return Err(Error::HoleTooSmall);
        }
        let [vertices_out, indices_out] = job.slot_sizes(largest_indices, most_vertices).ok_or(Error::OutputTooSmall)?;
        let slots = u64::from(segments.min(2)) * (u64::from(a16(vertices_out)) + u64::from(a16(indices_out)));
        let needed = slots + 16 + Output::hole_size(hole);
        if (!options.overflow_like_original && needed > job.output.size.into()) || hole as usize > SIZE {
            return Err(Error::OutputTooSmall);
        }
        fits(job.output.base, job.output.size)?;

        job.slots[0] = Slot {
            indices,
            index_count: first.index_count,
            index_base: first.index_base,
            vertices,
            count: first.count,
            deltas,
            replacement_uv,
            morph,
            positions: vertices,
            ..Slot::default()
        };
        if segments > 1 {
            let [vertices, indices, deltas, replacement_uv, morph] = job.second_slot;
            job.slots[1] =
                Slot { indices, vertices, deltas, replacement_uv, morph, positions: vertices, ..Slot::default() };
        }
        Ok(job)
    }

    /// Bytes of one slot's output: vertices and indices, and 16 for what the
    /// segment before left.
    fn slot_sizes(&self, largest_indices: u32, most_vertices: u32) -> Option<[u32; 2]> {
        let vertices = most_vertices.checked_mul(self.frame.stride)?.checked_add(16)?;
        let indices = largest_indices.checked_mul(2)?.checked_add(16)?;
        (vertices as usize <= SIZE && indices as usize <= SIZE).then_some([vertices, indices])
    }

    fn allocate<T: Transfers>(&mut self, ls: &mut LocalStore, t: &mut T) -> Result<(), Error> {
        let (largest_indices, most_vertices) = (ls.word(self.mesh + 0xC), ls.word(self.mesh + 0x10));
        let sizes = self.slot_sizes(largest_indices, most_vertices).ok_or(Error::OutputTooSmall)?;
        for i in 0..self.segments.min(2) as usize {
            self.slots[i].out_vertices = self.output.take(ls, t, sizes[0])?;
            self.slots[i].out_indices = self.output.take(ls, t, sizes[1])?;
        }
        Ok(())
    }

    /// Moves `size` bytes with one command, however many there are. An MFC would
    /// not take more than [`CHUNK`]; the original does not care.
    fn transfer<T: Transfers>(ls: &mut LocalStore, t: &mut T, whole: Transfer) -> Result<(), Error> {
        fits(whole.local, whole.size)?;
        if on(Fault::LongTransfersSplit) && whole.size > CHUNK {
            t.transfer(ls, Transfer { size: CHUNK, ..whole })?;
            let (local, address) = (whole.local + CHUNK, whole.address.wrapping_add(CHUNK));
            return Self::transfer(ls, t, Transfer { local, address, size: whole.size - CHUNK, ..whole });
        }
        Ok(t.transfer(ls, whole)?)
    }

    /// Reserves room for the whole mesh in the ring of this SPU number. Returns
    /// the bytes for vertices, which come first.
    fn reserve<T: Transfers>(&mut self, ls: &mut LocalStore, t: &mut T) -> Result<u32, Error> {
        let [index_total, vertex_total] = [4, 8].map(|at| ls.word(self.mesh + at));
        let vertices = a128(vertex_total.wrapping_mul(self.frame.stride));
        let indices = a128(index_total.wrapping_mul(2).wrapping_add(12 * self.segments));
        let size = a128(vertices.wrapping_add(indices));

        let (table, poll) = (ls.word(self.parameters), self.poll_buffer());
        self.room = Ring { table, size: RING, line: RING_LINE, poll, tag: self.tag }.reserve(ls, t, size)?;
        self.vertex_address = self.room.address;
        self.index_address = self.room.address.wrapping_add(vertices);
        Ok(vertices)
    }

    /// Where the read position of the ring is read to: a frame of the original,
    /// from a multiple of 128 on. Seen in its transfers, for every alignment.
    fn poll_buffer(&self) -> u32 {
        (self.stack - 0x2F0) & !127
    }

    /// Gets segment `next` into the slot that this round does not use.
    fn get_segment<T: Transfers>(&mut self, ls: &mut LocalStore, t: &mut T, next: u32) -> Result<(), Error> {
        if self.segments == 1 {
            return Ok(());
        }
        if next > 1 {
            t.wait(1 << INPUT_TAG);
        }
        if next >= self.segments {
            if ls.byte(self.entry_descriptor + 0x2C) & 1 != 0 && !on(Fault::StallNotAcknowledged) {
                t.acknowledge_stall(5);
            }
            return Ok(());
        }
        let segment = Segment::read(ls, self.mesh, next);
        let slot = &mut self.slots[next as usize & 1];
        slot.index_count = segment.index_count;
        slot.index_base = segment.index_base;
        slot.count = segment.count;
        (slot.visible, slot.handedness, slot.skin) = (0, 0, 0);
        (slot.used_vertices, slot.used_indices) = (0, 0);
        let slot = *slot;
        let mut get = |local, address, size| {
            Self::transfer(ls, t, Transfer { command: command::GET, local, address, size, tag: INPUT_TAG })
        };
        get(slot.vertices, segment.vertices, segment.size)?;
        get(slot.indices, segment.indices, a16(2 * segment.index_count))?;
        let morph_size = ls_word(self.frame.has_morph, ls, self.parameters + 0x2C);
        let streams = [(slot.deltas, 12), (slot.replacement_uv, 4), (slot.morph, morph_size)];
        for (stream, (local, size)) in self.streams.iter_mut().zip(streams) {
            if *stream != 0 {
                let size = size * segment.count;
                let whole = Transfer { command: command::GET, local, address: *stream, size, tag: INPUT_TAG };
                Self::transfer(ls, t, whole)?;
                if !on(Fault::StreamNotAdvanced) {
                    *stream = stream.wrapping_add(size);
                }
            }
        }
        Ok(())
    }

    /// Puts what segment `segment` made into the ring. The transfers are whole
    /// units of 16 bytes; what is left goes in front of the next segment's.
    fn put_segment<T: Transfers>(&mut self, ls: &mut LocalStore, t: &mut T, segment: u32) -> Result<(), Error> {
        if self.sent && !on(Fault::NoWaitBeforePut) {
            t.wait(1 << self.tag);
        }
        let this = self.slots[segment as usize & 1];
        let other = &mut self.slots[(segment + 1) as usize & 1];
        let (vertices, indices) = (this.used_vertices, this.used_indices);
        let tail = |ls: &mut LocalStore, from: u32, used: u32, to: u32| {
            for k in 0..used & 15 {
                let byte = ls.byte(from + (used & !15) + k);
                ls.0[(to + k) as usize & (SIZE - 1)] = byte;
            }
            if on(Fault::TailDropped) { 0 } else { used & 15 }
        };
        other.used_vertices = tail(ls, this.out_vertices, vertices, other.out_vertices);
        other.used_indices = tail(ls, this.out_indices, indices, other.out_indices);
        self.sent = this.visible != 0;
        if !self.sent {
            if !on(Fault::EmptySegmentKeepsAddress) {
                self.vertex_address = self.vertex_address.wrapping_add(vertices);
            }
            return Ok(());
        }
        let streams = [
            (this.out_vertices, vertices, &mut self.vertex_address),
            (this.out_indices, indices, &mut self.index_address),
        ];
        for (local, used, address) in streams {
            let whole = Transfer { command: command::PUT, local, address: *address & !15, size: a16(used), tag: self.tag };
            Self::transfer(ls, t, whole)?;
            *address = address.wrapping_add(used & !15);
        }
        self.visible += this.visible;
        Ok(())
    }

    /// Fills the hole in the command buffer. The RSX is let go with the last
    /// transfer.
    fn finish<T: Transfers>(&mut self, ls: &mut LocalStore, t: &mut T, vertex_room: u32) -> Result<(), Error> {
        let local = self.output.take(ls, t, 4)?;
        self.room.read_back(ls, t, local, self.tag)?;

        let [address, size] = [4, 8].map(|at| ls.word(self.parameters + at));
        let hole = Hole { address, size };
        let start = self.output.take_hole(ls, t, hole)?;
        let indices = self.room.offset.wrapping_add(vertex_room);
        let arrays = self.vertex_arrays();
        let draw = INVALIDATE_LEN + 2 * arrays.iter().flatten().count() as u32 + draw_len(self.visible, indices);
        let too_long = self.visible != 0 && 4 * (draw + RELEASE_LEN) > size & !3;
        let mut words = Words::new(ls, start);
        if self.visible != 0 && !too_long {
            words.invalidate_caches();
            for (slot, offset) in arrays.into_iter().flatten() {
                words.vertex_array(slot, self.room.offset.wrapping_add(offset));
            }
            words.draw(self.visible, indices);
        }
        self.room.release(&mut words);
        words.fill(hole.end(start));
        hole.publish(ls, t, start, self.tag)?;
        if too_long { Err(Error::CommandsTooLong) } else { Ok(()) }
    }

    /// The vertex arrays of the output: slot and offset within a vertex.
    fn vertex_arrays(&self) -> [Option<(u32, u32)>; 20] {
        let frame = &self.frame;
        let mut arrays = [None; 20];
        let (mut count, mut offset) = (0, 0);
        let mut add = |slot: u32, size: u32| {
            arrays[count] = Some((slot, offset));
            count += 1;
            offset += size;
        };
        add(0, 12);
        if frame.has(features::NORMAL) {
            add(2, 4);
            if frame.has(features::TANGENT) {
                add(14, 4);
                add(15, 4); // also if there is no binormal
            }
        }
        if frame.has(features::COLOR) {
            add(3, 4);
        }
        if frame.has(features::UV) {
            for set in (0..frame.uv_sets()).filter(|&set| frame.outputs_uv(set)) {
                add(8 + set, 4);
            }
        }
        arrays
    }
}

/// A word that is only there under a condition.
fn ls_word(present: bool, ls: &LocalStore, at: u32) -> u32 {
    if present { ls.word(at) } else { 0 }
}

/// One entry of the segment table.
#[derive(Clone, Copy, Debug, Default)]
struct Segment {
    vertices: u32,
    count: u32,
    size: u32,
    indices: u32,
    index_count: u32,
    index_base: u32,
}
impl Segment {
    fn read(ls: &LocalStore, mesh: u32, i: u32) -> Self {
        let [vertices, count, size, indices, index_count, index_base] =
            [0, 4, 8, 0xC, 0x10, 0x14].map(|at| ls.word(mesh + 0x20 + 0x20 * i + at));
        Self { vertices, count, size, indices, index_count, index_base }
    }
}
