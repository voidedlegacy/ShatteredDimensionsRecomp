//! Job 5234025349DF0019: turns a list of draws into commands for the RSX and into
//! jobs that finish them.
//!
//! For each draw it writes state, programs and constants into a command buffer
//! ([`crate::command_writer`]), and leaves holes. It then makes a job 84AB28AB, which
//! writes the vertices and fills one hole, and if the fragment program takes
//! constants a job F65B77DD, which patches the program and fills two more.
//!
//! Inputs: parameters (0x250 bytes), 141 constants, counts and places (0x30), the list
//! of draws, the first two draws, and for each program its header, the header of its
//! fragment program, microcode, and where that takes constants.
//!
//! **Everything is checked before the first byte goes out**, all draws included, so
//! that a job it cannot do is refused without a trace. Only what the PPU answers is
//! not known by then.

use crate::draw_builder::{Builder, Extras, Frame, IDENTITY, Layout, Mesh, PROGRAMS, Program, Setup, TEXTURES};
use crate::fault::{Fault, on};
use crate::host::Host;
use crate::local_store::LocalStore;
use crate::render_state::{CONSTANTS, SHADOW_WRAPS, set_texture};
use crate::transfer::{Backend, Entry, Error, Transfer, command, inputs};
use crate::vector::ONE;

/// Bytes of a draw.
const RECORD: u32 = 0x610;
/// The first four inputs, two draws, and four for each program.
const INPUTS: usize = 6 + 4 * PROGRAMS;
const LAYOUT: Layout = Layout { control: 0x88, jobs: 0x90 };
const FRAME: Frame = Frame { size: 0xE10, control: 0x230 };
const RECORD_TAG: u32 = 9;

/// Flags of a draw.
mod flag {
    pub const TRANSFORM: u32 = 2;
    pub const STATE: u32 = 4;
    pub const OWN_PROGRAM: u32 = 8;
    pub const SHADOW: u32 = 0x10;
    pub const SHADOW_FILTER: u32 = 0x20;
}

/// A word of a draw that is not in the local store.
fn word(record: &[u8; RECORD as usize], at: u32) -> u32 {
    u32::from_be_bytes(record[at as usize..][..4].try_into().unwrap())
}

/// The program of a draw with these flags and this number of its own.
fn choose(setup: &Setup, flags: u32, own: u32) -> Option<&Program> {
    let chosen = setup.draws_choose && (flags & flag::OWN_PROGRAM != 0 || on(Fault::ProgramFlagIgnored));
    setup.program(if chosen { own as usize } else { setup.program })
}

/// Bytes of jobs and of parameters that a draw makes. `None` if it cannot be done.
fn check_draw(setup: &Setup, ls: &LocalStore, record: &[u8; RECORD as usize]) -> Option<[u32; 2]> {
    let flags = word(record, 0);
    let program = choose(setup, flags, word(record, 0x320))?;
    if flags & flag::OWN_PROGRAM != 0 {
        let count = word(record, 0x324);
        let fits = count <= (RECORD - 0x328) / 20;
        if !fits || (0..count).any(|i| word(record, 0x328 + 20 * i) as usize >= CONSTANTS) {
            return None;
        }
    }
    let has_shadow = flags & flag::TRANSFORM != 0 && flags & flag::SHADOW != 0;
    if has_shadow && word(record, 0x70) != 0 && ls.word(setup.defaults + 0xC) >= TEXTURES {
        return None;
    }
    let uv = if has_shadow { word(record, 0x98) } else { 0 };
    setup.check_mesh(ls, program, &Mesh::read(|at| word(record, 4 + at)), &Extras { uv: [uv, 0], ..Extras::NONE })
}

