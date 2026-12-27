//! Starting, running and ending the game's audio: `AudioMgr`'s part of it, and the
//! part of Sony's MultiStream that runs on the PPU.
//!
//! `AudioMgr` has a thread ([`mixer_thread_run`]) that has the SPUs mix two blocks
//! ([`signal_spu`]) whenever two are free in the port's ring, and then tells the
//! game which streams need data ([`generate_callbacks`]). The ring and its read
//! index are the only way to the audio device: see [`crate::audio_backend`].
//!
//! The state is shared with SPU programs, with the rest of MultiStream and with
//! other threads. It stays in guest memory, and is read again after every call.
//! What these call and in which order is the original's. Scratch registers are
//! not reproduced.
//!
//! The rules: `docs/wave3_audio.md`, step 3B.

use crate::caller::{Caller, Frame};
use crate::float::{mul, narrow, single};
use crate::guest::{GuestCalls, GuestMemory, PpuContext, System};

/// `AudioMgr`, as offsets.
mod manager {
    /// There is one. Its thread uses it from here, whatever it is told.
    pub const ADDRESS: u32 = 0x0075_D260;
    pub const VTABLE: u32 = 0x0;
    pub const SPEAKERS: u32 = 0x4;
    /// The port's number, and how many rounds the thread has made.
    pub const PORT: u32 = 0x788;
    pub const ROUNDS: u32 = 0x78C;
    /// The thread: an object of its own, with these up to `THREAD_ID`.
    pub const THREAD: u32 = 0x790;
    pub const STOP: u32 = 0x798;
    pub const RUNNING: u32 = 0x799;
    pub const THREAD_NAME: u32 = 0x7A0;
    /// 64 bits.
    pub const THREAD_ID: u32 = 0x7E0;
    pub const MIXER_MEMORY: u32 = 0x7E8;
}
/// The thread's own, from `manager::THREAD`.
const THREAD_STOP: u32 = manager::STOP - manager::THREAD;

/// What a stream says about itself, for its gains.
mod stream {
    pub const FLAGS: u32 = 0xC;
    /// What it plays, 0, or [`NO_ASSET`].
    pub const ASSET: u32 = 0x10;
    pub const SOURCE: u32 = 0x84;
    /// The mixer's numbers for its two inputs. The second can be missing.
    pub const HANDLE: u32 = 0xC8;
    pub const SECOND_HANDLE: u32 = 0xCC;
    pub const NO_ASSET: u32 = -2i32 as u32;
    // FLAGS
    pub const STREAMED: u32 = 0x1;
    pub const FROM_SOURCE: u32 = 0x800;
}

/// MultiStream's variables.
mod mixer {
    /// The number of streams, a word.
    pub const STATE: u32 = 0x0078_E8E8;
    /// The block of the ring the next packet goes to.
    pub const CURSOR: u32 = STATE + 0x10;
    pub const PAUSED: u32 = STATE + 0x14;
    pub const PROFILED: u32 = STATE + 0x18;
    /// Set while streams are updated, and while the game is called back.
    pub const UPDATING: u32 = STATE + 0x1C;
    pub const CALLING_BACK: u32 = STATE + 0x20;
    /// Which of two lists is filled.
    pub const LIST: u32 = STATE + 0x24;
    /// A byte.
    pub const READY: u32 = STATE + 0x30;
    pub const HAS_EFFECTS: u32 = STATE + 0x3C;
    pub const PARITY: u32 = STATE + 0x44;
    /// With packets of 0x80 samples, two are one block: whether this is the second.
    pub const SECOND_HALF: u32 = STATE + 0x48;
    pub const BUFFER: u32 = STATE + 0x4C;
    pub const STARTED: u32 = STATE + 0x50;

    /// Not 0 when the output goes to memory, not to a port.
    pub const TO_MEMORY: u32 = 0x0083_3F90;
    /// The port: blocks in the ring (-1: no port yet), the address of its 64-bit
    /// read index, channels, and the ring.
    pub const BLOCKS: u32 = 0x006B_DC14;
    pub const READ_INDEX: u32 = 0x0083_3F94;
    pub const CHANNELS: u32 = 0x0083_3F98;
    pub const RING: u32 = 0x0083_3F9C;
    /// Samples in a packet, and how many flags ask for fewer than 0x400.
    pub const PACKET: u32 = 0x0083_3FAC;
    pub const SMALL_PACKETS: u32 = 0x0083_3FB0;

    /// Pointers to a flag for each stream, and to their records.
    pub const CALLBACK_FLAGS: u32 = 0x0083_3FB4;
    pub const STREAMS: u32 = 0x0083_3BA0;

    /// The two blocks of parameters the SPU program reads.
    pub const PARAMETERS: u32 = 0x0083_4100;
    pub const MORE_PARAMETERS: u32 = 0x0083_4200;
    pub const LISTS: u32 = 0x0083_4080;
    /// The areas around the mixer's memory that nobody should write to.
    pub const GUARDS: [u32; 2] = [0x0083_4288, 0x0083_42EC];
    pub const GUARD_COUNTER: u32 = 0x0083_42F8;
    /// Commands from other threads: twice how many, and the commands.
    pub const COMMANDS: u32 = 0x0083_42F0;
    pub const COMMAND_LIST: u32 = 0x0083_5E20;
    /// Points at a byte for each stream that command 2 clears.
    pub const BUSY_FLAGS: u32 = 0x0083_9E20;
    /// Not 0 if the program runs under SPURS, and what wakes it then: a word that
    /// says where its parameters are, a queue, and the size of an entry.
    pub const UNDER_SPURS: u32 = 0x0083_4304;
    pub const MESSAGE: u32 = 0x0083_4380;
    pub const MESSAGE_QUEUE: u32 = 0x0083_4400;
    pub const MESSAGE_TASK: u32 = 0x0083_5D00;
    /// The event flag it answers with, and the bits to wait for.
    pub const DONE: u32 = 0x0083_5D80;
    pub const DONE_BITS: u32 = 0x006B_DC18;
    /// Without SPURS, the SPU thread and the event queue.
    pub const SPU_THREAD: u32 = 0x0083_4308;
    pub const EVENT_QUEUE: u32 = 0x0083_5D04;
}

