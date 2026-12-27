//! What the two jobs share that make commands of draws, 5234025349DF0019 and
//! FD5B897D86EC5628: programs, and the jobs that finish a draw.
//!
//! Both have the same parameters but for where they are, and make the same jobs. They
//! differ in the form of a draw, and in what it can have.
//!
//! In the new jobs' descriptors the originals leave bytes of their stack behind the
//! list of inputs. Nothing reads them. Here they are zero.

use crate::command_writer::{BUFFER, Places, UV_SETS, Writer, attribute, method};
use crate::fault::{Fault, on};
use crate::host::Host;
use crate::local_store::{LocalStore, a16};
use crate::math::Arith;
use crate::render_state::{COLORS, CONSTANTS, RenderState};
use crate::ring::SPU_NUMBER;
use crate::transfer::{Backend, Entry, Error, Transfer, command, fits};
use crate::vector::{ONE, Work, bits, exactly, numbers, with_arithmetic};

/// The least sizes of the first inputs: parameters, constants, counts and places.
const SIZES: [u32; 3] = [0x250, 16 * CONSTANTS as u32, 0x30];
pub(crate) const PROGRAMS: usize = 10;
/// The most the job collects of a stream before it sends it.
const STREAM: u32 = 0x2000;
/// A job's input is one transfer.
const MOST: u32 = 0x4000;
/// Bytes of the parameters for a job that draws.
const PARAMETERS: u32 = 256;
/// Bytes of the holes around a fragment program.
const PROGRAM_HOLE: u32 = 16;
/// Of a place where a program takes a constant.
const PATCH: u32 = 64;
/// Instructions that a vertex program can have.
const INSTRUCTIONS: u32 = 512;
/// Constants in the header of a vertex program.
const HEADER_CONSTANTS: u32 = 16;
/// Units for textures.
pub(crate) const TEXTURES: u32 = 16;
/// The first SPU that runs these jobs.
const FIRST_SPU: u32 = 2;
/// Two of the matrices in the parameters.
const VIEW: u32 = 8;

/// Tag of the streams.
const STREAM_TAG: u32 = 7;

pub(crate) const IDENTITY: [u32; 16] = [ONE, 0, 0, 0, 0, ONE, 0, 0, 0, 0, ONE, 0, 0, 0, 0, ONE];

/// Where the parameters have what the two jobs have in different places.
pub(crate) struct Layout {
    /// The address of the table of control blocks.
    pub control: u32,
    /// What to make a job of: that which draws. The rest follows.
    pub jobs: u32,
}
/// The original's stack.
pub(crate) struct Frame {
    /// Its size: how far the frame is below the job's first stack pointer.
    pub size: u32,
    /// Where in it the copy of the control block is.
    pub control: u32,
}
/// Where the originals have the two words that they transfer alone: below the frame,
/// in those of functions that they call.
const POLL: u32 = 0x560;
const CALL: u32 = 0x90;

/// What the parameters say about the jobs of one kind that are to be made.
#[derive(Clone, Copy, Default)]
pub(crate) struct NewJob {
    /// The address of the program, 64 bits.
    image: [u32; 2],
    /// Its size, as in a descriptor.
    size: u32,
    /// A word for the job.
    word: u32,
    /// Bytes of a descriptor.
    pub descriptor: u32,
}
impl NewJob {
    pub fn read(ls: &LocalStore, at: u32) -> Option<Self> {
        let [high, low, size, word] = ls.words4(at);
        let (kind, descriptor) = (ls.word(at + 0x10), ls.word(at + 0x14));
        (kind <= 2 && descriptor == 64 << kind).then_some(Self { image: [high, low], size: size >> 16, word, descriptor })
    }
}

/// A vertex program with its fragment program: where they are in the local store.
#[derive(Clone, Copy, Default)]
pub(crate) struct Program {
    pub header: u32,
    microcode: u32,
    fragment: u32,
    /// Where the fragment program takes constants.
    patches: u32,
}
impl Program {
    /// How many constants the fragment program takes.
    pub fn patch_count(&self, ls: &LocalStore) -> u32 {
        ls.word(self.fragment + 0x20)
    }
}

