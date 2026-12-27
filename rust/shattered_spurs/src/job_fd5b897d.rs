//! Job FD5B897D86EC5628: like [`crate::job_52340253`], for draws that can have more:
//! bones, two more vertex streams, textures of their own, and always a render state.
//!
//! A draw is in up to four pieces: a record, two blocks A and B, and a list of
//! textures. Three buffers take turns. While a draw is done, the record of the one after
//! the next comes in, and the rest of the next.
//!
//! Inputs: parameters (0x250 bytes), 141 constants, counts and places (0x30), the list
//! of draws, the first draw's record, A and B, the second one's record if there is one,
//! four for each program as there, and the first draw's textures if it has some.

use crate::draw_builder::{Builder, Extras, Frame, Layout, Mesh, PROGRAMS, Program, Setup, TEXTURES};
use crate::fault::{Fault, on};
use crate::host::Host;
use crate::local_store::LocalStore;
use crate::math::{IntegersOnly, exact};
use crate::render_state::{CONSTANTS, TEXTURE_ENTRY};
use crate::single::{V3, div, length};
use crate::transfer::{Backend, Entry, Error, Transfer, command, inputs};
use crate::vector::ONE;

/// Bytes of a draw's pieces.
const RECORD: u32 = 0x300;
const A: u32 = 0x10;
const B: u32 = 0x340;
/// Textures that a buffer has room for.
const TEXTURE_LIST: u32 = 4;
const TEXTURES_SIZE: u32 = TEXTURE_LIST * TEXTURE_ENTRY;
/// Entries that B has room for.
const OWN_CONSTANTS: u32 = 37;
/// The first four inputs, five of draws, and four for each program.
const INPUTS: usize = 9 + 4 * PROGRAMS;
const LAYOUT: Layout = Layout { control: 0x94, jobs: 0x98 };
const FRAME: Frame = Frame { size: 0x1BA0, control: 0xEC0 };
/// Where in the frame the buffers are that are no inputs.
mod frame {
    pub const RECORD: u32 = 0x4E0;
    pub const A: [u32; 2] = [0xD0, 0xE0];
    pub const B: [u32; 2] = [0x7E0, 0xB20];
    pub const TEXTURES: [u32; 3] = [0x360, 0x3E0, 0x460];
}
const RECORD_TAG: u32 = 9;

/// Three numbers in the parameters: where a draw with bones is.
const ORIGIN: u32 = 0x88;
/// The bit in the second word of flags for them. All draws have program 0 then.
const HAS_ORIGIN: u32 = 0x40_0000;
/// Bits in the first word of flags: what vertex constant 13 is.
const COLOR_OF_A: u32 = 0x10;
const NO_COLOR: u32 = 0x20;
const ONLY_ALPHA: u32 = 0x80;

/// Flags of a draw.
mod flag {
    pub const MORE_STREAMS: u32 = 1;
    pub const VECTORS: u32 = 2;
    pub const NORMAL: u32 = 4;
    pub const COLOR_OF_ID: u32 = 8;
}
/// The render state of a record, and its mesh.
const STATE: u32 = 0x50;
const MESH: u32 = 0x2D8;
/// Of the state's flags.
const WANTS_TEXTURES: u32 = 4;

/// Where the pieces of a draw are in the local store.
#[derive(Clone, Copy, Default)]
struct Slot {
    record: u32,
    a: u32,
    b: u32,
    textures: u32,
}

/// The pieces of a draw but for A, wherever they are.
struct Draw<'a> {
    record: &'a [u8],
    b: &'a [u8],
    textures: &'a [u8],
}
fn word(bytes: &[u8], at: u32) -> u32 {
    bytes.get(at as usize..).and_then(|bytes| bytes.first_chunk()).map_or(0, |bytes| u32::from_be_bytes(*bytes))
}
impl<'a> Draw<'a> {
    fn new(ls: &'a LocalStore, slot: Slot) -> Self {
        let bytes = |at: u32, size: u32| &ls.0[at as usize..][..size as usize];
        Self { record: bytes(slot.record, RECORD), b: bytes(slot.b, B), textures: bytes(slot.textures, TEXTURES_SIZE) }
    }
}