/// The callees.
mod guest {
    // AudioMgr, and the engine.
    pub const BASE_DESTRUCTOR: u32 = 0x0006_F150;
    pub const DESTRUCTOR: u32 = 0x0009_0194;
    pub const LOAD_REVERB: u32 = 0x0009_2860;
    pub const ALLOCATE: u32 = 0x002B_4C80;
    pub const DELETE: u32 = 0x002B_7B18;
    pub const FREE: u32 = 0x002B_7B40;
    pub const MEMCPY: u32 = 0x004B_A4AC;
    pub const PUTS: u32 = 0x004B_C040;
    pub const STRNCPY: u32 = 0x004D_5640;
    pub const PRINTF: u32 = 0x004D_5F10;
    pub const MEMSET: u32 = 0x004D_ECCC;
    // MultiStream.
    pub const PREPARE_STREAMS: u32 = 0x004F_AA1C;
    pub const SET_ERROR: u32 = 0x004F_B3B4;
    pub const CONFIGURE_SPEAKERS: u32 = 0x004F_B4C0;
    pub const CONFIGURE_PORT: u32 = 0x004F_BA78;
    pub const NEEDED_MEMORY: u32 = 0x004F_BC60;
    pub const GENERATE_CALLBACKS: u32 = 0x004F_BF40;
    pub const UPDATE_STREAMS: u32 = 0x004F_C28C;
    pub const CLOSE: u32 = 0x004F_D6F8;
    pub const SIGNAL_SPU: u32 = 0x004F_DA6C;
    pub const OPEN_UNDER_SPURS: u32 = 0x004F_E2B8;
    pub const SET_BUS: u32 = 0x0050_04A0;
    pub const SET_BUS_INPUT: u32 = 0x0050_0960;
    pub const SET_VOLUMES: u32 = 0x0050_1040;
    pub const SET_VOLUME_MATRIX: u32 = 0x0050_142C;
    pub const SET_ROUTE: u32 = 0x0050_2310;
    pub const START_STREAM: u32 = 0x0050_8794;
    pub const STOP_STREAM: u32 = 0x0050_8A14;
    pub const UPDATE_BUSES: u32 = 0x0050_D360;
    pub const LOAD_OF_SPUS: u32 = 0x0051_C9A8;
    pub const TRACE: u32 = 0x0051_CC04;
    pub const PROFILE: u32 = 0x0051_D2A4;
    pub const PROFILE_DONE: u32 = 0x0051_D6C8;
    pub const CAPTURE_EFFECTS: u32 = 0x0051_DD0C;
    pub const CAPTURE: u32 = 0x0051_DFE4;
    // The system's modules, through the stubs of the imports.
    pub const AUDIO_INIT: u32 = 0x005A_CFD8;
    pub const AUDIO_PORT_CLOSE: u32 = 0x005A_CFF8;
    pub const AUDIO_PORT_STOP: u32 = 0x005A_D018;
    pub const AUDIO_GET_PORT_CONFIG: u32 = 0x005A_D038;
    pub const AUDIO_PORT_START: u32 = 0x005A_D058;
    pub const AUDIO_QUIT: u32 = 0x005A_D078;
    pub const AUDIO_PORT_OPEN: u32 = 0x005A_D098;
    pub const EVENT_FLAG_WAIT: u32 = 0x005A_D5F8;
    pub const SEND_SIGNAL: u32 = 0x005A_D738;
    pub const THREAD_CREATE: u32 = 0x005A_D7B8;
}

/// The addresses are the originals', the sizes those of their stack frames.
mod frame {
    use super::{Frame, guest};
    pub const INITIALIZE: Frame = (0x0009_0380, 0x200);
    pub const THREAD_RUN: Frame = (0x0009_0010, 0x80);
    pub const DESTRUCTOR: Frame = (guest::DESTRUCTOR, 0x90);
    pub const DELETING_DESTRUCTOR: Frame = (0x0009_0314, 0x80);
    pub const DESTROY: Frame = (0x0009_0358, 0x70);
    pub const APPLY_GAINS: Frame = (0x0009_5CF0, 0xC0);
    pub const CONFIGURE_PORT: Frame = (guest::CONFIGURE_PORT, 0x80);
    pub const NEEDED_MEMORY: Frame = (guest::NEEDED_MEMORY, 0x80);
    pub const SIGNAL_SPU: Frame = (guest::SIGNAL_SPU, 0x110);
    pub const GENERATE_CALLBACKS: Frame = (guest::GENERATE_CALLBACKS, 0xA0);
}

/// The EBOOT's r2. A call to another module changes it.
const TOC: u64 = 0x006A_2EB8;

// System calls.
const THREAD_JOIN: u64 = 0x2C;
const EVENT_RECEIVE: u64 = 0x82;
const SLEEP: u64 = 0x8D;
const WRITE_SPU_SIGNAL: u64 = 0xBE;
/// What the join says when another thread joins already.
const BEING_JOINED: u32 = 0x8001_0002;

// MultiStream's errors.
const PAUSED: u32 = 0x007A_1201;
const BAD_ARGUMENT: u32 = 0x007A_1202;
const WRONG_ORDER: u32 = 0x007A_1203;