/// Runs the job that is set up in `ls`. `float_rz` is as in
/// [`crate::transfer::Options`]. It needs mailboxes.
pub fn run<T: Host>(ls: &mut LocalStore, entry: Entry, t: &mut T, backend: Backend, float_rz: bool) -> Result<(), Error> {
    if t.mailboxes().is_none() {
        return Err(Error::NeedsHost);
    }
    let (inputs, count) = inputs::<INPUTS>(ls, entry)?;
    let inputs = inputs.get(..count).ok_or(Error::BadMesh)?;
    let (setup, slots, _) = Setup::read(ls, inputs, &LAYOUT, |inputs, [first, end]| {
        // The two buffers for draws.
        let mut slots = [inputs.next(RECORD)?; 2];
        if end - first != 1 {
            slots[(first + 1) as usize & 1] = inputs.next(RECORD)?;
        }
        Ok(slots)
    })?;
    // Whether every draw can be done.
    setup.check_all(|i| {
        let mut record = [0; RECORD as usize];
        if i == setup.first {
            let at = slots[i as usize & 1] as usize;
            record.copy_from_slice(&ls.0[at..at + RECORD as usize]);
        } else {
            let address = ls.word(setup.list + 4 * i);
            if address % 16 != 0 {
                return Err(Error::Halts);
            }
            t.peek(address, &mut record).ok_or(Error::BadDescriptor)?;
        }
        check_draw(&setup, ls, &record).ok_or(Error::BadMesh)
    })?;

    let mut builder = Builder::new(ls, entry, t, &setup, &LAYOUT, &FRAME, (backend, float_rz))?;
    builder.set_world(IDENTITY)?;
    for i in setup.first..setup.end {
        let [this, next] = [0, 1].map(|k| slots[(i + k) as usize & 1]);
        let has_next = i + 1 < setup.end;
        if has_next {
            // It comes while this one is done.
            let address = builder.word(setup.list + 4 * (i + 1));
            let get = Transfer { command: command::GET, local: next, address, size: RECORD, tag: RECORD_TAG };
            builder.out.t.transfer(builder.out.ls, get)?;
        }
        draw(&mut builder, &setup, this)?;
        if has_next {
            builder.out.t.wait(1 << RECORD_TAG);
            // It was sound before; somebody may have changed it.
            let at = next as usize;
            let record = builder.out.ls.0[at..at + RECORD as usize].try_into().unwrap();
            check_draw(&setup, builder.out.ls, &record).ok_or(Error::BadLateInput)?;
        }
    }
    builder.finish()
}

fn draw<T: Host>(b: &mut Builder<T>, setup: &Setup, at: u32) -> Result<(), Error> {
    let flags = b.word(at);
    b.state.constants[14] = b.out.ls.words4(at + 0x9C);
    if flags & flag::OWN_PROGRAM != 0 {
        for i in 0..b.word(at + 0x324) {
            let entry = at + 0x328 + 20 * i;
            b.state.constants[b.word(entry) as usize] = b.out.ls.words4(entry + 4);
        }
    }
    if flags & flag::STATE != 0 {
        b.state.set(&mut b.out, at + 0xB0, (0, 0))?;
    }
    let program = choose(setup, flags, b.word(at + 0x320)).ok_or(Error::BadLateInput)?;
    let first_hole = b.bind(program)?;
    let mut extras = Extras::NONE;
    if flags & flag::TRANSFORM != 0 {
        let world = std::array::from_fn(|i| b.word(at + 0x2C + 4 * i as u32));
        b.set_world(world)?;
        b.state.constants[55] = [ONE, ONE, ONE, b.word(at + 0x6C)];
        if flags & flag::SHADOW != 0 {
            extras.uv = [b.word(at + 0x98), b.word(setup.defaults + 0x10)];
            if b.word(at + 0x70) != 0 && !on(Fault::ShadowSkipped) {
                shadow(b, setup, at, flags & flag::SHADOW_FILTER != 0)?;
            }
        }
    }
    b.make_mesh_job(at + 4, &extras)?;
    if let Some(hole) = first_hole {
        b.make_constants_job(program, hole)?;
    }
    if flags & flag::STATE != 0 {
        b.state.restore(&mut b.out, at + 0xB0)?;
    }
    Ok(())
}
/// The texture with shadows, and a constant for it.
fn shadow<T: Host>(b: &mut Builder<T>, setup: &Setup, at: u32, has_filter: bool) -> Result<(), Error> {
    let [x, y, z, _] = b.out.ls.words4(at + 0x74);
    b.state.constants[80] = [x, y, z, 0];
    let unit = b.word(setup.defaults + 0xC);
    let filter = if has_filter { 7 } else { 0 };
    set_texture(&mut b.out, unit, at + 0x80, filter << 20 | SHADOW_WRAPS)
}