/// Whether draws choose their programs, and the program of those that do not.
fn choice(setup: &Setup, flags: [u32; 2]) -> (bool, usize) {
    if flags[1] & HAS_ORIGIN != 0 { (false, 0) } else { (setup.draws_choose && !on(Fault::OwnProgramIgnored), setup.program) }
}
/// The program of a draw, by the word in B for it.
fn choose(setup: &Setup, flags: [u32; 2], own: u32) -> Option<&Program> {
    let (can_choose, program) = choice(setup, flags);
    setup.program(if can_choose { (own & 255) as usize } else { program })
}
/// What a record asks for besides its mesh.
fn extras(word: impl Fn(u32) -> u32) -> Extras {
    let mut extras = Extras { deltas: word(0x2C4), ..Extras::NONE };
    let bones = word(0x2C0);
    if bones > 1 {
        extras.bones = (word(0x2BC), bones.saturating_mul(64));
    }
    if word(0) & flag::MORE_STREAMS != 0 {
        extras.morph = word(0x2C8);
        extras.morph_kind = word(0x2CC);
        extras.morph_stride = word(0x2D0);
        extras.morph_factor = word(0x2D4);
    }
    extras
}
/// Bytes of jobs and of parameters that a draw makes. `None` if it cannot be done.
fn check_draw(setup: &Setup, ls: &LocalStore, flags: [u32; 2], draw: &Draw) -> Option<[u32; 2]> {
    let record = |at| word(draw.record, at);
    let program = choose(setup, flags, word(draw.b, 0x2E8))?;
    let count = word(draw.b, 0);
    if count > OWN_CONSTANTS || (0..count).any(|i| word(draw.b, 20 * i + 4) as usize >= CONSTANTS) {
        return None;
    }
    let entries = draw.textures.chunks(TEXTURE_ENTRY as usize).take((textures_size(draw.record)? / TEXTURE_ENTRY) as usize);
    if entries.into_iter().any(|entry| u32::from(entry[0]) >= TEXTURES) {
        return None;
    }
    setup.check_mesh(ls, program, &Mesh::read(|at| record(MESH + at)), &extras(record))
}
/// Bytes of a record's list of textures. `None` if a buffer has no room for it, or if the
/// state wants textures and there is no list: it would take that of another draw.
fn textures_size(record: &[u8]) -> Option<u32> {
    let [count, address] = [0x2B4, 0x2B8].map(|at| word(record, at));
    if address != 0 {
        (count <= TEXTURE_LIST).then_some(TEXTURE_ENTRY * count)
    } else {
        (count == 0 || word(record, STATE) & WANTS_TEXTURES == 0).then_some(0)
    }
}