// Its messages.
const LAGGING: u32 = 0x005E_D698;
const NOT_INITIALIZED: u32 = 0x005E_D3B8;
const BAD_STREAMS: u32 = 0x005E_D248;
const BAD_BUSES: u32 = 0x005E_D290;
const BAD_SLOTS: u32 = 0x005E_D2D8;
const NAME_OF_NEEDED_MEMORY: u32 = 0x005E_2E18;
const NAME_OF_SIGNAL_SPU: u32 = 0x005E_2E80;
const GUARD_MESSAGES: [u32; 2] = [0x005E_D578, 0x005E_D608];

fn signed(word: u32) -> u64 {
    word as i32 as u64
}
/// An argument that is an address or a word.
fn argument(c: &PpuContext, register: usize) -> u32 {
    c.gpr[register] as u32
}
/// The place in one of a frame's or an object's fields.
fn at(object: u32, offset: u32) -> u32 {
    object.wrapping_add(offset)
}

/// Calls a function of the system.
fn import<const N: usize>(m: &mut Caller<impl GuestMemory, impl GuestCalls>, function: u32, arguments: [u32; N]) -> u32 {
    let result = m.call_module(function, arguments);
    m.c.gpr[2] = TOC;
    result
}
/// Makes a system call.
fn syscall<const N: usize>(
    m: &mut Caller<impl GuestMemory, impl GuestCalls>, system: &impl System, number: u64, arguments: [u64; N],
) -> u32 {
    m.c.gpr[3..3 + N].copy_from_slice(&arguments);
    m.c.gpr[11] = number;
    system.syscall(m.c);
    argument(m.c, 3)
}
fn sleep(m: &mut Caller<impl GuestMemory, impl GuestCalls>, system: &impl System, microseconds: u64) {
    syscall(m, system, SLEEP, [microseconds]);
}
/// What MultiStream does when it is used wrongly: it says so, and never returns.
/// The original keeps a processor busy with that.
fn stop_here() -> ! {
    loop {
        std::thread::park();
    }
}

// ==== AudioMgr ================================================================

/// 0x00090380: opens the port, starts the mixer and the effects, then the thread
/// for the `AudioMgr` at r3. r3 = whether all of it worked.
///
/// The results of the audio library are not looked at: it goes on with whatever
/// the port and its configuration are then.
pub fn initialize(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let manager = argument(c, 3);
    let started = Caller::new(c, memory, calls).framed(frame::INITIALIZE, |m| {
        open_port(m, manager);
        open_mixer(m, manager) && {
            route_buses(m);
            m.call_module(guest::LOAD_REVERB, [0x0075_DA60]) != 0
        } && start_thread(m, manager)
    });
    c.gpr[3] = started.into();
}

fn open_port(m: &mut Caller<impl GuestMemory, impl GuestCalls>, manager: u32) {
    let speakers = m.call_module(guest::CONFIGURE_SPEAKERS, [15]);
    m.write(at(manager, manager::SPEAKERS), speakers & 15);
    import(m, guest::AUDIO_INIT, []);
    // Channels, blocks and attributes, then a level of 0, which means the usual one.
    let (parameters, config) = (m.local(0x70), m.local(0x90));
    for (offset, value) in [(0, 8), (8, 8), (16, 0)] {
        m.memory.write_u64(at(parameters, offset), value);
    }
    m.write(at(parameters, 24), 0);
    import(m, guest::AUDIO_PORT_OPEN, [parameters, at(manager, manager::PORT)]);
    let port = m.read(at(manager, manager::PORT));
    m.write(at(manager, manager::ROUNDS), 0);
    import(m, guest::AUDIO_GET_PORT_CONFIG, [port, config]);
    m.call_module(guest::CONFIGURE_PORT, [parameters, config]);
}

/// Gives the mixer its memory and SPURS. Returns whether that worked.
fn open_mixer(m: &mut Caller<impl GuestMemory, impl GuestCalls>, manager: u32) -> bool {
    // Streams, buses, slots for effects, flags.
    let limits = m.local(0xB0);
    for (offset, value) in [(0, 0xEC), (4, 5), (8, 5), (12, 0x8A)] {
        m.write(at(limits, offset), value);
    }
    let size = m.call_module(guest::NEEDED_MEMORY, [limits]);
    let heap = m.read(0x006A_0538);
    let mixer_memory = m.call_module_wide(guest::ALLOCATE, [heap.into(), size.into(), 0x80, signed(u32::MAX), 0, 0]);
    m.write(at(manager, manager::MIXER_MEMORY), mixer_memory);
    // The priority on each of 8 SPUs: only the first one.
    let priorities = m.local(0x1C0);
    m.memory.write_u64(priorities, 1 << 56);
    let spurs = m.read(at(m.read(0x006A_088C), 4));
    m.call_module(guest::OPEN_UNDER_SPURS, [mixer_memory, limits, spurs, priorities]) == 0
}

/// The buses that all others end in: every channel stays where it is.
fn route_buses(m: &mut Caller<impl GuestMemory, impl GuestCalls>) {
    const MASTER: u32 = 0x8_0000;
    const DRY: u32 = 0x8_0005;
    let matrix = m.local(0xC0);
    m.call_module(guest::MEMCPY, [matrix, 0x0069_F62C, 0x100]);
    m.call_module(guest::SET_VOLUME_MATRIX, [MASTER, 0, matrix]);
    m.call_module(guest::SET_VOLUME_MATRIX, [DRY, 0, matrix]);
    m.call_module(guest::SET_BUS_INPUT, [DRY, 1, 1]);
    m.call_module(guest::SET_BUS_INPUT, [DRY, 0, 0]);
    m.call_module(guest::SET_BUS, [DRY, 0, 1]);
    m.with([1.0, 0.0]).call_module(guest::SET_ROUTE, [DRY, MASTER, 1, 0]);
    m.with([1.0, 0.0]).call_module(guest::SET_ROUTE, [DRY, MASTER, 0, 1]);
}