/// Bytes that go to main memory one after the other, collected in the local store.
pub(crate) struct Stream {
    base: u32,
    /// Room in the local store.
    room: u32,
    used: u32,
    address: u32,
}
impl Stream {
    pub fn send<T: Host>(&mut self, out: &mut Writer<T>) -> Result<(), Error> {
        let Self { base: local, address, used: size, .. } = *self;
        if size > 0 {
            out.t.transfer(out.ls, Transfer { command: command::PUT, local, address, size, tag: STREAM_TAG })?;
        }
        out.t.wait(1 << STREAM_TAG);
        self.address += size;
        self.used = 0;
        Ok(())
    }
    /// The next `size` bytes: where they are here, and where they will be.
    fn take<T: Host>(&mut self, out: &mut Writer<T>, size: u32) -> Result<(u32, u32), Error> {
        if self.used + size > self.room {
            self.send(out)?;
        }
        let at = self.used;
        self.used += size;
        Ok((self.base + at, self.address + at))
    }
}

/// The inputs that have not been looked at yet.
pub(crate) struct Inputs<'a>(std::slice::Iter<'a, (u32, u32)>);
impl Inputs<'_> {
    /// Where the next one is, if it has `size` bytes.
    pub fn next(&mut self, size: u32) -> Result<u32, Error> {
        match self.0.next() {
            Some(&(at, has)) if has >= size => Ok(at),
            Some(_) => Err(Error::BadMesh),
            None => Err(Error::MissingInput),
        }
    }
}

/// The job as its inputs describe it.
pub(crate) struct Setup {
    /// Parameters, and the defaults of the render state in them.
    pub parameters: u32,
    pub defaults: u32,
    /// Counts and places.
    places: u32,
    constants: u32,
    programs: [Option<Program>; PROGRAMS],
    /// The program of draws that do not choose one.
    pub program: usize,
    /// Whether draws can choose.
    pub draws_choose: bool,
    pub mesh_job: NewJob,
    pub constants_job: NewJob,
    /// The numbers of the first draw, and of the one after the last.
    pub first: u32,
    pub end: u32,
    pub list: u32,
    /// Bytes that there is room for in main memory.
    jobs_size: u32,
    parameters_size: u32,
}