/// Runs the job that is set up in `ls`. `float_rz` is as in
/// [`crate::transfer::Options`]. It needs mailboxes.
pub fn run<T: Host>(ls: &mut LocalStore, entry: Entry, t: &mut T, backend: Backend, float_rz: bool) -> Result<(), Error> {
    if t.mailboxes().is_none() {
        return Err(Error::NeedsHost);
    }
    let bottom = entry.stack.checked_sub(FRAME.size).filter(|_| entry.stack < 0x4_0000).ok_or(Error::LocalStoreFull)?;
    let (inputs, count) = inputs::<INPUTS>(ls, entry)?;
    let inputs = inputs.get(..count).ok_or(Error::BadMesh)?;
    let (setup, slots, mut rest) = Setup::read(ls, inputs, &LAYOUT, |inputs, [first, end]| {
        let turn = first as usize % 3;
        let mut slots = [Slot::default(); 3];
        slots[turn] = Slot { record: inputs.next(RECORD)?, a: inputs.next(A)?, b: inputs.next(B)?, textures: 0 };
        let second = if end - first != 1 { inputs.next(RECORD)? } else { 0 };
        slots[(turn + 1) % 3] = Slot { record: second, a: bottom + frame::A[0], b: bottom + frame::B[0], textures: 0 };
        slots[(turn + 2) % 3] = Slot { record: bottom + frame::RECORD, a: bottom + frame::A[1], b: bottom + frame::B[1], textures: 0 };
        for (i, at) in frame::TEXTURES.into_iter().enumerate() {
            slots[(turn + i) % 3].textures = bottom + at;
        }
        Ok(slots)
    })?;
    let slot = |i: u32| slots[i as usize % 3];
    let flags = [0, 4].map(|at| ls.word(setup.parameters + at));

    // Whether every draw can be done.
    let first = slot(setup.first);
    let record = &ls.0[first.record as usize..][..RECORD as usize];
    let size = if word(record, 0x2B8) == 0 { 0 } else { textures_size(record).ok_or(Error::BadMesh)? };
    let own_textures = if size == 0 { 0 } else { rest.next(size)? };
    setup.check_all(|i| {
        let mut textures = [0; TEXTURES_SIZE as usize];
        if i == setup.first {
            textures[..size as usize].copy_from_slice(&ls.0[own_textures as usize..][..size as usize]);
            let draw = Draw { textures: &textures, ..Draw::new(ls, first) };
            return check_draw(&setup, ls, flags, &draw).ok_or(Error::BadMesh);
        }
        let (mut record, mut b) = ([0; RECORD as usize], [0; B as usize]);
        let address = ls.word(setup.list + 4 * i);
        t.peek(address, &mut record).ok_or(Error::BadDescriptor)?;
        let size = textures_size(&record).ok_or(Error::BadMesh)?;
        let [a_at, b_at, textures_at] = [4, 8, 0x2B8].map(|at| word(&record, at));
        t.peek(a_at, &mut [0; A as usize]).ok_or(Error::BadDescriptor)?;
        t.peek(b_at, &mut b).ok_or(Error::BadDescriptor)?;
        t.peek(textures_at, &mut textures[..size as usize]).ok_or(Error::BadDescriptor)?;
        if (address | a_at | b_at | textures_at) % 16 != 0 {
            return Err(Error::Halts);
        }
        check_draw(&setup, ls, flags, &Draw { record: &record, b: &b, textures: &textures }).ok_or(Error::BadMesh)
    })?;

    let mut builder = Builder::new(ls, entry, t, &setup, &LAYOUT, &FRAME, (backend, float_rz))?;
    builder.out.ls.copy(own_textures, first.textures, size);
    for i in setup.first..setup.end {
        let [this, next, after] = [0, 1, 2].map(|k| slot(i + k));
        let get = |builder: &mut Builder<T>, local, address, size| {
            let get = Transfer { command: command::GET, local, address, size, tag: RECORD_TAG };
            builder.out.t.transfer(builder.out.ls, get)
        };
        if i + 2 < setup.end {
            let address = builder.word(setup.list + 4 * (i + 2));
            get(&mut builder, after.record, address, RECORD)?;
        }
        let has_next = i + 1 < setup.end;
        if has_next {
            let record = &builder.out.ls.0[next.record as usize..][..RECORD as usize];
            let size = textures_size(record).ok_or(Error::BadLateInput)?;
            let [a, b, textures] = [4, 8, 0x2B8].map(|at| word(record, at));
            get(&mut builder, next.a, a, A)?;
            get(&mut builder, next.b, b, B)?;
            if textures != 0 {
                get(&mut builder, next.textures, textures, size)?;
            }
        }
        draw(&mut builder, &setup, flags, this)?;
        if has_next {
            builder.out.t.wait(1 << RECORD_TAG);
            // It was sound before; somebody may have changed it.
            check_draw(&setup, builder.out.ls, flags, &Draw::new(builder.out.ls, next)).ok_or(Error::BadLateInput)?;
        }
    }
    builder.finish()
}