/// Starts [`mixer_thread_run`] in its thread. Returns whether that worked.
fn start_thread(m: &mut Caller<impl GuestMemory, impl GuestCalls>, manager: u32) -> bool {
    const NAME: u32 = 0x005C_C518;
    const NAME_SIZE: u32 = 0x40;
    const ENTRY: u32 = 0x0069_44E0;
    const STACK_SIZE: u32 = 0x4000;
    const NO_THREAD: u64 = 0xFFFF_FFFF;
    m.write_u8(at(manager, manager::STOP), 0);
    m.call_module(guest::STRNCPY, [at(manager, manager::THREAD_NAME), NAME, NAME_SIZE]);
    m.write_u8(at(manager, manager::THREAD_NAME + NAME_SIZE - 1), 0);
    let stack = m.read(0x0078_D108).wrapping_add(STACK_SIZE);
    m.write_u8(at(manager, manager::RUNNING), 1);
    let (id, thread) = (at(manager, manager::THREAD_ID), at(manager, manager::THREAD));
    let result = import(m, guest::THREAD_CREATE, [id, ENTRY, thread, 0, stack, 1, NAME]);
    if m.memory.read_u64(id) == NO_THREAD {
        m.write_u8(at(manager, manager::RUNNING), 0);
        return false;
    }
    result == 0
}

/// 0x00090010: what the thread at r3 does until it is told to stop. r3 = 0.
pub fn mixer_thread_run(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls, system: &impl System) {
    const PORT: u32 = manager::ADDRESS + manager::PORT;
    const ROUNDS: u32 = manager::ADDRESS + manager::ROUNDS;
    let stop = at(argument(c, 3), THREAD_STOP);
    Caller::new(c, memory, calls).framed(frame::THREAD_RUN, |m| {
        import(m, guest::AUDIO_PORT_START, [m.read(PORT)]);
        while m.read_u8(stop) == 0 {
            if m.call_module(guest::SIGNAL_SPU, []) == 0 {
                sleep(m, system, 1000);
            }
            m.call_module(guest::GENERATE_CALLBACKS, []);
            m.write(ROUNDS, m.read(ROUNDS).wrapping_add(1));
        }
        // Here, and not after the join: nobody writes to the ring any more.
        import(m, guest::AUDIO_PORT_STOP, [m.read(PORT)]);
    });
    c.gpr[3] = 0;
}

/// Waits for the thread, if it runs. `local` is where its result goes.
fn join(m: &mut Caller<impl GuestMemory, impl GuestCalls>, system: &impl System, manager: u32, local: u32) {
    let running = at(manager, manager::RUNNING);
    let id = m.memory.read_u64(at(manager, manager::THREAD_ID));
    m.memory.write_u64(local, 0);
    if syscall(m, system, THREAD_JOIN, [id, local.into()]) == BEING_JOINED {
        while m.read_u8(running) != 0 {
            sleep(m, system, 0);
        }
    }
}

/// 0x00090194: ends the audio of the `AudioMgr` at r3: the thread, the mixer, its
/// memory, the port and the library, in this order.
pub fn destructor(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls, system: &impl System) {
    let manager = argument(c, 3);
    let field = |offset| at(manager, offset);
    Caller::new(c, memory, calls).framed(frame::DESTRUCTOR, |m| {
        // The thread's own destructor tells it to stop too, and waits again.
        let stop = |m: &mut Caller<_, _>| {
            let runs = m.read_u8(field(manager::RUNNING)) != 0;
            m.write_u8(field(manager::STOP), 1);
            runs
        };
        let runs = stop(m);
        m.write(field(manager::VTABLE), 0x005E_5518);
        if runs {
            join(m, system, manager, m.local(0x78));
        }
        m.call_module(guest::CLOSE, []);
        m.call_module(guest::FREE, [m.read(field(manager::MIXER_MEMORY))]);
        import(m, guest::AUDIO_PORT_CLOSE, [m.read(field(manager::PORT))]);
        import(m, guest::AUDIO_QUIT, []);
        if stop(m) {
            m.write(field(manager::THREAD), 0x005E_5248);
            join(m, system, manager, m.local(0x70));
        }
        m.write(field(manager::THREAD), 0x005E_5220);
        m.call_module(guest::BASE_DESTRUCTOR, [manager]);
    });
}

/// 0x00090314: the same, then frees the object at r3. Nothing for 0.
pub fn deleting_destructor(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let manager = argument(c, 3);
    Caller::new(c, memory, calls).framed(frame::DELETING_DESTRUCTOR, |m| {
        if manager != 0 {
            m.call_module(guest::DESTRUCTOR, [manager]);
            m.call_module(guest::DELETE, [manager]);
        }
    });
}

/// 0x00090358: [`destructor`] under another name.
pub fn destroy(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let manager = argument(c, 3);
    Caller::new(c, memory, calls).framed(frame::DESTROY, |m| m.call_module(guest::DESTRUCTOR, [manager]));
}