impl Setup {
    /// Reads all but the draws. The inputs are the first four, those that `draws` takes,
    /// and those of the programs.
    pub fn read<'a, D>(
        ls: &LocalStore, inputs: &'a [(u32, u32)], at: &Layout, draws: impl FnOnce(&mut Inputs<'a>, [u32; 2]) -> Result<D, Error>,
    ) -> Result<(Self, D, Inputs<'a>), Error> {
        if inputs.len() < 8 {
            return Err(Error::MissingInput);
        }
        let sizes = SIZES.iter().zip(inputs).all(|(least, (_, size))| size >= least);
        if !sizes || inputs.iter().any(|(at, _)| at % 16 != 0) {
            return Err(Error::BadMesh);
        }
        let [p, constants, k, list] = [0, 1, 2, 3].map(|i| inputs[i].0);
        let (end, first) = (ls.word(k), ls.word(k + 4));
        if end <= first || u64::from(end) * 4 > a16(inputs[3].1).into() {
            return Err(Error::BadMesh);
        }
        let mut rest = Inputs(inputs[4..].iter());
        let draws = draws(&mut rest, [first, end])?;
        let counts = p + at.jobs + 0x30;
        let mut programs = [None; PROGRAMS];
        for i in 0..u32::from(ls.byte(counts)) {
            let (header, fragment) = (rest.next(0x1A0)?, rest.next(0x30)?);
            let (instructions, constants) = (u32::from(ls.half(header + 2)), ls.word(header + 0xC));
            let microcode = rest.next(16 * instructions)?;
            let mut program = Program { header, microcode, fragment, patches: 0 };
            let patches = program.patch_count(ls);
            if instructions > INSTRUCTIONS || constants > HEADER_CONSTANTS || patches > MOST / PATCH {
                return Err(Error::BadMesh);
            }
            if patches != 0 {
                program.patches = rest.next(PATCH * patches)?;
                if (0..patches).any(|i| usize::from(ls.half(program.patches + PATCH * i + 0x3E)) >= CONSTANTS) {
                    return Err(Error::BadMesh);
                }
                let [size, address] = [0x1C, 0x18].map(|at| ls.word(fragment + at));
                if !can_be_input(address, size) || !can_be_input(ls.word(fragment + 0x24), PATCH * patches) {
                    return Err(Error::BadMesh);
                }
            }
            *programs.get_mut(usize::from(ls.byte(counts + 3 + i))).ok_or(Error::BadMesh)? = Some(program);
        }
        let draws_choose = ls.byte(counts + 2) != 0;
        let program = if draws_choose { 0 } else { ls.byte(counts + 1).into() };
        let new_job = |at| NewJob::read(ls, p + at).ok_or(Error::BadMesh);
        let setup = Self {
            parameters: p, defaults: counts + 0x10, places: k, constants, programs, program, draws_choose, mesh_job: new_job(at.jobs)?,
            constants_job: new_job(at.jobs + 0x18)?, first, end, list, jobs_size: ls.word(k + 0xC), parameters_size: ls.word(k + 0x14),
        };
        let addresses = [8, 0x10, 0x18].map(|at| ls.word(k + at));
        let sizes = [setup.jobs_size, setup.parameters_size];
        let fits = sizes.iter().zip(addresses).all(|(size, address)| address.checked_add(*size).is_some());
        if addresses.iter().chain(&sizes).any(|v| v % 16 != 0) || !fits || ls.word(setup.defaults + 4) > COLORS {
            return Err(Error::BadMesh);
        }
        Ok((setup, draws, rest))
    }
    /// The program with this number.
    pub fn program(&self, number: usize) -> Option<&Program> {
        self.programs.get(number)?.as_ref()
    }

    /// Checks the mesh of a draw. Returns bytes of jobs and of parameters that it makes,
    /// or `None` if it cannot be done.
    pub fn check_mesh(&self, ls: &LocalStore, program: &Program, mesh: &Mesh, extras: &Extras) -> Option<[u32; 2]> {
        let mask = extras.mask(ls.word(program.header + 0x10));
        let is_sound = mesh.uv_sets <= UV_SETS && mesh.hole_size(mask) <= BUFFER - 128
            && mesh.inputs(0, extras).iter().flatten().all(|&(address, size)| can_be_input(address, size));
        let patches = program.patch_count(ls);
        let (mut jobs, mut parameters) = (self.mesh_job.descriptor, PARAMETERS);
        if patches != 0 {
            jobs += self.constants_job.descriptor;
            parameters += 16 * patches + 32;
        }
        is_sound.then_some([jobs, parameters])
    }
    /// Checks every draw with `check`, which returns the same, and whether the new jobs
    /// have room.
    pub fn check_all(&self, mut check: impl FnMut(u32) -> Result<[u32; 2], Error>) -> Result<(), Error> {
        let (mut jobs, mut parameters) = (0, 0);
        for i in self.first..self.end {
            let own = check(i)?;
            jobs += u64::from(own[0]);
            parameters += u64::from(own[1]);
        }
        if jobs > self.jobs_size.into() || parameters > self.parameters_size.into() {
            return Err(Error::OutputTooSmall);
        }
        Ok(())
    }
}

/// Whether a transfer can load an input. The original leaves out others, but counts
/// them.
pub(crate) fn can_be_input(address: u32, size: u32) -> bool {
    let is_small = size < 16 && (size == 0 || size.is_power_of_two() && address % size == 0);
    size <= MOST && (is_small || (address | size) % 16 == 0)
}

/// Bits of an attribute mask that only draws with the streams for them keep.
mod stream {
    pub const SKIN: u32 = 0x8000;
    pub const DELTAS: u32 = 0x2_0000;
    /// A stream to blend with. No program has this bit of its own.
    pub const MORPH: u32 = 0x1000_0000;
}

/// What a draw can have besides its mesh. An address of 0 says that it does not.
#[derive(Clone, Copy)]
pub(crate) struct Extras {
    /// Differences of the positions, 12 bytes for each vertex.
    pub deltas: u32,
    /// Coordinates in place of the first set, 4 bytes for each vertex, and a word with them.
    pub uv: [u32; 2],
    /// Another form of the mesh: bytes for each vertex, how much of it, and bits that say
    /// what of it.
    pub morph: u32,
    pub morph_stride: u32,
    pub morph_factor: u32,
    pub morph_kind: u32,
    /// The matrices of bones, and their size.
    pub bones: (u32, u32),
}
impl Extras {
    pub const NONE: Self =
        Self { deltas: 0, uv: [0; 2], morph: 0, morph_stride: 0, morph_factor: ONE, morph_kind: 0, bones: (0, 0) };