fn draw<T: Host>(builder: &mut Builder<T>, setup: &Setup, flags: [u32; 2], slot: Slot) -> Result<(), Error> {
    let Slot { record, a, b, textures } = slot;
    let own = builder.word(record);
    let mut world: [u32; 16] = std::array::from_fn(|i| builder.word(record + 0xC + 4 * i as u32));
    let bones = builder.word(record + 0x2C0);
    if flags[1] & HAS_ORIGIN != 0 && bones != 0 {
        for (k, place) in world[12..15].iter_mut().enumerate() {
            let origin = builder.word(setup.parameters + ORIGIN + 4 * k as u32);
            // The one bone's matrix is the world.
            *place = if bones == 1 && !on(Fault::OriginAlwaysAdded) { origin } else { exact::fa(*place, origin) };
        }
    }
    builder.set_world(world)?;

    let ls = &*builder.out.ls;
    let constants = &mut builder.state.constants;
    let byte = |at: u32| u32::from(ls.byte(at));
    constants[55] = [ONE, ONE, ONE, ls.word(record + 0x4C)];
    let has_id = own & flag::COLOR_OF_ID != 0;
    if flags[0] & COLOR_OF_A != 0 {
        const PART: u32 = 0x3B80_8080; // 1 / 255, cut
        let [red, green, blue] = [0, 1, 2].map(|k| exact::fm(exact::from_u32(byte(a + k)), PART));
        constants[13] = [red, green, blue, ls.word(a + 4)];
    } else if flags[0] & NO_COLOR != 0 {
        constants[13] = [0; 4];
    } else if flags[0] & ONLY_ALPHA != 0 {
        constants[13] = [0, 0, 0, ONE];
    } else if has_id {
        const PART: u32 = 0x3B80_0000; // 1 / 256
        let order = if on(Fault::IdColorsTurned) { [2, 0, 1, 3] } else { [0, 1, 2, 3] };
        constants[13] = order.map(|k| exact::fm(exact::from_u32(byte(a + 8 + k) + 1), PART));
    }
    if own & flag::VECTORS != 0 {
        // Two matrices of three columns: a column of the one, then of the other.
        for (i, column) in [0, 3, 1, 4, 2, 5].into_iter().enumerate() {
            let [x, y, z] = [0, 6, 12].map(|row| ls.word(b + 0x2F8 + 4 * (column + row)));
            constants[81 + i] = [x, y, z, ONE];
        }
    }
    if own & flag::NORMAL != 0 {
        let normal: V3 = [0, 4, 8].map(|k| ls.word(b + 0x2EC + k));
        let length = length::<IntegersOnly>(normal);
        let [x, y, z] = if length & 0x7F80_0000 == 0 || on(Fault::NormalNotScaled) {
            normal
        } else {
            let part = div::<IntegersOnly>(ONE, length);
            normal.map(|x| exact::fm(x, part))
        };
        constants[63] = [x, y, z, ONE];
    }
    for entry in (b..).step_by(20).take(ls.word(b) as usize) {
        constants[ls.word(entry + 4) as usize] = ls.words4(entry + 8);
    }

    let count = builder.word(record + 0x2B4);
    builder.state.set(&mut builder.out, record + STATE, (textures, count))?;
    let program = choose(setup, flags, builder.word(b + 0x2E8)).ok_or(Error::BadLateInput)?;
    let first_hole = builder.bind(program)?;
    let extras = extras(|at| builder.word(record + at));
    builder.make_mesh_job(record + MESH, &extras)?;
    if let Some(hole) = first_hole {
        builder.make_constants_job(program, hole)?;
    }
    builder.state.restore(&mut builder.out, record + STATE)?;
    // The jobs above have copies of all they need.
    let constants = &mut builder.state.constants;
    if (flags[0] & (COLOR_OF_A | NO_COLOR | ONLY_ALPHA) != 0 || has_id) && !on(Fault::ConstantStaysAfterDraw) {
        constants[13] = [0; 4];
    }
    constants[55] = [0x3F8C_CCCC; 4]; // 1.1
    constants[63] = [0; 4];
    Ok(())
}