/// 0x00095CF0: gives the mixer the gains of the stream at r3: the 7 at r4, for all
/// speakers but the subwoofer, times f1, and f2 for the effects.
pub fn apply_stream_gains(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    /// Among 8 channels.
    const SUBWOOFER: u32 = 3;
    let (stream, gains, dry, wet) = (argument(c, 3), argument(c, 4), c.fpr[1], c.fpr[2]);
    let field = |offset| at(stream, offset);
    Caller::new(c, memory, calls).framed(frame::APPLY_GAINS, |m| {
        let (dry_gains, wet_gains) = (m.local(0x70), m.local(0x90));
        let mut from = gains;
        for channel in 0..8 {
            let [mut to_speaker, mut to_effects] = [0; 2];
            if channel != SUBWOOFER {
                to_speaker = narrow(single(mul(m.single(from), dry)));
                to_effects = narrow(wet);
                from = at(from, 4);
            }
            m.write(at(dry_gains, 4 * channel), to_speaker);
            m.write(at(wet_gains, 4 * channel), to_effects);
        }
        let has_second = m.read(field(stream::SECOND_HANDLE)) != u32::MAX;
        let set = |m: &mut Caller<_, _>, wet: u64, input: u64, gains: u32| {
            let handle = signed(m.read(field(stream::HANDLE)));
            m.call_module_wide(guest::SET_VOLUMES, [handle, wet, input, gains.into()]);
        };
        set(m, 0, 0, dry_gains);
        if has_second {
            set(m, 1, 0, wet_gains);
        }
        if !is_mono(m, stream) {
            set(m, 0, 1, dry_gains);
        }
    });
}

/// Whether what a stream plays has one channel. Otherwise its second one needs
/// gains too.
fn is_mono(m: &Caller<impl GuestMemory, impl GuestCalls>, stream: u32) -> bool {
    let is_one = |address| m.read(address) == 1;
    let asset = m.read(at(stream, stream::ASSET));
    if asset == stream::NO_ASSET {
        return true;
    }
    if asset == 0 {
        return false;
    }
    let flags = m.read(at(stream, stream::FLAGS));
    let source = || m.read(at(m.read(at(stream, stream::SOURCE)), 0x8));
    let streamed = flags & stream::STREAMED != 0;
    is_one(at(asset, if streamed { 0x30 } else { 0x3C })) || flags & stream::FROM_SOURCE != 0 && is_one(at(source(), 0x30))
}

// ==== MultiStream =============================================================

fn set_error(m: &mut Caller<impl GuestMemory, impl GuestCalls>, error: u32) {
    m.call_module(guest::SET_ERROR, [error]);
}

/// 0x004FBA78: `cellMSSystemConfigureLibAudio`. r3 = the parameters a port was
/// opened with, r4 = its configuration. r3 = 0, or -1.
pub fn configure_port(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let (parameters, config) = (argument(c, 3), argument(c, 4));
    let result = Caller::new(c, memory, calls).framed(frame::CONFIGURE_PORT, |m| {
        let error = if m.read(mixer::TO_MEMORY) != 0 {
            WRONG_ORDER
        } else if parameters == 0 || config == 0 {
            BAD_ARGUMENT
        } else {
            let (ring, read_index) = (m.read(at(config, 0x1C)), m.read(config));
            // Both have 64 bits there.
            let (channels, blocks) = (m.memory.read_u64(parameters) as u32, m.memory.read_u64(at(parameters, 8)) as u32);
            m.write(mixer::READ_INDEX, read_index);
            m.write(mixer::BLOCKS, blocks);
            m.write(mixer::CURSOR, 0);
            m.write(mixer::CHANNELS, channels);
            m.write(mixer::RING, ring);
            0
        };
        set_error(m, error);
        if error == 0 { 0 } else { u64::MAX }
    });
    c.gpr[3] = result;
}

/// 0x004FBC60: `cellMSSystemGetNeededMemorySize`. r3 = how many streams, buses and
/// slots for effects there are, and flags. r3 = bytes, or -1.
///
/// This is also what sets the size of a packet.
pub fn needed_memory(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls) {
    let is_null = c.gpr[3] == 0;
    let limits = argument(c, 3);
    let result = Caller::new(c, memory, calls).framed(frame::NEEDED_MEMORY, |m| {
        let size = if is_null { None } else { memory_for(m, limits) };
        set_error(m, if size.is_some() { 0 } else { BAD_ARGUMENT });
        size.unwrap_or(u32::MAX)
    });
    c.gpr[3] = signed(result);
}

fn memory_for(m: &mut Caller<impl GuestMemory, impl GuestCalls>, limits: u32) -> Option<u32> {
    let [streams, buses, slots] = [
        (0, 1, 0x200, BAD_STREAMS),
        (4, 0, 0x1F, BAD_BUSES),
        (8, 0, 7, BAD_SLOTS),
    ].map(|(offset, least, most, message)| {
        let value = m.read(at(limits, offset));
        if !(least..=most).contains(&value) {
            m.call_module_wide(guest::PRINTF, [message.into(), NAME_OF_NEEDED_MEMORY.into(), signed(value)]);
            stop_here();
        }
        value
    });
    let flags = m.read(at(limits, 0xC));
    let has = |flag: u32| flags & flag != 0;

    let (mut packet, mut small) = (0x400, 0);
    for (flag, samples) in [(0x10, 0x80), (0x20, 0x100), (0x40, 0x200)] {
        if has(flag) {
            packet = samples;
            small += 1;
        }
    }
    m.write(mixer::SMALL_PACKETS, small);
    m.write(mixer::PACKET, packet);
    if small != 0 {
        return None; // these only work without a port
    }

    let mut size = 0xDC8 * streams + 2 * streams; // records
    size += (0xC40 + 0x1_0000) * (buses + 1);
    size += (0x3000 + 0xC0) * slots;
    size += 0x5980 + 0x1000 + 0x1_0000 - 0x2F17; // whatever there is one of
    if has(0x1) {
        size += 8 * (streams + streams % 2) + 0x1A0;
    }
    if has(0x2) {
        size += streams * packet * 8;
    }
    if has(0x4) {
        size += 0x8000;
    }
    if has(0x80) {
        size += 0x40 * (buses + 1) * (streams + buses + 1); // routes
    }
    Some(size)
}

/// Tells the profiler something.
fn trace(m: &mut Caller<impl GuestMemory, impl GuestCalls>, event: u32, status: u32, [r9, r10]: [u64; 2], numbers: [f64; 4]) {
    m.with(numbers).call_module_wide(guest::TRACE, [event.into(), status.into(), 0, 0, 0, 0, r9, r10]);
}