    /// What the job that draws gets of a program's attribute mask.
    pub fn mask(&self, mask: u32) -> u32 {
        let mut mask = mask;
        if self.deltas == 0 {
            mask &= !stream::DELTAS;
        }
        if self.bones.0 == 0 && !on(Fault::SkinWithoutBones) {
            mask &= !stream::SKIN;
        }
        if self.morph != 0 {
            mask |= stream::MORPH;
        }
        mask
    }
}

/// The part of a draw about its mesh.
pub(crate) struct Mesh {
    pub uv_sets: u32,
    /// Indices that it can have at most after the culling.
    most_indices: u32,
    indices: u32,
    vertices: u32,
    /// Bytes of the packed vertices.
    source_size: u32,
    segments: u32,
    source: u32,
    index_address: u32,
    segment_address: u32,
}
impl Mesh {
    pub fn read(word: impl Fn(u32) -> u32) -> Self {
        Self {
            uv_sets: word(0) >> 5 & 15, most_indices: word(4), indices: word(0xC), vertices: word(0x10), source_size: word(0x14),
            segments: word(0x18), source: word(0x1C), index_address: word(0x20), segment_address: word(0x24),
        }
    }
    /// Bytes of commands that draw it: the program's attributes decide how many.
    pub fn hole_size(&self, mask: u32) -> u32 {
        /// Indices that one method can draw.
        const SPLIT: u32 = 0x7_FF00;
        let mut words = match mask & (attribute::NORMAL | attribute::TANGENT) {
            m if m & attribute::NORMAL == 0 => 10,
            attribute::NORMAL => 12,
            _ => 16,
        };
        words += mask & attribute::COLOR;
        if mask & attribute::UV != 0 {
            words += 2 * (0..self.uv_sets).filter(|i| mask & attribute::FIRST_UV << i != 0).count() as u32;
        }
        let splits = self.most_indices.saturating_sub(1) / SPLIT;
        words += 10 + 0x800 * splits + (self.most_indices - SPLIT * splits).div_ceil(256);
        (4 * words + 143) & !127
    }
    /// Address and size of the job's inputs.
    pub fn inputs(&self, parameters: u32, extras: &Extras) -> [Option<(u32, u32)>; 8] {
        let size = |count: u32, each: u32, more: u32| count.checked_mul(each).and_then(|size| size.checked_add(more)).unwrap_or(!0);
        let quads = |size: u32| size.checked_next_multiple_of(16).unwrap_or(!0);
        let stream = |address: u32, each: u32| (address != 0).then(|| (address, quads(size(self.vertices, each, 0))));
        [
            Some((parameters, PARAMETERS)),
            Some((self.segment_address, size(self.segments, 32, 32))),
            Some((self.index_address, quads(size(self.indices, 2, 0)))),
            Some((self.source, self.source_size)),
            stream(extras.deltas, 12),
            stream(extras.uv[0], 4),
            stream(extras.morph, extras.morph_stride),
            (extras.bones.0 != 0).then_some(extras.bones),
        ]
    }
    /// Bytes that the job needs for its output and between its steps.
    fn output_and_scratch(&self, mask: u32, stride: u32, hole: u32, extras: &Extras) -> (u32, u32) {
        let each = match mask {
            m if m & attribute::TANGENT != 0 => 40,
            m if m & attribute::NORMAL != 0 => 28,
            _ => 16,
        };
        let vertices = a16(self.vertices.wrapping_mul(stride).wrapping_add(16));
        let once = vertices.wrapping_add(a16(2 * self.indices + 16));
        let mut output = once.wrapping_add(hole).wrapping_add(272);
        let mut scratch = self.vertices.wrapping_mul(each);
        if self.segments > 1 {
            // Two segments at a time.
            output = output.wrapping_add(once);
            scratch = scratch.wrapping_add(a16(self.source_size) + a16(2 * self.indices));
            for (address, each) in [(extras.deltas, 12), (extras.uv[0], 4), (extras.morph, extras.morph_stride)] {
                if address != 0 {
                    scratch = scratch.wrapping_add(a16(self.vertices.wrapping_mul(each)));
                }
            }
        }
        if on(Fault::OutputSizeOff) {
            output += 16;
        }
        (output, scratch)
    }
}