/// 0x004FDA6C: `cellMSSystemSignalSPU`. Waits until there is room in the ring, has
/// the SPUs mix a packet into it, and updates the streams. r3 = where the packet
/// went, or 0 if there was nothing to do.
pub fn signal_spu(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls, system: &impl System) {
    let result = Caller::new(c, memory, calls).framed(frame::SIGNAL_SPU, |m| mix_packet(m, system));
    c.gpr[3] = result.into();
}

fn mix_packet(m: &mut Caller<impl GuestMemory, impl GuestCalls>, system: &impl System) -> u32 {
    let captures = m.read(0x0078_F180);
    // A packet of 0x400 samples is two blocks, and those of 0x80 and 0x100 are one.
    let is_small = m.read(mixer::SMALL_PACKETS) != 0 && matches!(m.read(mixer::PACKET), 0x80 | 0x100);
    let blocks_needed = if is_small { 1 } else { 2 };
    if m.read_u8(mixer::READY) != 1 {
        m.call_module(guest::PRINTF, [NOT_INITIALIZED, NAME_OF_SIGNAL_SPU]);
        stop_here();
    }
    check_guards(m);
    let error = if m.read(mixer::TO_MEMORY) == 0 && m.read(mixer::BLOCKS) == u32::MAX {
        WRONG_ORDER
    } else if m.read(mixer::PAUSED) != 0 {
        PAUSED
    } else {
        0
    };
    if error != 0 {
        set_error(m, error);
        trace(m, 0x5A, error, [0; 2], [0.0; 4]);
        return 0;
    }
    run_commands(m);
    // Where this packet goes comes from the cursor as it is before the wait.
    let (output, has_to_wait) = set_parameters(m, captures);
    let lag = if has_to_wait { wait_for_room(m, system, blocks_needed) } else { 0 };
    if m.read(mixer::PROFILED) != 0 && m.read(mixer::TO_MEMORY) == 0 && lag > 2 {
        m.call_module_wide(guest::PRINTF, [LAGGING.into(), lag.wrapping_sub(blocks_needed) as u64]);
    }

    let load = m.cleared(0x70, 2);
    m.call_module(guest::LOAD_OF_SPUS, [load, load + 4]);
    let number = |word: u32| single((word as i32).into());
    let numbers = [m.read(mixer::CURSOR), lag as u32, m.read(load), m.read(load + 4)].map(number);
    trace(m, 0x5A, 0, [m.read(0x0083_429C).into(), 0x880], numbers);
    m.call_module(guest::UPDATE_BUSES, []);
    m.call_module(guest::PREPARE_STREAMS, []);
    hand_over_lists(m);
    run_spu_program(m, system);
    after_mixing(m, system);

    if captures != 0 {
        capture(m);
    }
    set_error(m, 0);
    output
}

/// Every 96th time, looks whether something wrote around the mixer's memory.
fn check_guards(m: &mut Caller<impl GuestMemory, impl GuestCalls>) {
    let count = m.read(mixer::GUARD_COUNTER);
    m.write(mixer::GUARD_COUNTER, count.wrapping_add(1));
    if count as i32 <= 0x5E {
        return;
    }
    for i in 0..0x80 {
        for (guard, message) in mixer::GUARDS.into_iter().zip(GUARD_MESSAGES) {
            if m.read_u8(at(m.read(guard), i)) != 0x55 {
                m.call_module(guest::PUTS, [message]);
            }
        }
    }
    m.write(mixer::GUARD_COUNTER, 0);
}

/// Does what other threads asked for. A command is two words: what in bits 28 and
/// 29 and the stream in the lowest 11, then a value.
fn run_commands(m: &mut Caller<impl GuestMemory, impl GuestCalls>) {
    let mut words = 0;
    while words < m.read(mixer::COMMANDS) as i32 {
        let command = at(mixer::COMMAND_LIST, 4 * words as u32);
        let (value, what) = (m.read(at(command, 4)), m.read(command));
        let stream = what & 0x7FF;
        match what >> 28 & 3 {
            0 => _ = m.call_module_wide(guest::STOP_STREAM, [stream.into(), signed(value), 0]),
            1 => _ = m.call_module_wide(guest::START_STREAM, [stream.into(), signed(value), 0]),
            2 => m.write_u8(at(m.read(mixer::BUSY_FLAGS), stream), 0),
            _ => {}
        }
        words += 2;
    }
}

/// Fills in most of what the SPU program is told. Returns where its output goes,
/// and whether that is a ring that has to have room for it.
fn set_parameters(m: &Caller<impl GuestMemory, impl GuestCalls>, captures: u32) -> (u32, bool) {
    let to_memory = m.read(mixer::TO_MEMORY);
    let (half, cursor) = (m.read(mixer::SECOND_HALF), m.read(mixer::CURSOR));
    let (ring, channels) = (m.read(mixer::RING), m.read(mixer::CHANNELS));
    let addresses = [(0x10, 0x0087_7400), (0x14, 0x0087_7404), (0x1C, 0x0087_7408), (0x20, 0x0087_740C)];
    m.write(mixer::COMMANDS, 0);
    for (offset, address) in addresses {
        m.write(at(mixer::MORE_PARAMETERS, offset), m.read(address).wrapping_mul(captures));
    }
    let parameter = |offset, value| m.write(at(mixer::PARAMETERS, offset), value);
    parameter(0x44, m.read(0x0083_4280));
    parameter(0x4C, cursor);
    parameter(0x50, m.read(mixer::BLOCKS));
    parameter(0x54, (half << 1).wrapping_add(to_memory));
    parameter(0x58, ring);
    parameter(0x5C, channels);
    if to_memory != 0 {
        let buffer = m.read(mixer::BUFFER);
        parameter(0x48, buffer);
        return ((buffer << 14).wrapping_add(m.read(0x0083_42A0)), false);
    }
    // 0x100 singles for each channel.
    (ring.wrapping_add((cursor << 10).wrapping_mul(channels)), half == 0)
}

/// Waits until the port has played `needed` blocks after the cursor, and moves that
/// past them. Returns how many there were.
///
/// The ring being all played looks like nothing being played: a mixer that comes 8
/// blocks late waits for 8 more.
fn wait_for_room(m: &mut Caller<impl GuestMemory, impl GuestCalls>, system: &impl System, needed: i32) -> i32 {
    if m.read(mixer::STARTED) == 0 {
        let index = m.memory.read_u64(m.read(mixer::READ_INDEX)) as u32;
        m.write(mixer::CURSOR, index);
        m.write(mixer::STARTED, 1);
    }
    let (cursor, lag) = loop {
        let index = m.read(at(m.read(mixer::READ_INDEX), 4)) as i32;
        let cursor = m.read(mixer::CURSOR) as i32;
        let mut lag = index.wrapping_sub(cursor);
        if index < cursor {
            lag = lag.wrapping_add(m.read(mixer::BLOCKS) as i32);
        }
        if index != cursor && lag >= needed {
            break (cursor, lag);
        }
        sleep(m, system, 800);
    };
    // Two packets of 0x80 are one block: the second one moves it.
    if m.read(mixer::PACKET) != 0x80 {
        move_cursor(m, cursor.wrapping_add(needed));
    }
    lag
}
fn move_cursor(m: &Caller<impl GuestMemory, impl GuestCalls>, to: i32) {
    let blocks = m.read(mixer::BLOCKS) as i32;
    m.write(mixer::CURSOR, if to < blocks { to } else { to.wrapping_sub(blocks) } as u32);
}

/// Copies what was prepared to where the SPU program reads it, and starts the
/// other one of the two lists.
fn hand_over_lists(m: &mut Caller<impl GuestMemory, impl GuestCalls>) {
    const ROUTES: u32 = 0x0083_4298;
    const ROUTES_COPY: u32 = 0x0083_429C;
    let list = |index: u32| mixer::LISTS.wrapping_add(index << 6);
    let other = |index: u32| 1u32.wrapping_sub(index);
    let (to, from) = (m.read(0x0083_3FC8), m.read(0x0083_3FCC));
    m.call_module(guest::MEMCPY, [to, from, 0x200]);
    let index = m.read(mixer::LIST);
    m.write(mixer::PARITY, other(m.read(mixer::PARITY)));
    m.call_module(guest::MEMSET, [list(other(index)), 0, 0x40]);
    let index = m.read(mixer::LIST);
    m.write(at(mixer::PARAMETERS, 0x78), list(index));
    m.write(mixer::LIST, other(index));
    m.call_module(guest::MEMCPY, [m.read(ROUTES_COPY), m.read(ROUTES), 0x880]);
}

/// Has the SPU program mix, and waits for it.
fn run_spu_program(m: &mut Caller<impl GuestMemory, impl GuestCalls>, system: &impl System) {
    if m.read(mixer::UNDER_SPURS) == 0 {
        let thread = m.read(mixer::SPU_THREAD);
        syscall(m, system, WRITE_SPU_SIGNAL, [thread.into(), mixer::PARAMETERS.into()]);
    } else {
        let task = m.read(mixer::MESSAGE_TASK);
        m.write(mixer::MESSAGE, mixer::PARAMETERS);
        import(m, guest::SEND_SIGNAL, [mixer::MESSAGE_QUEUE, task]);
    }
    if m.read(mixer::UNDER_SPURS) == 0 {
        // The event comes in registers, and nobody looks at it.
        let (queue, event) = (m.read(mixer::EVENT_QUEUE), m.local(0x78));
        syscall(m, system, EVENT_RECEIVE, [queue.into(), event.into(), 0]);
    } else {
        import(m, guest::EVENT_FLAG_WAIT, [mixer::DONE, mixer::DONE_BITS, 1]);
    }
}

/// Clears the buffer the program has used, then lets the streams go on: not while
/// the game is called back, and [`generate_callbacks`] waits for this in turn.
fn after_mixing(m: &mut Caller<impl GuestMemory, impl GuestCalls>, system: &impl System) {
    const USED: u32 = mixer::PARAMETERS + 0x10;
    let buffer = (m.read(USED) << 9).wrapping_add(m.read(0x0083_42B0));
    m.call_module(guest::MEMSET, [buffer, 0, 0x200]);
    m.write(USED, 1u32.wrapping_sub(m.read(USED)));
    while m.read(mixer::CALLING_BACK) != 0 {
        sleep(m, system, 1000);
    }
    if m.read(mixer::PACKET) == 0x80 {
        let half = m.read(mixer::SECOND_HALF);
        if half != 0 {
            move_cursor(m, (m.read(mixer::CURSOR) as i32).wrapping_add(1));
        }
        m.write(mixer::SECOND_HALF, 1u32.wrapping_sub(half));
    }
    m.write(mixer::UPDATING, 1);
    m.call_module(guest::UPDATE_STREAMS, []);
    let buffer = m.read(mixer::BUFFER);
    m.write(mixer::UPDATING, 0);
    m.write(mixer::BUFFER, (buffer == 0).into());
}