/// The job while it runs.
pub(crate) struct Builder<'a, 'b, 's, T> {
    pub out: Writer<'a, 'b, T>,
    setup: &'s Setup,
    pub state: RenderState,
    jobs: Stream,
    parameters: Stream,
    /// Kept from one draw to the next: the matrix, the vertex program that the RSX has,
    /// and its attributes with their stride.
    world: [u32; 16],
    loaded: u32,
    attributes: [u32; 2],
    /// How to multiply.
    arithmetic: (Backend, bool),
    /// Two words for the job that draws.
    surface: [u32; 2],
}

/// World matrix times view.
struct Product([u32; 16], [u32; 16]);
impl Work for Product {
    type Output = [u32; 16];
    fn run<A: Arith>(self, a: &mut A) -> [u32; 16] {
        exactly!(a, product, &self.0, &self.1)
    }
}
#[inline(always)]
fn product<A: Arith>(a: &mut A, m: &[u32; 16], view: &[u32; 16]) -> [u32; 16] {
    let mut rows = [0, 4, 8, 12].map(|at| [0, 1, 2, 3].map(|k| m[at + k]));
    let view = [0, 4, 8, 12].map(|at| numbers(a, [0, 1, 2, 3].map(|k| view[at + k])));
    for row in &mut rows {
        let v = numbers(a, *row);
        let [x, y, z, w] = [a.lane::<0>(v), a.lane::<1>(v), a.lane::<2>(v), a.lane::<3>(v)];
        // From the second on, not from the first.
        let sum = a.fm(y, view[1]);
        let sum = a.fma(x, view[0], sum);
        let sum = if on(Fault::FourthRowEarly) {
            let sum = a.fma(w, view[3], sum);
            a.fma(z, view[2], sum)
        } else {
            let sum = a.fma(z, view[2], sum);
            a.fma(w, view[3], sum)
        };
        *row = bits(a, sum);
    }
    rows.as_flattened().try_into().unwrap()
}
/// Columns as rows.
fn transposed(m: &[u32; 16]) -> [u32; 16] {
    std::array::from_fn(|i| m[4 * (i % 4) + i / 4])
}

impl<'a, 'b, 's, T: Host> Builder<'a, 'b, 's, T> {
    /// Checks what is left to check, and loads the control block. Nothing outside has
    /// changed yet. `arithmetic` is a backend, and `float_rz` as in
    /// [`crate::transfer::Options`].
    pub fn new(
        ls: &'a mut LocalStore<'b>, entry: Entry, t: &'a mut T, setup: &'s Setup, at: &Layout, frame: &Frame,
        arithmetic: (Backend, bool),
    ) -> Result<Self, Error> {
        let scratch = ls.word(entry.context + 0x20);
        let rooms = [setup.jobs_size, setup.parameters_size].map(|size| size.min(STREAM));
        // A stream has room for what is taken from it at once.
        let most = setup.programs.iter().flatten().map(|program| 16 * program.patch_count(ls)).max().unwrap_or(0);
        if most > rooms[1] {
            return Err(Error::OutputTooSmall);
        }
        let bottom = entry.stack.checked_sub(frame.size).ok_or(Error::LocalStoreFull)?;
        fits(entry.stack, 0)?;
        if scratch % 16 != 0 || scratch + BUFFER + rooms[0] + rooms[1] + 0x800 > bottom {
            return Err(Error::LocalStoreFull);
        }
        let spu = ls.word(SPU_NUMBER).checked_sub(if on(Fault::ControlOfNextSpu) { FIRST_SPU - 1 } else { FIRST_SPU });
        let control = ls.word(setup.parameters + at.control).wrapping_add(128 * spu.ok_or(Error::BadMesh)?);
        let k = setup.places;
        let call = ls.word(k + 0x18);
        if control % 16 != 0 {
            return Err(Error::Halts);
        }
        for (address, size) in [(call, 4), (ls.word(k + 8), setup.jobs_size), (ls.word(k + 0x10), setup.parameters_size)] {
            // Its last word is inside, so all of it is.
            t.peek(address + size.max(4) - 4, &mut [0; 4]).ok_or(Error::BadDescriptor)?;
        }

        let constants = std::array::from_fn(|i| ls.words4(setup.constants + 16 * i as u32));
        let flags = [0, 4].map(|at| ls.word(setup.parameters + at));
        let state = RenderState::new(constants, flags, setup.defaults, ls.byte(k + 0x24) != 0);
        let surface = [ls.word(k + 0x1C), ls.word(k + 0x20)];
        let stream = |base, room, at| Stream { base, room, used: 0, address: ls.word(k + at) };
        let jobs = stream(scratch + BUFFER, rooms[0], 8);
        let parameters = stream(scratch + BUFFER + rooms[0], rooms[1], 0x10);
        let places = Places { buffer: scratch, control: bottom + frame.control, poll: bottom - POLL, call: bottom - CALL };
        let out = Writer::new(ls, t, places, control)?;
        Ok(Self { out, setup, state, jobs, parameters, world: IDENTITY, loaded: 0, attributes: [0; 2], arithmetic, surface })
    }
    /// Sends everything that is left.
    pub fn finish(mut self) -> Result<(), Error> {
        let call = self.word(self.setup.places + 0x18);
        self.out.finish(call)?;
        self.parameters.send(&mut self.out)?;
        self.jobs.send(&mut self.out)
    }