/// Hands the packet to the debugging tools.
fn capture(m: &mut Caller<impl GuestMemory, impl GuestCalls>) {
    let send = |m: &mut Caller<_, _>, function, buffer| {
        let packet = signed(m.read(mixer::PACKET));
        m.call_module_wide(function, [m.read(buffer).into(), packet]);
    };
    send(m, guest::CAPTURE, 0x0083_42A4);
    if m.read(mixer::HAS_EFFECTS) != 0 {
        send(m, guest::CAPTURE_EFFECTS, 0x0083_42B4);
    }
    if m.read(mixer::PROFILED) != 0 {
        m.call_module(guest::PROFILE, [m.read(0x0083_3FA0)]);
    }
    trace(m, 0x5B, 0, [0; 2], [0.0; 4]);
    m.call_module(guest::PROFILE_DONE, []);
}

/// 0x004FBF40: `cellMSSystemGenerateCallbacks`. Calls the game back for each stream
/// that has something to tell, and takes its flag away.
pub fn generate_callbacks(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls, system: &impl System) {
    const RECORD: u32 = 0x490;
    let mut m = Caller::new(c, memory, calls);
    m.framed(frame::GENERATE_CALLBACKS, |m| {
        while m.read(mixer::UPDATING) != 0 {
            sleep(m, system, 10);
        }
        let (flags, streams) = (m.read(mixer::CALLBACK_FLAGS), m.read(mixer::STATE));
        trace(m, 0x4B, 0, [flags.into(), signed(streams)], [0.0; 4]);
        m.write(mixer::CALLING_BACK, 1);
        // A callback can end streams, or have the mixer move its tables.
        let mut stream = 0;
        while (stream as i32) < m.read(mixer::STATE) as i32 {
            let flag = m.read_u8(at(m.read(mixer::CALLBACK_FLAGS), stream)) as i8;
            if flag != 0 {
                let record = at(m.read(mixer::STREAMS), stream.wrapping_mul(RECORD));
                let wide = |offset| m.memory.read_u64(at(record, offset));
                let (callback, user) = (wide(0x28), wide(0x30) as u32);
                if callback != 0 {
                    let (data, bytes) = (wide(0x2A0) as u32, m.read(at(record, 0x290)));
                    m.call_descriptor_wide(callback as u32, [stream.into(), user.into(), flag as u64, data.into(), signed(bytes)]);
                }
                m.write_u8(at(m.read(mixer::CALLBACK_FLAGS), stream), 0);
            }
            stream += 1;
        }
        m.write(mixer::CALLING_BACK, 0);
    });
    // The original ends in this one, from its caller's frame.
    c.gpr[3] = 0;
    calls.direct(c, guest::SET_ERROR);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_backend::tests::SharedRam;
    use std::sync::Arc;
    use std::sync::mpsc::{Sender, channel};
    use std::time::Duration;

    /// Reports each call, with r3 to r5.
    struct Calls(Sender<(u32, [u64; 3])>);
    impl GuestCalls for Calls {
        fn indirect(&self, _: &mut PpuContext) { unreachable!() }
        fn original(&self, _: &mut PpuContext, _: u32) { unreachable!() }
        fn direct(&self, c: &mut PpuContext, address: u32) {
            self.0.send((address, [c.gpr[3], c.gpr[4], c.gpr[5]])).unwrap();
        }
    }
    impl System for Calls {
        fn timebase(&self) -> u64 { unreachable!() }
        fn syscall(&self, _: &mut PpuContext) { unreachable!() }
    }
    fn context(argument: u32) -> PpuContext {
        let mut c = PpuContext::default();
        (c.gpr[1], c.gpr[3]) = (0x2000, argument.into());
        c
    }

    /// The one thing the comparison with the originals cannot run.
    #[test]
    fn wrong_use_is_reported_and_never_returns() {
        type Run = fn(&mut PpuContext, &SharedRam, &Calls);
        let needed: Run = |c, memory, calls| needed_memory(c, memory, calls);
        let signal: Run = |c, memory, calls| signal_spu(c, memory, calls, calls);
        let name = u64::from(NAME_OF_NEEDED_MEMORY);
        for (run, limits, expected) in [
            (needed, [0, 5, 5, 0], [BAD_STREAMS.into(), name, 0]),
            (needed, [0x201, 5, 5, 0], [BAD_STREAMS.into(), name, 0x201]),
            (needed, [u32::MAX, 0x20, 8, 0], [BAD_STREAMS.into(), name, u64::MAX]),
            (needed, [0x200, 0x20, 8, 0], [BAD_BUSES.into(), name, 0x20]),
            (needed, [1, 0x1F, 8, 0], [BAD_SLOTS.into(), name, 8]),
            (signal, [0; 4], [NOT_INITIALIZED.into(), NAME_OF_SIGNAL_SPU.into(), 0]),
        ] {
            let memory = Arc::new(SharedRam::new(0x88_0000));
            (0x100..).step_by(4).zip(limits).for_each(|(at, value)| memory.write_u32(at, value));
            let (send, calls) = channel();
            let theirs = memory.clone();
            // It is still there when the tests are done.
            let thread = std::thread::spawn(move || run(&mut context(0x100), &theirs, &Calls(send)));
            assert_eq!(calls.recv().unwrap(), (guest::PRINTF, expected));
            assert!(calls.recv_timeout(Duration::from_millis(30)).is_err(), "it goes on");
            assert!(!thread.is_finished());
        }
    }

    #[test]
    fn the_games_mixer_needs_this_much() {
        let memory = SharedRam::new(0x84_0000);
        let (send, calls) = channel();
        (0x100..).step_by(4).zip([0xEC, 5, 5, 0x8A]).for_each(|(at, value)| memory.write_u32(at, value));
        let mut c = context(0x100);
        needed_memory(&mut c, &memory, &Calls(send));
        assert_eq!(c.gpr[3], 0x34_18E1);
        let (function, [error, ..]) = calls.recv().unwrap();
        assert_eq!((function, error), (guest::SET_ERROR, 0));
    }
}