    pub fn word(&self, at: u32) -> u32 {
        self.out.ls.word(at)
    }
    /// One of the matrices in the parameters.
    fn matrix(&self, at: u32) -> [u32; 16] {
        std::array::from_fn(|i| self.word(self.setup.parameters + at + 4 * i as u32))
    }
    pub fn set_world(&mut self, m: [u32; 16]) -> Result<(), Error> {
        let (backend, float_rz) = self.arithmetic;
        let product = with_arithmetic(backend, float_rz, Product(m, self.matrix(VIEW)));
        self.world = m;
        self.out.vertex_constants(0, &transposed(&m))?;
        self.out.vertex_constants(12, &transposed(&product))
    }

    /// Selects both programs. Returns the hole for the fragment program's constants, if
    /// it takes some.
    pub fn bind(&mut self, program: &Program) -> Result<Option<u32>, Error> {
        let Program { header, microcode, fragment, .. } = *program;
        if self.loaded != header {
            self.loaded = header;
            self.vertex_program(header, microcode)?;
            for i in 0..self.word(header + 0xC) {
                let (vector, number) = (self.out.ls.words4(header + 0x18 + 16 * i), self.out.ls.half(header + 0x11C + 8 * i));
                self.out.vertex_constants(number.into(), &vector)?;
            }
            self.attributes = [0x10, 0x14].map(|at| self.word(header + at));
        }
        self.fragment_program(fragment)?;
        let takes_constants = program.patch_count(self.out.ls) != 0;
        if takes_constants { self.out.hole(PROGRAM_HOLE).map(Some) } else { Ok(None) }
    }
    fn vertex_program(&mut self, header: u32, microcode: u32) -> Result<(), Error> {
        const LOAD_AND_START: u32 = method(2, 0x1E9C);
        const CODE: u32 = 0x0B80;
        const INPUTS: u32 = method(1, 0x1FF0);
        const REGISTERS: u32 = method(1, 0x1EF8);
        let [start, instructions, inputs] = [0, 2, 4].map(|at| u32::from(self.out.ls.half(header + at)));
        let registers = self.out.ls.byte(header + 6);
        let words: Vec<u32> = (0..4 * instructions).map(|i| self.word(microcode + 4 * i)).collect();
        let packets = words.chunks(32);
        self.out.room((words.len() + packets.len()) as u32 + 7)?;
        self.out.put(&[LOAD_AND_START, start, start]);
        for packet in packets {
            self.out.put(&[method(packet.len() as u32, CODE)]);
            self.out.put(packet);
        }
        let most = if on(Fault::RegistersOffByOne) { 31 } else { 32 };
        self.out.put(&[INPUTS, inputs, REGISTERS, if registers > most { 0x30_FFFF } else { 0x20_FFFF }]);
        Ok(())
    }
    fn fragment_program(&mut self, at: u32) -> Result<(), Error> {
        const PROGRAM: u32 = method(1, 0x08E4);
        const OUTPUTS: u32 = method(1, 0x1FF4);
        const COORDINATES: u32 = method(1, 0x0B40);
        const CONTROL: u32 = method(1, 0x1D60);
        /// In the RSX's own memory; in main memory, where the job with the constants
        /// puts its copy.
        const LOCATION: [u32; 2] = [2, 1];
        let location = LOCATION[usize::from(self.word(at + 0x20) != 0 && !on(Fault::PatchedLikePlain))];
        let program = [PROGRAM, self.word(at) & 0x1FFF_FFFF | location, OUTPUTS, self.word(at + 4)];
        self.out.emit(&program)?;
        let [used, two, centroid] = [8, 10, 12].map(|k| u32::from(self.out.ls.half(at + k)));
        for i in (0..16).filter(|i| used >> i & 1 != 0) {
            self.out.emit(&[COORDINATES + 4 * i, two >> i & 1 | (centroid >> i & 1) << 4])?;
        }
        let registers = u32::from(self.out.ls.byte(at + 0x14)).max(2);
        let control = registers << 24 | self.word(at + 0x10);
        self.out.emit(&[CONTROL, control])
    }

    /// The job 84AB28AB for the mesh at `at`.
    pub fn make_mesh_job(&mut self, at: u32, extras: &Extras) -> Result<(), Error> {
        let mesh = Mesh::read(|k| self.word(at + k));
        let [mask, stride] = self.attributes;
        self.out.vertex_attributes(mask, stride, mesh.uv_sets)?;
        let mask = extras.mask(mask);
        const LINES: u32 = 1;
        const STRIP: u32 = 3;
        const TRIANGLES: u32 = 5;
        let kind = match self.surface {
            [0, _] => LINES,
            [_, 0x405] => TRIANGLES,
            _ => STRIP,
        };
        let kind = if extras.morph != 0 { kind | extras.morph_kind } else { kind };
        let size = mesh.hole_size(mask);
        let (local, address) = self.parameters.take(&mut self.out, PARAMETERS)?;
        let job = self.setup.mesh_job;
        let hole = self.out.hole(size)?;
        self.out.ls.set_words(local, &[
            job.word, hole, size, mask, stride, kind, extras.deltas, extras.uv[0], extras.uv[1], extras.morph, extras.morph_factor,
            extras.morph_stride,
        ]);
        for (k, matrix) in [(0x30, self.matrix(0x48)), (0x70, self.world), (0xB0, self.matrix(VIEW))] {
            self.out.ls.set_words(local + k, &matrix);
        }
        self.out.ls.set_word(local + 0xF0, 0);
        let (output, scratch) = mesh.output_and_scratch(mask, stride, size, extras);
        let inputs: Vec<_> = mesh.inputs(address, extras).into_iter().flatten().collect();
        self.make_job(&job, &inputs, 0, output, scratch >> 3 & 0xFFFF, mesh.segments > 1)
    }
    /// The job F65B77DD for a fragment program. `hole` is the one before the draw.
    pub fn make_constants_job(&mut self, program: &Program, hole: u32) -> Result<(), Error> {
        let count = program.patch_count(self.out.ls);
        let (local, constants) = self.parameters.take(&mut self.out, 16 * count)?;
        for i in 0..count {
            let number = self.out.ls.half(program.patches + PATCH * i + 0x3E);
            self.out.ls.set_words(local + 16 * i, &self.state.constants[usize::from(number)]);
        }
        let (local, address) = self.parameters.take(&mut self.out, 32)?;
        let [size, code, patches] = [0x1C, 0x18, 0x24].map(|k| self.word(program.fragment + k));
        let job = self.setup.constants_job;
        // The job releases the program's place once this draw is over.
        let last_hole = self.out.hole(PROGRAM_HOLE)?;
        self.out.ls.set_words(local, &[count, size, hole, PROGRAM_HOLE, last_hole, PROGRAM_HOLE, job.word, 0]);
        let inputs = [(address, 32), (code, size), (patches, PATCH * count), (constants, 16 * count)];
        self.make_job(&job, &inputs, 1, 0x400, 0, false)
    }
    fn make_job(&mut self, job: &NewJob, inputs: &[(u32, u32)], kind: u32, output: u32, scratch: u32, is_double: bool) -> Result<(), Error> {
        let mut words = [0; 64];
        words[..2].copy_from_slice(&job.image);
        words[2] = (job.size << 16) | (8 * inputs.len() as u32);
        words[4] = kind;
        words[5] = inputs.iter().fold(0, |sum, (_, size)| sum + size);
        words[6] = output;
        words[7] = scratch;
        words[11] = u32::from(is_double) << 24;
        for (entry, (address, size)) in words[12..].chunks_mut(2).zip(inputs) {
            entry.copy_from_slice(&[*size, *address]);
        }
        let (local, _) = self.jobs.take(&mut self.out, job.descriptor)?;
        self.out.ls.set_words(local, &words[..job.descriptor as usize / 4]);
        Ok(())
    }
}
